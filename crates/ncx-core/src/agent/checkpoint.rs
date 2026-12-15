use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{NcxError, Result};
use crate::security::WorkspacePathGuard;

/// Hard heap memory cap across all in-memory turn checkpoints (16 MiB).
const MAX_CHECKPOINT_STORE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum size of a single snapshotted file (4 MiB).
const MAX_SINGLE_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileChangeStat {
    pub rel_path: String,
    pub lines_added: usize,
    pub lines_removed: usize,
    pub diff: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FilesChangedSummary {
    pub files: Vec<FileChangeStat>,
    pub total_added: usize,
    pub total_removed: usize,
    #[serde(default)]
    pub reverted: bool,
}

impl FilesChangedSummary {
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    pub fn record_diff(&mut self, rel_path: String, diff: String) {
        let (added, removed) = compute_diff_line_stats(&diff);
        if let Some(existing) = self.files.iter_mut().find(|f| f.rel_path == rel_path) {
            self.total_added = self.total_added.saturating_sub(existing.lines_added) + added;
            self.total_removed =
                self.total_removed.saturating_sub(existing.lines_removed) + removed;
            existing.lines_added = added;
            existing.lines_removed = removed;
            existing.diff = diff;
        } else {
            self.total_added += added;
            self.total_removed += removed;
            self.files.push(FileChangeStat {
                rel_path,
                lines_added: added,
                lines_removed: removed,
                diff,
            });
        }
    }
}

/// Counts `+` and `-` content lines inside a unified diff (excluding `+++`/`---` headers).
pub fn compute_diff_line_stats(diff: &str) -> (usize, usize) {
    let mut added = 0usize;
    let mut removed = 0usize;
    for line in diff.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    (added, removed)
}

#[derive(Debug, Clone)]
struct FileSnapshot {
    rel_path: String,
    existed: bool,
    original_bytes: Vec<u8>,
}

#[derive(Debug, Default)]
struct StoreInner {
    by_turn: HashMap<Uuid, Vec<FileSnapshot>>,
    order: VecDeque<Uuid>,
    total_bytes: usize,
}

/// Thread-safe, memory-bounded pre-mutation snapshot store enabling one-click turn rollback.
#[derive(Debug, Default)]
pub struct CheckpointStore {
    inner: Mutex<StoreInner>,
}

impl CheckpointStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Captures the pre-mutation contents of `target_path` for `(turn_id, rel_path)`.
    /// Only the FIRST snapshot per `(turn_id, rel_path)` is kept so multiple edits to the same
    /// file in a single turn cleanly revert all the way back to its pre-turn state.
    pub fn capture_before_write(&self, turn_id: Uuid, rel_path: &str, target_path: &Path) {
        let (existed, original_bytes) = match fs::metadata(target_path) {
            Ok(meta) if meta.is_file() && (meta.len() as usize) <= MAX_SINGLE_SNAPSHOT_BYTES => {
                match fs::read(target_path) {
                    Ok(bytes) => (true, bytes),
                    Err(_) => return,
                }
            }
            Ok(_) => return,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, Vec::new()),
            Err(_) => return,
        };

        let Ok(mut guard) = self.inner.lock() else {
            return;
        };

        if let Some(list) = guard.by_turn.get(&turn_id)
            && list.iter().any(|s| s.rel_path == rel_path)
        {
            return;
        }

        let snap_bytes = original_bytes.len();
        let is_new_turn = !guard.by_turn.contains_key(&turn_id);
        guard
            .by_turn
            .entry(turn_id)
            .or_default()
            .push(FileSnapshot {
                rel_path: rel_path.to_owned(),
                existed,
                original_bytes,
            });
        if is_new_turn {
            guard.order.push_back(turn_id);
        }
        guard.total_bytes += snap_bytes;

        // Enforce 16 MiB store ceiling via FIFO eviction of oldest turns (never evicting active turn).
        while guard.total_bytes > MAX_CHECKPOINT_STORE_BYTES && guard.order.len() > 1 {
            if let Some(oldest) = guard.order.pop_front() {
                if oldest == turn_id {
                    guard.order.push_back(oldest);
                    break;
                }
                if let Some(removed) = guard.by_turn.remove(&oldest) {
                    let freed: usize = removed.iter().map(|s| s.original_bytes.len()).sum();
                    guard.total_bytes = guard.total_bytes.saturating_sub(freed);
                }
            } else {
                break;
            }
        }
    }

    pub fn has_checkpoint(&self, turn_id: Uuid) -> bool {
        self.inner
            .lock()
            .map(|g| g.by_turn.contains_key(&turn_id))
            .unwrap_or(false)
    }

    /// Reverts every file captured for `turn_id`, strictly confined via `WorkspacePathGuard`.
    pub fn revert_turn(&self, turn_id: Uuid, workspace_root: &Path) -> Result<usize> {
        let snapshots = {
            let mut guard = self
                .inner
                .lock()
                .map_err(|_| NcxError::Tool("checkpoint store lock poisoned".to_owned()))?;
            let snaps = guard.by_turn.remove(&turn_id).ok_or_else(|| {
                NcxError::Tool(
                    "No in-memory checkpoint available for this turn (checkpoints are cleared on restart or conversation switch)."
                        .to_owned(),
                )
            })?;
            guard.order.retain(|id| *id != turn_id);
            let freed: usize = snaps.iter().map(|s| s.original_bytes.len()).sum();
            guard.total_bytes = guard.total_bytes.saturating_sub(freed);
            snaps
        };

        let path_guard = WorkspacePathGuard::new(workspace_root)?;
        let mut restored = 0usize;

        // Restore in reverse order of mutation.
        for snap in snapshots.into_iter().rev() {
            let resolved = path_guard.resolve_for_write(&snap.rel_path)?;
            if snap.existed {
                if let Some(parent) = resolved.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::write(&resolved, &snap.original_bytes)?;
            } else if resolved.exists() {
                let _ = fs::remove_file(&resolved);
            }
            restored += 1;
        }

        Ok(restored)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.by_turn.clear();
            guard.order.clear();
            guard.total_bytes = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_edit_and_new_file_revert_cleanly_within_workspace() {
        let root = std::env::temp_dir().join(format!("ncx-ckpt-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        let existing = root.join("hello.rs");
        fs::write(&existing, "fn main() { println!(\"v1\"); }\n").unwrap();

        let store = CheckpointStore::new();
        let turn_id = Uuid::new_v4();

        // First edit to existing file
        store.capture_before_write(turn_id, "hello.rs", &existing);
        fs::write(&existing, "fn main() { println!(\"v2\"); }\n").unwrap();

        // Second edit to same file in same turn should NOT overwrite v1 snapshot
        store.capture_before_write(turn_id, "hello.rs", &existing);
        fs::write(&existing, "fn main() { println!(\"v3\"); }\n").unwrap();

        // Newly created file
        let created = root.join("extra.txt");
        store.capture_before_write(turn_id, "extra.txt", &created);
        fs::write(&created, "temporary generated file").unwrap();

        assert!(store.has_checkpoint(turn_id));
        let count = store.revert_turn(turn_id, &root).unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            fs::read_to_string(&existing).unwrap(),
            "fn main() { println!(\"v1\"); }\n"
        );
        assert!(!created.exists());
        assert!(!store.has_checkpoint(turn_id));

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn diff_line_stats_ignore_headers() {
        let diff = "--- a/foo.rs\n+++ b/foo.rs\n@@ -1,2 +1,3 @@\n-old\n+new1\n+new2\n unchanged\n";
        assert_eq!(compute_diff_line_stats(diff), (2, 1));
    }
}
