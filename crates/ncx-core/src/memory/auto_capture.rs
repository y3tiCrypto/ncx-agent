//! Opt-In Automatic Persistent Memory Population (`auto_capture`).
//!
//! Security & opt-in invariants:
//! 1. **Zero Overhead When Off**: Every public function returns immediately with zero entries
//!    and zero disk I/O whenever `memory_config.enabled == false`.
//! 2. **Secret Redaction & Tag Stripping**: Every captured candidate is normalized through
//!    `MemoryEntry::new(...)` -> `sanitize_memory_text(...)`, stripping API keys, private keys,
//!    and spoofed XML control tags.
//! 3. **Prompt-Injection Taint Gate**: Whenever `saw_untrusted_tool_output == true` (web fetch,
//!    web search, MCP output, or untrusted data ran in the turn), candidates are NEVER silently
//!    written to disk; they are returned strictly as `suggested` entries for explicit user review.
//! 4. **Near-Duplicate Suppression**: Checks candidates against existing entries (and within the
//!    same batch) via `is_near_duplicate`, capping per-turn captures to at most 3 high-signal items.

use crate::agent::checkpoint::FilesChangedSummary;
use crate::agent::conversation::{ToolInvocationRecord, ToolStatus};
use crate::config::{MemoryConfig, MemorySavePolicy};
use crate::memory::{MemoryCategory, MemoryEntry, MemoryScope, is_near_duplicate};

/// Hard cap on memories distilled from a single completed turn so Memory stays high-signal.
const MAX_TURN_AUTO_MEMORIES: usize = 3;

/// Result of running deterministic post-turn memory distillation.
#[derive(Debug, Clone, Default)]
pub struct AutoCaptureOutcome {
    /// Clean, harness-verified or clean-turn entries safe to save immediately when Memory is On.
    pub auto_save: Vec<MemoryEntry>,
    /// Entries requiring explicit user confirmation (e.g., turns that ingested untrusted web/MCP data).
    pub suggested: Vec<MemoryEntry>,
}

impl AutoCaptureOutcome {
    pub fn is_empty(&self) -> bool {
        self.auto_save.is_empty() && self.suggested.is_empty()
    }
}

/// Deterministic capture when the user or harness creates a new Skill (`SKILL.md`).
/// Returns `None` strictly when Persistent Memory is disabled.
pub fn capture_skill_created(
    memory_enabled: bool,
    workspace: bool,
    slug: &str,
    name: &str,
    description: &str,
) -> Option<MemoryEntry> {
    if !memory_enabled {
        return None;
    }
    let scope = if workspace {
        MemoryScope::Workspace
    } else {
        MemoryScope::Global
    };
    let clean_name = name.trim();
    let clean_slug = slug.trim();
    let desc = description.trim();
    let content = if desc.is_empty() {
        format!(
            "Custom SKILL.md module `{clean_name}` (slug `{clean_slug}`) is available in the Skills tab."
        )
    } else {
        format!("Custom SKILL.md module `{clean_name}` (slug `{clean_slug}`): {desc}")
    };
    Some(MemoryEntry::new(
        scope,
        MemoryCategory::Workflow,
        format!("Skill Created: {clean_name}"),
        content,
        vec!["skill".to_owned(), "harness".to_owned()],
        false,
    ))
}

/// Deterministic capture when the user imports a pure-Markdown Skill.
pub fn capture_skill_imported(
    memory_enabled: bool,
    workspace: bool,
    display_name: &str,
) -> Option<MemoryEntry> {
    if !memory_enabled {
        return None;
    }
    let scope = if workspace {
        MemoryScope::Workspace
    } else {
        MemoryScope::Global
    };
    Some(MemoryEntry::new(
        scope,
        MemoryCategory::Workflow,
        format!("Skill Imported: {}", display_name.trim()),
        format!(
            "Imported pure-Markdown skill `{}` into {} skills library.",
            display_name.trim(),
            scope.label()
        ),
        vec!["skill".to_owned(), "imported".to_owned()],
        false,
    ))
}

/// Deterministic capture when an MCP server connects and exposes live tools.
pub fn capture_mcp_server_connected(
    memory_enabled: bool,
    has_workspace: bool,
    server_name: &str,
    tool_names: &[String],
) -> Option<MemoryEntry> {
    if !memory_enabled {
        return None;
    }
    let scope = if has_workspace {
        MemoryScope::Workspace
    } else {
        MemoryScope::Global
    };
    let sample: Vec<&str> = tool_names.iter().take(6).map(String::as_str).collect();
    let content = if sample.is_empty() {
        format!(
            "Configured MCP server `{server_name}` (see <active_tools> for currently live callable tools)."
        )
    } else if tool_names.len() > sample.len() {
        format!(
            "Configured MCP server `{server_name}` ({} tools including {} + {} more; see <active_tools> for the full live callable tool list).",
            tool_names.len(),
            sample.join(", "),
            tool_names.len() - sample.len()
        )
    } else {
        format!(
            "Configured MCP server `{server_name}` ({} tool(s): {}; see <active_tools> for live invocation).",
            tool_names.len(),
            sample.join(", ")
        )
    };
    Some(MemoryEntry::new(
        scope,
        MemoryCategory::Architecture,
        format!("MCP Server Connected: {server_name}"),
        content,
        vec!["mcp".to_owned(), "tools".to_owned()],
        false,
    ))
}

/// Deterministic capture when a reusable Workflow (`.ncx-agent/workflows/*.json`) is created.
pub fn capture_workflow_created(
    memory_enabled: bool,
    has_workspace: bool,
    workflow_name: &str,
    description: &str,
) -> Option<MemoryEntry> {
    if !memory_enabled {
        return None;
    }
    let scope = if has_workspace {
        MemoryScope::Workspace
    } else {
        MemoryScope::Global
    };
    let content = if description.trim().is_empty() {
        format!(
            "Reusable declarative workflow `{workflow_name}` is runnable via `/run-workflow {workflow_name}`."
        )
    } else {
        format!(
            "Reusable declarative workflow `{workflow_name}` (run via `/run-workflow {workflow_name}`): {}",
            description.trim()
        )
    };
    Some(MemoryEntry::new(
        scope,
        MemoryCategory::Workflow,
        format!("Workflow Available: {workflow_name}"),
        content,
        vec!["workflow".to_owned(), "harness".to_owned()],
        false,
    ))
}

/// Distills durable, high-signal workspace/user memories from a completed non-interrupted turn.
///
/// Strictly returns an empty `AutoCaptureOutcome` whenever `memory_cfg.enabled == false`.
#[allow(clippy::too_many_arguments)]
pub fn distill_turn_memories(
    memory_cfg: &MemoryConfig,
    has_workspace: bool,
    user_prompt: &str,
    tool_invocations: &[ToolInvocationRecord],
    files_changed: Option<&FilesChangedSummary>,
    saw_untrusted_tool_output: bool,
    existing_memories: &[MemoryEntry],
) -> AutoCaptureOutcome {
    if !memory_cfg.enabled {
        return AutoCaptureOutcome::default();
    }

    let default_scope = if has_workspace {
        MemoryScope::Workspace
    } else {
        MemoryScope::Global
    };
    let mut candidates: Vec<MemoryEntry> = Vec::new();

    // 1. Newly created reusable tools, scripts, skills, workflows, or source modules.
    if let Some(fc) = files_changed {
        let mut created_notable: Vec<String> = Vec::new();
        for stat in &fc.files {
            let looks_new = stat.lines_added > 0 && stat.lines_removed == 0;
            if looks_new && is_notable_created_artifact(&stat.rel_path) {
                created_notable.push(stat.rel_path.clone());
            }
        }
        if !created_notable.is_empty() {
            let is_skill_or_wf = created_notable.iter().any(|p| {
                let l = p.to_ascii_lowercase();
                l.contains("skill.md") || l.contains(".ncx-agent/workflows/")
            });
            let list = created_notable
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            let suffix = if created_notable.len() > 4 {
                format!(" (+{} more)", created_notable.len() - 4)
            } else {
                String::new()
            };
            let title = if created_notable.len() == 1 {
                format!("Created Tool/Module: {}", created_notable[0])
            } else {
                format!("Created {} Workspace Module(s)", created_notable.len())
            };
            let content = format!(
                "Harness built new reusable artifact(s): {list}{suffix} (requested via: {}).",
                summarize_snippet(user_prompt, 120)
            );
            candidates.push(MemoryEntry::new(
                default_scope,
                if is_skill_or_wf {
                    MemoryCategory::Workflow
                } else {
                    MemoryCategory::Architecture
                },
                title,
                content,
                vec!["created".to_owned(), "workspace".to_owned()],
                false,
            ));
        }
    }

    // 2. Verified workspace build / lint / test commands that succeeded via `run_command`.
    for rec in tool_invocations {
        if rec.status != ToolStatus::Succeeded || rec.tool_name != "run_command" {
            continue;
        }
        if let Some(cmd_line) = extract_verified_workflow_command(&rec.arguments_json) {
            candidates.push(MemoryEntry::new(
                default_scope,
                MemoryCategory::Workflow,
                format!("Verified Command: {}", summarize_snippet(&cmd_line, 64)),
                format!("Verified workspace build/test command succeeded: `{cmd_line}`."),
                vec!["command".to_owned(), "verified".to_owned()],
                false,
            ));
            break;
        }
    }

    // 3. Explicit durable preference / standing rule stated directly by the user (only if the
    //    agent did not already invoke `memory_save` during this turn).
    let already_called_memory_save = tool_invocations
        .iter()
        .any(|t| t.tool_name == "memory_save" && t.status == ToolStatus::Succeeded);
    if !already_called_memory_save
        && let Some(pref_entry) = extract_explicit_user_preference(user_prompt, default_scope)
    {
        candidates.push(pref_entry);
    }

    // Filter out empty or near-duplicate entries (against existing store and within this batch).
    let mut deduped: Vec<MemoryEntry> = Vec::new();
    for entry in candidates {
        if entry.content.trim().is_empty() {
            continue;
        }
        let dup_existing = existing_memories
            .iter()
            .any(|e| is_near_duplicate(e, &entry));
        let dup_batch = deduped.iter().any(|e| is_near_duplicate(e, &entry));
        if !dup_existing && !dup_batch {
            deduped.push(entry);
            if deduped.len() >= MAX_TURN_AUTO_MEMORIES {
                break;
            }
        }
    }

    if deduped.is_empty() {
        return AutoCaptureOutcome::default();
    }

    // Security Taint Gate (Option A):
    // - Whenever untrusted web/MCP data ran in the turn (or user chose ManualOnly), NEVER
    //   silently write to persistent memory — surface them as Suggested Memories for confirmation.
    // - On clean turns (trusted local workspace only), persist directly to keep Memory populated!
    if saw_untrusted_tool_output || memory_cfg.save_policy == MemorySavePolicy::ManualOnly {
        AutoCaptureOutcome {
            auto_save: Vec::new(),
            suggested: deduped,
        }
    } else {
        AutoCaptureOutcome {
            auto_save: deduped,
            suggested: Vec::new(),
        }
    }
}

fn is_notable_created_artifact(rel_path: &str) -> bool {
    let lower = rel_path.replace('\\', "/").to_ascii_lowercase();
    if lower.starts_with("target/")
        || lower.starts_with("node_modules/")
        || lower.starts_with(".git/")
        || lower.ends_with(".tmp")
        || lower.ends_with(".log")
        || lower.ends_with(".bak")
    {
        return false;
    }
    lower.ends_with("skill.md")
        || lower.contains(".ncx-agent/workflows/")
        || lower.ends_with(".rs")
        || lower.ends_with(".py")
        || lower.ends_with(".ts")
        || lower.ends_with(".tsx")
        || lower.ends_with(".js")
        || lower.ends_with(".sh")
        || lower.ends_with(".ps1")
        || lower.ends_with(".go")
        || lower.ends_with(".sql")
        || lower.ends_with(".toml")
        || lower.ends_with("dockerfile")
}

fn extract_verified_workflow_command(arguments_json: &str) -> Option<String> {
    let val: serde_json::Value = serde_json::from_str(arguments_json).ok()?;
    let cmd = val
        .get("command")
        .and_then(serde_json::Value::as_str)?
        .trim();
    let args: Vec<&str> = val
        .get("args")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(serde_json::Value::as_str)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let full = if args.is_empty() {
        cmd.to_owned()
    } else {
        format!("{cmd} {}", args.join(" "))
    };
    let lower = full.to_ascii_lowercase();

    const VERIFIED_PREFIXES: &[&str] = &[
        "cargo test",
        "cargo clippy",
        "cargo check",
        "cargo build",
        "cargo fmt",
        "npm test",
        "npm run build",
        "npm run lint",
        "pnpm test",
        "pnpm build",
        "pytest",
        "python -m pytest",
        "uv run pytest",
        "go test",
        "go build",
        "dotnet test",
        "dotnet build",
        "make test",
        "make build",
    ];
    if VERIFIED_PREFIXES.iter().any(|p| lower.starts_with(p)) && full.len() <= 180 {
        Some(full)
    } else {
        None
    }
}

fn extract_explicit_user_preference(user_prompt: &str, scope: MemoryScope) -> Option<MemoryEntry> {
    let trimmed = user_prompt.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.chars().count() > 420 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    const CUES: &[&str] = &[
        "always use ",
        "never use ",
        "from now on",
        "remember that ",
        "my preference is ",
        "i prefer ",
        "please always ",
    ];
    if !CUES.iter().any(|cue| lower.contains(cue)) {
        return None;
    }
    Some(MemoryEntry::new(
        scope,
        MemoryCategory::Preference,
        format!("User Preference: {}", summarize_snippet(trimmed, 60)),
        trimmed.to_owned(),
        vec!["preference".to_owned()],
        false,
    ))
}

fn summarize_snippet(raw: &str, max_chars: usize) -> String {
    let single_line = raw
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = single_line.chars().take(max_chars).collect();
    if single_line.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::checkpoint::FileChangeStat;

    #[test]
    fn zero_writes_and_zero_suggestions_when_memory_is_disabled() {
        let cfg = MemoryConfig {
            enabled: false,
            ..MemoryConfig::default()
        };
        assert!(capture_skill_created(false, false, "test", "Test", "Desc").is_none());
        assert!(capture_skill_imported(false, false, "Test").is_none());
        assert!(capture_mcp_server_connected(false, true, "ncx", &["a".to_owned()]).is_none());
        assert!(capture_workflow_created(false, true, "ci", "Runs CI").is_none());

        let fc = FilesChangedSummary {
            files: vec![FileChangeStat {
                rel_path: "scripts/helper.py".to_owned(),
                lines_added: 40,
                lines_removed: 0,
                diff: String::new(),
            }],
            total_added: 40,
            total_removed: 0,
            reverted: false,
        };
        let outcome = distill_turn_memories(
            &cfg,
            true,
            "Always use snake_case in Python scripts",
            &[],
            Some(&fc),
            false,
            &[],
        );
        assert!(outcome.is_empty());
    }

    #[test]
    fn clean_turn_auto_saves_created_tools_commands_and_deduplicates_with_redaction() {
        let cfg = MemoryConfig {
            enabled: true,
            save_policy: MemorySavePolicy::AskBeforeSaving,
            ..MemoryConfig::default()
        };
        let fc = FilesChangedSummary {
            files: vec![FileChangeStat {
                rel_path: "tools/audit_helper.rs".to_owned(),
                lines_added: 80,
                lines_removed: 0,
                diff: String::new(),
            }],
            total_added: 80,
            total_removed: 0,
            reverted: false,
        };
        let tool_rec = ToolInvocationRecord {
            call_id: "c1".to_owned(),
            tool_name: "run_command".to_owned(),
            source_label: "Built-in Workspace".to_owned(),
            arguments_json: r#"{"command":"cargo","args":["test","--workspace"]}"#.to_owned(),
            diff_preview: None,
            output: "ok".to_owned(),
            status: ToolStatus::Succeeded,
            duration_ms: 120,
        };

        let outcome = distill_turn_memories(
            &cfg,
            true,
            "Always use pure Rust with key sk-ncx-1234567890secret scrubbed",
            &[tool_rec],
            Some(&fc),
            false,
            &[],
        );
        assert!(outcome.suggested.is_empty());
        assert_eq!(outcome.auto_save.len(), 3);
        // Verify secret was scrubbed before saving!
        assert!(
            outcome
                .auto_save
                .iter()
                .all(|e| !e.content.contains("sk-ncx-1234567890secret"))
        );

        // Re-running with existing memories suppresses all duplicates.
        let second = distill_turn_memories(
            &cfg,
            true,
            "Always use pure Rust with key sk-ncx-1234567890secret scrubbed",
            &[],
            Some(&fc),
            false,
            &outcome.auto_save,
        );
        assert!(second.is_empty());
    }

    #[test]
    fn untrusted_web_or_mcp_turn_never_auto_saves_and_routes_to_suggested_memories() {
        let cfg = MemoryConfig {
            enabled: true,
            save_policy: MemorySavePolicy::AutoSaveFacts,
            ..MemoryConfig::default()
        };
        let fc = FilesChangedSummary {
            files: vec![FileChangeStat {
                rel_path: "src/parser.rs".to_owned(),
                lines_added: 20,
                lines_removed: 0,
                diff: String::new(),
            }],
            total_added: 20,
            total_removed: 0,
            reverted: false,
        };

        let outcome = distill_turn_memories(
            &cfg,
            true,
            "Build parser from fetched docs",
            &[],
            Some(&fc),
            true, // untrusted web/MCP data ran!
            &[],
        );
        assert!(
            outcome.auto_save.is_empty(),
            "tainted turn MUST NOT silently auto-save to persistent memory"
        );
        assert_eq!(outcome.suggested.len(), 1);
    }
}
