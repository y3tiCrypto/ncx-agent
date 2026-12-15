pub mod board;
pub mod orchestrator;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use uuid::Uuid;

use crate::ncx::{ModelCategory, ModelInfo};
use crate::security::sanitized_child_env;

pub use board::{MAX_BOARD_MESSAGES, SwarmBoard, SwarmBoardMessage, WorkspaceFileLocks};
pub use orchestrator::{SwarmEventCallback, SwarmLaunchRequest, SwarmOrchestrator};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SwarmWorkerState {
    Queued,
    Working,
    Waiting,
    Done,
    Failed,
    Cancelled,
}

impl SwarmWorkerState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Working => "Working",
            Self::Waiting => "Waiting",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SwarmWorkerSnapshot {
    pub name: String,
    pub role: String,
    pub brief: String,
    pub model_id: Arc<str>,
    pub state: SwarmWorkerState,
    pub tokens_used: u64,
    pub cost_usd: f64,
    pub steps_completed: usize,
    pub touched_files: Vec<String>,
    pub summary: Option<String>,
    pub transcript_preview: String,
    pub worktree_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SwarmRunStatus {
    Planning,
    Running,
    PausedSpendCap,
    Completed,
    Cancelled,
    Failed(String),
}

impl SwarmRunStatus {
    pub fn label(&self) -> &str {
        match self {
            Self::Planning => "Planning",
            Self::Running => "Running",
            Self::PausedSpendCap => "Paused (Spend Cap)",
            Self::Completed => "Completed",
            Self::Cancelled => "Cancelled",
            Self::Failed(_) => "Failed",
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Self::Planning | Self::Running | Self::PausedSpendCap)
    }
}

/// Live UI-streamable snapshot of a Multi-Agent Swarm session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwarmSnapshot {
    pub run_id: Uuid,
    pub title: String,
    pub goal: String,
    pub status: SwarmRunStatus,
    pub max_concurrent_workers: usize,
    pub spend_cap_usd: f64,
    pub total_tokens: u64,
    pub total_cost_usd: f64,
    pub workers: Vec<SwarmWorkerSnapshot>,
    pub board: Vec<SwarmBoardMessage>,
    pub final_report: Option<String>,
}

/// Selects the best live NCX chat model for a Swarm worker based on its role, optional hint,
/// and `allow_specialist_models` policy. Falls back cleanly to `active_model_id`.
pub fn select_swarm_worker_model(
    role: &str,
    model_hint: Option<&str>,
    active_model_id: &Arc<str>,
    available_models: &[ModelInfo],
    allow_specialist_models: bool,
) -> Arc<str> {
    if !allow_specialist_models || available_models.is_empty() {
        return Arc::clone(active_model_id);
    }
    let chat_models: Vec<&ModelInfo> = available_models
        .iter()
        .filter(|m| m.is_chat_model() && m.available)
        .collect();
    if chat_models.is_empty() {
        return Arc::clone(active_model_id);
    }

    if let Some(hint) = model_hint.map(str::trim).filter(|s| !s.is_empty()) {
        let h_lower = hint.to_ascii_lowercase();
        if let Some(found) = chat_models.iter().find(|m| {
            m.id.to_ascii_lowercase().contains(&h_lower)
                || m.display_name().to_ascii_lowercase().contains(&h_lower)
        }) {
            return Arc::clone(&found.id);
        }
    }

    let r_lower = role.to_ascii_lowercase();
    let preferred_cat = if r_lower.contains("cod")
        || r_lower.contains("build")
        || r_lower.contains("implement")
        || r_lower.contains("test")
        || r_lower.contains("fix")
    {
        Some(ModelCategory::CodingSwe)
    } else if r_lower.contains("architect")
        || r_lower.contains("plan")
        || r_lower.contains("audit")
        || r_lower.contains("security")
        || r_lower.contains("review")
    {
        Some(ModelCategory::DeepReasoning)
    } else if r_lower.contains("doc") || r_lower.contains("research") || r_lower.contains("writer")
    {
        Some(ModelCategory::FastEdge)
    } else {
        None
    };

    if let Some(cat) = preferred_cat
        && let Some(specialist) = chat_models.iter().find(|m| m.catalog_category() == cat)
    {
        return Arc::clone(&specialist.id);
    }

    Arc::clone(active_model_id)
}

/// Sanitizes a worker roster name to `[a-z0-9][a-z0-9_-]{0,23}` (never `coordinator` or `all`).
pub fn sanitize_worker_name(raw: &str, fallback_idx: usize) -> String {
    let mut out = String::new();
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
        } else if (lower == '-' || lower == '_' || lower.is_ascii_whitespace())
            && !out.is_empty()
            && !out.ends_with('-')
        {
            out.push('-');
        }
        if out.len() >= 24 {
            break;
        }
    }
    let clean = out.trim_matches(['-', '_']).to_owned();
    if clean.is_empty()
        || clean == "all"
        || clean == "coordinator"
        || clean.starts_with("coordinator-")
    {
        format!("worker-{fallback_idx}")
    } else {
        clean
    }
}

/// Creates a detached temporary Git worktree for a worker when `use_worktree_isolation == true`
/// and `workspace_root` is a valid Git repository. Returns `None` cleanly if unavailable.
pub async fn try_create_worker_worktree(
    workspace_root: &Path,
    run_id: Uuid,
    worker_name: &str,
) -> Option<PathBuf> {
    if !workspace_root.join(".git").exists() {
        return None;
    }
    let short_id = &run_id.to_string()[..8];
    let wt_dir = std::env::temp_dir().join(format!("ncx-swarm-{short_id}-{worker_name}"));
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(["worktree", "add", "--detach"])
        .arg(&wt_dir)
        .arg("HEAD")
        .current_dir(workspace_root)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let ok = tokio::time::timeout(Duration::from_secs(6), cmd.status())
        .await
        .ok()?
        .ok()?
        .success();
    if ok && wt_dir.is_dir() {
        Some(wt_dir)
    } else {
        None
    }
}

/// Removes a previously created temporary Swarm Git worktree cleanly.
pub async fn cleanup_worker_worktree(workspace_root: &Path, worktree_path: &Path) {
    let mut cmd = Command::new("git");
    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args(["worktree", "remove", "--force"])
        .arg(worktree_path)
        .current_dir(workspace_root)
        .env_clear()
        .envs(sanitized_child_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let _ = tokio::time::timeout(Duration::from_secs(5), cmd.status()).await;
    let _ = tokio::fs::remove_dir_all(worktree_path).await;
}
