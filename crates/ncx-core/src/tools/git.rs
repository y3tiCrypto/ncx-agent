use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use ignore::WalkBuilder;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::agent::checkpoint::FileChangeStat;
use crate::agent::conversation::PromptAttachment;
use crate::error::{NcxError, Result};
use crate::security::{WorkspacePathGuard, sanitized_child_env};

/// Maximum file preview size loaded for the right-hand `Files` inspector (256 KiB).
pub const MAX_FILE_PREVIEW_BYTES: usize = 256 * 1024;
/// Maximum raw `git diff` output inspected for the right-hand `Changes` tab (512 KiB).
const MAX_GIT_DIFF_BYTES: usize = 512 * 1024;

/// Maximum image attachment size (4 MiB) before base64 encoding.
pub const MAX_IMAGE_ATTACHMENT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum text file attachment size (128 KiB).
pub const MAX_TEXT_ATTACHMENT_BYTES: usize = 128 * 1024;
/// Maximum indexed files returned for `@file` autocomplete.
pub const MAX_WORKSPACE_INDEX_FILES: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitRepoStatus {
    pub branch: String,
    pub dirty_count: usize,
    pub ahead: usize,
    pub behind: usize,
}

/// Per-file workspace diff snapshot loaded for the right-hand `Changes` tab.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceGitDiff {
    pub branch: Option<String>,
    pub files: Vec<FileChangeStat>,
    pub total_added: usize,
    pub total_removed: usize,
}

/// Reads a workspace file strictly within `WorkspacePathGuard` for the right-hand `Files` preview.
/// Returns `(preview_text, total_bytes, truncated)`.
pub fn read_workspace_file_preview(
    workspace_root: &Path,
    rel_path: &str,
) -> Result<(String, usize, bool)> {
    let guard = WorkspacePathGuard::new(workspace_root)?;
    let resolved = guard.resolve_existing(rel_path)?;
    let meta = fs::metadata(&resolved)?;
    if !meta.is_file() {
        return Err(NcxError::Tool(format!(
            "'{rel_path}' is not a regular file"
        )));
    }
    let total_bytes = meta.len() as usize;
    let raw = fs::read(&resolved)?;
    if raw.iter().take(4096).any(|&b| b == 0) {
        return Err(NcxError::Tool(
            "Binary file preview is not supported in text mode.".to_owned(),
        ));
    }
    let truncated = raw.len() > MAX_FILE_PREVIEW_BYTES;
    let slice = if truncated {
        &raw[..MAX_FILE_PREVIEW_BYTES]
    } else {
        &raw[..]
    };
    let text = String::from_utf8_lossy(slice).into_owned();
    Ok((text, total_bytes, truncated))
}

/// Inspects live uncommitted Git diffs across the active workspace (shell-free, `CREATE_NO_WINDOW`).
pub async fn inspect_workspace_git_diff(workspace_root: &Path) -> Result<WorkspaceGitDiff> {
    let status = inspect_git_status(workspace_root).await;
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(["diff", "HEAD", "--unified=3", "--no-color"])
        .current_dir(workspace_root)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
        .await
        .map_err(|_| NcxError::Timeout(5))?
        .map_err(|e| NcxError::Tool(format!("failed running git diff: {e}")))?;

    let raw_bytes = if out.stdout.len() > MAX_GIT_DIFF_BYTES {
        &out.stdout[..MAX_GIT_DIFF_BYTES]
    } else {
        &out.stdout[..]
    };
    let raw = String::from_utf8_lossy(raw_bytes);
    let mut files = parse_unified_git_diff(&raw);

    // Also surface untracked files (not yet in `git diff HEAD`).
    let mut ls_cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        ls_cmd.creation_flags(CREATE_NO_WINDOW);
    }
    ls_cmd
        .args(["ls-files", "--others", "--exclude-standard"])
        .current_dir(workspace_root)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    if let Ok(Ok(ls_out)) = tokio::time::timeout(Duration::from_secs(3), ls_cmd.output()).await
        && ls_out.status.success()
    {
        for rel in String::from_utf8_lossy(&ls_out.stdout)
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(32)
        {
            if files.iter().any(|f| f.rel_path == rel) {
                continue;
            }
            let preview_diff = match read_workspace_file_preview(workspace_root, rel) {
                Ok((txt, _, _)) => {
                    let mut lines = Vec::new();
                    lines.push(format!("--- /dev/null\n+++ b/{rel}\n@@ -0,0 +1 @@"));
                    for l in txt.lines().take(120) {
                        lines.push(format!("+{l}"));
                    }
                    let count = txt.lines().count();
                    (count, lines.join("\n"))
                }
                Err(_) => (
                    0,
                    format!("+++ b/{rel} (binary or unreadable untracked file)"),
                ),
            };
            files.push(FileChangeStat {
                rel_path: rel.to_owned(),
                lines_added: preview_diff.0,
                lines_removed: 0,
                diff: preview_diff.1,
            });
        }
    }

    let total_added = files.iter().map(|f| f.lines_added).sum();
    let total_removed = files.iter().map(|f| f.lines_removed).sum();
    Ok(WorkspaceGitDiff {
        branch: status.map(|s| s.branch),
        files,
        total_added,
        total_removed,
    })
}

pub fn parse_unified_git_diff(raw: &str) -> Vec<FileChangeStat> {
    let mut files = Vec::new();
    let mut current_path: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();
    let mut added = 0usize;
    let mut removed = 0usize;

    let flush = |path: &mut Option<String>,
                 lines: &mut Vec<&str>,
                 add: &mut usize,
                 rem: &mut usize,
                 out: &mut Vec<FileChangeStat>| {
        if let Some(rel) = path.take() {
            out.push(FileChangeStat {
                rel_path: rel,
                lines_added: *add,
                lines_removed: *rem,
                diff: lines.join("\n"),
            });
        }
        lines.clear();
        *add = 0;
        *rem = 0;
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            flush(
                &mut current_path,
                &mut current_lines,
                &mut added,
                &mut removed,
                &mut files,
            );
            let rel = rest.split(" b/").nth(1).unwrap_or(rest).trim().to_owned();
            current_path = Some(rel);
            current_lines.push(line);
        } else if current_path.is_some() {
            if line.starts_with('+') && !line.starts_with("+++") {
                added += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                removed += 1;
            }
            if current_lines.len() < 400 {
                current_lines.push(line);
            }
        }
    }
    flush(
        &mut current_path,
        &mut current_lines,
        &mut added,
        &mut removed,
        &mut files,
    );
    files
}

/// Safely queries Git branch & dirty count without invoking a shell (`git status --porcelain=v2 --branch`).
pub async fn inspect_git_status(workspace_root: &Path) -> Option<GitRepoStatus> {
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(["status", "--porcelain=v2", "--branch"])
        .current_dir(workspace_root)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    parse_git_porcelain_v2(&text)
}

pub fn parse_git_porcelain_v2(raw: &str) -> Option<GitRepoStatus> {
    let mut branch = String::new();
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut dirty = 0usize;

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            branch = rest.trim().to_owned();
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = tok.strip_prefix('-') {
                    behind = b.parse().unwrap_or(0);
                }
            }
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            dirty += 1;
        }
    }

    if branch.is_empty() {
        None
    } else {
        Some(GitRepoStatus {
            branch,
            dirty_count: dirty,
            ahead,
            behind,
        })
    }
}

/// Lists non-ignored relative workspace file paths for fast fuzzy `@file` mention autocomplete.
pub fn list_workspace_files(workspace_root: &Path, limit: usize) -> Vec<String> {
    let cap = limit.min(MAX_WORKSPACE_INDEX_FILES);
    let mut files = Vec::with_capacity(cap.min(256));
    let walker = WalkBuilder::new(workspace_root)
        .follow_links(false)
        .hidden(false)
        .git_ignore(true)
        .max_depth(Some(8))
        .build();

    for entry in walker.flatten() {
        if files.len() >= cap {
            break;
        }
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Ok(rel) = path.strip_prefix(workspace_root) {
            let norm = rel.to_string_lossy().replace('\\', "/");
            if norm.starts_with(".git/") || norm == ".git" {
                continue;
            }
            files.push(norm);
        }
    }
    files.sort();
    files
}

/// Loads a workspace file (or optional 1-based inclusive line slice) into a bounded `PromptAttachment`.
pub fn load_workspace_file_attachment(
    workspace_root: &Path,
    rel_path: &str,
    line_range: Option<(usize, usize)>,
) -> Result<PromptAttachment> {
    let guard = WorkspacePathGuard::new(workspace_root)?;
    let resolved = guard.resolve_existing(rel_path)?;
    load_local_file_attachment(&resolved, Some(rel_path.to_owned()), line_range)
}

/// Loads a local file (PNG/JPEG/WebP image or UTF-8 text file) into a bounded `PromptAttachment`.
pub fn load_local_file_attachment(
    path: &Path,
    display_rel_path: Option<String>,
    line_range: Option<(usize, usize)>,
) -> Result<PromptAttachment> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(NcxError::Tool(format!(
            "'{}' is not a regular file",
            path.display()
        )));
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if let Some(mime) = image_mime_for_ext(&ext) {
        if meta.len() as usize > MAX_IMAGE_ATTACHMENT_BYTES {
            return Err(NcxError::Security(format!(
                "image exceeds {} MiB attachment safety limit",
                MAX_IMAGE_ATTACHMENT_BYTES / (1024 * 1024)
            )));
        }
        let bytes = fs::read(path)?;
        let b64 = encode_base64(&bytes);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("image")
            .to_owned();
        return Ok(PromptAttachment::Image {
            name,
            mime: mime.to_owned(),
            data_uri: format!("data:{mime};base64,{b64}"),
            bytes_len: bytes.len(),
        });
    }

    if meta.len() as usize > MAX_TEXT_ATTACHMENT_BYTES * 4 {
        return Err(NcxError::Security(
            "file is too large to attach directly; use a line range (e.g. @file:1-200)".to_owned(),
        ));
    }

    let raw = fs::read(path)?;
    if raw.iter().take(4096).any(|&b| b == 0) {
        return Err(NcxError::Tool(
            "binary files cannot be attached as text (PNG/JPEG/WebP images are supported)"
                .to_owned(),
        ));
    }
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (start_line, end_line, content) = if let Some((s, e)) = line_range {
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let s1 = s.max(1);
        let e1 = e.min(total).max(s1);
        let slice = if s1 <= total {
            lines[(s1 - 1)..e1].join("\n")
        } else {
            String::new()
        };
        (Some(s1), Some(e1), slice)
    } else {
        (None, None, text)
    };

    let bounded: String = content.chars().take(MAX_TEXT_ATTACHMENT_BYTES).collect();
    let label = display_rel_path.unwrap_or_else(|| {
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file")
            .to_owned()
    });

    Ok(PromptAttachment::FileSlice {
        rel_path: label,
        start_line,
        end_line,
        content: bounded,
    })
}

fn image_mime_for_ext(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "gif" => Some("image/gif"),
        _ => None,
    }
}

/// Pure-Rust zero-dependency standard Base64 encoder (RFC 4648).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Pure-Rust zero-dependency standard Base64 decoder (RFC 4648).
/// Strips an optional `data:<mime>;base64,` prefix and ASCII whitespace, and enforces `max_output_bytes`.
pub fn decode_base64(input: &str, max_output_bytes: usize) -> Result<Vec<u8>> {
    let raw = match input.trim().find(";base64,") {
        Some(idx) if input.trim().starts_with("data:") => &input.trim()[idx + 8..],
        _ => input.trim(),
    };
    let clean: Vec<u8> = raw.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        return Ok(Vec::new());
    }
    if !clean.len().is_multiple_of(4) {
        return Err(NcxError::InvalidPayload(
            "invalid base64 length (not a multiple of 4)".to_owned(),
        ));
    }
    let estimated = (clean.len() / 4) * 3;
    if estimated > max_output_bytes.saturating_add(3) {
        return Err(NcxError::InvalidPayload(format!(
            "base64 payload exceeds safety limit of {max_output_bytes} bytes"
        )));
    }
    let decode_val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };

    let mut out = Vec::with_capacity(estimated.min(max_output_bytes));
    let total_chunks = clean.len() / 4;
    for (idx, chunk) in clean.as_chunks::<4>().0.iter().enumerate() {
        let is_last = idx + 1 == total_chunks;
        let a = decode_val(chunk[0])
            .ok_or_else(|| NcxError::InvalidPayload("invalid base64 character".to_owned()))?;
        let b = decode_val(chunk[1])
            .ok_or_else(|| NcxError::InvalidPayload("invalid base64 character".to_owned()))?;
        out.push((a << 2) | (b >> 4));

        if chunk[2] == b'=' {
            if !is_last || chunk[3] != b'=' {
                return Err(NcxError::InvalidPayload(
                    "invalid base64 padding".to_owned(),
                ));
            }
            break;
        }
        let c = decode_val(chunk[2])
            .ok_or_else(|| NcxError::InvalidPayload("invalid base64 character".to_owned()))?;
        out.push((b << 4) | (c >> 2));

        if chunk[3] == b'=' {
            if !is_last {
                return Err(NcxError::InvalidPayload(
                    "invalid base64 padding".to_owned(),
                ));
            }
            break;
        }
        let d = decode_val(chunk[3])
            .ok_or_else(|| NcxError::InvalidPayload("invalid base64 character".to_owned()))?;
        out.push((c << 6) | d);

        if out.len() > max_output_bytes {
            return Err(NcxError::InvalidPayload(format!(
                "decoded media exceeded safety limit of {max_output_bytes} bytes"
            )));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_rfc4648_base64() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"NCX-Agent"), "TkNYLUFnZW50");
        assert_eq!(decode_base64("TkNYLUFnZW50", 64).unwrap(), b"NCX-Agent");
        assert_eq!(
            decode_base64("data:image/png;base64,Zm9v", 64).unwrap(),
            b"foo"
        );
        assert!(decode_base64("TkNYLUFnZW50", 4).is_err());
    }

    #[test]
    fn parses_git_porcelain_v2_status() {
        let raw = "# branch.oid abc123\n# branch.head main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/main.rs\n? untracked.txt\n";
        let st = parse_git_porcelain_v2(raw).unwrap();
        assert_eq!(st.branch, "main");
        assert_eq!(st.ahead, 2);
        assert_eq!(st.behind, 1);
        assert_eq!(st.dirty_count, 2);
    }

    #[test]
    fn loads_text_slice_and_png_image_attachments() {
        let dir = std::env::temp_dir().join(format!("ncx-att-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let txt = dir.join("sample.rs");
        fs::write(&txt, "line1\nline2\nline3\nline4\n").unwrap();
        let att = load_workspace_file_attachment(&dir, "sample.rs", Some((2, 3))).unwrap();
        match att {
            PromptAttachment::FileSlice {
                rel_path,
                start_line,
                end_line,
                content,
            } => {
                assert_eq!(rel_path, "sample.rs");
                assert_eq!(start_line, Some(2));
                assert_eq!(end_line, Some(3));
                assert_eq!(content, "line2\nline3");
            }
            _ => panic!("expected FileSlice"),
        }

        let img = dir.join("dot.png");
        fs::write(&img, [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]).unwrap();
        let img_att = load_local_file_attachment(&img, None, None).unwrap();
        match img_att {
            PromptAttachment::Image { mime, data_uri, .. } => {
                assert_eq!(mime, "image/png");
                assert!(data_uri.starts_with("data:image/png;base64,"));
            }
            _ => panic!("expected Image"),
        }
        let _ = fs::remove_dir_all(dir);
    }
}
