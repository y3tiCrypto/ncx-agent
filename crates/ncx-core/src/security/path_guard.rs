use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::error::{NcxError, Result};

/// Reserved Windows DOS device names (case-insensitive, even with extensions like `NUL.txt`).
const RESERVED_DOS_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Enforces strict filesystem confinement within a canonicalized workspace root directory.
#[derive(Debug, Clone)]
pub struct WorkspacePathGuard {
    root: PathBuf,
}

impl WorkspacePathGuard {
    pub fn new(workspace_root: &Path) -> Result<Self> {
        let canonical = fs::canonicalize(workspace_root).map_err(|e| {
            NcxError::Security(format!(
                "workspace root '{}' is invalid or inaccessible: {e}",
                workspace_root.display()
            ))
        })?;
        if !canonical.is_dir() {
            return Err(NcxError::Security(
                "workspace root must be a directory".to_owned(),
            ));
        }
        Ok(Self { root: canonical })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves and validates a path that must already exist inside the workspace.
    pub fn resolve_existing(&self, raw_path: &str) -> Result<PathBuf> {
        let candidate = self.normalize_candidate(raw_path)?;
        let canonical = fs::canonicalize(&candidate).map_err(|e| {
            NcxError::Tool(format!(
                "path '{}' does not exist or cannot be accessed: {e}",
                raw_path
            ))
        })?;
        self.assert_within_root(&canonical)?;
        Ok(canonical)
    }

    /// Resolves and validates a path for writing/creating a file inside the workspace.
    ///
    /// Canonicalizes the deepest existing ancestor to defeat symlink escapes even when
    /// target subdirectories do not exist yet.
    pub fn resolve_for_write(&self, raw_path: &str) -> Result<PathBuf> {
        let candidate = self.normalize_candidate(raw_path)?;

        // Walk up using `symlink_metadata` (NOT `exists()`) so dangling symlinks are detected
        // and rejected rather than silently walked past (AUDIT-03).
        let mut cursor = candidate.as_path();
        let mut tail_components = Vec::new();
        let existing_ancestor = loop {
            if let Ok(meta) = fs::symlink_metadata(cursor) {
                if meta.file_type().is_symlink() {
                    return Err(NcxError::Security(format!(
                        "refusing to write through symlink '{}'",
                        cursor.display()
                    )));
                }
                break cursor.to_path_buf();
            }
            let Some(name) = cursor.file_name() else {
                return Err(NcxError::Security(
                    "write target escapes workspace root".to_owned(),
                ));
            };
            tail_components.push(name.to_os_string());
            cursor = cursor.parent().ok_or_else(|| {
                NcxError::Security("write target has no parent inside workspace".to_owned())
            })?;
        };

        let canonical_ancestor = fs::canonicalize(&existing_ancestor).map_err(|e| {
            NcxError::Security(format!("failed to canonicalize ancestor directory: {e}"))
        })?;
        self.assert_within_root(&canonical_ancestor)?;

        let mut final_path = canonical_ancestor;
        for comp in tail_components.into_iter().rev() {
            final_path.push(comp);
        }
        self.assert_within_root(&final_path)?;
        Ok(final_path)
    }

    /// Returns true if the target path touches high-sensitivity project metadata or secrets.
    pub fn is_sensitive_path(&self, resolved: &Path) -> bool {
        let rel = resolved
            .strip_prefix(&self.root)
            .unwrap_or(resolved)
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();

        rel == ".git"
            || rel.starts_with(".git/")
            || rel.starts_with(".ncx-agent/")
            || rel.starts_with(".agent/")
            || rel == ".env"
            || rel.starts_with(".env.")
            || rel.ends_with("/.env")
            || rel.contains("/.env.")
            || rel.ends_with(".pem")
            || rel.ends_with(".key")
            || rel.ends_with("id_rsa")
            || rel.ends_with("id_ed25519")
    }

    fn normalize_candidate(&self, raw_path: &str) -> Result<PathBuf> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(NcxError::Security("path must not be empty".to_owned()));
        }
        if trimmed.bytes().any(|b| b == 0 || b < 0x20) {
            return Err(NcxError::Security(
                "path contains illegal control or NUL characters".to_owned(),
            ));
        }

        // Block Windows UNC shares (`\\server\share`, `//server/share`) and extended device prefixes.
        if trimmed.starts_with("\\\\") || trimmed.starts_with("//") {
            return Err(NcxError::Security(
                "UNC network shares and device paths are strictly forbidden".to_owned(),
            ));
        }

        // Reject Windows drive-relative paths like `C:secret.txt` (drive letter without slash),
        // which `Path::join` resolves relative to another drive's CWD outside the workspace (AUDIT-03).
        let has_drive_prefix = trimmed.len() >= 2
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':';
        if has_drive_prefix {
            let third = trimmed.as_bytes().get(2).copied();
            if third != Some(b'\\') && third != Some(b'/') {
                return Err(NcxError::Security(
                    "Windows drive-relative paths (e.g. 'C:file') are strictly forbidden"
                        .to_owned(),
                ));
            }
        }

        // Reject NTFS Alternate Data Streams (`foo.txt:stream`).
        let colon_offset = if has_drive_prefix { 2 } else { 0 };
        if trimmed[colon_offset..].contains(':') {
            return Err(NcxError::Security(
                "NTFS Alternate Data Streams (':') are strictly forbidden".to_owned(),
            ));
        }

        let input = Path::new(trimmed);
        let candidate = if input.is_absolute() {
            input.to_path_buf()
        } else {
            self.root.join(input)
        };

        // Lexically inspect every component to reject `..`, Windows prefixes outside root,
        // reserved DOS device names, and trailing dots/spaces.
        let mut clean = PathBuf::new();
        for comp in candidate.components() {
            match comp {
                Component::ParentDir => {
                    return Err(NcxError::Security(
                        "parent directory traversal ('..') is forbidden".to_owned(),
                    ));
                }
                Component::CurDir => {}
                Component::Normal(os) => {
                    let s = os.to_string_lossy();
                    validate_segment(&s)?;
                    clean.push(os);
                }
                Component::RootDir | Component::Prefix(_) => {
                    clean.push(comp.as_os_str());
                }
            }
        }

        Ok(clean)
    }

    fn assert_within_root(&self, path: &Path) -> Result<()> {
        if !path.starts_with(&self.root) {
            return Err(NcxError::Security(format!(
                "path '{}' escapes the active workspace root",
                path.display()
            )));
        }
        Ok(())
    }
}

fn validate_segment(seg: &str) -> Result<()> {
    if seg.is_empty() {
        return Ok(());
    }
    if seg.ends_with('.') || seg.ends_with(' ') {
        return Err(NcxError::Security(format!(
            "path segment '{seg}' has trailing dot or space"
        )));
    }
    let stem = seg.split('.').next().unwrap_or(seg).to_ascii_uppercase();
    if RESERVED_DOS_NAMES.contains(&stem.as_str()) {
        return Err(NcxError::Security(format!(
            "reserved OS device name '{seg}' is forbidden"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_workspace() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ncx-pathguard-{}", Uuid::new_v4()));
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}").unwrap();
        dir
    }

    #[test]
    fn allows_valid_relative_and_nested_write_paths() {
        let dir = temp_workspace();
        let guard = WorkspacePathGuard::new(&dir).unwrap();

        let existing = guard.resolve_existing("src/main.rs").unwrap();
        assert!(existing.ends_with("main.rs"));

        let new_file = guard.resolve_for_write("src/nested/new_mod.rs").unwrap();
        assert!(new_file.starts_with(guard.root()));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn blocks_traversal_unc_ads_nul_and_dos_devices() {
        let dir = temp_workspace();
        let guard = WorkspacePathGuard::new(&dir).unwrap();

        let bad_paths = [
            "../outside.txt",
            "src/../../etc/passwd",
            r"\\attacker\share\payload.exe",
            "//attacker/share/payload",
            r"\\?\C:\Windows\System32\cmd.exe",
            "src/main.rs:hidden_stream",
            "CON",
            "src/NUL.txt",
            "src/COM1",
            "C:drive_relative.txt",
            "bad\0name.txt",
            "trailing_dot.",
            "",
        ];

        for bad in bad_paths {
            assert!(
                guard.resolve_for_write(bad).is_err(),
                "expected '{bad}' to be blocked"
            );
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn flags_sensitive_workspace_paths() {
        let dir = temp_workspace();
        let guard = WorkspacePathGuard::new(&dir).unwrap();

        let git_hook = guard.resolve_for_write(".git/hooks/pre-commit").unwrap();
        assert!(guard.is_sensitive_path(&git_hook));

        let env_file = guard.resolve_for_write(".env.local").unwrap();
        assert!(guard.is_sensitive_path(&env_file));

        let normal = guard.resolve_existing("src/main.rs").unwrap();
        assert!(!guard.is_sensitive_path(&normal));

        let _ = fs::remove_dir_all(dir);
    }
}
