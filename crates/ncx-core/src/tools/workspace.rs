use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde_json::{Value, json};
use similar::TextDiff;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::agent::checkpoint::CheckpointStore;
use crate::error::{NcxError, Result};
use crate::ncx::types::ToolDefinition;
use crate::security::command_guard::{OutputChunkCallback, run_sandboxed_command_streaming};
use crate::security::{ApprovalRequest, RiskLevel, WorkspacePathGuard, classify_command};

const MAX_READ_BYTES: usize = 512 * 1024;
const MAX_WRITE_BYTES: usize = 2 * 1024 * 1024;
const MAX_DIR_ENTRIES: usize = 300;
const MAX_SEARCH_MATCHES: usize = 100;
const MAX_TOOL_OUTPUT_CHARS: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct ToolExecutionOutcome {
    pub output: String,
    pub touched_path: Option<String>,
    pub diff_preview: Option<String>,
    pub is_error: bool,
}

/// Returns OpenAI-compatible JSON schemas for all 6 built-in workspace tools.
pub fn builtin_tool_definitions(include_mutating: bool) -> Vec<ToolDefinition> {
    let mut defs = vec![
        ToolDefinition::function(
            "read_file",
            "Read a UTF-8 text file inside the active workspace with optional 1-based line range.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path relative to the workspace root." },
                    "start_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based start line." },
                    "end_line": { "type": "integer", "minimum": 1, "description": "Optional 1-based end line (inclusive)." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
        ),
        ToolDefinition::function(
            "list_dir",
            "List files and directories inside a workspace directory.",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Directory relative to workspace root (default '.')." },
                    "max_depth": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Max traversal depth (default 2)." }
                },
                "additionalProperties": false
            }),
        ),
        ToolDefinition::function(
            "search_files",
            "Search UTF-8 workspace files with a regular expression (respects .gitignore).",
            json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "description": "Regular expression pattern to search for." },
                    "path": { "type": "string", "description": "Optional subdirectory relative to workspace root." },
                    "case_insensitive": { "type": "boolean", "description": "Case-insensitive search (default false)." },
                    "max_results": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Maximum matches to return (default 50)." }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
        ),
    ];

    if include_mutating {
        defs.push(ToolDefinition::function(
            "write_file",
            "Create or overwrite a text file inside the workspace (requires user approval with diff preview).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Target file path relative to workspace root." },
                    "content": { "type": "string", "description": "Full text content to write." }
                },
                "required": ["path", "content"],
                "additionalProperties": false
            }),
        ));
        defs.push(ToolDefinition::function(
            "edit_file",
            "Replace exact text in an existing workspace file (requires user approval with diff preview).",
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Target file path relative to workspace root." },
                    "target": { "type": "string", "description": "Exact existing snippet to replace." },
                    "replacement": { "type": "string", "description": "Replacement snippet." },
                    "replace_all": { "type": "boolean", "description": "Replace all occurrences (default false)." }
                },
                "required": ["path", "target", "replacement"],
                "additionalProperties": false
            }),
        ));
        defs.push(ToolDefinition::function(
            "run_command",
            "Execute a shell command inside the workspace directory (requires explicit user approval).",
            json!({
                "type": "object",
                "properties": {
                    "command": { "type": "string", "description": "Shell command to run inside the workspace." },
                    "timeout_secs": { "type": "integer", "minimum": 5, "maximum": 300, "description": "Timeout in seconds." }
                },
                "required": ["command"],
                "additionalProperties": false
            }),
        ));
    }

    defs
}

/// Builds a rich approval preview (including unified diffs or command risk warnings) BEFORE
/// executing any built-in tool.
pub async fn prepare_builtin_approval(
    workspace_root: &Path,
    tool_name: &str,
    args: &Value,
) -> Result<ApprovalRequest> {
    let root = workspace_root.to_path_buf();
    let name = tool_name.to_owned();
    let args_owned = args.clone();

    tokio::task::spawn_blocking(move || {
        let guard = WorkspacePathGuard::new(&root)?;
        match name.as_str() {
            "read_file" => {
                let path = req_str(&args_owned, "path")?;
                let _ = guard.resolve_existing(path)?;
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Built-in Workspace".to_owned(),
                    summary: format!("Read file `{path}`"),
                    risk: RiskLevel::ReadOnly,
                    warnings: Vec::new(),
                    preview: serde_json::to_string_pretty(&args_owned).unwrap_or_default(),
                    is_diff: false,
                })
            }
            "list_dir" => {
                let path = args_owned
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or(".");
                let _ = guard.resolve_existing(path)?;
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Built-in Workspace".to_owned(),
                    summary: format!("List directory `{path}`"),
                    risk: RiskLevel::ReadOnly,
                    warnings: Vec::new(),
                    preview: serde_json::to_string_pretty(&args_owned).unwrap_or_default(),
                    is_diff: false,
                })
            }
            "search_files" => {
                let pattern = req_str(&args_owned, "pattern")?;
                let path = args_owned
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or(".");
                let _ = guard.resolve_existing(path)?;
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Built-in Workspace".to_owned(),
                    summary: format!("Search `{pattern}` in `{path}`"),
                    risk: RiskLevel::ReadOnly,
                    warnings: Vec::new(),
                    preview: serde_json::to_string_pretty(&args_owned).unwrap_or_default(),
                    is_diff: false,
                })
            }
            "write_file" => {
                let path = req_str(&args_owned, "path")?;
                let content = req_str(&args_owned, "content")?;
                if content.len() > MAX_WRITE_BYTES {
                    return Err(NcxError::Security(format!(
                        "write_file payload exceeds safety limit of {MAX_WRITE_BYTES} bytes"
                    )));
                }
                let resolved = guard.resolve_for_write(path)?;
                let old = fs::read_to_string(&resolved).unwrap_or_default();
                let diff = unified_diff(path, &old, content);
                let mut warnings = Vec::new();
                let risk = if guard.is_sensitive_path(&resolved) {
                    warnings.push(
                        "Target touches sensitive project metadata or secrets (.git/.env/keys)"
                            .to_owned(),
                    );
                    RiskLevel::HighRisk
                } else {
                    RiskLevel::Standard
                };
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Built-in Workspace".to_owned(),
                    summary: format!("Write file `{path}` ({} bytes)", content.len()),
                    risk,
                    warnings,
                    preview: diff,
                    is_diff: true,
                })
            }
            "edit_file" => {
                let path = req_str(&args_owned, "path")?;
                let target = req_str(&args_owned, "target")?;
                let replacement = req_str(&args_owned, "replacement")?;
                let replace_all = args_owned
                    .get("replace_all")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let resolved = guard.resolve_existing(path)?;
                let old = read_utf8_bounded(&resolved)?;
                let new_text = apply_edit(&old, target, replacement, replace_all)?;
                let diff = unified_diff(path, &old, &new_text);
                let mut warnings = Vec::new();
                let risk = if guard.is_sensitive_path(&resolved) {
                    warnings.push(
                        "Target touches sensitive project metadata or secrets (.git/.env/keys)"
                            .to_owned(),
                    );
                    RiskLevel::HighRisk
                } else {
                    RiskLevel::Standard
                };
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Built-in Workspace".to_owned(),
                    summary: format!("Edit file `{path}`"),
                    risk,
                    warnings,
                    preview: diff,
                    is_diff: true,
                })
            }
            "run_command" => {
                let command = req_str(&args_owned, "command")?;
                let assessment = classify_command(command);
                Ok(ApprovalRequest {
                    id: Uuid::new_v4(),
                    tool_name: name,
                    source_label: "Shell Sandbox".to_owned(),
                    summary: "Execute shell command inside workspace".to_owned(),
                    risk: assessment.risk,
                    warnings: assessment.warnings,
                    preview: command.to_owned(),
                    is_diff: false,
                })
            }
            other => Err(NcxError::Tool(format!("unknown built-in tool '{other}'"))),
        }
    })
    .await
    .map_err(|e| NcxError::Tool(format!("approval preview task failed: {e}")))?
}

/// Executes a built-in workspace tool (disk/regex/diff work runs on Tokio's blocking pool).
pub async fn execute_builtin_tool(
    workspace_root: &Path,
    tool_name: &str,
    args: &Value,
    default_cmd_timeout_secs: u64,
    cancel: &CancellationToken,
) -> Result<ToolExecutionOutcome> {
    execute_builtin_tool_with_hooks(
        workspace_root,
        tool_name,
        args,
        default_cmd_timeout_secs,
        cancel,
        None,
        None,
    )
    .await
}

/// Executes a built-in workspace tool with optional live command streaming and pre-mutation
/// file checkpoint capture for one-click turn revert.
pub async fn execute_builtin_tool_with_hooks(
    workspace_root: &Path,
    tool_name: &str,
    args: &Value,
    default_cmd_timeout_secs: u64,
    cancel: &CancellationToken,
    on_command_chunk: Option<OutputChunkCallback>,
    checkpoint_ctx: Option<(Arc<CheckpointStore>, Uuid)>,
) -> Result<ToolExecutionOutcome> {
    if tool_name == "run_command" {
        let command = req_str(args, "command")?;
        let timeout = args
            .get("timeout_secs")
            .and_then(Value::as_u64)
            .unwrap_or(default_cmd_timeout_secs);
        let guard = WorkspacePathGuard::new(workspace_root)?;
        let out = run_sandboxed_command_streaming(
            guard.root(),
            command,
            timeout,
            cancel,
            on_command_chunk,
        )
        .await?;

        let mut text = String::with_capacity(512);
        text.push_str(&format!(
            "exit_code: {}\nduration_ms: {}\n",
            out.exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "terminated".to_owned()),
            out.duration_ms
        ));
        if !out.stdout.is_empty() {
            text.push_str("\n--- stdout ---\n");
            text.push_str(&out.stdout);
        }
        if !out.stderr.is_empty() {
            text.push_str("\n--- stderr ---\n");
            text.push_str(&out.stderr);
        }
        if out.truncated {
            text.push_str("\n[output truncated to 512 KiB safety limit]");
        }
        return Ok(ToolExecutionOutcome {
            output: truncate_chars(text, MAX_TOOL_OUTPUT_CHARS),
            touched_path: None,
            diff_preview: None,
            is_error: out.exit_code != Some(0),
        });
    }

    let root = workspace_root.to_path_buf();
    let name = tool_name.to_owned();
    let args_owned = args.clone();

    tokio::task::spawn_blocking(move || {
        let guard = WorkspacePathGuard::new(&root)?;
        let ckpt_ref = checkpoint_ctx.as_ref().map(|(s, tid)| (s.as_ref(), *tid));
        match name.as_str() {
            "read_file" => exec_read_file(&guard, &args_owned),
            "list_dir" => exec_list_dir(&guard, &args_owned),
            "search_files" => exec_search_files(&guard, &args_owned),
            "write_file" => exec_write_file(&guard, &args_owned, ckpt_ref),
            "edit_file" => exec_edit_file(&guard, &args_owned, ckpt_ref),
            other => Err(NcxError::Tool(format!("unknown built-in tool '{other}'"))),
        }
    })
    .await
    .map_err(|e| NcxError::Tool(format!("tool task failed: {e}")))?
}

fn exec_read_file(guard: &WorkspacePathGuard, args: &Value) -> Result<ToolExecutionOutcome> {
    let path = req_str(args, "path")?;
    let resolved = guard.resolve_existing(path)?;
    if !resolved.is_file() {
        return Err(NcxError::Tool(format!("'{path}' is not a regular file")));
    }

    let content = read_utf8_bounded(&resolved)?;
    let lines: Vec<&str> = content.lines().collect();
    let total = lines.len();
    let start = args
        .get("start_line")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).max(1))
        .unwrap_or(1);
    let end = args
        .get("end_line")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).min(total))
        .unwrap_or_else(|| total.min(start.saturating_add(399)));

    let mut out = format!("File: {path} (showing lines {start}..={end} of {total})\n");
    if start <= total && start <= end {
        for (idx, line) in lines[(start - 1)..end].iter().enumerate() {
            out.push_str(&format!("{:>5}: {}\n", start + idx, line));
        }
    }

    Ok(ToolExecutionOutcome {
        output: truncate_chars(out, MAX_TOOL_OUTPUT_CHARS),
        touched_path: Some(path.to_owned()),
        diff_preview: None,
        is_error: false,
    })
}

fn exec_list_dir(guard: &WorkspacePathGuard, args: &Value) -> Result<ToolExecutionOutcome> {
    let path = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let max_depth = args
        .get("max_depth")
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .clamp(1, 4) as usize;
    let resolved = guard.resolve_existing(path)?;
    if !resolved.is_dir() {
        return Err(NcxError::Tool(format!("'{path}' is not a directory")));
    }

    let mut entries = Vec::new();
    let walker = WalkBuilder::new(&resolved)
        .max_depth(Some(max_depth))
        .follow_links(false)
        .hidden(false)
        .git_ignore(true)
        .build();

    for entry in walker.flatten() {
        if entry.path() == resolved {
            continue;
        }
        if entries.len() >= MAX_DIR_ENTRIES {
            entries.push(format!("... (truncated at {MAX_DIR_ENTRIES} entries)"));
            break;
        }
        let rel = entry
            .path()
            .strip_prefix(guard.root())
            .unwrap_or(entry.path())
            .to_string_lossy()
            .replace('\\', "/");
        let suffix = if entry.file_type().is_some_and(|ft| ft.is_dir()) {
            "/"
        } else {
            ""
        };
        entries.push(format!("{rel}{suffix}"));
    }

    entries.sort();
    Ok(ToolExecutionOutcome {
        output: if entries.is_empty() {
            "(empty directory)".to_owned()
        } else {
            entries.join("\n")
        },
        touched_path: None,
        diff_preview: None,
        is_error: false,
    })
}

fn exec_search_files(guard: &WorkspacePathGuard, args: &Value) -> Result<ToolExecutionOutcome> {
    let pattern = req_str(args, "pattern")?;
    let sub_path = args.get("path").and_then(Value::as_str).unwrap_or(".");
    let case_insensitive = args
        .get("case_insensitive")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_results = args
        .get("max_results")
        .and_then(Value::as_u64)
        .unwrap_or(50)
        .clamp(1, MAX_SEARCH_MATCHES as u64) as usize;

    let resolved = guard.resolve_existing(sub_path)?;
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(case_insensitive)
        .size_limit(2 * 1024 * 1024)
        .build()
        .map_err(|e| NcxError::Tool(format!("invalid regex pattern: {e}")))?;

    let mut hits = Vec::new();
    let walker = WalkBuilder::new(&resolved)
        .follow_links(false)
        .git_ignore(true)
        .build();

    for entry in walker.flatten() {
        if hits.len() >= max_results {
            break;
        }
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let p = entry.path();
        let Ok(content) = read_utf8_bounded(p) else {
            continue;
        };
        let rel = p
            .strip_prefix(guard.root())
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        for (line_idx, line) in content.lines().enumerate() {
            if regex.is_match(line) {
                let snippet: String = line.chars().take(240).collect();
                hits.push(format!("{rel}:{}: {snippet}", line_idx + 1));
                if hits.len() >= max_results {
                    break;
                }
            }
        }
    }

    let output = if hits.is_empty() {
        format!("No matches found for `{pattern}`.")
    } else {
        hits.join("\n")
    };

    Ok(ToolExecutionOutcome {
        output: truncate_chars(output, MAX_TOOL_OUTPUT_CHARS),
        touched_path: None,
        diff_preview: None,
        is_error: false,
    })
}

fn exec_write_file(
    guard: &WorkspacePathGuard,
    args: &Value,
    ckpt: Option<(&CheckpointStore, Uuid)>,
) -> Result<ToolExecutionOutcome> {
    let path = req_str(args, "path")?;
    let content = req_str(args, "content")?;
    if content.len() > MAX_WRITE_BYTES {
        return Err(NcxError::Security(format!(
            "write_file exceeds {MAX_WRITE_BYTES} bytes limit"
        )));
    }
    let resolved = guard.resolve_for_write(path)?;
    if let Some((store, turn_id)) = ckpt {
        store.capture_before_write(turn_id, path, &resolved);
    }
    let old = fs::read_to_string(&resolved).unwrap_or_default();
    let diff = unified_diff(path, &old, content);
    write_text_atomic(&resolved, content)?;

    Ok(ToolExecutionOutcome {
        output: format!("Successfully wrote {} bytes to `{path}`.", content.len()),
        touched_path: Some(path.to_owned()),
        diff_preview: Some(diff),
        is_error: false,
    })
}

fn exec_edit_file(
    guard: &WorkspacePathGuard,
    args: &Value,
    ckpt: Option<(&CheckpointStore, Uuid)>,
) -> Result<ToolExecutionOutcome> {
    let path = req_str(args, "path")?;
    let target = req_str(args, "target")?;
    let replacement = req_str(args, "replacement")?;
    let replace_all = args
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let resolved = guard.resolve_existing(path)?;
    let old = read_utf8_bounded(&resolved)?;
    let new_text = apply_edit(&old, target, replacement, replace_all)?;
    let diff = unified_diff(path, &old, &new_text);
    if let Some((store, turn_id)) = ckpt {
        store.capture_before_write(turn_id, path, &resolved);
    }
    write_text_atomic(&resolved, &new_text)?;

    Ok(ToolExecutionOutcome {
        output: format!("Successfully edited `{path}`."),
        touched_path: Some(path.to_owned()),
        diff_preview: Some(diff),
        is_error: false,
    })
}

fn apply_edit(old: &str, target: &str, replacement: &str, replace_all: bool) -> Result<String> {
    if target.is_empty() {
        return Err(NcxError::Tool(
            "edit_file target string must not be empty".to_owned(),
        ));
    }
    let matches = old.matches(target).count();
    if matches == 0 {
        return Err(NcxError::Tool(
            "edit_file target snippet not found in file".to_owned(),
        ));
    }
    if !replace_all && matches > 1 {
        return Err(NcxError::Tool(format!(
            "edit_file target matched {matches} times; include more surrounding context or set replace_all=true"
        )));
    }
    if replace_all {
        Ok(old.replace(target, replacement))
    } else {
        Ok(old.replacen(target, replacement, 1))
    }
}

fn unified_diff(path: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    let rendered = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string();
    truncate_chars(rendered, 16 * 1024)
}

fn read_utf8_bounded(path: &Path) -> Result<String> {
    let meta = fs::metadata(path)?;
    if meta.len() > MAX_READ_BYTES as u64 {
        return Err(NcxError::Tool(format!(
            "file '{}' is {} bytes (exceeds {MAX_READ_BYTES} byte safety cap)",
            path.display(),
            meta.len()
        )));
    }
    let bytes = fs::read(path)?;
    if bytes.contains(&0) {
        return Err(NcxError::Tool(
            "binary file detected (NUL bytes present); refusing to read as text".to_owned(),
        ));
    }
    String::from_utf8(bytes).map_err(|_| NcxError::Tool("file is not valid UTF-8 text".to_owned()))
}

fn write_text_atomic(path: &Path, content: &str) -> Result<()> {
    // Re-check right before writing that the destination is not a symlink (reduces TOCTOU window).
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(NcxError::Security(
            "refusing to overwrite a symlink target".to_owned(),
        ));
    }
    let parent = path
        .parent()
        .ok_or_else(|| NcxError::Tool("target file has no parent directory".to_owned()))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".ncx-write-{}.tmp", Uuid::new_v4()));
    {
        let mut f = File::create(&tmp)?;
        f.write_all(content.as_bytes())?;
        f.sync_all()?;
    }
    if let Err(err) = fs::rename(&tmp, path) {
        if path.exists() {
            let bak = parent.join(format!(".ncx-write-{}.bak", Uuid::new_v4()));
            fs::rename(path, &bak)?;
            if let Err(rename_err) = fs::rename(&tmp, path) {
                let _ = fs::rename(&bak, path);
                let _ = fs::remove_file(&tmp);
                return Err(NcxError::Io(rename_err));
            }
            let _ = fs::remove_file(&bak);
        } else {
            let _ = fs::remove_file(&tmp);
            return Err(NcxError::Io(err));
        }
    }
    Ok(())
}

fn req_str<'a>(args: &'a Value, field: &str) -> Result<&'a str> {
    args.get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| NcxError::Tool(format!("missing required string argument '{field}'")))
}

fn truncate_chars(mut s: String, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        s = s.chars().take(max_chars).collect();
        s.push_str("\n...[truncated]");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workspace_tools_read_write_edit_and_search_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ncx-tools-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let cancel = CancellationToken::new();

        // Write
        let write_out = execute_builtin_tool(
            &dir,
            "write_file",
            &json!({"path": "hello.txt", "content": "line one\nline two\nline three\n"}),
            30,
            &cancel,
        )
        .await
        .unwrap();
        assert!(!write_out.is_error);
        assert!(
            write_out
                .diff_preview
                .as_deref()
                .unwrap()
                .contains("+line one")
        );

        // Edit
        let edit_out = execute_builtin_tool(
            &dir,
            "edit_file",
            &json!({"path": "hello.txt", "target": "line two", "replacement": "LINE TWO UPDATED"}),
            30,
            &cancel,
        )
        .await
        .unwrap();
        assert!(!edit_out.is_error);
        assert!(
            edit_out
                .diff_preview
                .as_deref()
                .unwrap()
                .contains("+LINE TWO UPDATED")
        );

        // Read
        let read_out = execute_builtin_tool(
            &dir,
            "read_file",
            &json!({"path": "hello.txt", "start_line": 1, "end_line": 3}),
            30,
            &cancel,
        )
        .await
        .unwrap();
        assert!(read_out.output.contains("LINE TWO UPDATED"));

        // Search
        let search_out = execute_builtin_tool(
            &dir,
            "search_files",
            &json!({"pattern": "UPDATED"}),
            30,
            &cancel,
        )
        .await
        .unwrap();
        assert!(search_out.output.contains("hello.txt:2:"));

        // Traversal blocked
        assert!(
            execute_builtin_tool(
                &dir,
                "read_file",
                &json!({"path": "../secret.txt"}),
                30,
                &cancel,
            )
            .await
            .is_err()
        );

        let _ = fs::remove_dir_all(dir);
    }
}
