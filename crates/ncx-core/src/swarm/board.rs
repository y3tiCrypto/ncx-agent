//! Shared `@mention` Swarm Message Board & per-file workspace write lock registry.
//!
//! Concurrency guarantees:
//! - Both `SwarmBoard` and `WorkspaceFileLocks` hold their inner `std::sync::Mutex` ONLY for
//!   O(1) map/vec operations and NEVER across `.await` points (deadlock-free).
//! - Board history is bounded at `MAX_BOARD_MESSAGES = 200` (FIFO eviction for flat RAM usage).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Maximum board messages retained in memory for a single Swarm run.
pub const MAX_BOARD_MESSAGES: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SwarmBoardMessage {
    pub id: Uuid,
    pub seq: u64,
    pub author: String,
    pub mentions: Vec<String>,
    pub body: String,
    pub timestamp_utc: String,
}

/// Shared, thread-safe `@mention` collaboration board read by the Coordinator, Workers, and UI.
#[derive(Default)]
pub struct SwarmBoard {
    next_seq: AtomicU64,
    messages: Mutex<VecDeque<SwarmBoardMessage>>,
}

impl SwarmBoard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Posts a message onto the board, extracting any `@<name>` mentions automatically.
    pub fn post(&self, author: impl Into<String>, body: impl Into<String>) -> SwarmBoardMessage {
        let body_str: String = body.into().trim().chars().take(2400).collect();
        let mentions = extract_mentions(&body_str);
        let msg = SwarmBoardMessage {
            id: Uuid::new_v4(),
            seq: self.next_seq.fetch_add(1, Ordering::Relaxed) + 1,
            author: author.into(),
            mentions,
            body: body_str,
            timestamp_utc: jiff::Timestamp::now().to_string(),
        };
        if let Ok(mut guard) = self.messages.lock() {
            if guard.len() >= MAX_BOARD_MESSAGES {
                guard.pop_front();
            }
            guard.push_back(msg.clone());
        }
        msg
    }

    pub fn snapshot(&self) -> Vec<SwarmBoardMessage> {
        self.messages
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Formats the most recent messages relevant to `recipient` (or broadcast `@all`) for LLM context.
    pub fn format_recent_for_prompt(&self, recipient: &str, max_items: usize) -> String {
        let snap = self.snapshot();
        if snap.is_empty() {
            return String::new();
        }
        let rec_lower = recipient.to_ascii_lowercase();
        let mut lines = Vec::new();
        for m in snap.iter().rev().take(max_items * 2).rev() {
            let relevant = m.mentions.is_empty()
                || m.mentions
                    .iter()
                    .any(|x| x == "all" || x.eq_ignore_ascii_case(&rec_lower))
                || m.author.eq_ignore_ascii_case(&rec_lower)
                || rec_lower == "coordinator";
            if relevant {
                lines.push(format!("[#{} {}]: {}", m.seq, m.author, m.body));
            }
            if lines.len() >= max_items {
                break;
            }
        }
        if lines.is_empty() {
            String::new()
        } else {
            format!("<swarm_board>\n{}\n</swarm_board>", lines.join("\n"))
        }
    }
}

/// Extracts lowercased `@mention` tokens (`@[a-zA-Z0-9_-]+`) from a board message.
pub fn extract_mentions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'@' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b'_'))
            {
                end += 1;
            }
            if end > start {
                let tag = text[start..end].to_ascii_lowercase();
                if !out.contains(&tag) {
                    out.push(tag);
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// Per-file async mutex registry so parallel Swarm workers editing distinct files proceed
/// concurrently while concurrent writes to the same relative path serialize cleanly.
#[derive(Default)]
pub struct WorkspaceFileLocks {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl WorkspaceFileLocks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn lock_for(&self, rel_path: &str) -> Arc<tokio::sync::Mutex<()>> {
        let key = rel_path.replace('\\', "/").trim().to_ascii_lowercase();
        let mut map = self.locks.lock().expect("file lock map poisoned");
        Arc::clone(
            map.entry(key)
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    /// Acquires locks for a set of relative paths in deterministic sorted order (prevents AB-BA deadlocks).
    pub async fn acquire_sorted(&self, paths: &[String]) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let mut sorted: Vec<String> = paths
            .iter()
            .map(|p| p.replace('\\', "/").trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        sorted.sort();
        sorted.dedup();
        let arcs: Vec<Arc<tokio::sync::Mutex<()>>> =
            sorted.iter().map(|p| self.lock_for(p)).collect();
        let mut guards = Vec::with_capacity(arcs.len());
        for arc in arcs {
            guards.push(arc.lock_owned().await);
        }
        guards
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_extracts_mentions_and_enforces_bounded_history() {
        let board = SwarmBoard::new();
        let msg = board.post(
            "coordinator",
            "@builder-1 and @reviewer please check src/auth.rs (cc @all)",
        );
        assert_eq!(msg.mentions, vec!["builder-1", "reviewer", "all"]);

        for i in 0..(MAX_BOARD_MESSAGES + 25) {
            board.post("worker", format!("update #{i}"));
        }
        assert_eq!(board.snapshot().len(), MAX_BOARD_MESSAGES);
    }

    #[tokio::test]
    async fn file_locks_serialize_same_path_deadlock_free() {
        let locks = Arc::new(WorkspaceFileLocks::new());
        let l1 = Arc::clone(&locks);
        let l2 = Arc::clone(&locks);

        let g1 = l1
            .acquire_sorted(&["b.rs".to_owned(), "a.rs".to_owned()])
            .await;
        let waiting = tokio::spawn(async move {
            let _g2 = l2
                .acquire_sorted(&["a.rs".to_owned(), "b.rs".to_owned()])
                .await;
            true
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        drop(g1);
        assert!(waiting.await.unwrap());
    }
}
