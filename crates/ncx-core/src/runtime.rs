use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{RwLock, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;

use crate::agent::{
    AgentEventSink, AgentTurnConfig, ApprovalBroker, CheckpointStore, Conversation,
    ConversationSummary, ConversationTurn, FilesChangedSummary, PromptAttachment, SlashCommand,
    ToolInvocationRecord, parse_slash_command, run_agent_turn,
};
use crate::config::{AppConfig, CURRENT_SCHEMA_VERSION, McpServerConfig};
use crate::crypto::{get_or_create_local_master_key, try_get_local_master_key};
use crate::diagnostics::append_rotating_log;
use crate::error::{NcxError, Result};
use crate::mcp::{McpManager, McpServerSnapshot};
use crate::ncx::{
    ConnectionProbe, ModelInfo, NcxClient, PlatformStatusResponse, ReceiptLookup, ResponseMeta,
    StatsMetricsResponse, TokenUsage, UsageQuery, UsageReport,
};
use crate::security::{ApprovalDecision, ApprovalRequest};
use crate::skills::{
    SkillSummary, create_skill, discover_skills_async, load_skill_body, load_skill_raw_async,
};
use crate::storage::{AppStorage, McpConfigFile};
use crate::tools::{
    GitRepoStatus, inspect_git_status, list_workspace_files, load_local_file_attachment,
    load_workspace_file_attachment,
};
use crate::updater::{UpdateCheckOutcome, check_for_cloud_update};
use crate::vault::{OsKeyringVault, SecretString, SecretVault};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub id: Uuid,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Lock-free status snapshot published via `tokio::sync::watch`.
#[derive(Debug, Clone)]
pub struct ConnectionStatusSnapshot {
    pub profile_name: Arc<str>,
    pub is_cloud: bool,
    pub endpoint_url: Arc<str>,
    pub has_api_key: bool,
    pub connected_mcp_count: usize,
    pub is_streaming: bool,
}

impl Default for ConnectionStatusSnapshot {
    fn default() -> Self {
        Self {
            profile_name: Arc::from("NCX Cloud"),
            is_cloud: true,
            endpoint_url: Arc::from("https://api.ncx.one/v1"),
            has_api_key: false,
            connected_mcp_count: 0,
            is_streaming: false,
        }
    }
}

/// Commands sent from the UI thread to `BackendActor` over a bounded `mpsc(64)` channel.
#[derive(Debug)]
pub enum UiCommand {
    Bootstrap,
    SaveConfig(Box<AppConfig>),
    SwitchProfile(Uuid),
    SetProfileApiKey {
        profile_id: Uuid,
        api_key: SecretString,
    },
    ClearProfileApiKey(Uuid),
    SetVaultSecret {
        account: String,
        secret: SecretString,
    },
    DeleteVaultSecret(String),
    RefreshModels,
    TestConnection,
    NewConversation,
    LoadConversation(Uuid),
    DeleteConversation(Uuid),
    RenameConversation {
        id: Uuid,
        title: String,
    },
    SendPrompt(String),
    SendPromptWithAttachments {
        text: String,
        attachments: Vec<PromptAttachment>,
    },
    QueuePrompt(String),
    RemoveQueuedPrompt(Uuid),
    SendQueuedNow(Uuid),
    RevertTurn(Uuid),
    ForkFromTurn {
        turn_index: usize,
        edited_prompt: String,
    },
    AttachWorkspaceFile {
        rel_path: String,
        line_range: Option<(usize, usize)>,
    },
    AttachLocalPath(PathBuf),
    AttachMcpResource {
        server: String,
        uri: String,
    },
    InvokeMcpPrompt {
        server: String,
        prompt_name: String,
    },
    RefreshWorkspaceContext,
    CancelActiveTurn,
    ResolveApproval {
        request_id: Uuid,
        decision: ApprovalDecision,
    },
    CompactConversation,
    RefreshSkills,
    TrustWorkspaceSkill(PathBuf),
    ToggleSkill {
        name: String,
        enabled: bool,
    },
    CreateSkill {
        workspace: bool,
        slug: String,
        name: String,
        description: String,
        body: String,
    },
    InspectSkill(PathBuf),
    SaveMcpServers(Vec<McpServerConfig>),
    ConnectMcpServer(String),
    DisconnectMcpServer(String),
    RemoveMcpServer(String),
    InstallNcxMcpSdk,
    CopyActiveKeyToMcpVault {
        account: String,
    },
    FetchUsage(UsageQuery),
    LookupReceipt(String),
    FetchStatsMetrics(String),
    FetchPlatformStatus,
    ExportConversations {
        path: PathBuf,
        markdown: bool,
    },
    WipeLocalData,
    CheckForUpdates,
    Shutdown,
}

/// Events streamed back from `BackendActor` to the UI thread over a bounded `mpsc(256)` channel.
#[derive(Debug)]
pub enum CoreEvent {
    Initialized {
        config: Box<AppConfig>,
        summaries: Vec<ConversationSummary>,
        active_conversation: Box<Conversation>,
        has_api_key: bool,
        skills: Vec<SkillSummary>,
        mcp_servers: Vec<McpServerSnapshot>,
    },
    ConfigUpdated {
        config: Box<AppConfig>,
        has_api_key: bool,
    },
    ModelsLoaded(Arc<[ModelInfo]>),
    ConnectionTested(std::result::Result<ConnectionProbe, String>),
    ConversationSummaries(Vec<ConversationSummary>),
    ConversationLoaded(Box<Conversation>),
    TurnStarted {
        conversation_id: Uuid,
        turn_id: Uuid,
        model_id: Arc<str>,
        queued_user_prompt: Option<String>,
    },
    StreamDelta {
        turn_id: Uuid,
        content: String,
        reasoning: String,
    },
    ToolCallUpdated {
        turn_id: Uuid,
        record: ToolInvocationRecord,
    },
    ToolOutputDelta {
        turn_id: Uuid,
        call_id: String,
        chunk: String,
    },
    ApprovalRequired(ApprovalRequest),
    TurnFinished {
        conversation_id: Uuid,
        turn_id: Uuid,
        usage: Option<TokenUsage>,
        meta: Option<ResponseMeta>,
        interrupted: bool,
        touched_files: Vec<String>,
        files_changed: Option<FilesChangedSummary>,
    },
    QueuedPromptsUpdated(Vec<QueuedPrompt>),
    TurnReverted {
        turn_id: Uuid,
        files_restored: usize,
    },
    WorkspaceContextUpdated {
        files: Arc<[String]>,
        git: Option<GitRepoStatus>,
    },
    AttachmentReady(PromptAttachment),
    McpPromptResolved {
        server: String,
        prompt_name: String,
        text: String,
    },
    SkillsLoaded(Vec<SkillSummary>),
    SkillContentLoaded {
        path: PathBuf,
        content: String,
    },
    McpSnapshots(Vec<McpServerSnapshot>),
    NcxMcpInstallFinished(std::result::Result<String, String>),
    UsageLoaded(std::result::Result<UsageReport, String>),
    ReceiptLoaded(std::result::Result<ReceiptLookup, String>),
    StatsMetricsLoaded(std::result::Result<StatsMetricsResponse, String>),
    PlatformStatusLoaded(std::result::Result<PlatformStatusResponse, String>),
    UpdateStatusChanged(UpdateCheckOutcome),
    LocalDataWiped,
    NavigateToTab(&'static str),
    Toast {
        level: ToastLevel,
        message: String,
    },
}

/// Handle held exclusively by the GUI thread.
///
/// Guarantees:
/// - Non-blocking sends (`try_send`) and receives (`try_recv`) on the GUI thread.
/// - Tuned Tokio worker pool (2..=4 workers, max 8 blocking threads) to keep RAM modest.
/// - Structured shutdown via `CancellationToken` + `TaskTracker` (zero zombie child processes).
pub struct NcxRuntime {
    runtime: Option<Runtime>,
    cmd_tx: mpsc::Sender<UiCommand>,
    evt_rx: mpsc::Receiver<CoreEvent>,
    status_rx: watch::Receiver<ConnectionStatusSnapshot>,
    root_cancel: CancellationToken,
}

impl NcxRuntime {
    pub fn start(
        storage: AppStorage,
        vault: Arc<dyn SecretVault>,
        on_wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self> {
        let worker_threads = std::thread::available_parallelism()
            .map(|n| n.get().clamp(2, 4))
            .unwrap_or(2);

        let runtime = RuntimeBuilder::new_multi_thread()
            .worker_threads(worker_threads)
            .max_blocking_threads(8)
            .thread_name("ncx-worker")
            .enable_all()
            .build()
            .map_err(|e| NcxError::Config(format!("failed to start Tokio runtime: {e}")))?;

        let (cmd_tx, cmd_rx) = mpsc::channel(64);
        let (evt_tx, evt_rx) = mpsc::channel(256);
        let (status_tx, status_rx) = watch::channel(ConnectionStatusSnapshot::default());
        let root_cancel = CancellationToken::new();

        let actor_cancel = root_cancel.clone();
        runtime.spawn(async move {
            let mut actor =
                BackendActor::new(storage, vault, evt_tx, status_tx, on_wake, actor_cancel);
            actor.run(cmd_rx).await;
        });

        let _ = cmd_tx.try_send(UiCommand::Bootstrap);

        Ok(Self {
            runtime: Some(runtime),
            cmd_tx,
            evt_rx,
            status_rx,
            root_cancel,
        })
    }

    pub fn send(&self, cmd: UiCommand) -> bool {
        self.cmd_tx.try_send(cmd).is_ok()
    }

    pub fn try_recv_event(&mut self) -> Option<CoreEvent> {
        self.evt_rx.try_recv().ok()
    }

    pub fn status_snapshot(&self) -> ConnectionStatusSnapshot {
        self.status_rx.borrow().clone()
    }

    /// Gracefully stops active turns, disconnects all MCP stdio children, flushes state,
    /// and shuts down the Tokio worker threads within a bounded timeout.
    pub fn shutdown(mut self) {
        self.root_cancel.cancel();
        let _ = self.cmd_tx.try_send(UiCommand::Shutdown);
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(4));
        }
    }
}

impl Drop for NcxRuntime {
    fn drop(&mut self) {
        self.root_cancel.cancel();
        let _ = self.cmd_tx.try_send(UiCommand::Shutdown);
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(3));
        }
    }
}

struct EventBridge {
    evt_tx: mpsc::Sender<CoreEvent>,
    on_wake: Arc<dyn Fn() + Send + Sync>,
}

impl EventBridge {
    fn emit(&self, ev: CoreEvent) {
        let _ = self.evt_tx.try_send(ev);
        (self.on_wake)();
    }

    async fn emit_async(&self, ev: CoreEvent) {
        let _ = self.evt_tx.send(ev).await;
        (self.on_wake)();
    }
}

impl AgentEventSink for EventBridge {
    fn on_stream_delta(&self, turn_id: Uuid, content: String, reasoning: String) {
        self.emit(CoreEvent::StreamDelta {
            turn_id,
            content,
            reasoning,
        });
    }

    fn on_tool_update(&self, turn_id: Uuid, record: ToolInvocationRecord) {
        self.emit(CoreEvent::ToolCallUpdated { turn_id, record });
    }

    fn on_tool_output_delta(&self, turn_id: Uuid, call_id: &str, chunk: &str) {
        self.emit(CoreEvent::ToolOutputDelta {
            turn_id,
            call_id: call_id.to_owned(),
            chunk: chunk.to_owned(),
        });
    }

    fn on_approval_required(&self, request: ApprovalRequest) {
        self.emit(CoreEvent::ApprovalRequired(request));
    }
}

enum InternalEvent {
    TurnCompleted {
        conversation_id: Uuid,
        turn_id: Uuid,
        result: std::result::Result<Box<crate::agent::harness::AgentTurnResult>, String>,
    },
    ModelsRefreshed(std::result::Result<Arc<[ModelInfo]>, String>),
}

struct BackendActor {
    storage: AppStorage,
    vault: Arc<dyn SecretVault>,
    bridge: Arc<EventBridge>,
    status_tx: watch::Sender<ConnectionStatusSnapshot>,
    root_cancel: CancellationToken,
    tracker: TaskTracker,
    config: AppConfig,
    client: Option<NcxClient>,
    has_api_key: bool,
    models: Arc<[ModelInfo]>,
    summaries: Vec<ConversationSummary>,
    active_conversation: Conversation,
    skills: Vec<SkillSummary>,
    mcp: Arc<RwLock<McpManager>>,
    approvals: Arc<ApprovalBroker>,
    session_approved_tools: Arc<Mutex<HashSet<String>>>,
    checkpoints: Arc<CheckpointStore>,
    queued_prompts: VecDeque<QueuedPrompt>,
    active_turn_cancel: Option<CancellationToken>,
    internal_tx: mpsc::Sender<InternalEvent>,
    internal_rx: mpsc::Receiver<InternalEvent>,
}

impl BackendActor {
    fn new(
        storage: AppStorage,
        vault: Arc<dyn SecretVault>,
        evt_tx: mpsc::Sender<CoreEvent>,
        status_tx: watch::Sender<ConnectionStatusSnapshot>,
        on_wake: Arc<dyn Fn() + Send + Sync>,
        root_cancel: CancellationToken,
    ) -> Self {
        let (internal_tx, internal_rx) = mpsc::channel(32);
        let mcp = Arc::new(RwLock::new(McpManager::new(Vec::new(), Arc::clone(&vault))));
        Self {
            storage,
            vault,
            bridge: Arc::new(EventBridge { evt_tx, on_wake }),
            status_tx,
            root_cancel,
            tracker: TaskTracker::new(),
            config: AppConfig::default(),
            client: None,
            has_api_key: false,
            models: Arc::from(Vec::new()),
            summaries: Vec::new(),
            active_conversation: Conversation::new(),
            skills: Vec::new(),
            mcp,
            approvals: Arc::new(ApprovalBroker::new()),
            session_approved_tools: Arc::new(Mutex::new(HashSet::new())),
            checkpoints: Arc::new(CheckpointStore::new()),
            queued_prompts: VecDeque::new(),
            active_turn_cancel: None,
            internal_tx,
            internal_rx,
        }
    }

    async fn run(&mut self, mut cmd_rx: mpsc::Receiver<UiCommand>) {
        loop {
            tokio::select! {
                Some(internal) = self.internal_rx.recv() => {
                    self.handle_internal(internal).await;
                }
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(UiCommand::Shutdown) | None => break,
                        Some(command) => self.handle_command(command).await,
                    }
                }
            }
        }

        // Structured graceful teardown.
        self.root_cancel.cancel();
        if let Some(cancel) = self.active_turn_cancel.take() {
            cancel.cancel();
        }
        self.approvals.clear_all();
        {
            let mut mcp_guard = self.mcp.write().await;
            mcp_guard.disconnect_all().await;
        }
        self.persist_active_conversation().await;
        self.tracker.close();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.tracker.wait()).await;
    }

    async fn handle_internal(&mut self, ev: InternalEvent) {
        match ev {
            InternalEvent::ModelsRefreshed(res) => match res {
                Ok(models) => {
                    if self.config.selected_model_id.is_none()
                        && let Some(first_chat) = models
                            .iter()
                            .find(|m| m.is_chat_model() && m.available)
                            .or_else(|| models.first())
                    {
                        self.config.selected_model_id = Some(Arc::clone(&first_chat.id));
                        self.save_config_async().await;
                        self.bridge
                            .emit_async(CoreEvent::ConfigUpdated {
                                config: Box::new(self.config.clone()),
                                has_api_key: self.has_api_key,
                            })
                            .await;
                    }
                    self.models = Arc::clone(&models);
                    self.bridge
                        .emit_async(CoreEvent::ModelsLoaded(models))
                        .await;
                }
                Err(msg) => {
                    append_rotating_log(
                        &self.storage.logs_dir(),
                        "WARN",
                        &format!("Model list refresh failed: {msg}"),
                    );
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("Model list refresh failed: {msg}"),
                        })
                        .await;
                }
            },
            InternalEvent::TurnCompleted {
                conversation_id,
                turn_id,
                result,
            } => {
                self.active_turn_cancel = None;
                self.publish_status().await;

                match result {
                    Ok(outcome) => {
                        let outcome = *outcome;
                        if self.active_conversation.id == conversation_id {
                            if let Some(ConversationTurn::Assistant(a)) = self
                                .active_conversation
                                .turns
                                .iter_mut()
                                .rev()
                                .find(|t| {
                                    matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id)
                                })
                            {
                                a.content = outcome.final_content;
                                a.reasoning = outcome.final_reasoning;
                                a.tool_invocations = outcome.tool_invocations;
                                a.usage = outcome.usage.clone();
                                a.meta = outcome.meta.clone();
                                a.interrupted = outcome.interrupted;
                                a.files_changed = outcome.files_changed.clone();
                            }
                            for f in &outcome.touched_files {
                                self.active_conversation.record_touched_file(f);
                            }
                            self.persist_active_conversation().await;
                        }
                        let was_interrupted = outcome.interrupted;
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: outcome.usage,
                                meta: outcome.meta,
                                interrupted: outcome.interrupted,
                                touched_files: outcome.touched_files,
                                files_changed: outcome.files_changed,
                            })
                            .await;
                        self.bridge
                            .emit_async(CoreEvent::ConversationSummaries(self.summaries.clone()))
                            .await;
                        self.spawn_refresh_workspace_context();

                        // Automatically drain the next queued prompt when the active turn finished cleanly.
                        if !was_interrupted
                            && self.active_conversation.id == conversation_id
                            && let Some(next_q) = self.queued_prompts.pop_front()
                        {
                            self.emit_queued_prompts().await;
                            self.dispatch_user_prompt(next_q.content, Vec::new(), true)
                                .await;
                        }
                    }
                    Err(err_msg) => {
                        append_rotating_log(
                            &self.storage.logs_dir(),
                            "ERROR",
                            &format!("Agent turn failed: {err_msg}"),
                        );
                        if self.active_conversation.id == conversation_id {
                            self.active_conversation
                                .push_notice(format!("Error: {err_msg}"));
                            self.persist_active_conversation().await;
                        }
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: None,
                                meta: None,
                                interrupted: true,
                                touched_files: Vec::new(),
                                files_changed: None,
                            })
                            .await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: err_msg,
                            })
                            .await;
                    }
                }
            }
        }
    }

    async fn handle_command(&mut self, cmd: UiCommand) {
        match cmd {
            UiCommand::Bootstrap => self.bootstrap().await,
            UiCommand::SaveConfig(cfg) => {
                let mut cfg = *cfg;
                cfg.sanitize();
                let workspace_changed = self.config.workspace_path != cfg.workspace_path;
                self.config = cfg;
                self.save_config_async().await;
                self.rebuild_client().await;
                if workspace_changed {
                    self.refresh_skills().await;
                    self.spawn_refresh_workspace_context();
                }
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
            }
            UiCommand::SwitchProfile(profile_id) => {
                if self.config.profiles.iter().any(|p| p.id == profile_id) {
                    self.config.active_profile_id = profile_id;
                    self.save_config_async().await;
                    self.rebuild_client().await;
                    self.bridge
                        .emit_async(CoreEvent::ConfigUpdated {
                            config: Box::new(self.config.clone()),
                            has_api_key: self.has_api_key,
                        })
                        .await;
                    self.spawn_refresh_models();
                }
            }
            UiCommand::SetProfileApiKey {
                profile_id,
                api_key,
            } => {
                let account = format!("profile:{profile_id}");
                match OsKeyringVault::set_secret_async(Arc::clone(&self.vault), account, api_key)
                    .await
                {
                    Ok(()) => {
                        self.rebuild_client().await;
                        self.bridge
                            .emit_async(CoreEvent::ConfigUpdated {
                                config: Box::new(self.config.clone()),
                                has_api_key: self.has_api_key,
                            })
                            .await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: "API key saved securely to OS Credential Manager."
                                    .to_owned(),
                            })
                            .await;
                        self.spawn_refresh_models();
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed to save API key: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::ClearProfileApiKey(profile_id) => {
                let account = format!("profile:{profile_id}");
                let _ = OsKeyringVault::delete_secret_async(Arc::clone(&self.vault), account).await;
                self.rebuild_client().await;
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: "API key removed from OS Credential Manager.".to_owned(),
                    })
                    .await;
            }
            UiCommand::SetVaultSecret { account, secret } => {
                match crate::mcp::stdio::normalize_mcp_vault_key(&account) {
                    Ok(scoped) => {
                        match OsKeyringVault::set_secret_async(
                            Arc::clone(&self.vault),
                            scoped.clone(),
                            secret,
                        )
                        .await
                        {
                            Ok(()) => {
                                self.bridge
                                    .emit_async(CoreEvent::Toast {
                                        level: ToastLevel::Success,
                                        message: format!(
                                            "Saved MCP secret `{scoped}` in OS Credential Manager."
                                        ),
                                    })
                                    .await;
                            }
                            Err(e) => {
                                self.bridge
                                    .emit_async(CoreEvent::Toast {
                                        level: ToastLevel::Error,
                                        message: format!("Failed saving secret: {e}"),
                                    })
                                    .await;
                            }
                        }
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: e.to_string(),
                            })
                            .await;
                    }
                }
            }
            UiCommand::DeleteVaultSecret(account) => {
                if let Ok(scoped) = crate::mcp::stdio::normalize_mcp_vault_key(&account) {
                    let _ =
                        OsKeyringVault::delete_secret_async(Arc::clone(&self.vault), scoped).await;
                }
            }
            UiCommand::RefreshModels => self.spawn_refresh_models(),
            UiCommand::TestConnection => self.spawn_test_connection(),
            UiCommand::NewConversation => {
                self.cancel_active_turn();
                self.checkpoints.clear();
                self.queued_prompts.clear();
                self.emit_queued_prompts().await;
                self.persist_active_conversation().await;
                self.active_conversation = Conversation::new();
                if let Ok(mut set) = self.session_approved_tools.lock() {
                    set.clear();
                }
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
            UiCommand::LoadConversation(id) => {
                self.cancel_active_turn();
                self.checkpoints.clear();
                self.queued_prompts.clear();
                self.emit_queued_prompts().await;
                self.persist_active_conversation().await;
                let storage = self.storage.clone();
                let vault = Arc::clone(&self.vault);
                let loaded = tokio::task::spawn_blocking(move || {
                    let key = try_get_local_master_key(vault.as_ref()).ok().flatten();
                    storage.load_conversation(id, key.as_deref())
                })
                .await;
                match loaded {
                    Ok(Ok(conv)) => {
                        self.active_conversation = conv;
                        self.bridge
                            .emit_async(CoreEvent::ConversationLoaded(Box::new(
                                self.active_conversation.clone(),
                            )))
                            .await;
                    }
                    _ => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: "Could not load conversation file from disk.".to_owned(),
                            })
                            .await;
                    }
                }
            }
            UiCommand::DeleteConversation(id) => {
                let storage = self.storage.clone();
                let _ =
                    tokio::task::spawn_blocking(move || storage.delete_conversation_file(id)).await;
                self.summaries.retain(|s| s.id != id);
                self.save_summaries_async().await;
                if self.active_conversation.id == id {
                    self.active_conversation = Conversation::new();
                    self.bridge
                        .emit_async(CoreEvent::ConversationLoaded(Box::new(
                            self.active_conversation.clone(),
                        )))
                        .await;
                }
                self.bridge
                    .emit_async(CoreEvent::ConversationSummaries(self.summaries.clone()))
                    .await;
            }
            UiCommand::RenameConversation { id, title } => {
                let clean = title.trim().to_owned();
                if clean.is_empty() {
                    return;
                }
                if self.active_conversation.id == id {
                    self.active_conversation.title = clean.clone();
                    self.persist_active_conversation().await;
                }
                if let Some(s) = self.summaries.iter_mut().find(|s| s.id == id) {
                    s.title = Arc::from(clean);
                }
                self.save_summaries_async().await;
                self.bridge
                    .emit_async(CoreEvent::ConversationSummaries(self.summaries.clone()))
                    .await;
            }
            UiCommand::SendPrompt(text) => self.handle_send_prompt(text, Vec::new()).await,
            UiCommand::SendPromptWithAttachments { text, attachments } => {
                self.handle_send_prompt(text, attachments).await;
            }
            UiCommand::QueuePrompt(text) => self.enqueue_prompt(text).await,
            UiCommand::RemoveQueuedPrompt(id) => {
                self.queued_prompts.retain(|q| q.id != id);
                self.emit_queued_prompts().await;
            }
            UiCommand::SendQueuedNow(id) => {
                if let Some(pos) = self.queued_prompts.iter().position(|q| q.id == id)
                    && let Some(item) = self.queued_prompts.remove(pos)
                {
                    self.emit_queued_prompts().await;
                    if self.active_turn_cancel.is_some() {
                        self.cancel_active_turn();
                    }
                    self.dispatch_user_prompt(item.content, Vec::new(), true)
                        .await;
                }
            }
            UiCommand::RevertTurn(turn_id) => self.handle_revert_turn(turn_id).await,
            UiCommand::ForkFromTurn {
                turn_index,
                edited_prompt,
            } => {
                self.handle_fork_from_turn(turn_index, edited_prompt).await;
            }
            UiCommand::AttachWorkspaceFile {
                rel_path,
                line_range,
            } => self.spawn_attach_workspace_file(rel_path, line_range),
            UiCommand::AttachLocalPath(path) => self.spawn_attach_local_path(path),
            UiCommand::AttachMcpResource { server, uri } => {
                self.spawn_attach_mcp_resource(server, uri);
            }
            UiCommand::InvokeMcpPrompt {
                server,
                prompt_name,
            } => {
                self.spawn_invoke_mcp_prompt(server, prompt_name);
            }
            UiCommand::RefreshWorkspaceContext => self.spawn_refresh_workspace_context(),
            UiCommand::CancelActiveTurn => {
                self.cancel_active_turn();
            }
            UiCommand::ResolveApproval {
                request_id,
                decision,
            } => {
                self.approvals.resolve(request_id, decision);
            }
            UiCommand::CompactConversation => {
                let removed = self.active_conversation.compact();
                self.persist_active_conversation().await;
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: if removed > 0 {
                            format!(
                                "Compacted {removed} earlier turns to reclaim memory & context."
                            )
                        } else {
                            "Conversation is already compact.".to_owned()
                        },
                    })
                    .await;
            }
            UiCommand::RefreshSkills => self.refresh_skills().await,
            UiCommand::TrustWorkspaceSkill(path) => {
                if !self.config.trusted_workspace_skills.contains(&path) {
                    self.config.trusted_workspace_skills.push(path);
                    self.save_config_async().await;
                }
                self.refresh_skills().await;
            }
            UiCommand::ToggleSkill { name, enabled } => {
                if enabled {
                    if !self.config.enabled_skills.contains(&name) {
                        self.config.enabled_skills.push(name);
                    }
                } else {
                    self.config.enabled_skills.retain(|n| n != &name);
                }
                self.save_config_async().await;
                self.refresh_skills().await;
            }
            UiCommand::CreateSkill {
                workspace,
                slug,
                name,
                description,
                body,
            } => {
                let target_root = if workspace {
                    match &self.config.workspace_path {
                        Some(ws) => ws.join(".ncx-agent/skills"),
                        None => {
                            self.bridge
                                .emit_async(CoreEvent::Toast {
                                    level: ToastLevel::Warning,
                                    message:
                                        "Select a workspace first to create a workspace skill."
                                            .to_owned(),
                                })
                                .await;
                            return;
                        }
                    }
                } else {
                    self.storage.global_skills_dir()
                };

                let res = tokio::task::spawn_blocking(move || {
                    create_skill(&target_root, &slug, &name, &description, &body)
                })
                .await;

                match res {
                    Ok(Ok(path)) => {
                        if workspace && !self.config.trusted_workspace_skills.contains(&path) {
                            self.config.trusted_workspace_skills.push(path);
                            self.save_config_async().await;
                        }
                        self.refresh_skills().await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: "Skill created and indexed.".to_owned(),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed creating skill: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Skill task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::InspectSkill(path) => match load_skill_raw_async(path.clone()).await {
                Ok(content) => {
                    self.bridge
                        .emit_async(CoreEvent::SkillContentLoaded { path, content })
                        .await;
                }
                Err(e) => {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Error,
                            message: format!("Failed reading skill: {e}"),
                        })
                        .await;
                }
            },
            UiCommand::SaveMcpServers(servers) => {
                {
                    let mut guard = self.mcp.write().await;
                    for s in &servers {
                        let _ = guard.upsert_config(s.clone());
                    }
                }
                let file = McpConfigFile {
                    schema_version: CURRENT_SCHEMA_VERSION,
                    servers,
                };
                let storage = self.storage.clone();
                let _ = tokio::task::spawn_blocking(move || storage.save_mcp_config(&file)).await;
                self.emit_mcp_snapshots().await;
            }
            UiCommand::ConnectMcpServer(name) => {
                let cancel = self.root_cancel.child_token();
                let res = {
                    let mut guard = self.mcp.write().await;
                    guard.connect_server_with_backoff(&name, &cancel).await
                };
                self.emit_mcp_snapshots().await;
                self.publish_status().await;
                match res {
                    Ok(()) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!("Connected to MCP server `{name}`."),
                            })
                            .await;
                    }
                    Err(e) => {
                        append_rotating_log(
                            &self.storage.logs_dir(),
                            "ERROR",
                            &format!("MCP connect failed for `{name}`: {e}"),
                        );
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("MCP connect failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::DisconnectMcpServer(name) => {
                {
                    let mut guard = self.mcp.write().await;
                    guard.disconnect_server(&name).await;
                }
                self.emit_mcp_snapshots().await;
                self.publish_status().await;
            }
            UiCommand::RemoveMcpServer(name) => {
                let remaining = {
                    let mut guard = self.mcp.write().await;
                    guard.remove_server(&name).await;
                    guard.configs().to_vec()
                };
                let storage = self.storage.clone();
                let file = McpConfigFile {
                    schema_version: CURRENT_SCHEMA_VERSION,
                    servers: remaining,
                };
                let _ = tokio::task::spawn_blocking(move || storage.save_mcp_config(&file)).await;
                self.emit_mcp_snapshots().await;
                self.publish_status().await;
            }
            UiCommand::InstallNcxMcpSdk => {
                let bridge = self.bridge.clone();
                let cancel = self.root_cancel.child_token();
                let logs_dir = self.storage.logs_dir();
                self.tracker.spawn(async move {
                    match crate::mcp::install_ncx_mcp_sdk(&cancel).await {
                        Ok(msg) => {
                            bridge
                                .emit_async(CoreEvent::NcxMcpInstallFinished(Ok(msg.clone())))
                                .await;
                            bridge
                                .emit_async(CoreEvent::Toast {
                                    level: ToastLevel::Success,
                                    message: msg,
                                })
                                .await;
                        }
                        Err(e) => {
                            let err_str = e.to_string();
                            append_rotating_log(
                                &logs_dir,
                                "ERROR",
                                &format!("ncx-sdk install failed: {err_str}"),
                            );
                            bridge
                                .emit_async(CoreEvent::NcxMcpInstallFinished(Err(err_str.clone())))
                                .await;
                            bridge
                                .emit_async(CoreEvent::Toast {
                                    level: ToastLevel::Error,
                                    message: err_str,
                                })
                                .await;
                        }
                    }
                });
            }
            UiCommand::CopyActiveKeyToMcpVault { account } => {
                let profile_account = format!("profile:{}", self.config.active_profile_id);
                let scoped = match crate::mcp::stdio::normalize_mcp_vault_key(&account) {
                    Ok(s) => s,
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: e.to_string(),
                            })
                            .await;
                        return;
                    }
                };
                match OsKeyringVault::get_secret_async(Arc::clone(&self.vault), profile_account)
                    .await
                {
                    Ok(Some(secret)) => {
                        match OsKeyringVault::set_secret_async(
                            Arc::clone(&self.vault),
                            scoped.clone(),
                            secret,
                        )
                        .await
                        {
                            Ok(()) => {
                                self.bridge
                                    .emit_async(CoreEvent::Toast {
                                        level: ToastLevel::Success,
                                        message: format!(
                                            "Copied active NCX profile key into OS MCP Vault (`{scoped}`)."
                                        ),
                                    })
                                    .await;
                            }
                            Err(e) => {
                                self.bridge
                                    .emit_async(CoreEvent::Toast {
                                        level: ToastLevel::Error,
                                        message: format!("Failed saving MCP vault key: {e}"),
                                    })
                                    .await;
                            }
                        }
                    }
                    Ok(None) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message:
                                    "No NCX API key is saved on the active profile yet. Add it in Settings → NCX Connection first."
                                        .to_owned(),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed reading active profile key: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::FetchUsage(query) => self.spawn_fetch_usage(query),
            UiCommand::LookupReceipt(req_id) => self.spawn_lookup_receipt(req_id),
            UiCommand::FetchStatsMetrics(timespan) => self.spawn_fetch_stats(timespan),
            UiCommand::FetchPlatformStatus => self.spawn_fetch_status(),
            UiCommand::ExportConversations { path, markdown } => {
                self.persist_active_conversation().await;
                let storage = self.storage.clone();
                let vault = Arc::clone(&self.vault);
                let res = tokio::task::spawn_blocking(move || {
                    let key = try_get_local_master_key(vault.as_ref()).ok().flatten();
                    storage.export_conversations_to_path(&path, markdown, key.as_deref())
                })
                .await;
                match res {
                    Ok(Ok(count)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!("Exported {count} conversation(s)."),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Export failed: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Export task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::WipeLocalData => {
                self.cancel_active_turn();
                self.checkpoints.clear();
                self.queued_prompts.clear();
                self.summaries.clear();
                self.active_conversation = Conversation::new();
                self.config.pinned_conversations.clear();
                self.save_config_async().await;
                let storage = self.storage.clone();
                let res = tokio::task::spawn_blocking(move || storage.wipe_all_local_data()).await;
                match res {
                    Ok(Ok(())) => {
                        self.bridge.emit_async(CoreEvent::LocalDataWiped).await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: "Wiped all local conversations and logs.".to_owned(),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed wiping local data: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Wipe task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::CheckForUpdates => self.spawn_check_updates(),
            UiCommand::Shutdown => {}
        }
    }

    async fn bootstrap(&mut self) {
        let storage = self.storage.clone();
        let loaded = tokio::task::spawn_blocking(move || {
            let mut quarantined: Vec<PathBuf> = Vec::new();
            let (cfg_opt, cfg_q) =
                storage.read_json_or_quarantine::<AppConfig>(&storage.config_path());
            if let Some(q) = cfg_q {
                quarantined.push(q);
            }
            let mut cfg = cfg_opt.unwrap_or_default();
            cfg.sanitize();

            let (mcp_opt, mcp_q) =
                storage.read_json_or_quarantine::<McpConfigFile>(&storage.mcp_config_path());
            if let Some(q) = mcp_q {
                quarantined.push(q);
            }
            let mcp = mcp_opt.unwrap_or_default();

            let index_path = storage.conversation_index_path();
            let (sum_opt, sum_q) =
                storage.read_json_or_quarantine::<Vec<ConversationSummary>>(&index_path);
            if let Some(q) = sum_q {
                quarantined.push(q);
            }
            let summaries = sum_opt.unwrap_or_default();
            (cfg, mcp, summaries, quarantined)
        })
        .await;

        let mut quarantined_files = Vec::new();
        if let Ok((cfg, mcp_file, summaries, quarantined)) = loaded {
            self.config = cfg;
            self.summaries = summaries;
            quarantined_files = quarantined;
            let mut guard = self.mcp.write().await;
            *guard = McpManager::new(mcp_file.servers, Arc::clone(&self.vault));
        }

        if !quarantined_files.is_empty() {
            let msg = format!(
                "Quarantined {} unreadable config file(s) as .corrupt.*.bak and restored safe defaults.",
                quarantined_files.len()
            );
            append_rotating_log(&self.storage.logs_dir(), "WARN", &msg);
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: msg,
                })
                .await;
        }

        self.rebuild_client().await;
        self.skills = discover_skills_async(
            self.storage.global_skills_dir(),
            self.config.workspace_path.clone(),
            self.config.trusted_workspace_skills.clone(),
            self.config.enabled_skills.clone(),
        )
        .await
        .unwrap_or_default();

        let mcp_snapshots = self.mcp.read().await.snapshots();

        self.bridge
            .emit_async(CoreEvent::Initialized {
                config: Box::new(self.config.clone()),
                summaries: self.summaries.clone(),
                active_conversation: Box::new(self.active_conversation.clone()),
                has_api_key: self.has_api_key,
                skills: self.skills.clone(),
                mcp_servers: mcp_snapshots,
            })
            .await;

        self.spawn_refresh_models();
        self.spawn_refresh_workspace_context();
        // Automatically check for updates ONLY on Cloud profiles (zero traffic on On-Prem).
        if self.config.auto_check_updates
            && self.config.active_profile().is_some_and(|p| p.is_cloud())
        {
            self.spawn_check_updates();
        }
    }

    async fn rebuild_client(&mut self) {
        let Some(profile) = self.config.active_profile().cloned() else {
            self.client = None;
            self.has_api_key = false;
            self.publish_status().await;
            return;
        };

        let key =
            OsKeyringVault::get_secret_async(Arc::clone(&self.vault), profile.vault_account_key())
                .await
                .ok()
                .flatten();
        self.has_api_key = key.is_some();

        match NcxClient::from_profile(&profile, key) {
            Ok(client) => self.client = Some(client),
            Err(e) => {
                self.client = None;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("Profile configuration invalid: {e}"),
                    })
                    .await;
            }
        }
        self.publish_status().await;
    }

    async fn publish_status(&self) {
        let connected_mcp_count = self
            .mcp
            .read()
            .await
            .snapshots()
            .iter()
            .filter(|s| matches!(s.state, crate::mcp::McpServerState::Connected))
            .count();
        let (profile_name, is_cloud, endpoint_url) = self
            .config
            .active_profile()
            .map(|p| {
                (
                    Arc::from(p.name.as_str()),
                    p.is_cloud(),
                    Arc::from(p.raw_base_url()),
                )
            })
            .unwrap_or_else(|| {
                (
                    Arc::from("No Profile"),
                    true,
                    Arc::from("https://api.ncx.one/v1"),
                )
            });

        let _ = self.status_tx.send(ConnectionStatusSnapshot {
            profile_name,
            is_cloud,
            endpoint_url,
            has_api_key: self.has_api_key,
            connected_mcp_count,
            is_streaming: self.active_turn_cancel.is_some(),
        });
    }

    async fn emit_queued_prompts(&self) {
        let items: Vec<QueuedPrompt> = self.queued_prompts.iter().cloned().collect();
        self.bridge
            .emit_async(CoreEvent::QueuedPromptsUpdated(items))
            .await;
    }

    async fn enqueue_prompt(&mut self, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.queued_prompts.len() >= 16 {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Queue limit reached (16 queued messages).".to_owned(),
                })
                .await;
            return;
        }
        self.queued_prompts.push_back(QueuedPrompt {
            id: Uuid::new_v4(),
            content: trimmed.to_owned(),
        });
        self.emit_queued_prompts().await;
    }

    async fn handle_revert_turn(&mut self, turn_id: Uuid) {
        let Some(ws) = self.config.workspace_path.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "No active workspace selected to revert files.".to_owned(),
                })
                .await;
            return;
        };
        let store = Arc::clone(&self.checkpoints);
        let res = tokio::task::spawn_blocking(move || store.revert_turn(turn_id, &ws)).await;
        match res {
            Ok(Ok(count)) => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                    && let Some(fc) = a.files_changed.as_mut()
                {
                    fc.reverted = true;
                }
                self.persist_active_conversation().await;
                self.bridge
                    .emit_async(CoreEvent::TurnReverted {
                        turn_id,
                        files_restored: count,
                    })
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Reverted {count} file(s) from this turn."),
                    })
                    .await;
            }
            Ok(Err(e)) => {
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Warning,
                        message: e.to_string(),
                    })
                    .await;
            }
            Err(e) => {
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("Revert task failed: {e}"),
                    })
                    .await;
            }
        }
    }

    async fn handle_fork_from_turn(&mut self, turn_index: usize, edited_prompt: String) {
        let trimmed = edited_prompt.trim().to_owned();
        if trimmed.is_empty() || turn_index >= self.active_conversation.turns.len() {
            return;
        }
        self.cancel_active_turn();
        self.active_conversation.turns.truncate(turn_index);
        self.persist_active_conversation().await;
        self.bridge
            .emit_async(CoreEvent::ConversationLoaded(Box::new(
                self.active_conversation.clone(),
            )))
            .await;
        self.dispatch_user_prompt(trimmed, Vec::new(), true).await;
    }

    async fn handle_send_prompt(&mut self, text: String, attachments: Vec<PromptAttachment>) {
        let trimmed = text.trim();
        if trimmed.is_empty() && attachments.is_empty() {
            return;
        }

        if attachments.is_empty()
            && let Some(slash) = parse_slash_command(trimmed)
        {
            self.handle_slash_command(slash).await;
            return;
        }

        if self.active_turn_cancel.is_some() {
            self.enqueue_prompt(trimmed.to_owned()).await;
            return;
        }

        self.dispatch_user_prompt(trimmed.to_owned(), attachments, false)
            .await;
    }

    async fn dispatch_user_prompt(
        &mut self,
        trimmed: String,
        attachments: Vec<PromptAttachment>,
        from_queue_or_fork: bool,
    ) {
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Active NCX profile is not ready. Check Settings.".to_owned(),
                })
                .await;
            return;
        };

        let model_id: Arc<str> = self
            .config
            .selected_model_id
            .clone()
            .or_else(|| self.models.first().map(|m| Arc::clone(&m.id)))
            .unwrap_or_else(|| Arc::from("Qwen/Qwen4-35B-A3B"));

        let supports_system_role = self
            .models
            .iter()
            .find(|m| m.id == model_id)
            .map(|m| m.supports_system_role)
            .unwrap_or(true);

        self.active_conversation
            .push_user_with_attachments(trimmed.clone(), attachments);
        let turn_id = self
            .active_conversation
            .push_assistant(Arc::clone(&model_id));
        let conversation_id = self.active_conversation.id;

        // Snapshot conversation for the async turn (excluding the empty placeholder assistant turn).
        let mut conv_snapshot = self.active_conversation.clone();
        conv_snapshot.turns.pop();

        // Lazily load bodies only for currently enabled & trusted skills (offloaded via spawn_blocking).
        let enabled_skills: Vec<SkillSummary> = self
            .skills
            .iter()
            .filter(|s| s.trusted && s.enabled)
            .cloned()
            .collect();
        let loaded_skills = tokio::task::spawn_blocking(move || {
            enabled_skills
                .into_iter()
                .filter_map(|s| load_skill_body(&s).ok().map(|body| (s, body)))
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();

        let turn_cfg = AgentTurnConfig {
            model_id: Arc::clone(&model_id),
            supports_system_role,
            agent_mode: self.config.agent_mode,
            approval_policy: self.config.approval_policy,
            inference: self.config.inference.clone(),
            workspace_path: self.config.workspace_path.clone(),
            loaded_skills,
        };

        let turn_cancel = self.root_cancel.child_token();
        self.active_turn_cancel = Some(turn_cancel.clone());
        self.publish_status().await;

        self.bridge
            .emit_async(CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id,
                queued_user_prompt: if from_queue_or_fork {
                    Some(trimmed)
                } else {
                    None
                },
            })
            .await;

        let mcp = Arc::clone(&self.mcp);
        let approvals = Arc::clone(&self.approvals);
        let session_approved = Arc::clone(&self.session_approved_tools);
        let checkpoints = Arc::clone(&self.checkpoints);
        let bridge: Arc<dyn AgentEventSink> = Arc::clone(&self.bridge) as Arc<dyn AgentEventSink>;
        let internal_tx = self.internal_tx.clone();

        // Spawn with panic isolation via a supervised JoinHandle wrapper.
        self.tracker.spawn(async move {
            let inner_handle = tokio::spawn(async move {
                run_agent_turn(
                    &client,
                    &mcp,
                    &approvals,
                    &session_approved,
                    &checkpoints,
                    &conv_snapshot,
                    turn_id,
                    &turn_cfg,
                    &turn_cancel,
                    bridge,
                )
                .await
            });

            let mapped = match inner_handle.await {
                Ok(Ok(outcome)) => Ok(Box::new(outcome)),
                Ok(Err(e)) => Err(e.to_string()),
                Err(join_err) if join_err.is_panic() => Err(
                    "Agent task encountered an unexpected internal error and recovered safely."
                        .to_owned(),
                ),
                Err(_) => Err("Agent task cancelled.".to_owned()),
            };

            let _ = internal_tx
                .send(InternalEvent::TurnCompleted {
                    conversation_id,
                    turn_id,
                    result: mapped,
                })
                .await;
        });
    }

    async fn handle_slash_command(&mut self, cmd: SlashCommand) {
        match cmd {
            SlashCommand::Mode(mode) => {
                self.config.agent_mode = mode;
                self.save_config_async().await;
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: format!("Switched agent mode to {}.", mode.label()),
                    })
                    .await;
            }
            SlashCommand::Clear => {
                self.cancel_active_turn();
                self.active_conversation = Conversation::new();
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
            SlashCommand::Compact => {
                let removed = self.active_conversation.compact();
                self.persist_active_conversation().await;
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: format!("Compacted {removed} turns."),
                    })
                    .await;
            }
            SlashCommand::SelectModel(query) => {
                let q = query.to_ascii_lowercase();
                if let Some(found) = self.models.iter().find(|m| {
                    m.id.to_ascii_lowercase().contains(&q)
                        || m.display_name().to_ascii_lowercase().contains(&q)
                }) {
                    self.config.selected_model_id = Some(Arc::clone(&found.id));
                    self.save_config_async().await;
                    self.bridge
                        .emit_async(CoreEvent::ConfigUpdated {
                            config: Box::new(self.config.clone()),
                            has_api_key: self.has_api_key,
                        })
                        .await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Success,
                            message: format!("Switched active model to {}.", found.display_name()),
                        })
                        .await;
                } else {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("No live NCX model matched '{query}'."),
                        })
                        .await;
                }
            }
            SlashCommand::OpenSkills => {
                self.bridge
                    .emit_async(CoreEvent::NavigateToTab("skills"))
                    .await;
            }
            SlashCommand::OpenMcp => {
                self.bridge
                    .emit_async(CoreEvent::NavigateToTab("mcp"))
                    .await;
            }
            SlashCommand::OpenStats => {
                self.bridge
                    .emit_async(CoreEvent::NavigateToTab("usage"))
                    .await;
            }
            SlashCommand::Help => {
                self.active_conversation.push_notice(
                    "Slash commands: /agent • /plan • /chat • /model <name> • /compact • /clear • /skills • /mcp • /stats",
                );
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
        }
    }

    fn cancel_active_turn(&mut self) {
        if let Some(cancel) = self.active_turn_cancel.take() {
            cancel.cancel();
        }
        self.approvals.clear_all();
    }

    fn spawn_refresh_workspace_context(&self) {
        let Some(ws) = self.config.workspace_path.clone() else {
            self.bridge.emit(CoreEvent::WorkspaceContextUpdated {
                files: Arc::from(Vec::new()),
                git: None,
            });
            return;
        };
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let ws_files = ws.clone();
            let files = tokio::task::spawn_blocking(move || list_workspace_files(&ws_files, 2000))
                .await
                .unwrap_or_default();
            let git = inspect_git_status(&ws).await;
            bridge
                .emit_async(CoreEvent::WorkspaceContextUpdated {
                    files: Arc::from(files),
                    git,
                })
                .await;
        });
    }

    fn spawn_attach_workspace_file(&self, rel_path: String, line_range: Option<(usize, usize)>) {
        let Some(ws) = self.config.workspace_path.clone() else {
            self.bridge.emit(CoreEvent::Toast {
                level: ToastLevel::Warning,
                message: "Open a workspace folder first to attach workspace files.".to_owned(),
            });
            return;
        };
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = tokio::task::spawn_blocking(move || {
                load_workspace_file_attachment(&ws, &rel_path, line_range)
            })
            .await;
            match res {
                Ok(Ok(att)) => {
                    bridge.emit_async(CoreEvent::AttachmentReady(att)).await;
                }
                Ok(Err(e)) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("Could not attach file: {e}"),
                        })
                        .await;
                }
                Err(e) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Error,
                            message: format!("Attachment task failed: {e}"),
                        })
                        .await;
                }
            }
        });
    }

    fn spawn_attach_local_path(&self, path: PathBuf) {
        let ws_opt = self.config.workspace_path.clone();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = tokio::task::spawn_blocking(move || {
                let rel = ws_opt
                    .as_ref()
                    .and_then(|ws| path.strip_prefix(ws).ok())
                    .map(|p| p.to_string_lossy().replace('\\', "/"));
                load_local_file_attachment(&path, rel, None)
            })
            .await;
            match res {
                Ok(Ok(att)) => {
                    bridge.emit_async(CoreEvent::AttachmentReady(att)).await;
                }
                Ok(Err(e)) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: format!("Could not attach file: {e}"),
                        })
                        .await;
                }
                Err(e) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Error,
                            message: format!("Attachment task failed: {e}"),
                        })
                        .await;
                }
            }
        });
    }

    fn spawn_attach_mcp_resource(&self, server: String, uri: String) {
        let mcp = Arc::clone(&self.mcp);
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let guard = mcp.read().await;
            match guard.read_resource(&server, &uri, &cancel).await {
                Ok(content) => {
                    bridge
                        .emit_async(CoreEvent::AttachmentReady(PromptAttachment::McpResource {
                            server,
                            uri,
                            content,
                        }))
                        .await;
                }
                Err(e) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Error,
                            message: format!("Failed reading MCP resource: {e}"),
                        })
                        .await;
                }
            }
        });
    }

    fn spawn_invoke_mcp_prompt(&self, server: String, prompt_name: String) {
        let mcp = Arc::clone(&self.mcp);
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let guard = mcp.read().await;
            match guard
                .get_prompt(&server, &prompt_name, serde_json::Value::Null, &cancel)
                .await
            {
                Ok(text) => {
                    bridge
                        .emit_async(CoreEvent::McpPromptResolved {
                            server,
                            prompt_name,
                            text,
                        })
                        .await;
                }
                Err(e) => {
                    bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Error,
                            message: format!("Failed resolving MCP prompt: {e}"),
                        })
                        .await;
                }
            }
        });
    }

    fn spawn_refresh_models(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let cancel = self.root_cancel.child_token();
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            let res = client.list_models(&cancel).await.map_err(|e| e.to_string());
            let _ = internal_tx.send(InternalEvent::ModelsRefreshed(res)).await;
        });
    }

    fn spawn_test_connection(&self) {
        let Some(client) = self.client.clone() else {
            self.bridge.emit(CoreEvent::ConnectionTested(Err(
                "No valid active NCX profile".to_owned(),
            )));
            return;
        };
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = client
                .test_connection(&cancel)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::ConnectionTested(res)).await;
        });
    }

    fn spawn_fetch_usage(&self, query: UsageQuery) {
        let Some(client) = self.client.clone() else {
            self.bridge.emit(CoreEvent::UsageLoaded(Err(
                "Active profile not configured".to_owned()
            )));
            return;
        };
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = client
                .get_usage(&query, &cancel)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::UsageLoaded(res)).await;
        });
    }

    fn spawn_lookup_receipt(&self, req_id: String) {
        let Some(client) = self.client.clone() else {
            self.bridge.emit(CoreEvent::ReceiptLoaded(Err(
                "Active profile not configured".to_owned(),
            )));
            return;
        };
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = client
                .lookup_receipt(&req_id, &cancel)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::ReceiptLoaded(res)).await;
        });
    }

    fn spawn_fetch_stats(&self, timespan: String) {
        let Some(client) = self.client.clone() else {
            self.bridge.emit(CoreEvent::StatsMetricsLoaded(Err(
                "Active profile not configured".to_owned(),
            )));
            return;
        };
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = client
                .get_stats_metrics(&timespan, &cancel)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::StatsMetricsLoaded(res)).await;
        });
    }

    fn spawn_check_updates(&self) {
        let Some(profile) = self.config.active_profile().cloned() else {
            return;
        };
        let auto_enabled = self.config.auto_check_updates;
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let outcome = check_for_cloud_update(&profile, auto_enabled, &cancel).await;
            bridge
                .emit_async(CoreEvent::UpdateStatusChanged(outcome))
                .await;
        });
    }

    fn spawn_fetch_status(&self) {
        let Some(client) = self.client.clone() else {
            self.bridge.emit(CoreEvent::PlatformStatusLoaded(Err(
                "Active profile not configured".to_owned(),
            )));
            return;
        };
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = client
                .get_platform_status(&cancel)
                .await
                .map_err(|e| e.to_string());
            bridge
                .emit_async(CoreEvent::PlatformStatusLoaded(res))
                .await;
        });
    }

    async fn refresh_skills(&mut self) {
        self.skills = discover_skills_async(
            self.storage.global_skills_dir(),
            self.config.workspace_path.clone(),
            self.config.trusted_workspace_skills.clone(),
            self.config.enabled_skills.clone(),
        )
        .await
        .unwrap_or_default();
        self.bridge
            .emit_async(CoreEvent::SkillsLoaded(self.skills.clone()))
            .await;
    }

    async fn emit_mcp_snapshots(&self) {
        let snaps = self.mcp.read().await.snapshots();
        self.bridge.emit_async(CoreEvent::McpSnapshots(snaps)).await;
    }

    async fn save_config_async(&self) {
        let storage = self.storage.clone();
        let cfg = self.config.clone();
        let _ = tokio::task::spawn_blocking(move || storage.save_config(&cfg)).await;
    }

    async fn save_summaries_async(&self) {
        let storage = self.storage.clone();
        let summaries = self.summaries.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let path = storage.conversation_index_path();
            storage.write_json(&path, &summaries)
        })
        .await;
    }

    async fn persist_active_conversation(&mut self) {
        if self.active_conversation.turns.is_empty() {
            return;
        }
        let summary = self.active_conversation.summary();
        if let Some(existing) = self.summaries.iter_mut().find(|s| s.id == summary.id) {
            *existing = summary;
        } else {
            self.summaries.insert(0, summary);
        }
        self.summaries
            .sort_by(|a, b| b.updated_utc.cmp(&a.updated_utc));

        let storage = self.storage.clone();
        let vault = Arc::clone(&self.vault);
        let encrypt = self.config.encrypt_local_conversations;
        let conv = self.active_conversation.clone();
        let summaries = self.summaries.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let key = if encrypt {
                get_or_create_local_master_key(vault.as_ref()).ok()
            } else {
                None
            };
            let _ = storage.save_conversation(&conv, key.as_deref());
            let idx_path = storage.conversation_index_path();
            let _ = storage.write_json(&idx_path, &summaries);
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::InMemoryVault;

    #[test]
    fn runtime_bootstraps_and_shuts_down_cleanly() {
        let dir = std::env::temp_dir().join(format!("ncx-rt-test-{}", Uuid::new_v4()));
        let storage = AppStorage::at_dir(dir.clone()).unwrap();
        let vault: Arc<dyn SecretVault> = Arc::new(InMemoryVault::new());
        let woke = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let woke_clone = Arc::clone(&woke);

        let mut rt = NcxRuntime::start(
            storage,
            vault,
            Arc::new(move || {
                woke_clone.store(true, std::sync::atomic::Ordering::Relaxed);
            }),
        )
        .unwrap();

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut saw_init = false;
        while std::time::Instant::now() < deadline {
            if let Some(CoreEvent::Initialized { .. }) = rt.try_recv_event() {
                saw_init = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        assert!(saw_init);
        assert!(woke.load(std::sync::atomic::Ordering::Relaxed));
        rt.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}
