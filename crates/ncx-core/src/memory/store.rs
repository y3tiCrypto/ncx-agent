use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::CURRENT_SCHEMA_VERSION;
use crate::crypto::{EncryptedEnvelope, decrypt_envelope, encrypt_envelope};
use crate::error::{NcxError, Result};

use super::{
    MAX_ENTRIES_PER_SCOPE, MemoryEntry, MemoryScope, RepoMemoryStatus, estimate_text_tokens,
    is_near_duplicate, now_utc_iso, sanitize_memory_text, workspace_scope_hash,
};

/// Maximum memory store file size read from disk (4 MiB).
const MAX_MEMORY_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum `.ncx-agent/MEMORY.md` file size read from a trusted workspace (64 KiB).
const MAX_REPO_MEMORY_BYTES: u64 = 64 * 1024;

fn default_schema_version() -> u32 {
    CURRENT_SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryFile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub entries: Vec<MemoryEntry>,
}

impl Default for MemoryFile {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            entries: Vec::new(),
        }
    }
}

/// Atomic, optionally PQ-encrypted persistence for Global and per-Workspace persistent memories.
#[derive(Debug, Clone)]
pub struct MemoryStore {
    root_dir: PathBuf,
}

impl MemoryStore {
    pub fn new(app_base_dir: &Path) -> Result<Self> {
        let root_dir = app_base_dir.join("memory");
        let ws_dir = root_dir.join("workspaces");
        let newly_created = !ws_dir.exists();
        fs::create_dir_all(&ws_dir)?;
        if newly_created {
            ncx_sandbox::harden_storage_dir_permissions(&root_dir);
            ncx_sandbox::harden_storage_dir_permissions(&ws_dir);
        }
        Ok(Self { root_dir })
    }

    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    pub fn global_file_path(&self) -> PathBuf {
        self.root_dir.join("global.json")
    }

    pub fn workspace_file_path(&self, workspace_path: &Path) -> PathBuf {
        let hash = workspace_scope_hash(workspace_path);
        self.root_dir
            .join("workspaces")
            .join(format!("{hash}.json"))
    }

    pub fn load_scope(
        &self,
        scope: MemoryScope,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<Vec<MemoryEntry>> {
        let (path, ctx) = match scope {
            MemoryScope::Global => (self.global_file_path(), "memory:global".to_owned()),
            MemoryScope::Workspace => {
                let Some(ws) = workspace_path else {
                    return Ok(Vec::new());
                };
                let hash = workspace_scope_hash(ws);
                (self.workspace_file_path(ws), format!("memory:ws:{hash}"))
            }
        };
        if !path.exists() {
            return Ok(Vec::new());
        }
        let meta = fs::metadata(&path)?;
        if meta.len() > MAX_MEMORY_FILE_BYTES {
            return Err(NcxError::Storage(format!(
                "memory file exceeds safety ceiling of {MAX_MEMORY_FILE_BYTES} bytes"
            )));
        }
        let bytes = fs::read(&path)?;
        let file: MemoryFile = if let Ok(env) = serde_json::from_slice::<EncryptedEnvelope>(&bytes)
            && env.ncx_encrypted
        {
            let key = master_key.ok_or_else(|| {
                NcxError::Security(
                    "memory store is encrypted but local master key was not found in OS Credential Vault"
                        .to_owned(),
                )
            })?;
            let plain = decrypt_envelope(key, &ctx, &env)?;
            serde_json::from_slice(&plain)
                .map_err(|e| NcxError::Storage(format!("corrupt decrypted memory JSON: {e}")))?
        } else {
            match serde_json::from_slice(&bytes) {
                Ok(parsed) => parsed,
                Err(_) => {
                    quarantine_corrupt(&path);
                    return Ok(Vec::new());
                }
            }
        };

        let mut entries = file.entries;
        entries.truncate(MAX_ENTRIES_PER_SCOPE);
        for e in &mut entries {
            e.scope = scope;
            e.sanitize();
        }
        Ok(entries)
    }

    pub fn save_scope(
        &self,
        scope: MemoryScope,
        workspace_path: Option<&Path>,
        entries: &[MemoryEntry],
        master_key: Option<&[u8; 32]>,
    ) -> Result<()> {
        let (path, ctx) = match scope {
            MemoryScope::Global => (self.global_file_path(), "memory:global".to_owned()),
            MemoryScope::Workspace => {
                let Some(ws) = workspace_path else {
                    return Err(NcxError::Config(
                        "cannot save workspace memory when no workspace is selected".to_owned(),
                    ));
                };
                let hash = workspace_scope_hash(ws);
                (self.workspace_file_path(ws), format!("memory:ws:{hash}"))
            }
        };

        let mut sanitized: Vec<MemoryEntry> = entries
            .iter()
            .filter(|e| e.scope == scope)
            .take(MAX_ENTRIES_PER_SCOPE)
            .cloned()
            .collect();
        for e in &mut sanitized {
            e.sanitize();
        }
        let payload = MemoryFile {
            schema_version: CURRENT_SCHEMA_VERSION,
            entries: sanitized,
        };

        if let Some(key) = master_key {
            let raw = serde_json::to_vec(&payload)
                .map_err(|e| NcxError::Storage(format!("failed serializing memory store: {e}")))?;
            let env = encrypt_envelope(key, &ctx, &raw)?;
            write_json_atomic(&path, &env)
        } else {
            write_json_atomic(&path, &payload)
        }
    }

    pub fn load_all_active(
        &self,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<Vec<MemoryEntry>> {
        let mut all = self.load_scope(MemoryScope::Global, None, master_key)?;
        if let Some(ws) = workspace_path {
            let ws_entries = self.load_scope(MemoryScope::Workspace, Some(ws), master_key)?;
            all.extend(ws_entries);
        }
        Ok(all)
    }

    /// Upserts an entry (updating in place by `id` or merging near-duplicates) and persists atomically.
    pub fn upsert_entry(
        &self,
        mut entry: MemoryEntry,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<MemoryEntry> {
        entry.sanitize();
        entry.updated_utc = now_utc_iso();
        let mut entries = self.load_scope(entry.scope, workspace_path, master_key)?;

        if let Some(existing) = entries.iter_mut().find(|e| e.id == entry.id) {
            entry.created_utc = existing.created_utc.clone();
            entry.use_count = existing.use_count;
            entry.last_used_utc = existing.last_used_utc.clone();
            *existing = entry.clone();
        } else if let Some(dup) = entries.iter_mut().find(|e| is_near_duplicate(e, &entry)) {
            dup.category = entry.category;
            dup.title = entry.title.clone();
            dup.content = entry.content.clone();
            dup.tags = entry.tags.clone();
            dup.pinned = dup.pinned || entry.pinned;
            dup.updated_utc = entry.updated_utc.clone();
            if entry.embedding.is_some() {
                dup.embedding = entry.embedding.clone();
                dup.embedding_model = entry.embedding_model.clone();
            } else {
                dup.embedding = None;
                dup.embedding_model = None;
            }
            dup.sanitize();
            entry = dup.clone();
        } else {
            if entries.len() >= MAX_ENTRIES_PER_SCOPE {
                // Evict the oldest unpinned entry first so pinned facts are preserved.
                if let Some(evict_idx) = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| !e.pinned)
                    .min_by(|(_, a), (_, b)| a.updated_utc.cmp(&b.updated_utc))
                    .map(|(i, _)| i)
                {
                    entries.remove(evict_idx);
                } else {
                    entries.remove(0);
                }
            }
            entries.push(entry.clone());
        }

        self.save_scope(entry.scope, workspace_path, &entries, master_key)?;
        Ok(entry)
    }

    pub fn delete_entry(
        &self,
        scope: MemoryScope,
        id: Uuid,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<bool> {
        let mut entries = self.load_scope(scope, workspace_path, master_key)?;
        let before = entries.len();
        entries.retain(|e| e.id != id);
        let removed = entries.len() != before;
        if removed {
            self.save_scope(scope, workspace_path, &entries, master_key)?;
        }
        Ok(removed)
    }

    pub fn toggle_pin(
        &self,
        scope: MemoryScope,
        id: Uuid,
        pinned: bool,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<bool> {
        let mut entries = self.load_scope(scope, workspace_path, master_key)?;
        let mut changed = false;
        if let Some(e) = entries.iter_mut().find(|e| e.id == id) {
            e.pinned = pinned;
            e.updated_utc = now_utc_iso();
            changed = true;
        }
        if changed {
            self.save_scope(scope, workspace_path, &entries, master_key)?;
        }
        Ok(changed)
    }

    pub fn record_recall_usage(
        &self,
        ids: &[Uuid],
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = now_utc_iso();
        for scope in [MemoryScope::Global, MemoryScope::Workspace] {
            if scope == MemoryScope::Workspace && workspace_path.is_none() {
                continue;
            }
            let mut entries = self.load_scope(scope, workspace_path, master_key)?;
            let mut dirty = false;
            for e in &mut entries {
                if ids.contains(&e.id) {
                    e.use_count = e.use_count.saturating_add(1);
                    e.last_used_utc = Some(now.clone());
                    dirty = true;
                }
            }
            if dirty {
                self.save_scope(scope, workspace_path, &entries, master_key)?;
            }
        }
        Ok(())
    }

    pub fn clear_scope(&self, scope: MemoryScope, workspace_path: Option<&Path>) -> Result<()> {
        let path = match scope {
            MemoryScope::Global => self.global_file_path(),
            MemoryScope::Workspace => {
                let Some(ws) = workspace_path else {
                    return Ok(());
                };
                self.workspace_file_path(ws)
            }
        };
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn export_memories(entries: &[MemoryEntry], dest: &Path, markdown: bool) -> Result<usize> {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }
        if markdown {
            let mut md = String::from("# NCX-Agent Persistent Memory Export\n\n");
            for e in entries {
                md.push_str(&format!(
                    "## [{} / {}]{} {}\n\n{}\n\n",
                    e.scope.label(),
                    e.category.label(),
                    if e.pinned { " [Pinned]" } else { "" },
                    e.title,
                    e.content
                ));
            }
            fs::write(dest, md)?;
        } else {
            let file = MemoryFile {
                schema_version: CURRENT_SCHEMA_VERSION,
                entries: entries.to_vec(),
            };
            write_json_atomic(dest, &file)?;
        }
        Ok(entries.len())
    }

    pub fn import_memories(
        &self,
        src: &Path,
        workspace_path: Option<&Path>,
        master_key: Option<&[u8; 32]>,
    ) -> Result<usize> {
        let meta = fs::metadata(src)?;
        if meta.len() > MAX_MEMORY_FILE_BYTES {
            return Err(NcxError::Storage(format!(
                "import file exceeds {MAX_MEMORY_FILE_BYTES} byte safety limit"
            )));
        }
        let bytes = fs::read(src)?;
        let parsed: MemoryFile = serde_json::from_slice(&bytes)
            .map_err(|e| NcxError::Storage(format!("invalid memory export JSON: {e}")))?;

        let mut imported = 0usize;
        for mut entry in parsed.entries.into_iter().take(MAX_ENTRIES_PER_SCOPE) {
            if entry.scope == MemoryScope::Workspace && workspace_path.is_none() {
                entry.scope = MemoryScope::Global;
            }
            // Drop imported vectors so untrusted JSON cannot supply poisoned embeddings.
            entry.embedding = None;
            entry.embedding_model = None;
            entry.sanitize();
            self.upsert_entry(entry, workspace_path, master_key)?;
            imported += 1;
        }
        Ok(imported)
    }
}

/// Checks optional `<workspace>/.ncx-agent/MEMORY.md` with strict workspace boundary & trust gate.
/// Untrusted repo memory files are NEVER read into prompts until explicitly trusted by the user.
pub fn inspect_repo_memory_file(
    workspace_root: Option<&Path>,
    trusted_paths: &[PathBuf],
) -> (RepoMemoryStatus, Option<String>) {
    let Some(ws) = workspace_root else {
        return (RepoMemoryStatus::None, None);
    };
    let Ok(canon_ws) = fs::canonicalize(ws) else {
        return (RepoMemoryStatus::None, None);
    };
    let candidate = canon_ws.join(".ncx-agent").join("MEMORY.md");
    if !candidate.exists() {
        return (RepoMemoryStatus::None, None);
    }
    let Ok(canon_file) = fs::canonicalize(&candidate) else {
        return (RepoMemoryStatus::None, None);
    };
    // Prevent symlink escape outside the active workspace root.
    if !canon_file.starts_with(&canon_ws) {
        return (RepoMemoryStatus::None, None);
    }
    let Ok(meta) = fs::metadata(&canon_file) else {
        return (RepoMemoryStatus::None, None);
    };
    if !meta.is_file() || meta.len() == 0 {
        return (RepoMemoryStatus::None, None);
    }
    let size = meta.len().min(MAX_REPO_MEMORY_BYTES) as usize;

    let is_trusted = trusted_paths
        .iter()
        .any(|p| fs::canonicalize(p).ok().as_ref() == Some(&canon_file));

    if !is_trusted {
        return (
            RepoMemoryStatus::Untrusted {
                path: canon_file,
                preview_bytes: size,
            },
            None,
        );
    }

    let Ok(bytes) = fs::read(&canon_file) else {
        return (RepoMemoryStatus::None, None);
    };
    let bounded = &bytes[..bytes.len().min(MAX_REPO_MEMORY_BYTES as usize)];
    let text = String::from_utf8_lossy(bounded);
    let sanitized = sanitize_memory_text(&text, 4_000);
    let est = estimate_text_tokens(&sanitized);
    (
        RepoMemoryStatus::Trusted {
            path: canon_file,
            estimated_tokens: est,
        },
        Some(sanitized),
    )
}

fn quarantine_corrupt(path: &Path) {
    let ts = jiff::Timestamp::now().as_second();
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        let backup = path.with_file_name(format!("{name}.corrupt.{ts}.bak"));
        let _ = fs::rename(path, backup);
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_vec_pretty(value)
        .map_err(|e| NcxError::Storage(format!("JSON serialization failed: {e}")))?;

    let tmp_name = format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("memory"),
        Uuid::new_v4()
    );
    let tmp_path = path.with_file_name(tmp_name);
    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(&data)?;
        f.sync_all()?;
    }

    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::MemoryCategory;

    #[test]
    fn roundtrips_encrypted_and_isolates_workspaces() {
        let root = std::env::temp_dir().join(format!("ncx-mem-test-{}", Uuid::new_v4()));
        let ws_a = root.join("ws_a");
        let ws_b = root.join("ws_b");
        fs::create_dir_all(&ws_a).unwrap();
        fs::create_dir_all(&ws_b).unwrap();

        let store = MemoryStore::new(&root).unwrap();
        let key = [0x42u8; 32];

        let g = MemoryEntry::new(
            MemoryScope::Global,
            MemoryCategory::Preference,
            "Global Rule",
            "Always prefer idiomatic Rust.",
            vec!["rust".to_owned()],
            true,
        );
        let a = MemoryEntry::new(
            MemoryScope::Workspace,
            MemoryCategory::Architecture,
            "Repo A Secret Note",
            "Repo A uses API key sk-ncx-1234567890abcdef and Postgres.",
            vec!["db".to_owned()],
            false,
        );
        store.upsert_entry(g, None, Some(&key)).unwrap();
        let saved_a = store.upsert_entry(a, Some(&ws_a), Some(&key)).unwrap();

        // Secret was scrubbed before hitting disk.
        assert!(!saved_a.content.contains("sk-ncx-1234567890"));
        assert!(saved_a.content.contains("[REDACTED]"));

        // Ciphertext on disk does NOT contain plaintext title or content.
        let disk_raw = fs::read_to_string(store.workspace_file_path(&ws_a)).unwrap();
        assert!(disk_raw.contains("ncx_encrypted"));
        assert!(!disk_raw.contains("Postgres"));

        // Workspace A sees Global + A; Workspace B sees ONLY Global (zero cross-workspace leak).
        let loaded_a = store.load_all_active(Some(&ws_a), Some(&key)).unwrap();
        assert_eq!(loaded_a.len(), 2);

        let loaded_b = store.load_all_active(Some(&ws_b), Some(&key)).unwrap();
        assert_eq!(loaded_b.len(), 1);
        assert_eq!(loaded_b[0].title, "Global Rule");

        // Export & import round-trip.
        let exp_json = root.join("export.json");
        let exp_md = root.join("export.md");
        assert_eq!(
            MemoryStore::export_memories(&loaded_a, &exp_json, false).unwrap(),
            2
        );
        assert_eq!(
            MemoryStore::export_memories(&loaded_a, &exp_md, true).unwrap(),
            2
        );
        assert!(fs::read_to_string(&exp_md).unwrap().contains("Global Rule"));

        let imported = store
            .import_memories(&exp_json, Some(&ws_b), Some(&key))
            .unwrap();
        assert_eq!(imported, 2);

        // Pin toggle & delete work cleanly.
        assert!(
            store
                .toggle_pin(
                    MemoryScope::Workspace,
                    saved_a.id,
                    true,
                    Some(&ws_a),
                    Some(&key)
                )
                .unwrap()
        );
        assert!(
            store
                .delete_entry(MemoryScope::Workspace, saved_a.id, Some(&ws_a), Some(&key))
                .unwrap()
        );
        assert_eq!(
            store
                .load_scope(MemoryScope::Workspace, Some(&ws_a), Some(&key))
                .unwrap()
                .len(),
            0
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn repo_memory_file_requires_explicit_trust() {
        let ws = std::env::temp_dir().join(format!("ncx-repo-mem-{}", Uuid::new_v4()));
        let mem_dir = ws.join(".ncx-agent");
        fs::create_dir_all(&mem_dir).unwrap();
        let mem_file = mem_dir.join("MEMORY.md");
        fs::write(&mem_file, "Project builds with cargo build --release.").unwrap();

        // Untrusted by default -> body is NEVER returned.
        let (status, body) = inspect_repo_memory_file(Some(&ws), &[]);
        assert!(matches!(status, RepoMemoryStatus::Untrusted { .. }));
        assert!(body.is_none());

        // Once trusted -> sanitized body is returned cleanly.
        let (status2, body2) = inspect_repo_memory_file(Some(&ws), std::slice::from_ref(&mem_file));
        assert!(matches!(status2, RepoMemoryStatus::Trusted { .. }));
        assert!(body2.unwrap().contains("cargo build --release"));

        let _ = fs::remove_dir_all(&ws);
    }
}
