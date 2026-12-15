use std::collections::BTreeMap;
use std::sync::Arc;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent::checkpoint::FilesChangedSummary;
use crate::ncx::types::{ChatMessage, FunctionCall, ResponseMeta, TokenUsage, ToolCall};

const MAX_STORED_TOOL_OUTPUT_CHARS: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    PendingApproval,
    Running,
    Succeeded,
    Rejected,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInvocationRecord {
    pub call_id: String,
    pub tool_name: String,
    pub source_label: String,
    pub arguments_json: String,
    pub diff_preview: Option<String>,
    pub output: String,
    pub status: ToolStatus,
    pub duration_ms: u64,
}

impl ToolInvocationRecord {
    pub fn clamp_output_for_memory(&mut self) {
        if self.output.chars().count() > MAX_STORED_TOOL_OUTPUT_CHARS {
            self.output = self
                .output
                .chars()
                .take(MAX_STORED_TOOL_OUTPUT_CHARS)
                .collect();
            self.output.push_str("\n...[clamped for memory]");
        }
        self.output.shrink_to_fit();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssistantTurn {
    pub id: Uuid,
    pub timestamp_utc: String,
    pub model_id: Arc<str>,
    #[serde(default)]
    pub reasoning: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tool_invocations: Vec<ToolInvocationRecord>,
    #[serde(default)]
    pub usage: Option<TokenUsage>,
    #[serde(default)]
    pub meta: Option<ResponseMeta>,
    #[serde(default)]
    pub interrupted: bool,
    #[serde(default)]
    pub files_changed: Option<FilesChangedSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConversationTurn {
    User {
        id: Uuid,
        timestamp_utc: String,
        content: String,
    },
    Assistant(Box<AssistantTurn>),
    SystemNotice {
        id: Uuid,
        timestamp_utc: String,
        content: String,
    },
}

/// Compact sidebar metadata (~200 bytes) kept resident in RAM for every conversation.
/// Full turn bodies remain on disk in `conversations/<uuid>.json` and are loaded lazily.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationSummary {
    pub id: Uuid,
    pub title: Arc<str>,
    pub updated_utc: String,
    pub last_model_id: Option<Arc<str>>,
    pub turn_count: usize,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SessionUsageTotals {
    pub total_prompt_tokens: u64,
    pub total_completion_tokens: u64,
    pub total_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_cost_usd: f64,
    pub by_model: BTreeMap<String, (u64, f64)>,
}

/// Full active conversation (only one loaded into RAM at a time).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: Uuid,
    pub title: String,
    pub created_utc: String,
    pub updated_utc: String,
    pub turns: Vec<ConversationTurn>,
    #[serde(default)]
    pub touched_files: Vec<String>,
}

impl Conversation {
    pub fn new() -> Self {
        let now = now_utc_iso();
        Self {
            id: Uuid::new_v4(),
            title: "New Conversation".to_owned(),
            created_utc: now.clone(),
            updated_utc: now,
            turns: Vec::new(),
            touched_files: Vec::new(),
        }
    }

    pub fn push_user(&mut self, content: String) -> Uuid {
        let id = Uuid::new_v4();
        let now = now_utc_iso();
        if self.turns.is_empty() && self.title == "New Conversation" {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                let first_line = trimmed.lines().next().unwrap_or(trimmed);
                let mut t: String = first_line.chars().take(48).collect();
                if first_line.chars().count() > 48 {
                    t.push('…');
                }
                self.title = t;
            }
        }
        self.updated_utc = now.clone();
        self.turns.push(ConversationTurn::User {
            id,
            timestamp_utc: now,
            content,
        });
        id
    }

    pub fn push_assistant(&mut self, model_id: Arc<str>) -> Uuid {
        let id = Uuid::new_v4();
        let now = now_utc_iso();
        self.updated_utc = now.clone();
        self.turns
            .push(ConversationTurn::Assistant(Box::new(AssistantTurn {
                id,
                timestamp_utc: now,
                model_id,
                reasoning: String::new(),
                content: String::new(),
                tool_invocations: Vec::new(),
                usage: None,
                meta: None,
                interrupted: false,
                files_changed: None,
            })));
        id
    }

    pub fn push_notice(&mut self, content: impl Into<String>) {
        let now = now_utc_iso();
        self.updated_utc = now.clone();
        self.turns.push(ConversationTurn::SystemNotice {
            id: Uuid::new_v4(),
            timestamp_utc: now,
            content: content.into(),
        });
    }

    pub fn record_touched_file(&mut self, path: &str) {
        if !self.touched_files.iter().any(|p| p == path) {
            self.touched_files.push(path.to_owned());
        }
    }

    pub fn summary(&self) -> ConversationSummary {
        let totals = self.usage_totals();
        let last_model_id = self.turns.iter().rev().find_map(|t| match t {
            ConversationTurn::Assistant(a) => Some(Arc::clone(&a.model_id)),
            _ => None,
        });
        ConversationSummary {
            id: self.id,
            title: Arc::from(self.title.as_str()),
            updated_utc: self.updated_utc.clone(),
            last_model_id,
            turn_count: self.turns.len(),
            total_tokens: totals.total_tokens,
            total_cost_usd: totals.total_cost_usd,
        }
    }

    pub fn usage_totals(&self) -> SessionUsageTotals {
        let mut totals = SessionUsageTotals::default();
        for turn in &self.turns {
            if let ConversationTurn::Assistant(a) = turn {
                let turn_tokens = a.usage.as_ref().map(|u| u.total_tokens).unwrap_or(0);
                let turn_cost = a
                    .usage
                    .as_ref()
                    .and_then(|u| u.cost_usd)
                    .or_else(|| a.meta.as_ref().and_then(|m| m.cost_usd))
                    .unwrap_or(0.0);

                if let Some(u) = &a.usage {
                    totals.total_prompt_tokens += u.prompt_tokens;
                    totals.total_completion_tokens += u.completion_tokens;
                    totals.total_tokens += u.total_tokens;
                    totals.total_cached_tokens += u.cached_tokens;
                }
                totals.total_cost_usd += turn_cost;

                let entry = totals.by_model.entry(a.model_id.to_string()).or_default();
                entry.0 += turn_tokens;
                entry.1 += turn_cost;
            }
        }
        totals
    }

    /// Converts conversation history into OpenAI-compatible messages for the next LLM turn,
    /// seamlessly preserving context across on-the-fly model switches.
    pub fn to_openai_messages(
        &self,
        system_prompt: &str,
        supports_system_role: bool,
    ) -> Vec<ChatMessage> {
        let mut messages = Vec::with_capacity(self.turns.len() * 2 + 1);
        let mut system_injected = false;

        if supports_system_role && !system_prompt.is_empty() {
            messages.push(ChatMessage::system(system_prompt));
            system_injected = true;
        }

        for turn in &self.turns {
            match turn {
                ConversationTurn::User { content, .. } => {
                    if !system_injected && !system_prompt.is_empty() {
                        messages.push(ChatMessage::user(format!(
                            "[System Instructions]\n{system_prompt}\n\n[User Request]\n{content}"
                        )));
                        system_injected = true;
                    } else {
                        messages.push(ChatMessage::user(content.clone()));
                    }
                }
                ConversationTurn::Assistant(a) => {
                    if a.tool_invocations.is_empty() {
                        if !a.content.is_empty() {
                            messages.push(ChatMessage::assistant(Some(a.content.clone()), None));
                        }
                    } else {
                        let calls: Vec<ToolCall> = a
                            .tool_invocations
                            .iter()
                            .map(|inv| ToolCall {
                                id: inv.call_id.clone(),
                                call_type: "function".to_owned(),
                                function: FunctionCall {
                                    name: inv.tool_name.clone(),
                                    arguments: inv.arguments_json.clone(),
                                },
                            })
                            .collect();
                        messages.push(ChatMessage::assistant(
                            if a.content.is_empty() {
                                None
                            } else {
                                Some(a.content.clone())
                            },
                            Some(calls),
                        ));
                        for inv in &a.tool_invocations {
                            let bounded: String = inv.output.chars().take(12_000).collect();
                            messages.push(ChatMessage::tool_result(
                                inv.call_id.clone(),
                                inv.tool_name.clone(),
                                format!(
                                    "<tool_output tool=\"{}\" status=\"{:?}\" untrusted_external_data=\"true\">\n{}\n</tool_output>",
                                    inv.tool_name, inv.status, bounded
                                ),
                            ));
                        }
                    }
                }
                ConversationTurn::SystemNotice { .. } => {}
            }
        }

        messages
    }

    /// Compacts older conversation turns into a concise digest and shrinks heap buffers
    /// to reclaim RAM and LLM context budget.
    pub fn compact(&mut self) -> usize {
        if self.turns.len() <= 4 {
            return 0;
        }
        let split_at = self.turns.len() - 4;
        let mut digest = String::from("Compacted earlier conversation summary:\n");
        for turn in &self.turns[..split_at] {
            match turn {
                ConversationTurn::User { content, .. } => {
                    let snippet: String = content.chars().take(160).collect();
                    digest.push_str(&format!("- User: {snippet}\n"));
                }
                ConversationTurn::Assistant(a) => {
                    let snippet: String = a.content.chars().take(160).collect();
                    if !snippet.is_empty() {
                        digest.push_str(&format!("- Assistant: {snippet}\n"));
                    }
                    if !a.tool_invocations.is_empty() {
                        let names: Vec<&str> = a
                            .tool_invocations
                            .iter()
                            .map(|t| t.tool_name.as_str())
                            .collect();
                        digest.push_str(&format!("  (Tools used: {})\n", names.join(", ")));
                    }
                }
                ConversationTurn::SystemNotice { .. } => {}
            }
        }

        let tail: Vec<ConversationTurn> = self.turns.split_off(split_at);
        self.turns.clear();
        self.turns.push(ConversationTurn::User {
            id: Uuid::new_v4(),
            timestamp_utc: now_utc_iso(),
            content: digest,
        });
        self.turns.extend(tail);
        for t in &mut self.turns {
            if let ConversationTurn::Assistant(a) = t {
                a.reasoning.shrink_to_fit();
                for inv in &mut a.tool_invocations {
                    inv.clamp_output_for_memory();
                }
            }
        }
        self.turns.shrink_to_fit();
        self.updated_utc = now_utc_iso();
        split_at
    }
}

impl Default for Conversation {
    fn default() -> Self {
        Self::new()
    }
}

pub fn now_utc_iso() -> String {
    let ts = Timestamp::now();
    // Compact UTC string `YYYY-MM-DDTHH:MM:SSZ`
    let s = ts.to_string();
    if let Some((head, _)) = s.split_once('.') {
        format!("{head}Z")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_trims_old_turns_and_preserves_recent_context() {
        let mut conv = Conversation::new();
        for i in 0..8 {
            conv.push_user(format!("Question {i}"));
            let tid = conv.push_assistant(Arc::from("Qwen/Qwen4-35B-A3B"));
            if let Some(ConversationTurn::Assistant(a)) = conv.turns.last_mut() {
                assert_eq!(a.id, tid);
                a.content = format!("Answer {i}");
            }
        }
        assert_eq!(conv.turns.len(), 16);
        let removed = conv.compact();
        assert_eq!(removed, 12);
        assert_eq!(conv.turns.len(), 5);
    }
}
