//! Multi-Agent Swarm Orchestrator (`/swarm` & `/teamwork`).
//!
//! Architecture & security invariants:
//! - Bounded concurrency via `tokio::sync::Semaphore` strictly clamped to
//!   `config.swarm.max_concurrent_workers.clamp(1, 8)` (default `4`, max `8`).
//! - Every worker runs inside our real `run_agent_turn` harness using the **same central
//!   `ApprovalBroker` and `WorkspacePathGuard`**, tagging approval cards with
//!   `Swarm Worker (<name>)` so zero unapproved RCE or out-of-workspace writes are possible.
//! - Shared workspace edits serialize per-file via `WorkspaceFileLocks` (sorted lock acquisition
//!   prevents AB-BA deadlocks), or isolate via optional detached Git worktrees.
//! - Enforces a configurable soft spend guard (`spend_cap_usd`, default `$1.00`): if cumulative
//!   spend crosses the cap before synthesis/next wave, pauses in `PausedSpendCap` until the user
//!   explicitly approves continuing or stops the Swarm.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::agent::checkpoint::CheckpointStore;
use crate::agent::conversation::{Conversation, GeneratedMedia, ToolInvocationRecord};
use crate::agent::harness::{AgentEventSink, AgentTurnConfig, ApprovalBroker, run_agent_turn};
use crate::config::{
    AgentMode, ApprovalPolicy, InferenceDefaults, MAX_SWARM_WORKERS, MIN_SWARM_WORKERS,
    MemoryConfig, SwarmConfig,
};
use crate::error::{NcxError, Result};
use crate::mcp::McpManager;
use crate::memory::RecalledMemoryBundle;
use crate::memory::store::MemoryStore;
use crate::ncx::{ChatCompletionRequest, ChatMessage, ChatStreamEvent, ModelInfo, NcxClient};
use crate::security::ApprovalRequest;
use crate::skills::SkillSummary;
use crate::swarm::board::{SwarmBoard, WorkspaceFileLocks};
use crate::swarm::{
    SwarmRunStatus, SwarmSnapshot, SwarmWorkerSnapshot, SwarmWorkerState, cleanup_worker_worktree,
    sanitize_worker_name, select_swarm_worker_model, try_create_worker_worktree,
};

pub type SwarmEventCallback = Arc<dyn Fn(SwarmSnapshot) + Send + Sync>;

/// Parameters supplied to launch a Swarm or `/teamwork` run.
pub struct SwarmLaunchRequest {
    pub run_id: Uuid,
    pub goal: String,
    pub teamwork_preset: bool,
    pub profile_id: Uuid,
    pub active_model_id: Arc<str>,
    pub available_models: Arc<[ModelInfo]>,
    pub swarm_config: SwarmConfig,
    pub inference: InferenceDefaults,
    pub approval_policy: ApprovalPolicy,
    pub workspace_path: Option<PathBuf>,
    pub workspace_files_preview: Vec<String>,
    pub loaded_skills: Vec<(SkillSummary, String)>,
    pub memory_config: MemoryConfig,
    pub memory_store: Option<MemoryStore>,
    pub memory_master_key: Option<Zeroizing<[u8; 32]>>,
    pub generated_media_dir: PathBuf,
}

/// Shared runtime handle allowing the UI/BackendActor to post user steering messages onto the
/// live Swarm board or approve continuing past the soft spend cap.
pub struct SwarmControlHandle {
    pub run_id: Uuid,
    pub cancel: CancellationToken,
    pub board: Arc<SwarmBoard>,
    spend_approved: Arc<std::sync::atomic::AtomicBool>,
    spend_notify: Arc<Notify>,
}

impl SwarmControlHandle {
    pub fn new(run_id: Uuid, cancel: CancellationToken) -> Self {
        Self {
            run_id,
            cancel,
            board: Arc::new(SwarmBoard::new()),
            spend_approved: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            spend_notify: Arc::new(Notify::new()),
        }
    }

    pub fn approve_continue_over_budget(&self) {
        self.spend_approved
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.spend_notify.notify_waiters();
    }

    pub fn post_user_message(&self, body: String) {
        self.board.post("user", body);
    }

    pub fn stop(&self) {
        self.cancel.cancel();
        self.spend_notify.notify_waiters();
    }
}

#[derive(Debug, Deserialize)]
struct CoordinatorPlanJson {
    #[serde(default)]
    title: String,
    #[serde(default)]
    workers: Vec<PlannedWorkerSpec>,
}

#[derive(Debug, Clone, Deserialize)]
struct PlannedWorkerSpec {
    name: String,
    role: String,
    brief: String,
    #[serde(default)]
    model_hint: Option<String>,
    #[serde(default)]
    owns_files: Vec<String>,
}

struct SwarmSharedState {
    snapshot: Mutex<SwarmSnapshot>,
    board: Arc<SwarmBoard>,
    on_update: SwarmEventCallback,
}

impl SwarmSharedState {
    fn emit(&self) {
        let snap = {
            let mut guard = self.snapshot.lock().expect("swarm snapshot lock poisoned");
            guard.board = self.board.snapshot();
            guard.clone()
        };
        (self.on_update)(snap);
    }

    fn update_and_emit(&self, f: impl FnOnce(&mut SwarmSnapshot)) {
        let snap = {
            let mut guard = self.snapshot.lock().expect("swarm snapshot lock poisoned");
            f(&mut guard);
            guard.board = self.board.snapshot();
            guard.clone()
        };
        (self.on_update)(snap);
    }

    fn current_cost(&self) -> f64 {
        self.snapshot
            .lock()
            .map(|g| g.total_cost_usd)
            .unwrap_or(0.0)
    }
}

/// Event sink wrapper for an individual Swarm worker: forwards approval prompts to the central UI
/// tagged with the worker's identity while updating the worker's live transcript preview.
struct SwarmWorkerSink {
    worker_name: String,
    shared: Arc<SwarmSharedState>,
    parent_sink: Arc<dyn AgentEventSink>,
}

impl AgentEventSink for SwarmWorkerSink {
    fn on_stream_delta(&self, _turn_id: Uuid, content: String, _reasoning: String) {
        if content.is_empty() {
            return;
        }
        self.shared.update_and_emit(|snap| {
            if let Some(w) = snap.workers.iter_mut().find(|w| w.name == self.worker_name) {
                w.transcript_preview.push_str(&content);
                if w.transcript_preview.len() > 2400 {
                    let drain_to = w.transcript_preview.len() - 1800;
                    let split = w.transcript_preview.ceil_char_boundary(drain_to);
                    w.transcript_preview.drain(..split);
                }
            }
        });
    }

    fn on_tool_update(&self, _turn_id: Uuid, record: ToolInvocationRecord) {
        self.shared.update_and_emit(|snap| {
            if let Some(w) = snap.workers.iter_mut().find(|w| w.name == self.worker_name) {
                w.steps_completed = w.steps_completed.saturating_add(1);
                if record.status == crate::agent::conversation::ToolStatus::Running {
                    w.state = SwarmWorkerState::Working;
                }
            }
        });
    }

    fn on_approval_required(&self, mut request: ApprovalRequest) {
        request.source_label = format!(
            "Swarm Worker ({}) · {}",
            self.worker_name, request.source_label
        );
        self.parent_sink.on_approval_required(request);
    }

    fn on_media_generated(&self, turn_id: Uuid, media: GeneratedMedia) {
        self.parent_sink.on_media_generated(turn_id, media);
    }
}

pub struct SwarmOrchestrator;

impl SwarmOrchestrator {
    /// Executes a complete Coordinator + bounded parallel Workers Swarm session and returns the
    /// final synthesized `SwarmSnapshot`.
    #[allow(clippy::too_many_arguments)]
    pub async fn run(
        req: SwarmLaunchRequest,
        control: Arc<SwarmControlHandle>,
        client: NcxClient,
        mcp: Arc<tokio::sync::RwLock<McpManager>>,
        approvals: Arc<ApprovalBroker>,
        session_approved_tools: Arc<Mutex<HashSet<String>>>,
        checkpoints: Arc<CheckpointStore>,
        parent_sink: Arc<dyn AgentEventSink>,
        on_update: SwarmEventCallback,
    ) -> Result<SwarmSnapshot> {
        let max_workers = req
            .swarm_config
            .max_concurrent_workers
            .clamp(MIN_SWARM_WORKERS, MAX_SWARM_WORKERS);
        let spend_cap = req.swarm_config.spend_cap_usd.clamp(0.05, 100.0);

        let initial_title = if req.teamwork_preset {
            format!("Teamwork: {}", snippet(&req.goal, 48))
        } else {
            format!("Swarm: {}", snippet(&req.goal, 48))
        };

        let shared = Arc::new(SwarmSharedState {
            snapshot: Mutex::new(SwarmSnapshot {
                run_id: req.run_id,
                title: initial_title,
                goal: req.goal.clone(),
                status: SwarmRunStatus::Planning,
                max_concurrent_workers: max_workers,
                spend_cap_usd: spend_cap,
                total_tokens: 0,
                total_cost_usd: 0.0,
                workers: Vec::new(),
                board: Vec::new(),
                final_report: None,
            }),
            board: Arc::clone(&control.board),
            on_update,
        });

        shared
            .board
            .post("coordinator", format!("Planning Swarm goal: {}", req.goal));
        shared.emit();

        if control.cancel.is_cancelled() {
            shared.update_and_emit(|s| s.status = SwarmRunStatus::Cancelled);
            return Err(NcxError::Cancelled);
        }

        // Step 1: Decompose into Workers (either `/teamwork` 3-agent preset or dynamic Coordinator plan).
        let (title, planned_workers) = if req.teamwork_preset {
            let cap = max_workers.min(3);
            let mut team = vec![
                PlannedWorkerSpec {
                    name: "architect".to_owned(),
                    role: "Lead Architect".to_owned(),
                    brief: format!(
                        "Analyze the architecture, interfaces, edge cases, and verification plan for: {}",
                        req.goal
                    ),
                    model_hint: None,
                    owns_files: Vec::new(),
                },
                PlannedWorkerSpec {
                    name: "builder".to_owned(),
                    role: "Pragmatic Implementer".to_owned(),
                    brief: format!(
                        "Design and implement clean, minimal, well-tested changes for: {}",
                        req.goal
                    ),
                    model_hint: None,
                    owns_files: Vec::new(),
                },
                PlannedWorkerSpec {
                    name: "reviewer".to_owned(),
                    role: "Security & Quality Reviewer".to_owned(),
                    brief: format!(
                        "Audit security boundaries, error handling, tests, and cross-platform correctness for: {}",
                        req.goal
                    ),
                    model_hint: None,
                    owns_files: Vec::new(),
                },
            ];
            team.truncate(cap.max(1));
            (format!("Teamwork: {}", snippet(&req.goal, 48)), team)
        } else {
            plan_swarm_workers(&client, &req, max_workers, &control.cancel).await?
        };

        // Build roster with sanitized unique names & assigned live NCX models.
        let mut used_names = HashSet::new();
        let mut specs_with_models: Vec<(PlannedWorkerSpec, Arc<str>)> = Vec::new();
        let mut worker_snaps = Vec::new();
        for (idx, mut spec) in planned_workers.into_iter().take(max_workers).enumerate() {
            let mut clean_name = sanitize_worker_name(&spec.name, idx + 1);
            if !used_names.insert(clean_name.clone()) {
                clean_name = format!("{}-{}", clean_name, idx + 1);
                used_names.insert(clean_name.clone());
            }
            spec.name = clean_name.clone();
            let model_id = select_swarm_worker_model(
                &spec.role,
                spec.model_hint.as_deref(),
                &req.active_model_id,
                &req.available_models,
                req.swarm_config.allow_specialist_models,
            );
            shared.board.post(
                "coordinator",
                format!(
                    "@{} [{} · {}] Assigned: {}",
                    clean_name, spec.role, model_id, spec.brief
                ),
            );
            worker_snaps.push(SwarmWorkerSnapshot {
                name: clean_name,
                role: spec.role.clone(),
                brief: spec.brief.clone(),
                model_id: Arc::clone(&model_id),
                state: SwarmWorkerState::Queued,
                tokens_used: 0,
                cost_usd: 0.0,
                steps_completed: 0,
                touched_files: Vec::new(),
                summary: None,
                transcript_preview: String::new(),
                worktree_path: None,
            });
            specs_with_models.push((spec, model_id));
        }

        shared.update_and_emit(|s| {
            s.title = title;
            s.status = SwarmRunStatus::Running;
            s.workers = worker_snaps;
        });

        // Step 2: Execute workers concurrently bounded by Semaphore(max_workers) + WorkspaceFileLocks.
        let sem = Arc::new(Semaphore::new(max_workers));
        let file_locks = Arc::new(WorkspaceFileLocks::new());
        let mut join_set: JoinSet<(String, Result<String>)> = JoinSet::new();

        for (spec, model_id) in specs_with_models {
            let sem_c = Arc::clone(&sem);
            let locks_c = Arc::clone(&file_locks);
            let shared_c = Arc::clone(&shared);
            let control_c = Arc::clone(&control);
            let client_c = client.clone();
            let mcp_c = Arc::clone(&mcp);
            let approvals_c = Arc::clone(&approvals);
            let session_approved_c = Arc::clone(&session_approved_tools);
            let checkpoints_c = Arc::clone(&checkpoints);
            let parent_sink_c = Arc::clone(&parent_sink);

            let profile_id = req.profile_id;
            let available_models = Arc::clone(&req.available_models);
            let inference = req.inference.clone();
            let approval_policy = req.approval_policy;
            let base_ws = req.workspace_path.clone();
            let loaded_skills = req.loaded_skills.clone();
            let memory_config = req.memory_config.clone();
            let memory_store = req.memory_store.clone();
            let memory_master_key = req.memory_master_key.clone();
            let generated_media_dir = req.generated_media_dir.clone();
            let max_steps = req.swarm_config.max_steps_per_worker.clamp(2, 30);
            let use_worktree = req.swarm_config.use_worktree_isolation;
            let run_id = req.run_id;
            let overall_goal = req.goal.clone();

            join_set.spawn(async move {
                let Ok(_permit) = sem_c.acquire_owned().await else {
                    return (spec.name, Err(NcxError::Cancelled));
                };
                if control_c.cancel.is_cancelled() {
                    shared_c.update_and_emit(|s| {
                        if let Some(w) = s.workers.iter_mut().find(|w| w.name == spec.name) {
                            w.state = SwarmWorkerState::Cancelled;
                        }
                    });
                    return (spec.name, Err(NcxError::Cancelled));
                }

                // Optional detached Git worktree isolation when enabled inside a Git repo.
                let worktree_dir = if use_worktree {
                    if let Some(ws) = base_ws.as_deref() {
                        try_create_worker_worktree(ws, run_id, &spec.name).await
                    } else {
                        None
                    }
                } else {
                    None
                };

                // When sharing the workspace, hold sorted per-file locks on any explicitly owned files.
                let _file_guards = if worktree_dir.is_none() && !spec.owns_files.is_empty() {
                    locks_c.acquire_sorted(&spec.owns_files).await
                } else {
                    Vec::new()
                };

                shared_c.update_and_emit(|s| {
                    if let Some(w) = s.workers.iter_mut().find(|w| w.name == spec.name) {
                        w.state = SwarmWorkerState::Working;
                        w.worktree_path = worktree_dir.clone();
                    }
                });

                let effective_ws = worktree_dir.clone().or(base_ws.clone());
                let board_ctx = shared_c.board.format_recent_for_prompt(&spec.name, 10);
                let worker_prompt = format!(
                    "You are Swarm Worker `@{}` (Role: {}).\n\
                     Overall Swarm Goal: {}\n\
                     Your Assignment: {}\n\n\
                     {}\n\n\
                     Complete your assignment thoroughly and concisely. End with a clear summary of findings, edits, and verification results addressed to `@coordinator`.",
                    spec.name, spec.role, overall_goal, spec.brief, board_ctx
                );

                let mut conv = Conversation::new_for_workspace(effective_ws.clone());
                conv.push_user(worker_prompt);

                let mut worker_inf = inference;
                worker_inf.max_agent_steps = max_steps;
                let supports_system_role = available_models
                    .iter()
                    .find(|m| m.id == model_id)
                    .map(|m| m.supports_system_role)
                    .unwrap_or(true);

                // Security: Read-only roles (architect/reviewer/auditor/researcher) default to Plan mode;
                // coding/implementer/builder roles run in Agent mode (still approval-gated via ApprovalBroker!).
                let role_l = spec.role.to_ascii_lowercase();
                let worker_mode = if role_l.contains("review")
                    || role_l.contains("audit")
                    || role_l.contains("architect")
                    || role_l.contains("plan")
                    || role_l.contains("research")
                {
                    AgentMode::Plan
                } else {
                    AgentMode::Agent
                };

                let turn_cfg = AgentTurnConfig {
                    profile_id,
                    model_id: Arc::clone(&model_id),
                    supports_system_role,
                    agent_mode: worker_mode,
                    approval_policy,
                    inference: worker_inf,
                    workspace_path: effective_ws,
                    loaded_skills,
                    memory_config,
                    memory_store,
                    memory_master_key,
                    recalled_bundle: RecalledMemoryBundle::default(),
                    available_models,
                    generated_media_dir,
                    forced_media_kind: None,
                    voice_turn: false,
                    jarvis_persona: false,
                };

                let worker_sink: Arc<dyn AgentEventSink> = Arc::new(SwarmWorkerSink {
                    worker_name: spec.name.clone(),
                    shared: Arc::clone(&shared_c),
                    parent_sink: parent_sink_c,
                });

                let worker_cancel = control_c.cancel.child_token();
                let res = run_agent_turn(
                    &client_c,
                    &mcp_c,
                    &approvals_c,
                    &session_approved_c,
                    &checkpoints_c,
                    &conv,
                    Uuid::new_v4(),
                    &turn_cfg,
                    &worker_cancel,
                    worker_sink,
                )
                .await;

                if let (Some(ws), Some(wt)) = (base_ws.as_deref(), worktree_dir.as_deref()) {
                    cleanup_worker_worktree(ws, wt).await;
                }

                match res {
                    Ok(outcome) => {
                        let toks = outcome
                            .usage
                            .as_ref()
                            .map(|u| u.total_tokens)
                            .unwrap_or(0);
                        let cost = outcome
                            .usage
                            .as_ref()
                            .and_then(|u| u.cost_usd)
                            .or_else(|| outcome.meta.as_ref().and_then(|m| m.cost_usd))
                            .unwrap_or(0.0);
                        let summary_text = outcome.final_content.trim().to_owned();
                        let short_post = snippet(&summary_text, 480);
                        shared_c.board.post(
                            spec.name.clone(),
                            format!("@coordinator Done: {short_post}"),
                        );
                        shared_c.update_and_emit(|s| {
                            s.total_tokens = s.total_tokens.saturating_add(toks);
                            s.total_cost_usd += cost;
                            if let Some(w) = s.workers.iter_mut().find(|w| w.name == spec.name) {
                                w.state = if outcome.interrupted {
                                    SwarmWorkerState::Cancelled
                                } else {
                                    SwarmWorkerState::Done
                                };
                                w.tokens_used = toks;
                                w.cost_usd = cost;
                                w.touched_files = outcome.touched_files.clone();
                                w.summary = Some(summary_text.clone());
                                if w.transcript_preview.is_empty() {
                                    w.transcript_preview = summary_text.clone();
                                }
                            }
                        });
                        (spec.name, Ok(summary_text))
                    }
                    Err(e) => {
                        let is_cancel = matches!(e, NcxError::Cancelled);
                        shared_c.board.post(
                            spec.name.clone(),
                            format!(
                                "@coordinator {}",
                                if is_cancel {
                                    "Cancelled.".to_owned()
                                } else {
                                    format!("Failed: {e}")
                                }
                            ),
                        );
                        shared_c.update_and_emit(|s| {
                            if let Some(w) = s.workers.iter_mut().find(|w| w.name == spec.name) {
                                w.state = if is_cancel {
                                    SwarmWorkerState::Cancelled
                                } else {
                                    SwarmWorkerState::Failed
                                };
                                w.summary = Some(e.to_string());
                            }
                        });
                        (spec.name, Err(e))
                    }
                }
            });
        }

        let mut worker_reports: Vec<(String, String)> = Vec::new();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((name, res)) = joined {
                let text = match res {
                    Ok(s) => s,
                    Err(e) => format!("(Worker error: {e})"),
                };
                worker_reports.push((name, text));
            }
        }

        if control.cancel.is_cancelled() {
            shared.update_and_emit(|s| s.status = SwarmRunStatus::Cancelled);
            return Err(NcxError::Cancelled);
        }

        // Step 3: Soft Spend Cap Gate before Coordinator Final Synthesis!
        if shared.current_cost() > spend_cap
            && !control
                .spend_approved
                .load(std::sync::atomic::Ordering::SeqCst)
        {
            shared.board.post(
                "coordinator",
                format!(
                    "@user Spend reached ${:.4} (cap ${:.2}). Paused before final synthesis — click Continue Over Cap or Stop Swarm.",
                    shared.current_cost(),
                    spend_cap
                ),
            );
            shared.update_and_emit(|s| s.status = SwarmRunStatus::PausedSpendCap);

            loop {
                if control.cancel.is_cancelled() {
                    shared.update_and_emit(|s| s.status = SwarmRunStatus::Cancelled);
                    return Err(NcxError::Cancelled);
                }
                if control
                    .spend_approved
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    shared.update_and_emit(|s| s.status = SwarmRunStatus::Running);
                    break;
                }
                tokio::select! {
                    _ = control.cancel.cancelled() => {
                        shared.update_and_emit(|s| s.status = SwarmRunStatus::Cancelled);
                        return Err(NcxError::Cancelled);
                    }
                    _ = control.spend_notify.notified() => {}
                }
            }
        }

        // Step 4: Coordinator Final Synthesis across all worker outputs + Shared Board!
        worker_reports.sort_by(|a, b| a.0.cmp(&b.0));
        let mut combined = format!("Swarm Goal:\n{}\n\nWorker Reports:\n", req.goal);
        for (name, report) in &worker_reports {
            combined.push_str(&format!("\n### @{name}\n{report}\n"));
        }
        let board_summary = shared.board.format_recent_for_prompt("coordinator", 20);
        if !board_summary.is_empty() {
            combined.push_str(&format!("\n{board_summary}\n"));
        }

        let synth_res = run_coordinator_completion(
            &client,
            &req.active_model_id,
            vec![
                ChatMessage::system(
                    "You are the NCX-Agent Swarm Coordinator. Synthesize all worker reports into one crisp, unified, verified executive summary covering: (1) What was accomplished, (2) Files changed or reviewed, (3) Security/verification status, and (4) Any remaining follow-ups.",
                ),
                ChatMessage::user(combined),
            ],
            req.inference.privacy_shield,
            &control.cancel,
        )
        .await;

        let (final_report, synth_toks, synth_cost) = match synth_res {
            Ok((text, toks, cost)) => (text, toks, cost),
            Err(NcxError::Cancelled) => {
                shared.update_and_emit(|s| s.status = SwarmRunStatus::Cancelled);
                return Err(NcxError::Cancelled);
            }
            Err(_) => {
                // Graceful fallback if coordinator synthesis call fails: return joined worker reports.
                let fallback = worker_reports
                    .iter()
                    .map(|(n, r)| format!("### @{n}\n\n{r}"))
                    .collect::<Vec<_>>()
                    .join("\n\n---\n\n");
                (fallback, 0, 0.0)
            }
        };

        shared.board.post(
            "coordinator",
            "@all Swarm completed and final report published.",
        );
        shared.update_and_emit(|s| {
            s.total_tokens = s.total_tokens.saturating_add(synth_toks);
            s.total_cost_usd += synth_cost;
            s.status = SwarmRunStatus::Completed;
            s.final_report = Some(final_report);
        });

        let final_snap = shared
            .snapshot
            .lock()
            .expect("swarm snapshot lock poisoned")
            .clone();
        Ok(final_snap)
    }
}

async fn plan_swarm_workers(
    client: &NcxClient,
    req: &SwarmLaunchRequest,
    max_workers: usize,
    cancel: &CancellationToken,
) -> Result<(String, Vec<PlannedWorkerSpec>)> {
    let ws_files = if req.workspace_files_preview.is_empty() {
        "(no workspace files indexed)".to_owned()
    } else {
        req.workspace_files_preview
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ")
    };

    let planner_prompt = format!(
        "Decompose this goal into 2..={max_workers} parallel specialist workers that can run simultaneously.\n\
         Return STRICT JSON ONLY matching:\n\
         {{\"title\":\"Short Swarm Title\",\"workers\":[{{\"name\":\"slug\",\"role\":\"Role Title\",\"brief\":\"Clear assignment and done criteria\",\"owns_files\":[\"optional/path\"]}}]}}\n\n\
         Goal: {}\n\
         Workspace files sample: {ws_files}",
        req.goal
    );

    let fallback = || {
        let mut w = vec![
            PlannedWorkerSpec {
                name: "architect".to_owned(),
                role: "Architect & Planner".to_owned(),
                brief: format!(
                    "Analyze requirements, files, and security constraints for: {}",
                    req.goal
                ),
                model_hint: None,
                owns_files: Vec::new(),
            },
            PlannedWorkerSpec {
                name: "implementer".to_owned(),
                role: "Implementation Specialist".to_owned(),
                brief: format!(
                    "Produce concrete code, commands, and verification steps for: {}",
                    req.goal
                ),
                model_hint: None,
                owns_files: Vec::new(),
            },
        ];
        w.truncate(max_workers.max(1));
        (format!("Swarm: {}", snippet(&req.goal, 48)), w)
    };

    let Ok((raw, _, _)) = run_coordinator_completion(
        client,
        &req.active_model_id,
        vec![
            ChatMessage::system(
                "You are the NCX-Agent Swarm Coordinator planner. Output strictly valid JSON with no markdown prose outside JSON.",
            ),
            ChatMessage::user(planner_prompt),
        ],
        req.inference.privacy_shield,
        cancel,
    )
    .await
    else {
        return Ok(fallback());
    };

    if let Some(parsed) = parse_coordinator_plan_json(&raw)
        && !parsed.workers.is_empty()
    {
        let title = if parsed.title.trim().is_empty() {
            format!("Swarm: {}", snippet(&req.goal, 48))
        } else {
            snippet(parsed.title.trim(), 60)
        };
        return Ok((title, parsed.workers));
    }

    Ok(fallback())
}

fn parse_coordinator_plan_json(raw: &str) -> Option<CoordinatorPlanJson> {
    let trimmed = raw.trim();
    if let Ok(p) = serde_json::from_str::<CoordinatorPlanJson>(trimmed) {
        return Some(p);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<CoordinatorPlanJson>(&trimmed[start..=end]).ok()
}

async fn run_coordinator_completion(
    client: &NcxClient,
    model_id: &str,
    messages: Vec<ChatMessage>,
    privacy_shield: crate::config::PrivacyShieldMode,
    cancel: &CancellationToken,
) -> Result<(String, u64, f64)> {
    let req = ChatCompletionRequest {
        model: model_id.to_owned(),
        messages,
        tools: None,
        tool_choice: None,
        stream: true,
        temperature: Some(0.2),
        top_p: Some(0.9),
        max_tokens: Some(4096),
        num_ctx: None,
        keep_alive: None,
        routing_mode: Some("auto".to_owned()),
        reasoning_effort: None,
        enable_thinking: None,
    };
    let req_id = format!("ncx-swarm-coord-{}", Uuid::new_v4());
    let mut content = String::new();
    let mut tokens = 0u64;
    let mut cost = 0.0f64;
    client
        .stream_chat_completion(&req, privacy_shield, &req_id, cancel, |ev| match ev {
            ChatStreamEvent::ContentDelta(chunk) => content.push_str(&chunk),
            ChatStreamEvent::Usage(u) => {
                tokens = u.total_tokens;
                if let Some(c) = u.cost_usd {
                    cost = c;
                }
            }
            ChatStreamEvent::Meta(m) => {
                if cost == 0.0
                    && let Some(c) = m.cost_usd
                {
                    cost = c;
                }
            }
            _ => {}
        })
        .await?;
    Ok((content.trim().to_owned(), tokens, cost))
}

fn snippet(raw: &str, max_chars: usize) -> String {
    let line = raw
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out: String = line.chars().take(max_chars).collect();
    if line.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}
