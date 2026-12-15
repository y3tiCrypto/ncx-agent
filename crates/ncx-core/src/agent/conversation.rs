use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agent::checkpoint::FilesChangedSummary;
use crate::config::CURRENT_SCHEMA_VERSION;
use crate::ncx::types::{
    ChatMessage, ContentPart, FunctionCall, ImageUrlPart, ResponseMeta, TokenUsage, ToolCall,
};

fn default_conv_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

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

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GeneratedMediaKind {
    Image,
    Video,
}

/// Generated image or video artifact produced via NCX `/v1/images/generations` or `/v1/videos/generations`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneratedMedia {
    pub id: Uuid,
    pub kind: GeneratedMediaKind,
    pub model_id: Arc<str>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised_prompt: Option<String>,
    pub mime_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_sec: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<u32>,
    #[serde(default)]
    pub bytes_len: usize,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub generated_media: Vec<GeneratedMedia>,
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
pub enum PromptAttachment {
    FileSlice {
        rel_path: String,
        #[serde(default)]
        start_line: Option<usize>,
        #[serde(default)]
        end_line: Option<usize>,
        content: String,
    },
    Image {
        name: String,
        mime: String,
        data_uri: String,
        bytes_len: usize,
    },
    McpResource {
        server: String,
        uri: String,
        content: String,
    },
}

impl PromptAttachment {
    pub fn display_label(&self) -> String {
        match self {
            Self::FileSlice {
                rel_path,
                start_line: Some(s),
                end_line: Some(e),
                ..
            } => format!("@{rel_path}:{s}-{e}"),
            Self::FileSlice { rel_path, .. } => format!("@{rel_path}"),
            Self::Image {
                name, bytes_len, ..
            } => format!("{name} ({} KB)", (*bytes_len).div_ceil(1024)),
            Self::McpResource { server, uri, .. } => format!("@mcp:{server}/{uri}"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConversationTurn {
    User {
        id: Uuid,
        timestamp_utc: String,
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        attachments: Vec<PromptAttachment>,
    },
    Assistant(Box<AssistantTurn>),
    SystemNotice {
        id: Uuid,
        timestamp_utc: String,
        content: String,
    },
}

/// Compact sidebar metadata (~220 bytes) kept resident in RAM for every conversation.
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<PathBuf>,
}

/// Normalizes a project workspace path into a consistent grouping key
/// (trimming trailing slashes and comparing case-insensitively on Windows).
pub fn normalize_workspace_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches(['\\', '/']);
    let base = if trimmed.is_empty() {
        raw.as_ref()
    } else {
        trimmed
    };
    #[cfg(target_os = "windows")]
    {
        base.replace('/', "\\").to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        base.to_owned()
    }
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
    #[serde(default = "default_conv_schema_version")]
    pub schema_version: u32,
    pub id: Uuid,
    pub title: String,
    pub created_utc: String,
    pub updated_utc: String,
    pub turns: Vec<ConversationTurn>,
    #[serde(default)]
    pub touched_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_path: Option<PathBuf>,
}

impl Conversation {
    pub fn new() -> Self {
        Self::new_for_workspace(None)
    }

    pub fn new_for_workspace(workspace_path: Option<PathBuf>) -> Self {
        let now = now_utc_iso();
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            id: Uuid::new_v4(),
            title: "New Conversation".to_owned(),
            created_utc: now.clone(),
            updated_utc: now,
            turns: Vec::new(),
            touched_files: Vec::new(),
            workspace_path,
        }
    }

    pub fn push_user(&mut self, content: String) -> Uuid {
        self.push_user_with_attachments(content, Vec::new())
    }

    pub fn push_user_with_attachments(
        &mut self,
        content: String,
        attachments: Vec<PromptAttachment>,
    ) -> Uuid {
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
            } else if let Some(first_att) = attachments.first() {
                let label = first_att.display_label();
                let mut t: String = label.chars().take(48).collect();
                if label.chars().count() > 48 {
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
            attachments,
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
                generated_media: Vec::new(),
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
            workspace_path: self.workspace_path.clone(),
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
        self.to_openai_messages_with_options(system_prompt, supports_system_role, None, false)
            .0
    }

    /// Converts conversation history into OpenAI messages with optional Tier-2 per-turn recalled
    /// memory (injected adjacent to the final user turn to preserve static system prefix KV caching)
    /// and optional stale tool-output folding (folds tool outputs strictly older than 3 turns into
    /// compact 1-line stubs, returning estimated prompt tokens saved).
    pub fn to_openai_messages_with_options(
        &self,
        system_prompt: &str,
        supports_system_role: bool,
        recalled_memory_block: Option<&str>,
        fold_stale_tool_outputs: bool,
    ) -> (Vec<ChatMessage>, u64) {
        let mut messages = Vec::with_capacity(self.turns.len() * 2 + 1);
        let mut system_injected = false;
        let mut folded_tokens_saved: u64 = 0;

        if supports_system_role && !system_prompt.is_empty() {
            messages.push(ChatMessage::system(system_prompt));
            system_injected = true;
        }

        let last_user_idx = self
            .turns
            .iter()
            .rposition(|t| matches!(t, ConversationTurn::User { .. }));
        let fold_cutoff_idx = self.turns.len().saturating_sub(4);

        for (turn_idx, turn) in self.turns.iter().enumerate() {
            match turn {
                ConversationTurn::User {
                    content,
                    attachments,
                    ..
                } => {
                    let mut text_block = String::new();
                    if !system_injected && !system_prompt.is_empty() {
                        text_block.push_str(&format!(
                            "[System Instructions]\n{system_prompt}\n\n[User Request]\n"
                        ));
                        system_injected = true;
                    }
                    if Some(turn_idx) == last_user_idx
                        && let Some(recalled) = recalled_memory_block
                        && !recalled.trim().is_empty()
                    {
                        text_block.push_str(recalled);
                        text_block.push_str("\n\n");
                    }
                    let mut image_urls = Vec::new();
                    for att in attachments {
                        match att {
                            PromptAttachment::FileSlice {
                                rel_path,
                                start_line,
                                end_line,
                                content: file_body,
                            } => {
                                let range_str = match (start_line, end_line) {
                                    (Some(s), Some(e)) => format!(" lines=\"{s}-{e}\""),
                                    _ => String::new(),
                                };
                                text_block.push_str(&format!(
                                    "<attached_file path=\"{rel_path}\"{range_str}>\n{file_body}\n</attached_file>\n\n"
                                ));
                            }
                            PromptAttachment::McpResource {
                                server,
                                uri,
                                content: res_body,
                            } => {
                                text_block.push_str(&format!(
                                    "<mcp_resource server=\"{server}\" uri=\"{uri}\" untrusted_external_data=\"true\">\n{res_body}\n</mcp_resource>\n\n"
                                ));
                            }
                            PromptAttachment::Image { data_uri, .. } => {
                                image_urls.push(data_uri.clone());
                            }
                        }
                    }
                    text_block.push_str(content);

                    if image_urls.is_empty() {
                        messages.push(ChatMessage::user(text_block));
                    } else {
                        if text_block.trim().is_empty() {
                            text_block.push_str("Please inspect the attached image(s).");
                        }
                        let mut parts = Vec::with_capacity(image_urls.len() + 1);
                        parts.push(ContentPart::Text { text: text_block });
                        for url in image_urls {
                            parts.push(ContentPart::ImageUrl {
                                image_url: ImageUrlPart { url },
                            });
                        }
                        messages.push(ChatMessage::user_parts(parts));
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
                        let should_fold = fold_stale_tool_outputs && turn_idx < fold_cutoff_idx;
                        for inv in &a.tool_invocations {
                            let bounded: String = inv.output.chars().take(12_000).collect();
                            let body = if should_fold && bounded.len() > 320 {
                                let stub = format!(
                                    "[Folded earlier `{}` output (~{} chars, status={:?}) to save prompt tokens; call the tool again if exact output is needed.]",
                                    inv.tool_name,
                                    bounded.len(),
                                    inv.status
                                );
                                folded_tokens_saved +=
                                    (bounded.len().saturating_sub(stub.len()) / 4) as u64;
                                stub
                            } else {
                                bounded
                            };
                            messages.push(ChatMessage::tool_result(
                                inv.call_id.clone(),
                                inv.tool_name.clone(),
                                format!(
                                    "<tool_output tool=\"{}\" status=\"{:?}\" untrusted_external_data=\"true\">\n{}\n</tool_output>",
                                    inv.tool_name, inv.status, body
                                ),
                            ));
                        }
                    }
                }
                ConversationTurn::SystemNotice { .. } => {}
            }
        }

        (messages, folded_tokens_saved)
    }

    /// Compacts older conversation turns into a concise digest and shrinks heap buffers
    /// to reclaim RAM and LLM context budget.
    pub fn compact(&mut self) -> usize {
        self.compact_with_distill().0
    }

    /// Compacts older turns and returns `(removed_turn_count, optional (title, digest))`
    /// so callers with Persistent Memory enabled can preserve durable session findings.
    pub fn compact_with_distill(&mut self) -> (usize, Option<(String, String)>) {
        if self.turns.len() <= 4 {
            return (0, None);
        }
        let split_at = self.turns.len() - 4;
        let mut digest = String::from("Compacted earlier conversation summary:\n");
        let mut memory_notes = String::new();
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
                        if memory_notes.len() < 750 {
                            memory_notes.push_str(&format!("- {snippet}\n"));
                        }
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
        if !self.touched_files.is_empty() && memory_notes.len() < 950 {
            let files: Vec<&str> = self
                .touched_files
                .iter()
                .take(8)
                .map(String::as_str)
                .collect();
            memory_notes.push_str(&format!("Touched files: {}", files.join(", ")));
        }

        let tail: Vec<ConversationTurn> = self.turns.split_off(split_at);
        self.turns.clear();
        self.turns.push(ConversationTurn::User {
            id: Uuid::new_v4(),
            timestamp_utc: now_utc_iso(),
            content: digest,
            attachments: Vec::new(),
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
        let distilled = if memory_notes.trim().is_empty() {
            None
        } else {
            Some((
                format!("Session Summary: {}", self.title),
                memory_notes.trim().to_owned(),
            ))
        };
        (split_at, distilled)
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
    use crate::ncx::types::ChatMessageContent;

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
        let (removed, distilled) = conv.compact_with_distill();
        assert_eq!(removed, 12);
        assert_eq!(conv.turns.len(), 5);
        let (title, notes) = distilled.expect("expected distilled memory notes");
        assert!(title.starts_with("Session Summary:"));
        assert!(notes.contains("Answer 0"));
    }

    #[test]
    fn folds_stale_tool_outputs_and_injects_recalled_memory_without_mutating_system_prompt() {
        let mut conv = Conversation::new();
        for i in 0..4 {
            conv.push_user(format!("Prompt {i}"));
            let _ = conv.push_assistant(Arc::from("Qwen/Qwen4-35B-A3B"));
            if let Some(ConversationTurn::Assistant(a)) = conv.turns.last_mut() {
                a.content = format!("Done {i}");
                a.tool_invocations.push(ToolInvocationRecord {
                    call_id: format!("call_{i}"),
                    tool_name: "read_file".to_owned(),
                    source_label: "Built-in".to_owned(),
                    arguments_json: "{\"path\":\"src/lib.rs\"}".to_owned(),
                    diff_preview: None,
                    output: "x".repeat(4_000),
                    status: ToolStatus::Succeeded,
                    duration_ms: 5,
                });
            }
        }
        conv.push_user("Final prompt".to_owned());

        let sys = "STATIC_SYSTEM_PREFIX";
        let recalled = "<persistent_memory scope=\"recalled\">Important fact</persistent_memory>";
        let (msgs, saved) = conv.to_openai_messages_with_options(sys, true, Some(recalled), true);
        assert!(
            saved >= 1_500,
            "expected stale tool output folding savings, got {saved}"
        );

        // System message stays 100% byte-identical (KV prefix cache safe!).
        match msgs[0].content.as_ref() {
            Some(ChatMessageContent::Text(t)) => assert_eq!(t, sys),
            _ => panic!("expected static system message"),
        }

        // First tool result (old) was folded; last tool result (recent) stays verbatim!
        let tool_msgs: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == "tool")
            .filter_map(|m| match m.content.as_ref() {
                Some(ChatMessageContent::Text(t)) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tool_msgs.len(), 4);
        assert!(tool_msgs[0].contains("Folded earlier `read_file` output"));
        assert!(tool_msgs[3].contains(&"x".repeat(1000)));

        // Recalled memory appears ONLY on the final user message.
        match msgs.last().and_then(|m| m.content.as_ref()) {
            Some(ChatMessageContent::Text(t)) => {
                assert!(t.contains("Important fact"));
                assert!(t.ends_with("Final prompt"));
            }
            _ => panic!("expected final user message"),
        }
    }

    #[test]
    fn conversation_summary_preserves_workspace_and_normalizes_project_keys() {
        let project = PathBuf::from("/workspace/NCX-Agent");
        let conv = Conversation::new_for_workspace(Some(project.clone()));
        let sum = conv.summary();
        assert_eq!(sum.workspace_path.as_deref(), Some(project.as_path()));

        // Legacy index JSON without `workspace_path` must still deserialize cleanly.
        let legacy_json = r#"{
            "id": "00000000-0000-0000-0000-000000000001",
            "title": "Old Chat",
            "updated_utc": "2026-12-15T10:00:00Z",
            "last_model_id": null,
            "turn_count": 2,
            "total_tokens": 100,
            "total_cost_usd": 0.0
        }"#;
        let legacy: ConversationSummary = serde_json::from_str(legacy_json).unwrap();
        assert!(legacy.workspace_path.is_none());

        assert_eq!(
            normalize_workspace_key(Path::new("/work/NCX/")),
            normalize_workspace_key(Path::new("/work/NCX"))
        );
    }

    #[test]
    fn image_only_prompt_sets_title_and_non_empty_multimodal_payload() {
        let mut conv = Conversation::new();
        conv.push_user_with_attachments(
            String::new(),
            vec![PromptAttachment::Image {
                name: "clipboard-image-1.png".to_owned(),
                mime: "image/png".to_owned(),
                data_uri: "data:image/png;base64,iVBORw0KGgo=".to_owned(),
                bytes_len: 1024,
            }],
        );
        assert_eq!(conv.title, "clipboard-image-1.png (1 KB)");

        let msgs = conv.to_openai_messages("SYS", true);
        assert_eq!(msgs.len(), 2);
        match msgs[1].content.as_ref() {
            Some(ChatMessageContent::Parts(parts)) => {
                assert_eq!(parts.len(), 2);
                assert!(matches!(
                    &parts[0],
                    ContentPart::Text { text } if text.contains("Please inspect the attached image")
                ));
                assert!(matches!(
                    &parts[1],
                    ContentPart::ImageUrl { image_url } if image_url.url.starts_with("data:image/png;base64,")
                ));
            }
            other => panic!("expected multipart image content, got {other:?}"),
        }
    }
}
