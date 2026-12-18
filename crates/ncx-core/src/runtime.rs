use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{RwLock, mpsc, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::agent::{
    AgentEventSink, AgentTurnConfig, ApprovalBroker, CheckpointStore, Conversation,
    ConversationSummary, ConversationTurn, FilesChangedSummary, GeneratedMedia, GeneratedMediaKind,
    PromptAttachment, SlashCommand, ToolInvocationRecord, normalize_workspace_key,
    parse_slash_command, run_agent_turn,
};
use crate::config::{AppConfig, CURRENT_SCHEMA_VERSION, McpServerConfig};
use crate::crypto::{get_or_create_local_master_key, try_get_local_master_key};
use crate::diagnostics::append_rotating_log;
use crate::error::{NcxError, Result};
use crate::mcp::{McpManager, McpServerSnapshot, NcxSdkUpdateStatus, check_ncx_sdk_update};
use crate::memory::auto_capture::{
    capture_mcp_server_connected, capture_skill_created, capture_skill_imported,
    distill_turn_memories,
};
use crate::memory::search::assemble_turn_memory;
use crate::memory::store::inspect_repo_memory_file;
use crate::memory::{
    MemoryCategory, MemoryEntry, MemoryScope, MemoryStats, RecalledMemoryBundle, RepoMemoryStatus,
    is_near_duplicate, sanitize_memory_text,
};
use crate::ncx::{
    ChatCompletionRequest, ChatMessage, ChatStreamEvent, ConnectionProbe, ModelInfo, NcxClient,
    PlatformStatusResponse, ReceiptLookup, ResponseMeta, StatsMetricsResponse, TokenUsage,
    UsageQuery, UsageReport,
};
use crate::routines::{
    CURRENT_ROUTINES_SCHEMA_VERSION, JarvisRoutine, RoutineAction, RoutinesFile, ScriptPinCheck,
    execute_verified_script, find_routine_by_query, hash_script_file, launch_app_action,
    launch_url_action, match_voice_routine, position_self_action, sanitize_routines,
    today_date_string, verify_script_pin,
};
use crate::scheduler::{MAX_SCHEDULED_JOBS, ScheduledJob, SchedulesFile};
use crate::security::{ApprovalDecision, ApprovalRequest, RiskLevel};
use crate::skills::{
    SkillSummary, create_skill, discover_skills_async, import_skill_from_path, load_skill_body,
    load_skill_raw_async,
};
use crate::storage::{AppStorage, McpConfigFile};
use crate::swarm::orchestrator::SwarmControlHandle;
use crate::swarm::{SwarmLaunchRequest, SwarmOrchestrator, SwarmSnapshot};
use crate::tools::{
    GitRepoStatus, WebPageSnapshot, WorkspaceGitDiff, fetch_public_web_page, inspect_git_status,
    inspect_workspace_git_diff, list_workspace_files, load_local_file_attachment,
    load_workspace_file_attachment, read_workspace_file_preview, run_public_web_search,
};
use crate::updater::{UpdateCheckOutcome, check_for_cloud_update};
use crate::vault::{OsKeyringVault, SecretString, SecretVault};
use crate::voice::{
    AudioDeviceList, ChimeKind, JARVIS_WAKE_GREETING, PlaybackEvent, SpeechChunker,
    VOICE_SAMPLE_RATE, VadConfig, VoiceCaptureController, VoiceCaptureEvent,
    VoicePlaybackController, VoiceState, VoiceStatusSnapshot, WAKE_ENROLLMENT_TARGET, WakeTemplate,
    WakeTemplatesFile, build_wake_template, encode_pcm16_wav, enumerate_audio_devices,
    is_sleep_phrase, match_wake_utterance, strip_wake_prefix,
};
use crate::workflows::{WorkflowMode, discover_workflows, render_step_prompt};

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
    NewConversationInWorkspace(PathBuf),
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
    ImportSkill {
        source_path: PathBuf,
        workspace: bool,
    },
    InspectSkill(PathBuf),
    RefreshMemories,
    UpsertMemory(MemoryEntry),
    SaveSuggestedMemories(Vec<MemoryEntry>),
    DeleteMemory {
        scope: MemoryScope,
        id: Uuid,
    },
    ToggleMemoryPin {
        scope: MemoryScope,
        id: Uuid,
        pinned: bool,
    },
    TrustWorkspaceMemoryFile(PathBuf),
    ExportMemories {
        path: PathBuf,
        markdown: bool,
    },
    ImportMemories {
        path: PathBuf,
    },
    ClearMemories(MemoryScope),
    SaveMcpServers(Vec<McpServerConfig>),
    ConnectMcpServer(String),
    DisconnectMcpServer(String),
    RemoveMcpServer(String),
    InstallNcxMcpSdk,
    CheckNcxSdkUpdate,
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
    FetchWebPage(String),
    PreviewWorkspaceFile(String),
    RefreshWorkspaceDiff,
    CreateScheduledJob {
        spec: String,
        prompt: String,
    },
    ToggleScheduledJob {
        id: Uuid,
        paused: bool,
    },
    DeleteScheduledJob(Uuid),
    RunScheduledJobNow(Uuid),
    ExecutePlanInAgentMode(String),
    StopSwarm,
    ContinueSwarmOverBudget,
    PostSwarmBoardMessage(String),
    // Hands-Free Voice Input & Output ("Jarvis Mode")
    StartPushToTalk,
    StopPushToTalk,
    ToggleLiveVoice,
    SetWakeWordStandby(bool),
    StartWakeEnrollment,
    CancelWakeEnrollment,
    ClearWakeTemplates,
    StopVoicePlayback,
    SpeakMessage(String),
    RefreshAudioDevices,
    TestVoiceTts,
    // Jarvis Startup & Voice Routines + Multi-Monitor Workspaces
    SaveRoutines(Vec<JarvisRoutine>),
    RunRoutine(Uuid),
    RefreshMonitors,
    CaptureDesktopLayout,
    PinRoutineScript {
        routine_id: Uuid,
        step_index: usize,
        path: PathBuf,
    },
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
    TurnContentReplaced {
        turn_id: Uuid,
        content: String,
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
    MediaGenerated {
        turn_id: Uuid,
        media: GeneratedMedia,
    },
    TemporaryModelRoute(Option<Arc<str>>),
    ApprovalRequired(ApprovalRequest),
    TurnFinished {
        conversation_id: Uuid,
        turn_id: Uuid,
        usage: Option<TokenUsage>,
        meta: Option<ResponseMeta>,
        interrupted: bool,
        touched_files: Vec<String>,
        files_changed: Option<FilesChangedSummary>,
        generated_media: Vec<GeneratedMedia>,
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
    MemoriesLoaded {
        entries: Vec<MemoryEntry>,
        repo_status: RepoMemoryStatus,
        stats: MemoryStats,
    },
    SuggestedMemories(Vec<MemoryEntry>),
    TurnMemoryMetrics {
        pinned_count: usize,
        recalled_count: usize,
        folded_tokens_saved: u64,
        recall_tokens_saved: u64,
    },
    McpSnapshots(Vec<McpServerSnapshot>),
    NcxMcpInstallFinished(std::result::Result<String, String>),
    NcxSdkStatusUpdated(NcxSdkUpdateStatus),
    UsageLoaded(std::result::Result<UsageReport, String>),
    ReceiptLoaded(std::result::Result<ReceiptLookup, String>),
    StatsMetricsLoaded(std::result::Result<StatsMetricsResponse, String>),
    PlatformStatusLoaded(std::result::Result<PlatformStatusResponse, String>),
    UpdateStatusChanged(UpdateCheckOutcome),
    LocalDataWiped,
    NavigateToTab(&'static str),
    OpenRightPanelTab(&'static str),
    WebPageLoaded(std::result::Result<WebPageSnapshot, String>),
    WorkspaceFilePreviewLoaded {
        rel_path: String,
        result: std::result::Result<(String, usize, bool), String>,
    },
    WorkspaceDiffLoaded(std::result::Result<WorkspaceGitDiff, String>),
    BtwAnswerStarted {
        question: String,
    },
    BtwAnswerFinished {
        question: String,
        answer: std::result::Result<String, String>,
    },
    ScheduledJobsUpdated(Vec<ScheduledJob>),
    SwarmUpdated(Box<SwarmSnapshot>),
    VoiceStatusUpdated(VoiceStatusSnapshot),
    AudioDevicesLoaded(AudioDeviceList),
    VoiceTranscriptReady {
        text: String,
        auto_submitted: bool,
    },
    RoutinesLoaded(Vec<JarvisRoutine>),
    MonitorsLoaded(Vec<ncx_sandbox::MonitorInfo>),
    DesktopLayoutCaptured(Vec<ncx_sandbox::CapturedWindow>),
    RoutineExecuted {
        routine_name: String,
        summary: String,
    },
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

enum TtsPipelineMsg {
    Delta(String),
    Flush,
}

struct EventBridge {
    evt_tx: mpsc::Sender<CoreEvent>,
    on_wake: Arc<dyn Fn() + Send + Sync>,
    internal_tx: mpsc::Sender<InternalEvent>,
    active_tts: Mutex<Option<(Uuid, mpsc::UnboundedSender<TtsPipelineMsg>)>>,
    voice_session_active: AtomicBool,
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

    fn attach_tts_stream(&self, turn_id: Uuid, tx: mpsc::UnboundedSender<TtsPipelineMsg>) {
        if let Ok(mut guard) = self.active_tts.lock() {
            *guard = Some((turn_id, tx));
        }
    }

    fn flush_and_detach_tts_stream(&self, turn_id: Uuid) {
        if let Ok(mut guard) = self.active_tts.lock()
            && guard.as_ref().is_some_and(|(id, _)| *id == turn_id)
            && let Some((_, tx)) = guard.take()
        {
            let _ = tx.send(TtsPipelineMsg::Flush);
        }
    }

    fn clear_tts_stream(&self) {
        if let Ok(mut guard) = self.active_tts.lock() {
            *guard = None;
        }
    }

    fn set_voice_session_active(&self, active: bool) {
        self.voice_session_active.store(active, Ordering::Relaxed);
    }
}

impl AgentEventSink for EventBridge {
    fn on_stream_delta(&self, turn_id: Uuid, content: String, reasoning: String) {
        if !content.is_empty()
            && let Ok(guard) = self.active_tts.lock()
            && let Some((active_id, tx)) = guard.as_ref()
            && *active_id == turn_id
        {
            let _ = tx.send(TtsPipelineMsg::Delta(content.clone()));
        }
        self.emit(CoreEvent::StreamDelta {
            turn_id,
            content,
            reasoning,
        });
    }

    fn on_content_replace(&self, turn_id: Uuid, content: String) {
        self.emit(CoreEvent::TurnContentReplaced { turn_id, content });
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
        if self.voice_session_active.load(Ordering::Relaxed) {
            let _ = self.internal_tx.try_send(InternalEvent::VoiceApprovalAlert);
        }
        self.emit(CoreEvent::ApprovalRequired(request));
    }

    fn on_media_generated(&self, turn_id: Uuid, media: GeneratedMedia) {
        self.emit(CoreEvent::MediaGenerated { turn_id, media });
    }

    fn on_temporary_model_route(&self, routed_model_label: Option<Arc<str>>) {
        self.emit(CoreEvent::TemporaryModelRoute(routed_model_label));
    }
}

enum InternalEvent {
    TurnCompleted {
        conversation_id: Uuid,
        turn_id: Uuid,
        result: std::result::Result<Box<crate::agent::harness::AgentTurnResult>, String>,
    },
    ModelsRefreshed(std::result::Result<Arc<[ModelInfo]>, String>),
    ScheduledJobFinished {
        job_id: Uuid,
        job_name: String,
        result: std::result::Result<String, String>,
    },
    SynthesisFinished {
        conversation_id: Uuid,
        turn_id: Uuid,
        result: std::result::Result<String, String>,
    },
    SwarmCompleted {
        conversation_id: Uuid,
        turn_id: Uuid,
        result: std::result::Result<Box<SwarmSnapshot>, String>,
    },
    VoiceTranscriptionFinished {
        generation: u64,
        strip_wake: bool,
        from_ptt: bool,
        result: std::result::Result<String, String>,
    },
    VoiceWakeGreetingReady {
        cache_key: String,
        generation: u64,
        result: std::result::Result<Vec<u8>, String>,
    },
    VoiceTtsAudioEnqueued {
        generation: u64,
    },
    VoiceTtsPipelineFinished {
        generation: u64,
        enqueued_any: bool,
        error: Option<String>,
    },
    VoiceApprovalAlert,
    VoiceScriptMismatchAlert,
    RoutineAgentPrompt {
        prompt: String,
        speak_response: bool,
        followup_rearm: bool,
    },
    RoutineScriptRePinned {
        routine_id: Uuid,
        step_index: usize,
        new_sha256: String,
    },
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
    memories: Vec<MemoryEntry>,
    repo_memory_status: RepoMemoryStatus,
    trusted_repo_memory_body: Option<String>,
    mcp: Arc<RwLock<McpManager>>,
    approvals: Arc<ApprovalBroker>,
    session_approved_tools: Arc<Mutex<HashSet<String>>>,
    checkpoints: Arc<CheckpointStore>,
    queued_prompts: VecDeque<QueuedPrompt>,
    scheduled_jobs: Vec<ScheduledJob>,
    routines: Vec<JarvisRoutine>,
    active_turn_cancel: Option<CancellationToken>,
    active_swarm: Option<Arc<SwarmControlHandle>>,
    internal_tx: mpsc::Sender<InternalEvent>,
    internal_rx: mpsc::Receiver<InternalEvent>,
    // Jarvis Voice Mode subsystem
    voice_capture: VoiceCaptureController,
    voice_capture_rx: mpsc::Receiver<VoiceCaptureEvent>,
    voice_playback: Arc<VoicePlaybackController>,
    voice_playback_rx: mpsc::Receiver<PlaybackEvent>,
    voice_state: VoiceState,
    voice_level: f32,
    voice_last_error: Option<String>,
    voice_push_to_talk: bool,
    voice_followup_rearm: bool,
    voice_rearm_at: Option<tokio::time::Instant>,
    voice_idle_deadline: Option<tokio::time::Instant>,
    wake_templates: WakeTemplatesFile,
    enrollment_samples: Vec<WakeTemplate>,
    cached_wake_greeting: Option<(String, Vec<u8>)>,
    voice_stt_generation: u64,
    voice_tts_generation: u64,
    voice_tts_in_flight: bool,
    voice_tts_cancel: Option<CancellationToken>,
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
        let (internal_tx, internal_rx) = mpsc::channel(48);
        let (capture_tx, voice_capture_rx) = mpsc::channel(32);
        let (playback_tx, voice_playback_rx) = mpsc::channel(16);
        let voice_capture = VoiceCaptureController::spawn(capture_tx);
        let voice_playback = Arc::new(VoicePlaybackController::spawn(playback_tx));
        let mcp = Arc::new(RwLock::new(McpManager::new(Vec::new(), Arc::clone(&vault))));
        let bridge = Arc::new(EventBridge {
            evt_tx,
            on_wake,
            internal_tx: internal_tx.clone(),
            active_tts: Mutex::new(None),
            voice_session_active: AtomicBool::new(false),
        });
        Self {
            storage,
            vault,
            bridge,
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
            memories: Vec::new(),
            repo_memory_status: RepoMemoryStatus::None,
            trusted_repo_memory_body: None,
            mcp,
            approvals: Arc::new(ApprovalBroker::new()),
            session_approved_tools: Arc::new(Mutex::new(HashSet::new())),
            checkpoints: Arc::new(CheckpointStore::new()),
            queued_prompts: VecDeque::new(),
            scheduled_jobs: Vec::new(),
            routines: Vec::new(),
            active_turn_cancel: None,
            active_swarm: None,
            internal_tx,
            internal_rx,
            voice_capture,
            voice_capture_rx,
            voice_playback,
            voice_playback_rx,
            voice_state: VoiceState::Off,
            voice_level: 0.0,
            voice_last_error: None,
            voice_push_to_talk: false,
            voice_followup_rearm: false,
            voice_rearm_at: None,
            voice_idle_deadline: None,
            wake_templates: WakeTemplatesFile::default(),
            enrollment_samples: Vec::new(),
            cached_wake_greeting: None,
            voice_stt_generation: 0,
            voice_tts_generation: 0,
            voice_tts_in_flight: false,
            voice_tts_cancel: None,
        }
    }

    async fn run(&mut self, mut cmd_rx: mpsc::Receiver<UiCommand>) {
        let mut schedule_ticker = tokio::time::interval(Duration::from_secs(15));
        schedule_ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume initial immediate tick so bootstrap finishes first.
        schedule_ticker.tick().await;

        loop {
            let rearm_deadline = self.voice_rearm_at;
            let idle_deadline = self.voice_idle_deadline;
            tokio::select! {
                _ = schedule_ticker.tick() => {
                    self.poll_due_schedules().await;
                }
                _ = sleep_optional(rearm_deadline) => {
                    self.voice_rearm_at = None;
                    self.on_voice_rearm_timer().await;
                }
                _ = sleep_optional(idle_deadline) => {
                    self.voice_idle_deadline = None;
                    self.on_voice_idle_timeout().await;
                }
                Some(cap_ev) = self.voice_capture_rx.recv() => {
                    self.handle_voice_capture_event(cap_ev).await;
                }
                Some(pb_ev) = self.voice_playback_rx.recv() => {
                    self.handle_voice_playback_event(pb_ev).await;
                }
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

        // Structured graceful teardown — immediately release OS mic & speaker devices.
        self.root_cancel.cancel();
        self.bridge.clear_tts_stream();
        if let Some(cancel) = self.voice_tts_cancel.take() {
            cancel.cancel();
        }
        self.voice_playback.shutdown();
        self.voice_capture.shutdown();
        if let Some(cancel) = self.active_turn_cancel.take() {
            cancel.cancel();
        }
        if let Some(swarm) = self.active_swarm.take() {
            swarm.stop();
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
                    let mut config_changed = false;
                    if self.config.selected_model_id.is_none()
                        && let Some(first_chat) = models
                            .iter()
                            .find(|m| m.is_chat_model() && m.available)
                            .or_else(|| models.first())
                    {
                        self.config.selected_model_id = Some(Arc::clone(&first_chat.id));
                        config_changed = true;
                    }
                    let mut clamped_notice: Option<(String, u32, u32)> = None;
                    if let Some(active_id) = self.config.selected_model_id.as_ref()
                        && let Some(active_model) = models.iter().find(|m| &m.id == active_id)
                        && let Some((old_ctx, new_ctx)) = self
                            .config
                            .clamp_num_ctx_to_model(active_model.effective_context_window())
                    {
                        config_changed = true;
                        clamped_notice =
                            Some((active_model.display_name().to_owned(), old_ctx, new_ctx));
                    }
                    if config_changed {
                        self.save_config_async().await;
                        self.bridge
                            .emit_async(CoreEvent::ConfigUpdated {
                                config: Box::new(self.config.clone()),
                                has_api_key: self.has_api_key,
                            })
                            .await;
                    }
                    if let Some((model_name, old_ctx, new_ctx)) = clamped_notice {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Info,
                                message: format!(
                                    "Context window adjusted from {} to {} to match {} max CTX.",
                                    format_ctx_label(old_ctx),
                                    format_ctx_label(new_ctx),
                                    model_name
                                ),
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
                        let last_user_prompt = if self.active_conversation.id == conversation_id {
                            self.active_conversation
                                .turns
                                .iter()
                                .rev()
                                .find_map(|t| match t {
                                    ConversationTurn::User { content, .. } => Some(content.clone()),
                                    _ => None,
                                })
                                .unwrap_or_default()
                        } else {
                            String::new()
                        };
                        let tool_invocations_for_mem = outcome.tool_invocations.clone();
                        let files_changed_for_mem = outcome.files_changed.clone();
                        let saw_untrusted = outcome.saw_untrusted_tool_output;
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
                                a.generated_media = outcome.generated_media.clone();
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
                        if was_interrupted {
                            self.stop_voice_playback_only(false).await;
                        } else {
                            self.bridge.flush_and_detach_tts_stream(turn_id);
                        }
                        let memories_mutated = outcome.memories_mutated;
                        let turn_mem_metrics = CoreEvent::TurnMemoryMetrics {
                            pinned_count: outcome.memory_pinned_count,
                            recalled_count: outcome.memory_recalled_count,
                            folded_tokens_saved: outcome.folded_tokens_saved,
                            recall_tokens_saved: outcome.recalled_tokens_saved,
                        };
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: outcome.usage,
                                meta: outcome.meta,
                                interrupted: outcome.interrupted,
                                touched_files: outcome.touched_files,
                                files_changed: outcome.files_changed,
                                generated_media: outcome.generated_media,
                            })
                            .await;
                        self.bridge.emit_async(turn_mem_metrics).await;
                        if memories_mutated {
                            self.refresh_memories().await;
                        }
                        // Opt-in Auto-Populating Persistent Memory distillation (strictly zero-op when Off).
                        if !was_interrupted && self.config.memory.enabled {
                            let distilled = distill_turn_memories(
                                &self.config.memory,
                                self.config.workspace_path.is_some(),
                                &last_user_prompt,
                                &tool_invocations_for_mem,
                                files_changed_for_mem.as_ref(),
                                saw_untrusted,
                                &self.memories,
                            );
                            if !distilled.auto_save.is_empty() {
                                self.auto_persist_memories(distilled.auto_save, true).await;
                            }
                            if !distilled.suggested.is_empty() {
                                self.bridge
                                    .emit_async(CoreEvent::SuggestedMemories(distilled.suggested))
                                    .await;
                            }
                        }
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
                        self.stop_voice_playback_only(false).await;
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
                                generated_media: Vec::new(),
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
            InternalEvent::ScheduledJobFinished {
                job_id,
                job_name,
                result,
            } => {
                let now_str = jiff::Timestamp::now().to_string();
                let preview = match &result {
                    Ok(txt) => txt.chars().take(240).collect::<String>(),
                    Err(err) => format!("Error: {err}"),
                };
                if let Some(job) = self.scheduled_jobs.iter_mut().find(|j| j.id == job_id) {
                    job.last_run_utc = Some(now_str);
                    job.last_result_preview = Some(preview.clone());
                }
                self.save_schedules_async().await;
                self.bridge
                    .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
                    .await;
                match result {
                    Ok(txt) => {
                        self.active_conversation.push_notice(format!(
                            "⏰ Scheduled Automation `{job_name}` completed:\n\n{txt}"
                        ));
                        self.persist_active_conversation().await;
                        self.bridge
                            .emit_async(CoreEvent::ConversationLoaded(Box::new(
                                self.active_conversation.clone(),
                            )))
                            .await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Info,
                                message: format!("Scheduled job `{job_name}` finished."),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!("Scheduled job `{job_name}` failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            InternalEvent::SynthesisFinished {
                conversation_id,
                turn_id,
                result,
            } => {
                self.active_turn_cancel = None;
                self.publish_status().await;
                match result {
                    Ok(content) => {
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
                                a.content = content;
                            }
                            self.persist_active_conversation().await;
                            self.bridge
                                .emit_async(CoreEvent::ConversationLoaded(Box::new(
                                    self.active_conversation.clone(),
                                )))
                                .await;
                        }
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: None,
                                meta: None,
                                interrupted: false,
                                touched_files: Vec::new(),
                                files_changed: None,
                                generated_media: Vec::new(),
                            })
                            .await;
                    }
                    Err(err_msg) => {
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: None,
                                meta: None,
                                interrupted: true,
                                touched_files: Vec::new(),
                                files_changed: None,
                                generated_media: Vec::new(),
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
            InternalEvent::SwarmCompleted {
                conversation_id,
                turn_id,
                result,
            } => {
                self.active_swarm = None;
                self.active_turn_cancel = None;
                self.publish_status().await;
                match result {
                    Ok(snap) => {
                        let report = snap
                            .final_report
                            .clone()
                            .unwrap_or_else(|| "Swarm run finished.".to_owned());
                        let mut touched = Vec::new();
                        for w in &snap.workers {
                            for f in &w.touched_files {
                                if !touched.contains(f) {
                                    touched.push(f.clone());
                                }
                            }
                        }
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
                                a.content = report;
                            }
                            for f in &touched {
                                self.active_conversation.record_touched_file(f);
                            }
                            self.persist_active_conversation().await;
                            self.bridge
                                .emit_async(CoreEvent::ConversationLoaded(Box::new(
                                    self.active_conversation.clone(),
                                )))
                                .await;
                        }
                        self.bridge.emit_async(CoreEvent::SwarmUpdated(snap)).await;
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: None,
                                meta: None,
                                interrupted: false,
                                touched_files: touched,
                                files_changed: None,
                                generated_media: Vec::new(),
                            })
                            .await;
                        self.spawn_refresh_workspace_context();
                    }
                    Err(err_msg) => {
                        self.bridge
                            .emit_async(CoreEvent::TurnFinished {
                                conversation_id,
                                turn_id,
                                usage: None,
                                meta: None,
                                interrupted: true,
                                touched_files: Vec::new(),
                                files_changed: None,
                                generated_media: Vec::new(),
                            })
                            .await;
                        if err_msg != "operation cancelled" {
                            self.bridge
                                .emit_async(CoreEvent::Toast {
                                    level: ToastLevel::Warning,
                                    message: format!("Swarm ended: {err_msg}"),
                                })
                                .await;
                        }
                    }
                }
            }
            InternalEvent::VoiceTranscriptionFinished {
                generation,
                strip_wake,
                from_ptt,
                result,
            } => {
                self.handle_voice_transcription_finished(generation, strip_wake, from_ptt, result)
                    .await;
            }
            InternalEvent::VoiceWakeGreetingReady {
                cache_key,
                generation,
                result,
            } => {
                self.handle_voice_wake_greeting_ready(cache_key, generation, result)
                    .await;
            }
            InternalEvent::VoiceTtsAudioEnqueued { generation } => {
                if generation == self.voice_tts_generation {
                    self.voice_capture.set_muted_for_tts(true);
                    self.voice_idle_deadline = None;
                    self.voice_rearm_at = None;
                    self.voice_state = VoiceState::Speaking;
                    self.emit_voice_status().await;
                }
            }
            InternalEvent::VoiceTtsPipelineFinished {
                generation,
                enqueued_any,
                error,
            } => {
                if generation == self.voice_tts_generation {
                    self.voice_tts_in_flight = false;
                    if let Some(err) = error {
                        self.voice_last_error = Some(err.clone());
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!("Voice TTS notice: {err}"),
                            })
                            .await;
                    }
                    if !enqueued_any || !self.voice_playback.is_playing() {
                        self.finish_voice_speaking_or_rearm().await;
                    }
                }
            }
            InternalEvent::VoiceApprovalAlert => {
                self.announce_voice_approval_required().await;
            }
            InternalEvent::VoiceScriptMismatchAlert => {
                self.announce_voice_script_mismatch().await;
            }
            InternalEvent::RoutineAgentPrompt {
                prompt,
                speak_response,
                followup_rearm,
            } => {
                if self.active_turn_cancel.is_some() {
                    self.enqueue_prompt(prompt).await;
                } else {
                    self.voice_followup_rearm = followup_rearm;
                    self.dispatch_user_prompt_with_options(
                        prompt,
                        Vec::new(),
                        true,
                        None,
                        None,
                        speak_response,
                    )
                    .await;
                }
            }
            InternalEvent::RoutineScriptRePinned {
                routine_id,
                step_index,
                new_sha256,
            } => {
                let updated_name = if let Some(r) =
                    self.routines.iter_mut().find(|r| r.id == routine_id)
                    && let Some(RoutineAction::RunPinnedScript { pinned_sha256, .. }) =
                        r.actions.get_mut(step_index)
                {
                    *pinned_sha256 = new_sha256;
                    Some(r.name.clone())
                } else {
                    None
                };
                if let Some(routine_name) = updated_name {
                    self.save_routines_async().await;
                    self.bridge
                        .emit_async(CoreEvent::RoutinesLoaded(self.routines.clone()))
                        .await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Info,
                            message: format!(
                                "Updated SHA-256 integrity pin for routine `{routine_name}`."
                            ),
                        })
                        .await;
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
                if let Some(active_id) = cfg.selected_model_id.as_ref()
                    && let Some(model) = self.models.iter().find(|m| &m.id == active_id)
                {
                    cfg.clamp_num_ctx_to_model(model.effective_context_window());
                }
                let workspace_changed = self.config.workspace_path != cfg.workspace_path;
                let encrypt_changed =
                    self.config.encrypt_local_conversations != cfg.encrypt_local_conversations;
                let prev_voice = self.config.voice.clone();
                self.config = cfg;
                self.save_config_async().await;
                self.apply_voice_config_changes(&prev_voice).await;
                self.rebuild_client().await;
                if workspace_changed {
                    if self.active_conversation.turns.is_empty() {
                        self.active_conversation.workspace_path =
                            self.config.workspace_path.clone();
                    }
                    self.refresh_skills().await;
                    self.refresh_memories().await;
                    self.spawn_refresh_workspace_context();
                } else if encrypt_changed {
                    self.reencrypt_memories_for_current_policy().await;
                    self.refresh_memories().await;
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
                self.active_conversation =
                    Conversation::new_for_workspace(self.config.workspace_path.clone());
                if let Ok(mut set) = self.session_approved_tools.lock() {
                    set.clear();
                }
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
            UiCommand::NewConversationInWorkspace(folder) => {
                self.cancel_active_turn();
                self.checkpoints.clear();
                self.queued_prompts.clear();
                self.emit_queued_prompts().await;
                self.persist_active_conversation().await;
                self.switch_active_workspace(folder.clone()).await;
                self.active_conversation = Conversation::new_for_workspace(Some(folder));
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
                        let target_ws = conv.workspace_path.clone();
                        self.active_conversation = conv;
                        if let Some(ws) = target_ws {
                            self.switch_active_workspace(ws).await;
                        }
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
                    self.active_conversation =
                        Conversation::new_for_workspace(self.config.workspace_path.clone());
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
                if let Some(swarm) = self.active_swarm.take() {
                    swarm.stop();
                }
                self.cancel_active_turn();
            }
            UiCommand::ResolveApproval {
                request_id,
                decision,
            } => {
                self.approvals.resolve(request_id, decision);
            }
            UiCommand::CompactConversation => {
                self.compact_active_conversation().await;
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

                let slug_c = slug.clone();
                let name_c = name.clone();
                let desc_c = description.clone();
                let res = tokio::task::spawn_blocking(move || {
                    create_skill(&target_root, &slug_c, &name_c, &desc_c, &body)
                })
                .await;

                match res {
                    Ok(Ok(path)) => {
                        if workspace && !self.config.trusted_workspace_skills.contains(&path) {
                            self.config.trusted_workspace_skills.push(path);
                            self.save_config_async().await;
                        }
                        self.refresh_skills().await;
                        if let Some(mem) = capture_skill_created(
                            self.config.memory.enabled,
                            workspace,
                            &slug,
                            &name,
                            &description,
                        ) {
                            self.auto_persist_memories(vec![mem], false).await;
                        }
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
            UiCommand::ImportSkill {
                source_path,
                workspace,
            } => {
                let root = if workspace {
                    match &self.config.workspace_path {
                        Some(ws) => ws.join(".ncx-agent").join("skills"),
                        None => {
                            self.bridge
                                .emit_async(CoreEvent::Toast {
                                    level: ToastLevel::Warning,
                                    message:
                                        "Open a workspace folder first to import a workspace skill."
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
                    import_skill_from_path(&source_path, &root)
                })
                .await;
                match res {
                    Ok(Ok((display_name, dest_path))) => {
                        if workspace && !self.config.trusted_workspace_skills.contains(&dest_path) {
                            self.config.trusted_workspace_skills.push(dest_path);
                            self.save_config_async().await;
                        }
                        self.refresh_skills().await;
                        if let Some(mem) = capture_skill_imported(
                            self.config.memory.enabled,
                            workspace,
                            &display_name,
                        ) {
                            self.auto_persist_memories(vec![mem], false).await;
                        }
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!(
                                    "Imported pure-Markdown skill `{display_name}` (disabled by default; enable when needed)."
                                ),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed importing skill: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Skill import task failed: {e}"),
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
            UiCommand::RefreshMemories => self.refresh_memories().await,
            UiCommand::UpsertMemory(mut entry) => {
                if entry.scope == MemoryScope::Workspace && self.config.workspace_path.is_none() {
                    entry.scope = MemoryScope::Global;
                }
                entry.sanitize();
                if self.config.memory.hybrid_embeddings_enabled
                    && let Some(client) = self.client.clone()
                {
                    let input = entry.embedding_input_text();
                    let emb_model = self.config.memory.embedding_model.clone();
                    let cancel = self.root_cancel.child_token();
                    if let Ok(mut vecs) = client
                        .create_embeddings(
                            &emb_model,
                            &[input],
                            self.config.inference.privacy_shield,
                            Duration::from_secs(6),
                            &cancel,
                        )
                        .await
                        && let Some(vec) = vecs.pop()
                    {
                        entry.embedding = Some(vec);
                        entry.embedding_model = Some(emb_model);
                    }
                }
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let key = self.resolve_memory_master_key(true).await;
                let res = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.upsert_entry(entry, ws.as_deref(), key.as_deref())
                })
                .await;
                match res {
                    Ok(Ok(saved)) => {
                        self.refresh_memories().await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!("Saved memory `{}`.", saved.title),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed saving memory: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::SaveSuggestedMemories(entries) => {
                if !entries.is_empty() {
                    self.auto_persist_memories(entries, true).await;
                }
            }
            UiCommand::DeleteMemory { scope, id } => {
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let key = self.resolve_memory_master_key(false).await;
                let res = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.delete_entry(scope, id, ws.as_deref(), key.as_deref())
                })
                .await;
                if let Ok(Ok(true)) = res {
                    self.refresh_memories().await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Info,
                            message: "Memory deleted.".to_owned(),
                        })
                        .await;
                }
            }
            UiCommand::ToggleMemoryPin { scope, id, pinned } => {
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let key = self.resolve_memory_master_key(false).await;
                let _ = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.toggle_pin(scope, id, pinned, ws.as_deref(), key.as_deref())
                })
                .await;
                self.refresh_memories().await;
            }
            UiCommand::TrustWorkspaceMemoryFile(path) => {
                if !self
                    .config
                    .memory
                    .trusted_workspace_memories
                    .contains(&path)
                {
                    self.config.memory.trusted_workspace_memories.push(path);
                    self.save_config_async().await;
                }
                self.refresh_memories().await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: "Trusted workspace .ncx-agent/MEMORY.md.".to_owned(),
                    })
                    .await;
            }
            UiCommand::ExportMemories { path, markdown } => {
                let entries = self.memories.clone();
                let res = tokio::task::spawn_blocking(move || {
                    crate::memory::store::MemoryStore::export_memories(&entries, &path, markdown)
                })
                .await;
                match res {
                    Ok(Ok(n)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!("Exported {n} memory entries."),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory export failed: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory export task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::ImportMemories { path } => {
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let key = self.resolve_memory_master_key(true).await;
                let res = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.import_memories(&path, ws.as_deref(), key.as_deref())
                })
                .await;
                match res {
                    Ok(Ok(n)) => {
                        self.refresh_memories().await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!("Imported {n} sanitized memory entries."),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory import failed: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory import task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            UiCommand::ClearMemories(scope) => {
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.clear_scope(scope, ws.as_deref())
                })
                .await;
                self.refresh_memories().await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: format!("Cleared {} persistent memories.", scope.label()),
                    })
                    .await;
            }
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
                        if self.config.memory.enabled {
                            let tool_names: Vec<String> = {
                                let guard = self.mcp.read().await;
                                guard
                                    .snapshots()
                                    .into_iter()
                                    .find(|s| s.config.name == name)
                                    .map(|s| s.tools.into_iter().map(|t| t.name).collect())
                                    .unwrap_or_default()
                            };
                            if let Some(mem) = capture_mcp_server_connected(
                                true,
                                self.config.workspace_path.is_some(),
                                &name,
                                &tool_names,
                            ) {
                                self.auto_persist_memories(vec![mem], false).await;
                            }
                        }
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
                let is_cloud = self.config.active_profile().is_some_and(|p| p.is_cloud());
                let mcp = Arc::clone(&self.mcp);
                self.tracker.spawn(async move {
                    match crate::mcp::install_ncx_mcp_sdk(&cancel).await {
                        Ok(msg) => {
                            let status = check_ncx_sdk_update(is_cloud, is_cloud, &cancel).await;
                            bridge
                                .emit_async(CoreEvent::NcxSdkStatusUpdated(status))
                                .await;

                            // Cleanly reconnect any connected `ncx-mcp` server so new tools load immediately.
                            let connected_ncx_servers: Vec<String> = {
                                let guard = mcp.read().await;
                                guard
                                    .snapshots()
                                    .into_iter()
                                    .filter(|s| {
                                        matches!(s.state, crate::mcp::McpServerState::Connected)
                                            && matches!(
                                                &s.config.transport,
                                                crate::config::McpTransportConfig::Stdio { command, .. }
                                                if command.trim().eq_ignore_ascii_case("ncx-mcp")
                                                    || command.trim().eq_ignore_ascii_case("ncx-mcp.exe")
                                            )
                                    })
                                    .map(|s| s.config.name)
                                    .collect()
                            };
                            for srv in connected_ncx_servers {
                                let mut guard = mcp.write().await;
                                guard.disconnect_server(&srv).await;
                                let _ = guard.connect_server_with_backoff(&srv, &cancel).await;
                            }
                            let snaps = mcp.read().await.snapshots();
                            bridge.emit_async(CoreEvent::McpSnapshots(snaps)).await;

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
            UiCommand::CheckNcxSdkUpdate => {
                let is_cloud = self.config.active_profile().is_some_and(|p| p.is_cloud());
                self.spawn_check_ncx_sdk_update(is_cloud);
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
                self.active_conversation =
                    Conversation::new_for_workspace(self.config.workspace_path.clone());
                self.config.pinned_conversations.clear();
                self.config.voice.wake_word_enabled = false;
                self.wake_templates = WakeTemplatesFile::default();
                self.routines.clear();
                self.enrollment_samples.clear();
                self.cached_wake_greeting = None;
                self.set_voice_off().await;
                self.save_config_async().await;
                let storage = self.storage.clone();
                let res = tokio::task::spawn_blocking(move || storage.wipe_all_local_data()).await;
                match res {
                    Ok(Ok(())) => {
                        self.memories.clear();
                        self.refresh_memories().await;
                        self.bridge
                            .emit_async(CoreEvent::RoutinesLoaded(Vec::new()))
                            .await;
                        self.bridge.emit_async(CoreEvent::LocalDataWiped).await;
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message:
                                    "Wiped all local conversations, persistent memories, and logs."
                                        .to_owned(),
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
            UiCommand::FetchWebPage(url) => self.spawn_fetch_web_page(url),
            UiCommand::PreviewWorkspaceFile(rel_path) => {
                self.spawn_preview_workspace_file(rel_path)
            }
            UiCommand::RefreshWorkspaceDiff => self.spawn_refresh_workspace_diff(),
            UiCommand::CreateScheduledJob { spec, prompt } => {
                self.create_scheduled_job(spec, prompt).await;
            }
            UiCommand::ToggleScheduledJob { id, paused } => {
                if let Some(job) = self.scheduled_jobs.iter_mut().find(|j| j.id == id) {
                    job.paused = paused;
                }
                self.save_schedules_async().await;
                self.bridge
                    .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
                    .await;
            }
            UiCommand::DeleteScheduledJob(id) => {
                self.scheduled_jobs.retain(|j| j.id != id);
                self.save_schedules_async().await;
                self.bridge
                    .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
                    .await;
            }
            UiCommand::RunScheduledJobNow(id) => {
                if let Some(job) = self.scheduled_jobs.iter().find(|j| j.id == id).cloned() {
                    self.spawn_run_scheduled_job(job);
                }
            }
            UiCommand::ExecutePlanInAgentMode(plan_text) => {
                self.config.agent_mode = crate::config::AgentMode::Agent;
                self.save_config_async().await;
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
                let snippet: String = plan_text.chars().take(4000).collect();
                let exec_prompt = format!(
                    "The plan above is APPROVED. Now switch to Agent execution and implement it step by step, verifying your changes before finishing.\n\nApproved Plan Summary:\n{snippet}"
                );
                self.dispatch_user_prompt(exec_prompt, Vec::new(), true)
                    .await;
            }
            UiCommand::StopSwarm => {
                if let Some(swarm) = self.active_swarm.take() {
                    swarm.stop();
                    self.approvals.clear_all();
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Info,
                            message: "Stopping Swarm workers...".to_owned(),
                        })
                        .await;
                }
            }
            UiCommand::ContinueSwarmOverBudget => {
                if let Some(swarm) = &self.active_swarm {
                    swarm.approve_continue_over_budget();
                }
            }
            UiCommand::PostSwarmBoardMessage(msg) => {
                let clean = msg.trim().to_owned();
                if !clean.is_empty()
                    && let Some(swarm) = &self.active_swarm
                {
                    swarm.post_user_message(clean);
                }
            }
            UiCommand::StartPushToTalk => self.handle_start_push_to_talk().await,
            UiCommand::StopPushToTalk => self.handle_stop_push_to_talk().await,
            UiCommand::ToggleLiveVoice => self.handle_toggle_live_voice().await,
            UiCommand::SetWakeWordStandby(enabled) => {
                self.handle_set_wake_word_standby(enabled).await;
            }
            UiCommand::StartWakeEnrollment => self.handle_start_wake_enrollment().await,
            UiCommand::CancelWakeEnrollment => self.handle_cancel_wake_enrollment().await,
            UiCommand::ClearWakeTemplates => self.handle_clear_wake_templates().await,
            UiCommand::StopVoicePlayback => self.handle_stop_voice_playback().await,
            UiCommand::SpeakMessage(text) => self.handle_speak_message(text).await,
            UiCommand::RefreshAudioDevices => self.spawn_refresh_audio_devices(),
            UiCommand::TestVoiceTts => self.handle_test_voice_tts().await,
            UiCommand::SaveRoutines(mut routines) => {
                sanitize_routines(&mut routines);
                self.routines = routines;
                self.save_routines_async().await;
                self.bridge
                    .emit_async(CoreEvent::RoutinesLoaded(self.routines.clone()))
                    .await;
            }
            UiCommand::RunRoutine(id) => {
                if let Some(routine) = self.routines.iter().find(|r| r.id == id).cloned() {
                    self.trigger_routine_execution(routine, false, false).await;
                }
            }
            UiCommand::RefreshMonitors => self.spawn_refresh_monitors(),
            UiCommand::CaptureDesktopLayout => self.spawn_capture_desktop_layout(),
            UiCommand::PinRoutineScript {
                routine_id,
                step_index,
                path,
            } => {
                self.handle_pin_routine_script(routine_id, step_index, path)
                    .await;
            }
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
            let wake_templates = storage.load_wake_templates();
            let routines = storage.load_routines().routines;
            (cfg, mcp, summaries, wake_templates, routines, quarantined)
        })
        .await;

        let mut quarantined_files = Vec::new();
        if let Ok((cfg, mcp_file, summaries, wake_templates, routines, quarantined)) = loaded {
            self.config = cfg;
            self.summaries = summaries;
            self.wake_templates = wake_templates;
            self.routines = routines;
            if self.active_conversation.turns.is_empty() {
                self.active_conversation.workspace_path = self.config.workspace_path.clone();
            }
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

        self.refresh_memories().await;
        let storage_sched = self.storage.clone();
        if let Ok(sf) = tokio::task::spawn_blocking(move || storage_sched.load_schedules()).await {
            self.scheduled_jobs = sf.jobs;
            self.bridge
                .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
                .await;
        }
        self.bridge
            .emit_async(CoreEvent::RoutinesLoaded(self.routines.clone()))
            .await;
        self.spawn_refresh_monitors();
        self.spawn_refresh_models();
        self.spawn_refresh_workspace_context();
        // Automatically check for updates ONLY on Cloud profiles (zero traffic on On-Prem).
        let is_cloud = self.config.active_profile().is_some_and(|p| p.is_cloud());
        if self.config.auto_check_updates && is_cloud {
            self.spawn_check_updates();
            self.spawn_check_ncx_sdk_update(true);
        } else {
            // Detect local ncx-sdk version offline (zero network traffic on On-Prem).
            self.spawn_check_ncx_sdk_update(false);
        }

        // Only open OS microphone on startup if the user explicitly opted into Wake-Word Standby
        // AND has enrolled offline MFCC templates; default is strictly VoiceState::Off.
        if self.config.voice.wake_word_enabled && !self.wake_templates.templates.is_empty() {
            self.enter_voice_standby().await;
        } else {
            self.emit_voice_status().await;
        }

        // Execute strictly opt-in Startup Routines (respecting `startup_once_per_day` guard).
        let today = today_date_string();
        let due_startup: Vec<JarvisRoutine> = self
            .routines
            .iter()
            .filter(|r| {
                r.enabled
                    && r.trigger.run_on_startup
                    && (!r.trigger.startup_once_per_day
                        || r.last_run_date.as_deref() != Some(today.as_str()))
            })
            .cloned()
            .collect();
        for routine in due_startup {
            self.trigger_routine_execution(routine, false, false).await;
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
        self.dispatch_user_prompt_with_options(
            trimmed,
            attachments,
            from_queue_or_fork,
            None,
            None,
            false,
        )
        .await;
    }

    async fn dispatch_user_prompt_with_media(
        &mut self,
        trimmed: String,
        attachments: Vec<PromptAttachment>,
        from_queue_or_fork: bool,
        forced_media_kind: Option<GeneratedMediaKind>,
    ) {
        self.dispatch_user_prompt_with_options(
            trimmed,
            attachments,
            from_queue_or_fork,
            forced_media_kind,
            None,
            false,
        )
        .await;
    }

    async fn dispatch_user_prompt_with_options(
        &mut self,
        trimmed: String,
        attachments: Vec<PromptAttachment>,
        from_queue_or_fork: bool,
        forced_media_kind: Option<GeneratedMediaKind>,
        max_steps_override: Option<usize>,
        voice_turn: bool,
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

        let active_model = self.models.iter().find(|m| m.id == model_id);
        let supports_system_role = active_model.map(|m| m.supports_system_role).unwrap_or(true);
        let active_model_max_ctx = active_model.and_then(|m| m.effective_context_window());

        if self.active_conversation.workspace_path.is_none() && self.config.workspace_path.is_some()
        {
            self.active_conversation.workspace_path = self.config.workspace_path.clone();
        }

        self.active_conversation
            .push_user_with_attachments(trimmed.clone(), attachments);
        let turn_id = self
            .active_conversation
            .push_assistant(Arc::clone(&model_id));
        let conversation_id = self.active_conversation.id;

        // Immediately reflect the active conversation inside its Project container in the sidebar.
        let live_summary = self.active_conversation.summary();
        if let Some(existing) = self.summaries.iter_mut().find(|s| s.id == live_summary.id) {
            *existing = live_summary;
        } else {
            self.summaries.insert(0, live_summary);
        }
        self.summaries
            .sort_by(|a, b| b.updated_utc.cmp(&a.updated_utc));
        self.bridge
            .emit_async(CoreEvent::ConversationSummaries(self.summaries.clone()))
            .await;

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

        let memory_store = self.storage.memory_store().ok();
        let memory_master_key = self.resolve_memory_master_key(false).await;
        let turn_cancel = self.root_cancel.child_token();

        let recalled_bundle = if self.config.memory.enabled {
            let query_embedding = if self.config.memory.hybrid_embeddings_enabled
                && self
                    .memories
                    .iter()
                    .any(|m| !m.pinned && m.embedding.is_some())
            {
                let clean_q = sanitize_memory_text(&trimmed, 512);
                client
                    .create_embeddings(
                        &self.config.memory.embedding_model,
                        &[clean_q],
                        self.config.inference.privacy_shield,
                        Duration::from_secs(3),
                        &turn_cancel,
                    )
                    .await
                    .ok()
                    .and_then(|mut v| v.pop())
            } else {
                None
            };
            let emb_model = if query_embedding.is_some() {
                Some(self.config.memory.embedding_model.as_str())
            } else {
                None
            };
            let bundle = assemble_turn_memory(
                &self.memories,
                self.trusted_repo_memory_body.as_deref(),
                &trimmed,
                &self.active_conversation.touched_files,
                self.config.memory.budget_preset.pinned_limit_tokens(),
                self.config.memory.budget_preset.recall_limit_tokens(),
                query_embedding.as_deref(),
                emb_model,
            );
            if !bundle.recalled_ids.is_empty()
                && let Some(store_c) = memory_store.clone()
            {
                let ids_c = bundle.recalled_ids.clone();
                let ws_c = self.config.workspace_path.clone();
                let key_c = memory_master_key.clone();
                self.tracker.spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        store_c.record_recall_usage(&ids_c, ws_c.as_deref(), key_c.as_deref())
                    })
                    .await;
                });
            }
            bundle
        } else {
            RecalledMemoryBundle::default()
        };

        let mut effective_inference = self.config.inference.clone();
        if let Some(steps) = max_steps_override {
            effective_inference.max_agent_steps = steps.clamp(1, 30);
        }
        if let Some(cap) = active_model_max_ctx {
            let safe_cap = cap.clamp(crate::config::MIN_NUM_CTX, crate::config::MAX_NUM_CTX);
            if effective_inference.num_ctx > safe_cap {
                effective_inference.num_ctx = safe_cap;
            }
        }

        let turn_cfg = AgentTurnConfig {
            profile_id: self.config.active_profile_id,
            model_id: Arc::clone(&model_id),
            supports_system_role,
            agent_mode: self.config.agent_mode,
            approval_policy: self.config.approval_policy,
            inference: effective_inference,
            workspace_path: self.config.workspace_path.clone(),
            loaded_skills,
            memory_config: self.config.memory.clone(),
            memory_store,
            memory_master_key,
            recalled_bundle,
            available_models: Arc::clone(&self.models),
            generated_media_dir: self.storage.generated_media_dir(),
            forced_media_kind,
            voice_turn,
            jarvis_persona: voice_turn && self.config.voice.jarvis_persona,
        };

        self.active_turn_cancel = Some(turn_cancel.clone());
        self.publish_status().await;

        // If this turn was voice-originated (or Always Speak Replies is enabled), attach a
        // pipelined sentence-by-sentence TTS stream so Jarvis begins speaking on sentence 1.
        if voice_turn || self.config.voice.always_speak_replies {
            self.start_streaming_tts_for_turn(turn_id, client.clone(), voice_turn)
                .await;
        }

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
            SlashCommand::Turbo(explicit) => {
                let enable = explicit.unwrap_or(!self.config.approval_policy.is_turbo());
                self.config.approval_policy = if enable {
                    crate::config::ApprovalPolicy::Turbo
                } else {
                    crate::config::ApprovalPolicy::AutoReadAskMutate
                };
                self.save_config_async().await;
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: if enable {
                            ToastLevel::Warning
                        } else {
                            ToastLevel::Info
                        },
                        message: if enable {
                            "Turbo mode ON — standard edits, MCP tools, and safe shell commands auto-run (high-risk commands & sensitive files still prompt)."
                                .to_owned()
                        } else {
                            "Turbo mode OFF — returned to Auto-Read approval policy.".to_owned()
                        },
                    })
                    .await;
            }
            SlashCommand::Voice(subcmd) => match subcmd.as_deref() {
                None => self.handle_toggle_live_voice().await,
                Some("on" | "start" | "listen" | "live") => {
                    self.start_live_voice_listening(false).await;
                }
                Some("off" | "mute" | "sleep") => {
                    self.voice_followup_rearm = false;
                    self.set_voice_off().await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Info,
                            message: "Voice mode OFF — microphone released.".to_owned(),
                        })
                        .await;
                }
                Some("stop") => {
                    self.handle_stop_voice_playback().await;
                }
                Some("standby" | "wake") => {
                    self.handle_set_wake_word_standby(true).await;
                }
                Some("enroll") => {
                    self.handle_start_wake_enrollment().await;
                }
                Some(other) => {
                    self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Info,
                                message: format!(
                                    "Unknown `/voice {other}` option. Try `/voice`, `/voice on`, `/voice off`, `/voice standby`, `/voice stop`, or `/voice enroll`."
                                ),
                            })
                            .await;
                }
            },
            SlashCommand::Routine(query) => match query {
                None => {
                    self.spawn_refresh_monitors();
                    self.bridge
                        .emit_async(CoreEvent::NavigateToTab("routines"))
                        .await;
                }
                Some(q) => {
                    if let Some(found) = find_routine_by_query(&q, &self.routines).cloned() {
                        self.trigger_routine_execution(found, false, false).await;
                    } else {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Warning,
                                message: format!(
                                    "No Jarvis routine matched `{q}`. Type `/routine` to configure routines."
                                ),
                            })
                            .await;
                    }
                }
            },
            SlashCommand::PlanTask(task) => {
                self.config.agent_mode = crate::config::AgentMode::Plan;
                self.save_config_async().await;
                self.bridge
                    .emit_async(CoreEvent::ConfigUpdated {
                        config: Box::new(self.config.clone()),
                        has_api_key: self.has_api_key,
                    })
                    .await;
                let prompt = format!(
                    "Create a clear, structured, step-by-step implementation plan (read-only analysis — do NOT mutate files yet) for:\n\n{task}\n\nInclude concrete file paths, risks/security checks, and verification steps."
                );
                self.dispatch_user_prompt(prompt, Vec::new(), true).await;
            }
            SlashCommand::Btw(question) => {
                self.spawn_btw_side_query(question).await;
            }
            SlashCommand::Goal(objective) => {
                if self.active_turn_cancel.is_some() {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message:
                                "Wait for the current response to finish before starting /goal."
                                    .to_owned(),
                        })
                        .await;
                    return;
                }
                let prompt = format!(
                    "[GOAL MODE — Persistent Execution]\nDrive this objective all the way to verified completion without stopping early:\n\n{objective}\n\nVerify every step with concrete evidence before concluding."
                );
                self.dispatch_user_prompt_with_options(
                    prompt,
                    Vec::new(),
                    true,
                    None,
                    Some(30),
                    false,
                )
                .await;
            }
            SlashCommand::Schedule { spec, prompt } => {
                self.create_scheduled_job(spec, prompt).await;
            }
            SlashCommand::Automation(goal) => {
                self.bridge
                    .emit_async(CoreEvent::OpenRightPanelTab("context"))
                    .await;
                if let Some(g) = goal {
                    let prompt = format!(
                        "Help me design a scheduled background automation for: {g}\nSuggest the exact `/schedule <duration|\"cron\"> <instruction>` command I should run."
                    );
                    self.dispatch_user_prompt(prompt, Vec::new(), true).await;
                } else {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Info,
                            message: "Opened Scheduled Automations in the right-hand Context panel. Use `/schedule 15m <task>` or `/schedule \"*/30 * * * *\" <task>`."
                                .to_owned(),
                        })
                        .await;
                }
            }
            SlashCommand::Browser(target) => {
                self.bridge
                    .emit_async(CoreEvent::OpenRightPanelTab("web"))
                    .await;
                if let Some(raw) = target {
                    let looks_like_url = raw.starts_with("http://")
                        || raw.starts_with("https://")
                        || (!raw.contains(' ') && raw.contains('.'));
                    if looks_like_url {
                        self.spawn_fetch_web_page(raw);
                    } else {
                        self.spawn_web_search_to_browser_panel(raw);
                    }
                }
            }
            SlashCommand::GrillMe(idea) => {
                let prompt = format!(
                    "[GRILL-ME DESIGN INTERVIEW]\nBefore writing any code or full plan, interview me with 4–6 sharp, concrete, numbered clarifying questions to expose hidden assumptions, edge cases, security boundaries, and trade-offs for:\n\n{idea}"
                );
                self.dispatch_user_prompt(prompt, Vec::new(), true).await;
            }
            SlashCommand::Learn(topic) => {
                let focus = topic
                    .map(|t| format!(" Focus specifically on: {t}."))
                    .unwrap_or_default();
                let mem_note = if self.config.memory.enabled {
                    "Call `memory_save` for each high-signal durable rule/fact (secret-free)."
                } else {
                    "Summarize each rule clearly so the user can save it with `/remember` or enable Persistent Memory."
                };
                let prompt = format!(
                    "[LEARN & DISTILL]\nReflect on our recent conversation, fixes, and workflow discoveries.{focus} Extract concise, reusable lessons, project rules, or skill ideas. {mem_note}"
                );
                self.dispatch_user_prompt(prompt, Vec::new(), true).await;
            }
            SlashCommand::Boost(task) => {
                self.spawn_boost_synthesis(task).await;
            }
            SlashCommand::Swarm(goal) => {
                self.spawn_swarm_run(goal, false).await;
            }
            SlashCommand::Teamwork(project) => {
                self.spawn_swarm_run(project, true).await;
            }
            SlashCommand::OpenPlugins => {
                self.bridge
                    .emit_async(CoreEvent::NavigateToTab("skills"))
                    .await;
            }
            SlashCommand::RunWorkflow { name, input } => {
                self.handle_run_workflow(name, input).await;
            }
            SlashCommand::Clear => {
                self.cancel_active_turn();
                self.active_conversation =
                    Conversation::new_for_workspace(self.config.workspace_path.clone());
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
            SlashCommand::Compact => {
                self.compact_active_conversation().await;
            }
            SlashCommand::Remember { global, note } => {
                let scope = if global || self.config.workspace_path.is_none() {
                    MemoryScope::Global
                } else {
                    MemoryScope::Workspace
                };
                let title: String = note
                    .lines()
                    .next()
                    .unwrap_or("Saved Note")
                    .chars()
                    .take(60)
                    .collect();
                let mut entry =
                    MemoryEntry::new(scope, MemoryCategory::Fact, title, note, Vec::new(), false);
                if self.config.memory.hybrid_embeddings_enabled
                    && let Some(client) = self.client.clone()
                {
                    let input = entry.embedding_input_text();
                    let emb_model = self.config.memory.embedding_model.clone();
                    let cancel = self.root_cancel.child_token();
                    if let Ok(mut vecs) = client
                        .create_embeddings(
                            &emb_model,
                            &[input],
                            self.config.inference.privacy_shield,
                            Duration::from_secs(6),
                            &cancel,
                        )
                        .await
                        && let Some(vec) = vecs.pop()
                    {
                        entry.embedding = Some(vec);
                        entry.embedding_model = Some(emb_model);
                    }
                }
                let storage = self.storage.clone();
                let ws = self.config.workspace_path.clone();
                let key = self.resolve_memory_master_key(true).await;
                let res = tokio::task::spawn_blocking(move || {
                    let store = storage.memory_store()?;
                    store.upsert_entry(entry, ws.as_deref(), key.as_deref())
                })
                .await;
                match res {
                    Ok(Ok(saved)) => {
                        self.refresh_memories().await;
                        let suffix = if self.config.memory.enabled {
                            ""
                        } else {
                            " (Enable Persistent Memory in the Memory tab to inject into chats.)"
                        };
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Success,
                                message: format!(
                                    "Remembered `{}` in {} memory.{suffix}",
                                    saved.title,
                                    saved.scope.label()
                                ),
                            })
                            .await;
                    }
                    Ok(Err(e)) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Failed saving memory: {e}"),
                            })
                            .await;
                    }
                    Err(e) => {
                        self.bridge
                            .emit_async(CoreEvent::Toast {
                                level: ToastLevel::Error,
                                message: format!("Memory task failed: {e}"),
                            })
                            .await;
                    }
                }
            }
            SlashCommand::OpenMemory => {
                self.refresh_memories().await;
                self.bridge
                    .emit_async(CoreEvent::NavigateToTab("memory"))
                    .await;
            }
            SlashCommand::SelectModel(query) => {
                let q = query.to_ascii_lowercase();
                if let Some(found) = self.models.iter().find(|m| {
                    m.id.to_ascii_lowercase().contains(&q)
                        || m.display_name().to_ascii_lowercase().contains(&q)
                }) {
                    let found_id = Arc::clone(&found.id);
                    let found_name = found.display_name().to_owned();
                    let found_max_ctx = found.effective_context_window();
                    self.config.selected_model_id = Some(found_id);
                    let clamped = self.config.clamp_num_ctx_to_model(found_max_ctx);
                    self.save_config_async().await;
                    self.bridge
                        .emit_async(CoreEvent::ConfigUpdated {
                            config: Box::new(self.config.clone()),
                            has_api_key: self.has_api_key,
                        })
                        .await;
                    let msg = match clamped {
                        Some((old_ctx, new_ctx)) => format!(
                            "Switched active model to {found_name} (context window clamped {} → {}).",
                            format_ctx_label(old_ctx),
                            format_ctx_label(new_ctx),
                        ),
                        None => format!("Switched active model to {found_name}."),
                    };
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Success,
                            message: msg,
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
                    "Slash commands: /voice [on|off|standby|stop|enroll] • /turbo [on|off] • /btw <q> • /goal <task> • /plan [task] • /grill-me <idea> • /boost <task> • /swarm <goal> • /teamwork <project> • /browser [url] • /schedule <15m|\"cron\"> <task> • /automation • /learn [topic] • /run-workflow [name] • /compact • /remember <note> • /memory • /plugin • /skills • /mcp • /model <name> • /image <prompt> • /video <prompt> • /agent • /chat • /clear • /stats",
                );
                self.bridge
                    .emit_async(CoreEvent::ConversationLoaded(Box::new(
                        self.active_conversation.clone(),
                    )))
                    .await;
            }
            SlashCommand::GenerateImage(prompt) => {
                if self.active_turn_cancel.is_some() {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message:
                                "Wait for the current response to finish before running /image."
                                    .to_owned(),
                        })
                        .await;
                    return;
                }
                self.dispatch_user_prompt_with_media(
                    prompt,
                    Vec::new(),
                    true,
                    Some(GeneratedMediaKind::Image),
                )
                .await;
            }
            SlashCommand::GenerateVideo(prompt) => {
                if self.active_turn_cancel.is_some() {
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message:
                                "Wait for the current response to finish before running /video."
                                    .to_owned(),
                        })
                        .await;
                    return;
                }
                self.dispatch_user_prompt_with_media(
                    prompt,
                    Vec::new(),
                    true,
                    Some(GeneratedMediaKind::Video),
                )
                .await;
            }
        }
    }

    async fn resolve_memory_master_key(
        &self,
        create_if_encrypting: bool,
    ) -> Option<Zeroizing<[u8; 32]>> {
        let encrypt = self.config.encrypt_local_conversations;
        let vault = Arc::clone(&self.vault);
        tokio::task::spawn_blocking(move || {
            if encrypt && create_if_encrypting {
                get_or_create_local_master_key(vault.as_ref()).ok()
            } else {
                try_get_local_master_key(vault.as_ref()).ok().flatten()
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn auto_persist_memories(&mut self, entries: Vec<MemoryEntry>, emit_toast: bool) {
        if !self.config.memory.enabled || entries.is_empty() {
            return;
        }
        let mut to_save: Vec<MemoryEntry> = Vec::new();
        for mut cand in entries {
            if cand.scope == MemoryScope::Workspace && self.config.workspace_path.is_none() {
                cand.scope = MemoryScope::Global;
            }
            cand.sanitize();
            if cand.content.trim().is_empty() {
                continue;
            }
            let dup = self
                .memories
                .iter()
                .chain(to_save.iter())
                .any(|existing| is_near_duplicate(existing, &cand));
            if !dup {
                to_save.push(cand);
            }
        }
        if to_save.is_empty() {
            return;
        }
        let storage = self.storage.clone();
        let ws = self.config.workspace_path.clone();
        let key = self.resolve_memory_master_key(true).await;
        let saved_count = tokio::task::spawn_blocking(move || -> usize {
            let Ok(store) = storage.memory_store() else {
                return 0;
            };
            let mut count = 0usize;
            for entry in to_save {
                if store
                    .upsert_entry(entry, ws.as_deref(), key.as_deref())
                    .is_ok()
                {
                    count += 1;
                }
            }
            count
        })
        .await
        .unwrap_or(0);

        if saved_count > 0 {
            self.refresh_memories().await;
            if emit_toast {
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Info,
                        message: format!("Saved {saved_count} item(s) to Persistent Memory."),
                    })
                    .await;
            }
        }
    }

    async fn refresh_memories(&mut self) {
        let storage = self.storage.clone();
        let ws = self.config.workspace_path.clone();
        let trusted_repo = self.config.memory.trusted_workspace_memories.clone();
        let key = self.resolve_memory_master_key(false).await;
        let loaded = tokio::task::spawn_blocking(move || {
            let entries = storage
                .memory_store()
                .and_then(|s| s.load_all_active(ws.as_deref(), key.as_deref()))
                .unwrap_or_default();
            let (repo_status, repo_body) = inspect_repo_memory_file(ws.as_deref(), &trusted_repo);
            (entries, repo_status, repo_body)
        })
        .await;

        if let Ok((entries, repo_status, repo_body)) = loaded {
            let stats = MemoryStats::from_entries(&entries);
            self.memories = entries.clone();
            self.repo_memory_status = repo_status.clone();
            self.trusted_repo_memory_body = repo_body;
            self.bridge
                .emit_async(CoreEvent::MemoriesLoaded {
                    entries,
                    repo_status,
                    stats,
                })
                .await;
        }
    }

    async fn reencrypt_memories_for_current_policy(&mut self) {
        let storage = self.storage.clone();
        let ws = self.config.workspace_path.clone();
        let read_key = self.resolve_memory_master_key(false).await;
        let write_key = if self.config.encrypt_local_conversations {
            self.resolve_memory_master_key(true).await
        } else {
            None
        };
        let _ = tokio::task::spawn_blocking(move || -> Result<()> {
            let store = storage.memory_store()?;
            let global = store.load_scope(MemoryScope::Global, None, read_key.as_deref())?;
            if !global.is_empty() {
                store.save_scope(MemoryScope::Global, None, &global, write_key.as_deref())?;
            }
            if let Some(w) = ws.as_deref() {
                let ws_mem =
                    store.load_scope(MemoryScope::Workspace, Some(w), read_key.as_deref())?;
                if !ws_mem.is_empty() {
                    store.save_scope(
                        MemoryScope::Workspace,
                        Some(w),
                        &ws_mem,
                        write_key.as_deref(),
                    )?;
                }
            }
            Ok(())
        })
        .await;
    }

    async fn compact_active_conversation(&mut self) {
        let (removed, distilled) = self.active_conversation.compact_with_distill();
        self.persist_active_conversation().await;

        let mut distilled_saved = false;
        if removed > 0
            && self.config.memory.enabled
            && let Some((title, notes)) = distilled
        {
            let scope = if self.config.workspace_path.is_some() {
                MemoryScope::Workspace
            } else {
                MemoryScope::Global
            };
            let entry = MemoryEntry::new(
                scope,
                MemoryCategory::Decision,
                title,
                notes,
                vec!["compacted".to_owned()],
                false,
            );
            let storage = self.storage.clone();
            let ws = self.config.workspace_path.clone();
            let key = self.resolve_memory_master_key(true).await;
            if let Ok(Ok(_)) = tokio::task::spawn_blocking(move || {
                let store = storage.memory_store()?;
                store.upsert_entry(entry, ws.as_deref(), key.as_deref())
            })
            .await
            {
                distilled_saved = true;
                self.refresh_memories().await;
            }
        }

        self.bridge
            .emit_async(CoreEvent::ConversationLoaded(Box::new(
                self.active_conversation.clone(),
            )))
            .await;
        self.bridge
            .emit_async(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: if removed > 0 && distilled_saved {
                    format!(
                        "Compacted {removed} earlier turns and saved key takeaways to Persistent Memory."
                    )
                } else if removed > 0 {
                    format!("Compacted {removed} earlier turns to reclaim memory & context.")
                } else {
                    "Conversation is already compact.".to_owned()
                },
            })
            .await;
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

    async fn spawn_swarm_run(&mut self, goal: String, teamwork_preset: bool) {
        self.bridge
            .emit_async(CoreEvent::OpenRightPanelTab("swarm"))
            .await;

        if self.active_swarm.is_some() || self.active_turn_cancel.is_some() {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Wait for the active run or Swarm to finish (or stop it first)."
                        .to_owned(),
                })
                .await;
            return;
        }
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Active NCX profile is not ready. Configure it in Settings."
                        .to_owned(),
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

        let prefix = if teamwork_preset {
            "/teamwork"
        } else {
            "/swarm"
        };
        let display_prompt = format!("{prefix} {goal}");
        self.active_conversation.push_user(display_prompt.clone());
        let turn_id = self
            .active_conversation
            .push_assistant(Arc::clone(&model_id));
        let conversation_id = self.active_conversation.id;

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

        let ws_files_preview = if let Some(ws) = self.config.workspace_path.clone() {
            tokio::task::spawn_blocking(move || list_workspace_files(&ws, 60))
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let run_id = Uuid::new_v4();
        let swarm_cancel = self.root_cancel.child_token();
        let control = Arc::new(SwarmControlHandle::new(run_id, swarm_cancel.clone()));
        self.active_swarm = Some(Arc::clone(&control));
        self.active_turn_cancel = Some(swarm_cancel);
        self.publish_status().await;

        self.bridge
            .emit_async(CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id: Arc::clone(&model_id),
                queued_user_prompt: Some(display_prompt),
            })
            .await;

        let memory_store = self.storage.memory_store().ok();
        let memory_master_key = self.resolve_memory_master_key(false).await;
        let launch = SwarmLaunchRequest {
            run_id,
            goal,
            teamwork_preset,
            profile_id: self.config.active_profile_id,
            active_model_id: model_id,
            available_models: Arc::clone(&self.models),
            swarm_config: self.config.swarm.clone(),
            inference: self.config.inference.clone(),
            approval_policy: self.config.approval_policy,
            workspace_path: self.config.workspace_path.clone(),
            workspace_files_preview: ws_files_preview,
            loaded_skills,
            memory_config: self.config.memory.clone(),
            memory_store,
            memory_master_key,
            generated_media_dir: self.storage.generated_media_dir(),
        };

        let mcp = Arc::clone(&self.mcp);
        let approvals = Arc::clone(&self.approvals);
        let session_approved = Arc::clone(&self.session_approved_tools);
        let checkpoints = Arc::clone(&self.checkpoints);
        let parent_sink: Arc<dyn AgentEventSink> =
            Arc::clone(&self.bridge) as Arc<dyn AgentEventSink>;
        let bridge_cb = Arc::clone(&self.bridge);
        let on_update: crate::swarm::SwarmEventCallback = Arc::new(move |snap| {
            bridge_cb.emit(CoreEvent::SwarmUpdated(Box::new(snap)));
        });
        let internal_tx = self.internal_tx.clone();

        self.tracker.spawn(async move {
            let res = SwarmOrchestrator::run(
                launch,
                control,
                client,
                mcp,
                approvals,
                session_approved,
                checkpoints,
                parent_sink,
                on_update,
            )
            .await
            .map(Box::new)
            .map_err(|e| e.to_string());

            let _ = internal_tx
                .send(InternalEvent::SwarmCompleted {
                    conversation_id,
                    turn_id,
                    result: res,
                })
                .await;
        });
    }

    async fn save_schedules_async(&self) {
        let storage = self.storage.clone();
        let file = SchedulesFile {
            schema_version: CURRENT_SCHEMA_VERSION,
            jobs: self.scheduled_jobs.clone(),
        };
        let _ = tokio::task::spawn_blocking(move || storage.save_schedules(&file)).await;
    }

    async fn create_scheduled_job(&mut self, spec: String, prompt: String) {
        if self.scheduled_jobs.len() >= MAX_SCHEDULED_JOBS {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: format!(
                        "Schedule limit reached ({MAX_SCHEDULED_JOBS} jobs). Delete an old schedule first."
                    ),
                })
                .await;
            return;
        }
        let now = jiff::Timestamp::now();
        match ScheduledJob::from_spec(&spec, &prompt, now) {
            Ok(job) => {
                let label = job.schedule.display_label();
                let name = job.name.clone();
                self.scheduled_jobs.push(job);
                self.save_schedules_async().await;
                self.bridge
                    .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
                    .await;
                self.bridge
                    .emit_async(CoreEvent::OpenRightPanelTab("context"))
                    .await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Success,
                        message: format!("Scheduled `{name}` ({label})."),
                    })
                    .await;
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

    async fn poll_due_schedules(&mut self) {
        if self.scheduled_jobs.is_empty() || self.client.is_none() {
            return;
        }
        let now = jiff::Timestamp::now();
        let bucket = now.as_second() / 60;
        let mut due_jobs = Vec::new();
        for job in &mut self.scheduled_jobs {
            if job.is_due_at(now) {
                job.last_fired_minute_bucket = Some(bucket);
                job.run_count = job.run_count.saturating_add(1);
                due_jobs.push(job.clone());
            }
        }
        if due_jobs.is_empty() {
            return;
        }
        self.save_schedules_async().await;
        self.bridge
            .emit_async(CoreEvent::ScheduledJobsUpdated(self.scheduled_jobs.clone()))
            .await;
        for job in due_jobs {
            self.spawn_run_scheduled_job(job);
        }
    }

    fn spawn_run_scheduled_job(&self, job: ScheduledJob) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let model_id: Arc<str> = self
            .config
            .selected_model_id
            .clone()
            .or_else(|| self.models.first().map(|m| Arc::clone(&m.id)))
            .unwrap_or_else(|| Arc::from("Qwen/Qwen4-35B-A3B"));
        let shield = self.config.inference.privacy_shield;
        let cancel = self.root_cancel.child_token();
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            let messages = vec![
                ChatMessage::system(
                    "You are executing a scheduled NCX-Agent background automation in read-only safety mode. Be concise, factual, and actionable.",
                ),
                ChatMessage::user(job.prompt.clone()),
            ];
            let res = run_one_shot_completion(&client, &model_id, messages, shield, &cancel)
                .await
                .map_err(|e| e.to_string());
            let _ = internal_tx
                .send(InternalEvent::ScheduledJobFinished {
                    job_id: job.id,
                    job_name: job.name,
                    result: res,
                })
                .await;
        });
    }

    async fn spawn_btw_side_query(&self, question: String) {
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Configure an NCX profile before using /btw.".to_owned(),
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
        let shield = self.config.inference.privacy_shield;
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        bridge
            .emit_async(CoreEvent::BtwAnswerStarted {
                question: question.clone(),
            })
            .await;

        self.tracker.spawn(async move {
            let messages = vec![
                ChatMessage::system(
                    "You are answering a quick `/btw` side question inside NCX-Agent without interrupting the user's main session. Give a direct, concise answer.",
                ),
                ChatMessage::user(question.clone()),
            ];
            let answer = run_one_shot_completion(&client, &model_id, messages, shield, &cancel)
                .await
                .map_err(|e| e.to_string());
            bridge
                .emit_async(CoreEvent::BtwAnswerFinished { question, answer })
                .await;
        });
    }

    async fn spawn_boost_synthesis(&mut self, task: String) {
        if self.active_turn_cancel.is_some() {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Wait for the current response to finish before running /boost."
                        .to_owned(),
                })
                .await;
            return;
        }
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Active NCX profile is not ready.".to_owned(),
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
        let shield = self.config.inference.privacy_shield;
        let display_prompt = format!("/boost {task}");
        self.active_conversation.push_user(display_prompt.clone());
        let turn_id = self
            .active_conversation
            .push_assistant(Arc::clone(&model_id));
        let conversation_id = self.active_conversation.id;
        let turn_cancel = self.root_cancel.child_token();
        self.active_turn_cancel = Some(turn_cancel.clone());
        self.publish_status().await;

        self.bridge
            .emit_async(CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id: Arc::clone(&model_id),
                queued_user_prompt: Some(display_prompt),
            })
            .await;

        let bridge = Arc::clone(&self.bridge);
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            bridge.emit(CoreEvent::StreamDelta {
                turn_id,
                content: String::new(),
                reasoning: "Running 3 parallel Boost perspectives (Architect, Security/Edge-Case Auditor, Pragmatic Implementer)...\n".to_owned(),
            });

            let p_arch = run_one_shot_completion(
                &client,
                &model_id,
                vec![
                    ChatMessage::system(
                        "Role: Principal Software Architect. Provide a concise, high-signal architectural approach, key abstractions, and trade-offs.",
                    ),
                    ChatMessage::user(task.clone()),
                ],
                shield,
                &turn_cancel,
            );
            let p_sec = run_one_shot_completion(
                &client,
                &model_id,
                vec![
                    ChatMessage::system(
                        "Role: Security & Reliability Auditor. Identify concrete failure modes, edge cases, RCE/SSRF/injection risks, and mandatory invariants.",
                    ),
                    ChatMessage::user(task.clone()),
                ],
                shield,
                &turn_cancel,
            );
            let p_impl = run_one_shot_completion(
                &client,
                &model_id,
                vec![
                    ChatMessage::system(
                        "Role: Pragmatic Staff Engineer. Give the minimal, cleanest implementation steps and verification tests.",
                    ),
                    ChatMessage::user(task.clone()),
                ],
                shield,
                &turn_cancel,
            );

            let (r_arch, r_sec, r_impl) = tokio::join!(p_arch, p_sec, p_impl);
            let synth_input = format!(
                "Task:\n{task}\n\n--- Architect Perspective ---\n{}\n\n--- Security & Edge-Case Perspective ---\n{}\n\n--- Pragmatic Implementation Perspective ---\n{}",
                r_arch.unwrap_or_else(|e| format!("(unavailable: {e})")),
                r_sec.unwrap_or_else(|e| format!("(unavailable: {e})")),
                r_impl.unwrap_or_else(|e| format!("(unavailable: {e})")),
            );
            let final_res = run_one_shot_completion(
                &client,
                &model_id,
                vec![
                    ChatMessage::system(
                        "Synthesize the three specialist perspectives below into one clear, unified, decisive engineering answer with concrete steps and verification checks.",
                    ),
                    ChatMessage::user(synth_input),
                ],
                shield,
                &turn_cancel,
            )
            .await
            .map_err(|e| e.to_string());

            let _ = internal_tx
                .send(InternalEvent::SynthesisFinished {
                    conversation_id,
                    turn_id,
                    result: final_res,
                })
                .await;
        });
    }

    async fn handle_run_workflow(&mut self, name: Option<String>, input: String) {
        let global_dir = self.storage.global_workflows_dir();
        let ws = self.config.workspace_path.clone();
        let discovered =
            tokio::task::spawn_blocking(move || discover_workflows(&global_dir, ws.as_deref()))
                .await
                .unwrap_or_default();

        let Some(target_slug) = name.filter(|s| !s.is_empty()) else {
            let listing = if discovered.is_empty() {
                "No declarative workflows found yet. Place JSON files in `.ncx-agent/workflows/<slug>.json` (schema: `{\"name\", \"description\", \"mode\": \"pipeline\"|\"parallel\", \"steps\": [{\"name\", \"prompt\"}]}`), then run `/run-workflow <slug> [input]`.".to_owned()
            } else {
                let items: Vec<String> = discovered
                    .iter()
                    .map(|w| {
                        format!(
                            "- `{}` ({:?}, {} step(s)) — {}",
                            w.slug,
                            w.spec.mode,
                            w.spec.steps.len(),
                            w.spec.description
                        )
                    })
                    .collect();
                format!(
                    "Available workflows (`/run-workflow <slug> [input]`):\n{}",
                    items.join("\n")
                )
            };
            self.active_conversation.push_notice(listing);
            self.bridge
                .emit_async(CoreEvent::ConversationLoaded(Box::new(
                    self.active_conversation.clone(),
                )))
                .await;
            return;
        };

        let Some(wf) = discovered
            .into_iter()
            .find(|w| w.slug.eq_ignore_ascii_case(&target_slug))
        else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: format!(
                        "Workflow `{target_slug}` not found in .ncx-agent/workflows/."
                    ),
                })
                .await;
            return;
        };

        if self.active_turn_cancel.is_some() {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Wait for the active response to finish before running a workflow."
                        .to_owned(),
                })
                .await;
            return;
        }
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Error,
                    message: "Active NCX profile is not ready.".to_owned(),
                })
                .await;
            return;
        };

        let default_model: Arc<str> = self
            .config
            .selected_model_id
            .clone()
            .or_else(|| self.models.first().map(|m| Arc::clone(&m.id)))
            .unwrap_or_else(|| Arc::from("Qwen/Qwen4-35B-A3B"));
        let shield = self.config.inference.privacy_shield;
        let max_workers = self.config.swarm.max_concurrent_workers.clamp(1, 8);
        let display_prompt = if input.is_empty() {
            format!("/run-workflow {}", wf.slug)
        } else {
            format!("/run-workflow {} {}", wf.slug, input)
        };
        self.active_conversation.push_user(display_prompt.clone());
        let turn_id = self
            .active_conversation
            .push_assistant(Arc::clone(&default_model));
        let conversation_id = self.active_conversation.id;
        let turn_cancel = self.root_cancel.child_token();
        self.active_turn_cancel = Some(turn_cancel.clone());
        self.publish_status().await;

        self.bridge
            .emit_async(CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id: Arc::clone(&default_model),
                queued_user_prompt: Some(display_prompt),
            })
            .await;

        let bridge = Arc::clone(&self.bridge);
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            let outcome: std::result::Result<String, String> = match wf.spec.mode {
                WorkflowMode::Pipeline => {
                    let mut prev = String::new();
                    let mut sections = Vec::new();
                    let mut failed = None;
                    for (idx, step) in wf.spec.steps.iter().enumerate() {
                        bridge.emit(CoreEvent::StreamDelta {
                            turn_id,
                            content: String::new(),
                            reasoning: format!(
                                "Workflow `{}` — Step {}/{}: {}...\n",
                                wf.spec.name,
                                idx + 1,
                                wf.spec.steps.len(),
                                step.name
                            ),
                        });
                        let step_model = step
                            .model
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or(&default_model);
                        let rendered = render_step_prompt(&step.prompt, &input, &prev);
                        match run_one_shot_completion(
                            &client,
                            step_model,
                            vec![
                                ChatMessage::system(
                                    "You are executing one step of a declarative NCX-Agent workflow. Follow the step instructions precisely.",
                                ),
                                ChatMessage::user(rendered),
                            ],
                            shield,
                            &turn_cancel,
                        )
                        .await
                        {
                            Ok(out) => {
                                sections.push(format!("### Step {}: {}\n\n{}", idx + 1, step.name, out));
                                prev = out;
                            }
                            Err(e) => {
                                failed = Some(format!("Step `{}` failed: {e}", step.name));
                                break;
                            }
                        }
                    }
                    match failed {
                        Some(err) => Err(err),
                        None => Ok(sections.join("\n\n---\n\n")),
                    }
                }
                WorkflowMode::Parallel => {
                    bridge.emit(CoreEvent::StreamDelta {
                        turn_id,
                        content: String::new(),
                        reasoning: format!(
                            "Running {} parallel steps for workflow `{}` (concurrency cap {max_workers})...\n",
                            wf.spec.steps.len(),
                            wf.spec.name
                        ),
                    });
                    let sem = Arc::new(tokio::sync::Semaphore::new(max_workers));
                    let mut handles = Vec::new();
                    for (idx, step) in wf.spec.steps.into_iter().enumerate() {
                        let sem_c = Arc::clone(&sem);
                        let client_c = client.clone();
                        let model_c = step
                            .model
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| default_model.to_string());
                        let input_c = input.clone();
                        let cancel_c = turn_cancel.child_token();
                        handles.push(tokio::spawn(async move {
                            let Ok(_permit) = sem_c.acquire_owned().await else {
                                return (idx, step.name, Err("semaphore closed".to_owned()));
                            };
                            let rendered = render_step_prompt(&step.prompt, &input_c, "");
                            let r = run_one_shot_completion(
                                &client_c,
                                &model_c,
                                vec![
                                    ChatMessage::system(
                                        "You are executing one parallel branch of a declarative NCX-Agent workflow.",
                                    ),
                                    ChatMessage::user(rendered),
                                ],
                                shield,
                                &cancel_c,
                            )
                            .await
                            .map_err(|e| e.to_string());
                            (idx, step.name, r)
                        }));
                    }
                    let mut results = Vec::new();
                    for h in handles {
                        if let Ok((idx, name, r)) = h.await {
                            let body = r.unwrap_or_else(|e| format!("*Failed: {e}*"));
                            results.push((idx, format!("### {name}\n\n{body}")));
                        }
                    }
                    results.sort_by_key(|(idx, _)| *idx);
                    let joined: Vec<String> = results.into_iter().map(|(_, s)| s).collect();
                    Ok(joined.join("\n\n---\n\n"))
                }
            };
            let _ = internal_tx
                .send(InternalEvent::SynthesisFinished {
                    conversation_id,
                    turn_id,
                    result: outcome,
                })
                .await;
        });
    }

    fn spawn_fetch_web_page(&self, url: String) {
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = fetch_public_web_page(&url, 14_000, &cancel)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::WebPageLoaded(res)).await;
        });
    }

    fn spawn_web_search_to_browser_panel(&self, query: String) {
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = run_public_web_search(&query, 6, &cancel)
                .await
                .map(|body| WebPageSnapshot {
                    url: format!("search://{query}"),
                    status: 200,
                    content_type: "text/markdown".to_owned(),
                    title: Some(format!("Web Search: {query}")),
                    description: Some(
                        "Public knowledge search via DuckDuckGo & Wikipedia".to_owned(),
                    ),
                    body,
                    links: Vec::new(),
                    fetched_utc: jiff::Timestamp::now().to_string(),
                })
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::WebPageLoaded(res)).await;
        });
    }

    fn spawn_preview_workspace_file(&self, rel_path: String) {
        let Some(ws) = self.config.workspace_path.clone() else {
            self.bridge.emit(CoreEvent::WorkspaceFilePreviewLoaded {
                rel_path,
                result: Err("No active workspace open.".to_owned()),
            });
            return;
        };
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let rel_c = rel_path.clone();
            let res = tokio::task::spawn_blocking(move || read_workspace_file_preview(&ws, &rel_c))
                .await
                .map_err(|e| format!("Preview task failed: {e}"))
                .and_then(|r| r.map_err(|e| e.to_string()));
            bridge
                .emit_async(CoreEvent::WorkspaceFilePreviewLoaded {
                    rel_path,
                    result: res,
                })
                .await;
        });
    }

    fn spawn_refresh_workspace_diff(&self) {
        let Some(ws) = self.config.workspace_path.clone() else {
            self.bridge.emit(CoreEvent::WorkspaceDiffLoaded(Err(
                "No active workspace folder selected.".to_owned(),
            )));
            return;
        };
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let res = inspect_workspace_git_diff(&ws)
                .await
                .map_err(|e| e.to_string());
            bridge.emit_async(CoreEvent::WorkspaceDiffLoaded(res)).await;
        });
    }

    fn spawn_check_ncx_sdk_update(&self, allow_network: bool) {
        let is_cloud = self.config.active_profile().is_some_and(|p| p.is_cloud());
        let cancel = self.root_cancel.child_token();
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let status = check_ncx_sdk_update(is_cloud, allow_network, &cancel).await;
            bridge
                .emit_async(CoreEvent::NcxSdkStatusUpdated(status))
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

    async fn switch_active_workspace(&mut self, folder: PathBuf) {
        let target_key = normalize_workspace_key(&folder);
        let already_active = self
            .config
            .workspace_path
            .as_ref()
            .is_some_and(|cur| normalize_workspace_key(cur) == target_key);
        if already_active {
            return;
        }
        self.config.workspace_path = Some(folder.clone());
        self.config
            .recent_workspaces
            .retain(|p| normalize_workspace_key(p) != target_key);
        self.config.recent_workspaces.insert(0, folder);
        self.config.recent_workspaces.truncate(12);
        self.save_config_async().await;
        self.refresh_skills().await;
        self.refresh_memories().await;
        self.spawn_refresh_workspace_context();
        self.bridge
            .emit_async(CoreEvent::ConfigUpdated {
                config: Box::new(self.config.clone()),
                has_api_key: self.has_api_key,
            })
            .await;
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

    // -------------------------------------------------------------------------
    // Hands-Free Voice Input & Output ("Jarvis Mode")
    // -------------------------------------------------------------------------

    fn voice_status_snapshot(&self) -> VoiceStatusSnapshot {
        VoiceStatusSnapshot {
            state: self.voice_state.clone(),
            audio_level: if self.voice_state.is_mic_open() {
                self.voice_level
            } else {
                0.0
            },
            enrolled_count: self.wake_templates.templates.len(),
            wake_phrase_label: self.config.voice.primary_wake_phrase_label(),
            push_to_talk_active: self.voice_push_to_talk,
            last_error: self.voice_last_error.clone(),
        }
    }

    async fn emit_voice_status(&self) {
        self.bridge
            .set_voice_session_active(self.voice_state.is_active_session());
        self.bridge
            .emit_async(CoreEvent::VoiceStatusUpdated(self.voice_status_snapshot()))
            .await;
    }

    fn can_run_standby(&self) -> bool {
        self.config.voice.wake_word_enabled && !self.wake_templates.templates.is_empty()
    }

    fn greeting_cache_key(&self) -> String {
        format!(
            "{}|{}|{:.2}",
            self.config.voice.tts_model, self.config.voice.tts_voice, self.config.voice.tts_speed
        )
    }

    async fn apply_voice_config_changes(&mut self, prev: &crate::config::VoiceConfig) {
        let tts_changed = prev.tts_model != self.config.voice.tts_model
            || prev.tts_voice != self.config.voice.tts_voice
            || (prev.tts_speed - self.config.voice.tts_speed).abs() > 0.005;
        if tts_changed {
            self.cached_wake_greeting = None;
        }

        if prev.headphone_barge_in != self.config.voice.headphone_barge_in {
            self.voice_capture
                .set_barge_in(self.config.voice.headphone_barge_in);
        }

        if (prev.vad_sensitivity - self.config.voice.vad_sensitivity).abs() > 0.005
            || prev.silence_timeout_ms != self.config.voice.silence_timeout_ms
        {
            self.voice_capture
                .update_vad(self.config.voice.vad_config());
        }

        if prev.input_device_name != self.config.voice.input_device_name
            && self.voice_state.is_mic_open()
        {
            let muted = matches!(
                self.voice_state,
                VoiceState::Speaking | VoiceState::Transcribing
            );
            self.voice_capture.start(
                self.config.voice.input_device_name.clone(),
                self.config.voice.vad_config(),
                muted,
                self.config.voice.headphone_barge_in,
            );
        }

        if prev.wake_word_enabled != self.config.voice.wake_word_enabled {
            if self.config.voice.wake_word_enabled {
                if self.wake_templates.templates.is_empty() {
                    self.config.voice.wake_word_enabled = false;
                    self.save_config_async().await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Warning,
                            message: "Record 3 quick samples of 'Hi Jarvis' in Settings -> Voice & Audio before enabling Wake-Word Standby.".to_owned(),
                        })
                        .await;
                } else if self.voice_state == VoiceState::Off {
                    self.enter_voice_standby().await;
                }
            } else if self.voice_state == VoiceState::Standby {
                self.set_voice_off().await;
            }
        } else {
            self.emit_voice_status().await;
        }
    }

    async fn set_voice_off(&mut self) {
        self.voice_stt_generation = self.voice_stt_generation.wrapping_add(1);
        self.stop_voice_playback_only(false).await;
        self.voice_capture.stop();
        self.voice_state = VoiceState::Off;
        self.voice_level = 0.0;
        self.voice_push_to_talk = false;
        self.voice_followup_rearm = false;
        self.voice_rearm_at = None;
        self.voice_idle_deadline = None;
        self.enrollment_samples.clear();
        self.emit_voice_status().await;
    }

    async fn enter_voice_standby(&mut self) {
        self.voice_push_to_talk = false;
        self.voice_followup_rearm = false;
        self.voice_rearm_at = None;
        self.voice_idle_deadline = None;
        self.voice_last_error = None;
        self.voice_state = VoiceState::Standby;
        self.voice_capture.start(
            self.config.voice.input_device_name.clone(),
            self.config.voice.vad_config(),
            false,
            self.config.voice.headphone_barge_in,
        );
        self.emit_voice_status().await;
    }

    async fn start_live_voice_listening(&mut self, push_to_talk: bool) {
        self.stop_voice_playback_only(false).await;
        self.voice_last_error = None;
        self.voice_push_to_talk = push_to_talk;
        self.voice_followup_rearm = !push_to_talk;
        self.voice_rearm_at = None;
        self.voice_idle_deadline = if push_to_talk {
            None
        } else {
            Some(
                tokio::time::Instant::now()
                    + Duration::from_secs(u64::from(self.config.voice.followup_window_secs)),
            )
        };
        self.voice_state = VoiceState::Listening;
        if !push_to_talk && self.config.voice.chimes_enabled {
            self.voice_playback.play_chime(
                ChimeKind::Wake,
                self.config.voice.output_device_name.clone(),
                false,
            );
        }
        self.voice_capture.start(
            self.config.voice.input_device_name.clone(),
            self.config.voice.vad_config(),
            false,
            self.config.voice.headphone_barge_in,
        );
        self.emit_voice_status().await;
    }

    async fn handle_start_push_to_talk(&mut self) {
        if self.voice_push_to_talk && self.voice_state == VoiceState::Listening {
            self.handle_stop_push_to_talk().await;
            return;
        }
        self.start_live_voice_listening(true).await;
    }

    async fn handle_stop_push_to_talk(&mut self) {
        if !self.voice_push_to_talk {
            return;
        }
        self.voice_push_to_talk = false;
        self.voice_capture.force_flush();
        // If capture has no buffered audio to flush, gracefully step back immediately.
        if self.voice_state == VoiceState::Listening {
            if self.can_run_standby() {
                self.enter_voice_standby().await;
            } else {
                self.set_voice_off().await;
            }
        }
    }

    async fn handle_toggle_live_voice(&mut self) {
        match self.voice_state {
            VoiceState::Off | VoiceState::Standby => {
                self.start_live_voice_listening(false).await;
            }
            VoiceState::Enrolling { .. } => {
                self.handle_cancel_wake_enrollment().await;
            }
            VoiceState::Listening | VoiceState::Transcribing | VoiceState::Speaking => {
                let was_active = self.voice_state.is_active_session();
                self.voice_followup_rearm = false;
                self.voice_push_to_talk = false;
                self.voice_rearm_at = None;
                self.voice_idle_deadline = None;
                self.stop_voice_playback_only(false).await;
                if was_active && self.config.voice.chimes_enabled {
                    self.voice_playback.play_chime(
                        ChimeKind::Sleep,
                        self.config.voice.output_device_name.clone(),
                        false,
                    );
                }
                if self.can_run_standby() {
                    self.enter_voice_standby().await;
                } else {
                    self.set_voice_off().await;
                }
            }
        }
    }

    async fn handle_set_wake_word_standby(&mut self, enabled: bool) {
        if enabled && self.wake_templates.templates.is_empty() {
            self.config.voice.wake_word_enabled = false;
            self.save_config_async().await;
            self.bridge
                .emit_async(CoreEvent::ConfigUpdated {
                    config: Box::new(self.config.clone()),
                    has_api_key: self.has_api_key,
                })
                .await;
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Enroll 3 quick samples of 'Hi Jarvis' in Settings -> Voice & Audio first to activate offline Wake-Word Standby.".to_owned(),
                })
                .await;
            self.emit_voice_status().await;
            return;
        }

        self.config.voice.wake_word_enabled = enabled;
        self.save_config_async().await;
        self.bridge
            .emit_async(CoreEvent::ConfigUpdated {
                config: Box::new(self.config.clone()),
                has_api_key: self.has_api_key,
            })
            .await;

        if enabled {
            if self.voice_state == VoiceState::Off {
                self.enter_voice_standby().await;
            } else {
                self.emit_voice_status().await;
            }
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Success,
                    message: format!(
                        "Offline Wake-Word Standby ON — say \"{}\" anytime (0 network traffic until matched).",
                        self.config.voice.primary_wake_phrase_label()
                    ),
                })
                .await;
        } else {
            if self.voice_state == VoiceState::Standby {
                self.set_voice_off().await;
            } else {
                self.emit_voice_status().await;
            }
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Info,
                    message: "Wake-Word Standby OFF.".to_owned(),
                })
                .await;
        }
    }

    async fn handle_start_wake_enrollment(&mut self) {
        self.stop_voice_playback_only(false).await;
        self.voice_last_error = None;
        self.voice_push_to_talk = false;
        self.voice_followup_rearm = false;
        self.voice_rearm_at = None;
        self.voice_idle_deadline = None;
        self.enrollment_samples.clear();
        self.voice_state = VoiceState::Enrolling {
            recorded: 0,
            target: WAKE_ENROLLMENT_TARGET,
        };
        let enroll_vad = VadConfig {
            sensitivity: self.config.voice.vad_sensitivity.clamp(0.25, 1.0),
            silence_timeout_ms: 650,
            max_utterance_ms: 4_000,
        };
        self.voice_capture.start(
            self.config.voice.input_device_name.clone(),
            enroll_vad,
            false,
            false,
        );
        self.emit_voice_status().await;
        self.bridge
            .emit_async(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: format!(
                    "Say \"{}\" clearly 3 times (pause ~1 second between each sample).",
                    self.config.voice.primary_wake_phrase_label()
                ),
            })
            .await;
    }

    async fn handle_cancel_wake_enrollment(&mut self) {
        self.enrollment_samples.clear();
        if self.can_run_standby() {
            self.enter_voice_standby().await;
        } else {
            self.set_voice_off().await;
        }
    }

    async fn handle_clear_wake_templates(&mut self) {
        self.wake_templates.templates.clear();
        self.enrollment_samples.clear();
        self.config.voice.wake_word_enabled = false;
        let storage = self.storage.clone();
        let empty = self.wake_templates.clone();
        let _ = tokio::task::spawn_blocking(move || storage.save_wake_templates(&empty)).await;
        self.save_config_async().await;
        self.bridge
            .emit_async(CoreEvent::ConfigUpdated {
                config: Box::new(self.config.clone()),
                has_api_key: self.has_api_key,
            })
            .await;
        if matches!(
            self.voice_state,
            VoiceState::Standby | VoiceState::Enrolling { .. }
        ) {
            self.set_voice_off().await;
        } else {
            self.emit_voice_status().await;
        }
        self.bridge
            .emit_async(CoreEvent::Toast {
                level: ToastLevel::Info,
                message: "Cleared offline wake-word MFCC templates.".to_owned(),
            })
            .await;
    }

    async fn stop_voice_playback_only(&mut self, rearm_if_session: bool) {
        self.voice_tts_generation = self.voice_tts_generation.wrapping_add(1);
        self.voice_tts_in_flight = false;
        self.bridge.clear_tts_stream();
        if let Some(cancel) = self.voice_tts_cancel.take() {
            cancel.cancel();
        }
        self.voice_playback.stop_immediately();
        self.voice_rearm_at = None;
        if rearm_if_session && self.voice_followup_rearm {
            self.voice_state = VoiceState::Listening;
            self.voice_capture.set_muted_for_tts(false);
            self.voice_idle_deadline = Some(
                tokio::time::Instant::now()
                    + Duration::from_secs(u64::from(self.config.voice.followup_window_secs)),
            );
            self.emit_voice_status().await;
        }
    }

    async fn handle_stop_voice_playback(&mut self) {
        if self.voice_state == VoiceState::Speaking {
            if self.voice_followup_rearm {
                self.stop_voice_playback_only(true).await;
            } else {
                self.stop_voice_playback_only(false).await;
                if self.can_run_standby() {
                    self.enter_voice_standby().await;
                } else {
                    self.set_voice_off().await;
                }
            }
        } else {
            self.stop_voice_playback_only(false).await;
        }
    }

    async fn handle_speak_message(&mut self, text: String) {
        if SpeechChunker::chunk_full_text(&text).is_empty() {
            return;
        }
        let Some(client) = self.client.clone() else {
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: "Configure an NCX profile before using Voice playback.".to_owned(),
                })
                .await;
            return;
        };
        self.stop_voice_playback_only(false).await;
        self.voice_tts_generation = self.voice_tts_generation.wrapping_add(1);
        let generation = self.voice_tts_generation;
        let cancel = self.root_cancel.child_token();
        self.voice_tts_cancel = Some(cancel.clone());
        self.voice_tts_in_flight = true;

        let (tx, rx) = mpsc::unbounded_channel::<TtsPipelineMsg>();
        let _ = tx.send(TtsPipelineMsg::Delta(text));
        let _ = tx.send(TtsPipelineMsg::Flush);

        let voice_cfg = self.config.voice.clone();
        let privacy = self.config.inference.privacy_shield;
        let playback = Arc::clone(&self.voice_playback);
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            run_tts_pipeline_task(
                client,
                voice_cfg,
                privacy,
                playback,
                internal_tx,
                generation,
                cancel,
                rx,
            )
            .await;
        });
    }

    async fn handle_test_voice_tts(&mut self) {
        let sample = if self.config.voice.jarvis_persona {
            "Good day. NCX voice systems are online and operating within nominal parameters."
        } else {
            "NCX voice systems online. Ready whenever you are."
        };
        self.handle_speak_message(sample.to_owned()).await;
    }

    fn spawn_refresh_audio_devices(&self) {
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let devices = tokio::task::spawn_blocking(enumerate_audio_devices)
                .await
                .unwrap_or_default();
            bridge
                .emit_async(CoreEvent::AudioDevicesLoaded(devices))
                .await;
        });
    }

    async fn handle_voice_capture_event(&mut self, ev: VoiceCaptureEvent) {
        match ev {
            VoiceCaptureEvent::Level(level) => {
                self.voice_level = level;
                // Non-blocking level broadcast keeps audio & UI fluid with zero backpressure.
                self.bridge
                    .emit(CoreEvent::VoiceStatusUpdated(self.voice_status_snapshot()));
            }
            VoiceCaptureEvent::Error(err) => {
                append_rotating_log(
                    &self.storage.logs_dir(),
                    "WARN",
                    &format!("Voice capture error: {err}"),
                );
                self.voice_last_error = Some(err.clone());
                self.set_voice_off().await;
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: err,
                    })
                    .await;
            }
            VoiceCaptureEvent::BargeIn => {
                if self.voice_state == VoiceState::Speaking && self.config.voice.headphone_barge_in
                {
                    self.stop_voice_playback_only(true).await;
                }
            }
            VoiceCaptureEvent::Utterance(samples) => {
                match self.voice_state {
                    VoiceState::Enrolling { .. } => {
                        let phrase = self.config.voice.primary_wake_phrase_label();
                        let tpl_opt = tokio::task::spawn_blocking(move || {
                            build_wake_template(&phrase, &samples)
                        })
                        .await
                        .ok()
                        .flatten();

                        if let Some(tpl) = tpl_opt {
                            self.enrollment_samples.push(tpl);
                            let recorded = self.enrollment_samples.len();
                            if recorded >= WAKE_ENROLLMENT_TARGET {
                                let templates = std::mem::take(&mut self.enrollment_samples);
                                self.wake_templates.templates = templates;
                                let storage = self.storage.clone();
                                let to_save = self.wake_templates.clone();
                                let _ = tokio::task::spawn_blocking(move || {
                                    storage.save_wake_templates(&to_save)
                                })
                                .await;
                                self.config.voice.wake_word_enabled = true;
                                self.save_config_async().await;
                                self.bridge
                                    .emit_async(CoreEvent::ConfigUpdated {
                                        config: Box::new(self.config.clone()),
                                        has_api_key: self.has_api_key,
                                    })
                                    .await;
                                if self.config.voice.chimes_enabled {
                                    self.voice_playback.play_chime(
                                        ChimeKind::Enrolled,
                                        self.config.voice.output_device_name.clone(),
                                        false,
                                    );
                                }
                                self.enter_voice_standby().await;
                                self.prewarm_wake_greeting();
                                self.bridge
                                    .emit_async(CoreEvent::Toast {
                                        level: ToastLevel::Success,
                                        message: format!(
                                            "Enrolled 3/3 offline \"{}\" templates! Wake-Word Standby is active (0 bytes sent over network until matched).",
                                            self.config.voice.primary_wake_phrase_label()
                                        ),
                                    })
                                    .await;
                            } else {
                                if self.config.voice.chimes_enabled {
                                    self.voice_playback.play_chime(
                                        ChimeKind::Wake,
                                        self.config.voice.output_device_name.clone(),
                                        false,
                                    );
                                }
                                self.voice_state = VoiceState::Enrolling {
                                    recorded,
                                    target: WAKE_ENROLLMENT_TARGET,
                                };
                                self.emit_voice_status().await;
                            }
                        }
                    }
                    VoiceState::Standby => {
                        let templates = self.wake_templates.templates.clone();
                        let threshold = self.config.voice.wake_threshold;
                        let matched = tokio::task::spawn_blocking(move || {
                            let res = match_wake_utterance(&templates, &samples, threshold);
                            (res, samples)
                        })
                        .await;
                        if let Ok((Some(wake_match), samples)) = matched {
                            // Local offline wake-word gate matched!
                            if wake_match.has_trailing_command {
                                // One-shot command: "Hi Jarvis, check my BMC temperatures"
                                if self.config.voice.chimes_enabled {
                                    self.voice_playback.play_chime(
                                        ChimeKind::Wake,
                                        self.config.voice.output_device_name.clone(),
                                        false,
                                    );
                                }
                                self.voice_followup_rearm = true;
                                self.spawn_voice_transcription(samples, true, false).await;
                            } else {
                                // Bare "Hi Jarvis" -> zero STT call, instant Wake Chime + cached greeting!
                                drop(samples);
                                self.trigger_bare_wake_greeting().await;
                            }
                        }
                    }
                    VoiceState::Listening => {
                        if self.active_turn_cancel.is_some() {
                            return;
                        }
                        let from_ptt = self.voice_push_to_talk;
                        self.voice_push_to_talk = false;
                        self.spawn_voice_transcription(samples, false, from_ptt)
                            .await;
                    }
                    VoiceState::Off | VoiceState::Transcribing | VoiceState::Speaking => {}
                }
            }
        }
    }

    async fn spawn_voice_transcription(
        &mut self,
        samples: Zeroizing<Vec<i16>>,
        strip_wake: bool,
        from_ptt: bool,
    ) {
        let Some(client) = self.client.clone() else {
            self.voice_last_error = Some(
                "Configure an NCX Cloud or On-Prem profile in Settings to transcribe speech."
                    .to_owned(),
            );
            self.bridge
                .emit_async(CoreEvent::Toast {
                    level: ToastLevel::Warning,
                    message: self.voice_last_error.clone().unwrap_or_default(),
                })
                .await;
            if self.can_run_standby() {
                self.enter_voice_standby().await;
            } else {
                self.set_voice_off().await;
            }
            return;
        };

        self.voice_stt_generation = self.voice_stt_generation.wrapping_add(1);
        let generation = self.voice_stt_generation;
        self.voice_idle_deadline = None;
        self.voice_rearm_at = None;
        self.voice_capture.set_muted_for_tts(true);
        self.voice_state = VoiceState::Transcribing;
        self.emit_voice_status().await;

        let stt_model = self.config.voice.stt_model.clone();
        let language = Some(self.config.voice.language.clone()).filter(|s| !s.trim().is_empty());
        let privacy = self.config.inference.privacy_shield;
        let cancel = self.root_cancel.child_token();
        let internal_tx = self.internal_tx.clone();

        self.tracker.spawn(async move {
            let wav_bytes = encode_pcm16_wav(&samples, VOICE_SAMPLE_RATE);
            drop(samples);
            let req_id = format!("ncx-stt-{}", Uuid::new_v4());
            let res = client
                .transcribe_audio(
                    wav_bytes,
                    &stt_model,
                    language.as_deref(),
                    privacy,
                    &req_id,
                    &cancel,
                )
                .await
                .map(|(r, _)| r.text)
                .map_err(|e| e.to_string());

            let _ = internal_tx
                .send(InternalEvent::VoiceTranscriptionFinished {
                    generation,
                    strip_wake,
                    from_ptt,
                    result: res,
                })
                .await;
        });
    }

    async fn handle_voice_transcription_finished(
        &mut self,
        generation: u64,
        strip_wake: bool,
        from_ptt: bool,
        result: std::result::Result<String, String>,
    ) {
        if generation != self.voice_stt_generation {
            return;
        }

        match result {
            Ok(raw_text) => {
                let trimmed = raw_text.trim();
                if trimmed.is_empty() {
                    if !from_ptt && self.voice_followup_rearm {
                        self.voice_capture.set_muted_for_tts(false);
                        self.voice_state = VoiceState::Listening;
                        self.voice_idle_deadline = Some(
                            tokio::time::Instant::now()
                                + Duration::from_secs(u64::from(
                                    self.config.voice.followup_window_secs,
                                )),
                        );
                        self.emit_voice_status().await;
                    } else if self.can_run_standby() {
                        self.enter_voice_standby().await;
                    } else {
                        self.set_voice_off().await;
                    }
                    return;
                }

                // Detect graceful sleep / dismiss phrases during hands-free conversations.
                if !from_ptt && is_sleep_phrase(trimmed) {
                    if self.config.voice.chimes_enabled {
                        self.voice_playback.play_chime(
                            ChimeKind::Sleep,
                            self.config.voice.output_device_name.clone(),
                            false,
                        );
                    }
                    self.voice_followup_rearm = false;
                    if self.can_run_standby() {
                        self.enter_voice_standby().await;
                    } else {
                        self.set_voice_off().await;
                    }
                    return;
                }

                // Strip leading wake phrase on one-shot utterances ("Hi Jarvis, check my temps").
                let effective_prompt =
                    match strip_wake_prefix(trimmed, &self.config.voice.wake_phrases) {
                        Some(rest) if rest.is_empty() => {
                            // User spoke only the wake phrase -> greet and open active listening!
                            self.trigger_bare_wake_greeting().await;
                            return;
                        }
                        Some(rest) => rest,
                        None if strip_wake => trimmed.to_owned(),
                        None => trimmed.to_owned(),
                    };

                // Zero-token deterministic voice routine interception: matches user-enrolled
                // startup/voice routines (e.g. "open my email", "morning setup") immediately
                // without burning LLM tokens unless the routine includes an explicit briefing step.
                if let Some(matched) =
                    match_voice_routine(&effective_prompt, &self.routines).cloned()
                {
                    self.bridge
                        .emit_async(CoreEvent::VoiceTranscriptReady {
                            text: effective_prompt,
                            auto_submitted: true,
                        })
                        .await;
                    self.voice_followup_rearm = !from_ptt;
                    self.trigger_routine_execution(matched, true, !from_ptt)
                        .await;
                    return;
                }

                self.bridge
                    .emit_async(CoreEvent::VoiceTranscriptReady {
                        text: effective_prompt.clone(),
                        auto_submitted: true,
                    })
                    .await;

                self.voice_followup_rearm = !from_ptt;
                self.dispatch_user_prompt_with_options(
                    effective_prompt,
                    Vec::new(),
                    true,
                    None,
                    None,
                    true,
                )
                .await;
            }
            Err(err) => {
                append_rotating_log(
                    &self.storage.logs_dir(),
                    "WARN",
                    &format!("Voice STT failed: {err}"),
                );
                self.voice_last_error = Some(err.clone());
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("Voice transcription failed: {err}"),
                    })
                    .await;
                if self.can_run_standby() {
                    self.enter_voice_standby().await;
                } else {
                    self.set_voice_off().await;
                }
            }
        }
    }

    fn prewarm_wake_greeting(&self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let cache_key = self.greeting_cache_key();
        if self
            .cached_wake_greeting
            .as_ref()
            .is_some_and(|(k, _)| k == &cache_key)
        {
            return;
        }
        let req = crate::ncx::AudioSpeechRequest {
            model: self.config.voice.tts_model.clone(),
            input: JARVIS_WAKE_GREETING.to_owned(),
            voice: self.config.voice.tts_voice.clone(),
            response_format: Some("wav".to_owned()),
            speed: Some(self.config.voice.tts_speed),
        };
        let privacy = self.config.inference.privacy_shield;
        let cancel = self.root_cancel.child_token();
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            let req_id = format!("ncx-tts-prewarm-{}", Uuid::new_v4());
            let res = client
                .synthesize_speech(&req, privacy, &req_id, &cancel)
                .await
                .map(|r| r.audio_bytes)
                .map_err(|e| e.to_string());
            let _ = internal_tx
                .send(InternalEvent::VoiceWakeGreetingReady {
                    cache_key,
                    generation: 0, // 0 = silent cache pre-warm (do not play immediately)
                    result: res,
                })
                .await;
        });
    }

    async fn trigger_bare_wake_greeting(&mut self) {
        self.stop_voice_playback_only(false).await;
        self.voice_followup_rearm = true;
        self.voice_push_to_talk = false;
        self.voice_idle_deadline = None;
        self.voice_rearm_at = None;
        self.voice_capture.set_muted_for_tts(true);
        self.voice_state = VoiceState::Speaking;
        self.emit_voice_status().await;

        let out_dev = self.config.voice.output_device_name.clone();
        if self.config.voice.chimes_enabled {
            self.voice_playback
                .play_chime(ChimeKind::Wake, out_dev.clone(), true);
        }

        let cache_key = self.greeting_cache_key();
        if let Some((key, bytes)) = self.cached_wake_greeting.as_ref()
            && key == &cache_key
        {
            self.voice_playback
                .enqueue_audio(bytes.clone(), out_dev, true);
            return;
        }

        let Some(client) = self.client.clone() else {
            if !self.config.voice.chimes_enabled {
                self.finish_voice_speaking_or_rearm().await;
            }
            return;
        };

        self.voice_tts_generation = self.voice_tts_generation.wrapping_add(1);
        let generation = self.voice_tts_generation;
        self.voice_tts_in_flight = true;
        let req = crate::ncx::AudioSpeechRequest {
            model: self.config.voice.tts_model.clone(),
            input: JARVIS_WAKE_GREETING.to_owned(),
            voice: self.config.voice.tts_voice.clone(),
            response_format: Some("wav".to_owned()),
            speed: Some(self.config.voice.tts_speed),
        };
        let privacy = self.config.inference.privacy_shield;
        let cancel = self.root_cancel.child_token();
        self.voice_tts_cancel = Some(cancel.clone());
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            let req_id = format!("ncx-tts-greet-{}", Uuid::new_v4());
            let res = client
                .synthesize_speech(&req, privacy, &req_id, &cancel)
                .await
                .map(|r| r.audio_bytes)
                .map_err(|e| e.to_string());
            let _ = internal_tx
                .send(InternalEvent::VoiceWakeGreetingReady {
                    cache_key,
                    generation,
                    result: res,
                })
                .await;
        });
    }

    async fn handle_voice_wake_greeting_ready(
        &mut self,
        cache_key: String,
        generation: u64,
        result: std::result::Result<Vec<u8>, String>,
    ) {
        if let Ok(ref bytes) = result {
            self.cached_wake_greeting = Some((cache_key, bytes.clone()));
        }
        // generation == 0 means background pre-warm only.
        if generation == 0 || generation != self.voice_tts_generation {
            return;
        }
        self.voice_tts_in_flight = false;
        match result {
            Ok(bytes) => {
                self.voice_playback.enqueue_audio(
                    bytes,
                    self.config.voice.output_device_name.clone(),
                    true,
                );
            }
            Err(_) => {
                if !self.voice_playback.is_playing() {
                    self.finish_voice_speaking_or_rearm().await;
                }
            }
        }
    }

    async fn announce_voice_approval_required(&mut self) {
        if self.config.voice.chimes_enabled {
            self.voice_playback.play_chime(
                ChimeKind::ApprovalAlert,
                self.config.voice.output_device_name.clone(),
                false,
            );
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = crate::ncx::AudioSpeechRequest {
            model: self.config.voice.tts_model.clone(),
            input: "Approval required on screen before I proceed.".to_owned(),
            voice: self.config.voice.tts_voice.clone(),
            response_format: Some("wav".to_owned()),
            speed: Some(self.config.voice.tts_speed),
        };
        let privacy = self.config.inference.privacy_shield;
        let out_dev = self.config.voice.output_device_name.clone();
        let playback = Arc::clone(&self.voice_playback);
        let cancel = self.root_cancel.child_token();
        self.tracker.spawn(async move {
            let req_id = format!("ncx-tts-approval-{}", Uuid::new_v4());
            if let Ok(resp) = client
                .synthesize_speech(&req, privacy, &req_id, &cancel)
                .await
            {
                playback.enqueue_audio(resp.audio_bytes, out_dev, false);
            }
        });
    }

    async fn announce_voice_script_mismatch(&mut self) {
        if self.config.voice.chimes_enabled {
            self.voice_playback.play_chime(
                ChimeKind::ApprovalAlert,
                self.config.voice.output_device_name.clone(),
                false,
            );
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let req = crate::ncx::AudioSpeechRequest {
            model: self.config.voice.tts_model.clone(),
            input: "Script integrity mismatch detected. Please review on screen before I run it."
                .to_owned(),
            voice: self.config.voice.tts_voice.clone(),
            response_format: Some("wav".to_owned()),
            speed: Some(self.config.voice.tts_speed),
        };
        let privacy = self.config.inference.privacy_shield;
        let out_dev = self.config.voice.output_device_name.clone();
        let playback = Arc::clone(&self.voice_playback);
        let cancel = self.root_cancel.child_token();
        self.tracker.spawn(async move {
            let req_id = format!("ncx-tts-mismatch-{}", Uuid::new_v4());
            if let Ok(resp) = client
                .synthesize_speech(&req, privacy, &req_id, &cancel)
                .await
            {
                playback.enqueue_audio(resp.audio_bytes, out_dev, false);
            }
        });
    }

    async fn save_routines_async(&self) {
        let storage = self.storage.clone();
        let file = RoutinesFile {
            schema_version: CURRENT_ROUTINES_SCHEMA_VERSION,
            routines: self.routines.clone(),
        };
        let _ = tokio::task::spawn_blocking(move || storage.save_routines(&file)).await;
    }

    fn spawn_refresh_monitors(&self) {
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let monitors = tokio::task::spawn_blocking(ncx_sandbox::enumerate_monitors)
                .await
                .unwrap_or_default();
            bridge.emit_async(CoreEvent::MonitorsLoaded(monitors)).await;
        });
    }

    fn spawn_capture_desktop_layout(&self) {
        let bridge = Arc::clone(&self.bridge);
        self.tracker.spawn(async move {
            let (monitors, windows) = tokio::task::spawn_blocking(|| {
                (
                    ncx_sandbox::enumerate_monitors(),
                    ncx_sandbox::capture_visible_windows(),
                )
            })
            .await
            .unwrap_or_default();
            bridge.emit_async(CoreEvent::MonitorsLoaded(monitors)).await;
            bridge
                .emit_async(CoreEvent::DesktopLayoutCaptured(windows))
                .await;
        });
    }

    async fn handle_pin_routine_script(
        &mut self,
        routine_id: Uuid,
        step_index: usize,
        path: PathBuf,
    ) {
        let path_c = path.clone();
        let hashed = tokio::task::spawn_blocking(move || hash_script_file(&path_c)).await;
        match hashed {
            Ok(Ok(digest)) => {
                if let Some(routine) = self.routines.iter_mut().find(|r| r.id == routine_id)
                    && let Some(RoutineAction::RunPinnedScript {
                        path: step_path,
                        pinned_sha256,
                        ..
                    }) = routine.actions.get_mut(step_index)
                {
                    *step_path = path.clone();
                    *pinned_sha256 = digest.clone();
                    self.save_routines_async().await;
                    self.bridge
                        .emit_async(CoreEvent::RoutinesLoaded(self.routines.clone()))
                        .await;
                    self.bridge
                        .emit_async(CoreEvent::Toast {
                            level: ToastLevel::Success,
                            message: format!(
                                "Pinned SHA-256 ({}…) for `{}`.",
                                &digest[..12],
                                path.file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("script")
                            ),
                        })
                        .await;
                }
            }
            Ok(Err(e)) => {
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("Could not hash script: {e}"),
                    })
                    .await;
            }
            Err(e) => {
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("Script hashing task failed: {e}"),
                    })
                    .await;
            }
        }
    }

    async fn trigger_routine_execution(
        &mut self,
        routine: JarvisRoutine,
        from_voice: bool,
        followup_rearm: bool,
    ) {
        let today = today_date_string();
        let now_utc = jiff::Timestamp::now().to_string();
        if let Some(existing) = self.routines.iter_mut().find(|r| r.id == routine.id) {
            existing.last_run_date = Some(today);
            existing.last_run_utc = Some(now_utc);
        }
        self.save_routines_async().await;
        self.bridge
            .emit_async(CoreEvent::RoutinesLoaded(self.routines.clone()))
            .await;

        let has_agent_prompt = routine
            .actions
            .iter()
            .any(|a| matches!(a, RoutineAction::RunAgentPrompt { .. }));

        // Speak instant acknowledgment when triggered by voice (or when voice replies are active).
        let should_speak_ack = from_voice
            || self.config.voice.always_speak_replies
            || self.config.voice.wake_word_enabled;
        let mut started_ack_tts = false;
        if should_speak_ack
            && let Some(ack) = routine.spoken_ack.as_ref().filter(|s| !s.trim().is_empty())
            && self.client.is_some()
        {
            self.voice_followup_rearm = followup_rearm && !has_agent_prompt;
            self.handle_speak_message(ack.clone()).await;
            started_ack_tts = true;
        }
        if from_voice && !started_ack_tts && !has_agent_prompt {
            self.finish_voice_speaking_or_rearm().await;
        }

        let bridge = Arc::clone(&self.bridge);
        let approvals = Arc::clone(&self.approvals);
        let internal_tx = self.internal_tx.clone();
        let cancel = self.root_cancel.child_token();
        let logs_dir = self.storage.logs_dir();

        self.tracker.spawn(async move {
            let mut results: Vec<String> = Vec::new();
            let mut had_error = false;
            let mut trailing_prompts: Vec<(String, bool)> = Vec::new();

            for (step_index, action) in routine.actions.into_iter().enumerate() {
                if cancel.is_cancelled() {
                    break;
                }
                match action {
                    RoutineAction::OpenUrl {
                        url,
                        browser,
                        new_window,
                        monitor_index,
                        zone,
                    } => {
                        let res = tokio::task::spawn_blocking(move || {
                            launch_url_action(&url, browser, new_window, monitor_index, zone)
                        })
                        .await;
                        match res {
                            Ok(Ok(note)) => results.push(note),
                            Ok(Err(e)) => {
                                had_error = true;
                                results.push(format!("URL error: {e}"));
                            }
                            Err(e) => {
                                had_error = true;
                                results.push(format!("URL task failed: {e}"));
                            }
                        }
                    }
                    RoutineAction::LaunchApp {
                        executable,
                        args,
                        working_dir,
                        monitor_index,
                        zone,
                    } => {
                        let res = tokio::task::spawn_blocking(move || {
                            launch_app_action(
                                &executable,
                                &args,
                                working_dir.as_deref(),
                                monitor_index,
                                zone,
                            )
                        })
                        .await;
                        match res {
                            Ok(Ok(note)) => results.push(note),
                            Ok(Err(e)) => {
                                had_error = true;
                                results.push(format!("App error: {e}"));
                            }
                            Err(e) => {
                                had_error = true;
                                results.push(format!("App task failed: {e}"));
                            }
                        }
                    }
                    RoutineAction::PositionSelf {
                        monitor_index,
                        zone,
                    } => {
                        let res = tokio::task::spawn_blocking(move || {
                            position_self_action(monitor_index, zone)
                        })
                        .await;
                        match res {
                            Ok(Ok(note)) => results.push(note),
                            Ok(Err(e)) => {
                                had_error = true;
                                results.push(format!("Window position error: {e}"));
                            }
                            Err(e) => {
                                had_error = true;
                                results.push(format!("Window position task failed: {e}"));
                            }
                        }
                    }
                    RoutineAction::DelayMs { ms } => {
                        let dur = Duration::from_millis(ms.clamp(100, 15_000));
                        tokio::select! {
                            _ = cancel.cancelled() => break,
                            _ = tokio::time::sleep(dur) => {}
                        }
                    }
                    RoutineAction::RunPinnedScript {
                        path,
                        args,
                        pinned_sha256,
                        working_dir,
                        timeout_secs,
                    } => {
                        let path_check = path.clone();
                        let expected_check = pinned_sha256.clone();
                        let check = tokio::task::spawn_blocking(move || {
                            verify_script_pin(&path_check, &expected_check)
                        })
                        .await
                        .unwrap_or_else(|e| ScriptPinCheck::Unreadable(e.to_string()));

                        let approved_to_run = match check {
                            ScriptPinCheck::Matches => true,
                            ScriptPinCheck::Missing => {
                                had_error = true;
                                results.push(format!(
                                    "Script not found: '{}'",
                                    path.display()
                                ));
                                false
                            }
                            ScriptPinCheck::Unreadable(err) => {
                                had_error = true;
                                results.push(format!(
                                    "Script unreadable '{}': {err}",
                                    path.display()
                                ));
                                false
                            }
                            ScriptPinCheck::Mismatch {
                                expected_sha256,
                                actual_sha256,
                                preview,
                            } => {
                                let req = ApprovalRequest {
                                    id: Uuid::new_v4(),
                                    tool_name: "routine_script".to_owned(),
                                    source_label: format!("Jarvis Routine: {}", routine.name),
                                    summary: format!(
                                        "Script integrity mismatch: '{}'",
                                        path.display()
                                    ),
                                    risk: RiskLevel::HighRisk,
                                    warnings: vec![
                                        format!("Expected SHA-256: {expected_sha256}"),
                                        format!("Current  SHA-256: {actual_sha256}"),
                                        "This script changed on disk outside NCX-Agent. Click 'Approve Once' to run once, or 'Allow for Session' to run AND update the SHA-256 pin.".to_owned(),
                                    ],
                                    preview,
                                    is_diff: false,
                                };
                                let Ok(rx) = approvals.register(req.id) else {
                                    had_error = true;
                                    results.push(format!(
                                        "Blocked modified script '{}' (approval broker unavailable)",
                                        path.display()
                                    ));
                                    continue;
                                };
                                bridge.emit_async(CoreEvent::ApprovalRequired(req)).await;
                                let _ = internal_tx
                                    .send(InternalEvent::VoiceScriptMismatchAlert)
                                    .await;
                                let decision = tokio::select! {
                                    _ = cancel.cancelled() => ApprovalDecision::Reject("cancelled".to_owned()),
                                    res = rx => res.unwrap_or_else(|_| ApprovalDecision::Reject("closed".to_owned())),
                                };
                                match decision {
                                    ApprovalDecision::ApproveOnce => true,
                                    ApprovalDecision::ApproveSession => {
                                        let _ = internal_tx
                                            .send(InternalEvent::RoutineScriptRePinned {
                                                routine_id: routine.id,
                                                step_index,
                                                new_sha256: actual_sha256,
                                            })
                                            .await;
                                        true
                                    }
                                    ApprovalDecision::Reject(_) => {
                                        had_error = true;
                                        results.push(format!(
                                            "Blocked modified script '{}' (rejected by user)",
                                            path.display()
                                        ));
                                        false
                                    }
                                }
                            }
                            ScriptPinCheck::Unpinned {
                                actual_sha256,
                                preview,
                            } => {
                                let req = ApprovalRequest {
                                    id: Uuid::new_v4(),
                                    tool_name: "routine_script".to_owned(),
                                    source_label: format!("Jarvis Routine: {}", routine.name),
                                    summary: format!(
                                        "Unpinned routine script: '{}'",
                                        path.display()
                                    ),
                                    risk: RiskLevel::HighRisk,
                                    warnings: vec![
                                        format!("Current SHA-256: {actual_sha256}"),
                                        "This script has no pinned SHA-256 hash yet. Click 'Allow for Session' to run AND pin this SHA-256 hash.".to_owned(),
                                    ],
                                    preview,
                                    is_diff: false,
                                };
                                let Ok(rx) = approvals.register(req.id) else {
                                    had_error = true;
                                    results.push(format!(
                                        "Blocked unpinned script '{}' (approval broker unavailable)",
                                        path.display()
                                    ));
                                    continue;
                                };
                                bridge.emit_async(CoreEvent::ApprovalRequired(req)).await;
                                let _ = internal_tx
                                    .send(InternalEvent::VoiceScriptMismatchAlert)
                                    .await;
                                let decision = tokio::select! {
                                    _ = cancel.cancelled() => ApprovalDecision::Reject("cancelled".to_owned()),
                                    res = rx => res.unwrap_or_else(|_| ApprovalDecision::Reject("closed".to_owned())),
                                };
                                match decision {
                                    ApprovalDecision::ApproveOnce => true,
                                    ApprovalDecision::ApproveSession => {
                                        let _ = internal_tx
                                            .send(InternalEvent::RoutineScriptRePinned {
                                                routine_id: routine.id,
                                                step_index,
                                                new_sha256: actual_sha256,
                                            })
                                            .await;
                                        true
                                    }
                                    ApprovalDecision::Reject(_) => {
                                        had_error = true;
                                        results.push(format!(
                                            "Blocked unpinned script '{}' (rejected by user)",
                                            path.display()
                                        ));
                                        false
                                    }
                                }
                            }
                        };

                        if approved_to_run {
                            match execute_verified_script(
                                &path,
                                &args,
                                working_dir.as_deref(),
                                timeout_secs,
                                &cancel,
                            )
                            .await
                            {
                                Ok(out) => {
                                    let name = path
                                        .file_name()
                                        .and_then(|s| s.to_str())
                                        .unwrap_or("script");
                                    let code = out.exit_code.unwrap_or(-1);
                                    if code == 0 {
                                        results.push(format!(
                                            "Ran `{name}` (exit 0, {} ms)",
                                            out.duration_ms
                                        ));
                                    } else {
                                        had_error = true;
                                        results.push(format!(
                                            "Script `{name}` exited with code {code}"
                                        ));
                                    }
                                }
                                Err(e) => {
                                    had_error = true;
                                    results.push(format!("Script error: {e}"));
                                }
                            }
                        }
                    }
                    RoutineAction::RunAgentPrompt {
                        prompt,
                        speak_response,
                    } => {
                        let trimmed = prompt.trim().to_owned();
                        if !trimmed.is_empty() {
                            trailing_prompts.push((trimmed, speak_response));
                        }
                    }
                }
            }

            let summary = if results.is_empty() {
                if trailing_prompts.is_empty() {
                    "No actions configured.".to_owned()
                } else {
                    "Dispatching spoken NCX briefing.".to_owned()
                }
            } else {
                results.join(" · ")
            };

            append_rotating_log(
                &logs_dir,
                if had_error { "WARN" } else { "INFO" },
                &format!("Routine `{}` finished: {summary}", routine.name),
            );

            bridge
                .emit_async(CoreEvent::RoutineExecuted {
                    routine_name: routine.name.clone(),
                    summary: summary.clone(),
                })
                .await;
            bridge
                .emit_async(CoreEvent::Toast {
                    level: if had_error {
                        ToastLevel::Warning
                    } else {
                        ToastLevel::Success
                    },
                    message: format!("Routine `{}`: {summary}", routine.name),
                })
                .await;

            for (prompt, speak_response) in trailing_prompts {
                let _ = internal_tx
                    .send(InternalEvent::RoutineAgentPrompt {
                        prompt,
                        speak_response,
                        followup_rearm,
                    })
                    .await;
            }
        });
    }

    async fn start_streaming_tts_for_turn(
        &mut self,
        turn_id: Uuid,
        client: NcxClient,
        followup_after: bool,
    ) {
        self.stop_voice_playback_only(false).await;
        self.voice_followup_rearm = followup_after;
        self.voice_tts_generation = self.voice_tts_generation.wrapping_add(1);
        let generation = self.voice_tts_generation;
        let cancel = self.root_cancel.child_token();
        self.voice_tts_cancel = Some(cancel.clone());
        self.voice_tts_in_flight = true;

        let (tx, rx) = mpsc::unbounded_channel::<TtsPipelineMsg>();
        self.bridge.attach_tts_stream(turn_id, tx);

        let voice_cfg = self.config.voice.clone();
        let privacy = self.config.inference.privacy_shield;
        let playback = Arc::clone(&self.voice_playback);
        let internal_tx = self.internal_tx.clone();
        self.tracker.spawn(async move {
            run_tts_pipeline_task(
                client,
                voice_cfg,
                privacy,
                playback,
                internal_tx,
                generation,
                cancel,
                rx,
            )
            .await;
        });
    }

    async fn handle_voice_playback_event(&mut self, ev: PlaybackEvent) {
        match ev {
            PlaybackEvent::Drained => {
                if !self.voice_tts_in_flight && self.voice_state == VoiceState::Speaking {
                    self.finish_voice_speaking_or_rearm().await;
                }
            }
            PlaybackEvent::Error(err) => {
                append_rotating_log(
                    &self.storage.logs_dir(),
                    "WARN",
                    &format!("Voice playback error: {err}"),
                );
                self.voice_last_error = Some(err.clone());
                self.bridge
                    .emit_async(CoreEvent::Toast {
                        level: ToastLevel::Warning,
                        message: err,
                    })
                    .await;
                if !self.voice_tts_in_flight && self.voice_state == VoiceState::Speaking {
                    self.finish_voice_speaking_or_rearm().await;
                }
            }
        }
    }

    async fn finish_voice_speaking_or_rearm(&mut self) {
        if self.voice_followup_rearm {
            // 250 ms echo/reverb tail guard before unmuting the microphone for follow-up listening.
            self.voice_rearm_at = Some(tokio::time::Instant::now() + Duration::from_millis(250));
        } else if self.can_run_standby() {
            self.enter_voice_standby().await;
        } else {
            self.set_voice_off().await;
        }
    }

    async fn on_voice_rearm_timer(&mut self) {
        if !self.voice_followup_rearm || self.active_turn_cancel.is_some() {
            return;
        }
        self.voice_state = VoiceState::Listening;
        self.voice_capture.start(
            self.config.voice.input_device_name.clone(),
            self.config.voice.vad_config(),
            false,
            self.config.voice.headphone_barge_in,
        );
        self.voice_idle_deadline = Some(
            tokio::time::Instant::now()
                + Duration::from_secs(u64::from(self.config.voice.followup_window_secs)),
        );
        self.emit_voice_status().await;
    }

    async fn on_voice_idle_timeout(&mut self) {
        if self.voice_state != VoiceState::Listening || self.voice_push_to_talk {
            return;
        }
        self.voice_followup_rearm = false;
        if self.config.voice.chimes_enabled {
            self.voice_playback.play_chime(
                ChimeKind::Sleep,
                self.config.voice.output_device_name.clone(),
                false,
            );
        }
        if self.can_run_standby() {
            self.enter_voice_standby().await;
        } else {
            self.set_voice_off().await;
        }
    }
}

async fn sleep_optional(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(t) => tokio::time::sleep_until(t).await,
        None => std::future::pending::<()>().await,
    }
}

/// Pipelined sentence-by-sentence TTS synthesizer (`<= 2` concurrent HTTP requests, strict FIFO
/// playback order) wired directly into streamed LLM tokens so Jarvis speaks on sentence 1.
#[allow(clippy::too_many_arguments)]
async fn run_tts_pipeline_task(
    client: NcxClient,
    voice_cfg: crate::config::VoiceConfig,
    privacy: crate::config::PrivacyShieldMode,
    playback: Arc<VoicePlaybackController>,
    internal_tx: mpsc::Sender<InternalEvent>,
    generation: u64,
    cancel: CancellationToken,
    mut rx: mpsc::UnboundedReceiver<TtsPipelineMsg>,
) {
    let mut chunker = SpeechChunker::new();
    let mut in_flight: VecDeque<tokio::task::JoinHandle<Result<Vec<u8>>>> = VecDeque::new();
    let mut enqueued_any = false;
    let mut first_error: Option<String> = None;

    let spawn_synth = |sentence: String,
                       client: &NcxClient,
                       voice_cfg: &crate::config::VoiceConfig,
                       cancel: &CancellationToken| {
        let client_c = client.clone();
        let req = crate::ncx::AudioSpeechRequest {
            model: voice_cfg.tts_model.clone(),
            input: sentence,
            voice: voice_cfg.tts_voice.clone(),
            response_format: Some("wav".to_owned()),
            speed: Some(voice_cfg.tts_speed),
        };
        let cancel_c = cancel.clone();
        tokio::spawn(async move {
            let req_id = format!("ncx-tts-{}", Uuid::new_v4());
            client_c
                .synthesize_speech(&req, privacy, &req_id, &cancel_c)
                .await
                .map(|r| r.audio_bytes)
        })
    };

    let drain_oldest = |oldest: tokio::task::JoinHandle<Result<Vec<u8>>>,
                        playback: Arc<VoicePlaybackController>,
                        out_dev: Option<String>,
                        internal_tx: mpsc::Sender<InternalEvent>| async move {
        match oldest.await {
            Ok(Ok(bytes)) => {
                if !bytes.is_empty() {
                    playback.enqueue_audio(bytes, out_dev, true);
                    let _ = internal_tx
                        .send(InternalEvent::VoiceTtsAudioEnqueued { generation })
                        .await;
                    Ok(true)
                } else {
                    Ok(false)
                }
            }
            Ok(Err(NcxError::Cancelled)) => Ok(false),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Ok(false),
        }
    };

    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                for handle in in_flight.drain(..) {
                    handle.abort();
                }
                return;
            }
            msg = rx.recv() => {
                match msg {
                    Some(TtsPipelineMsg::Delta(chunk)) => {
                        let sentences = chunker.push_delta(&chunk);
                        for sentence in sentences {
                            if cancel.is_cancelled() {
                                break;
                            }
                            in_flight.push_back(spawn_synth(sentence, &client, &voice_cfg, &cancel));
                            // Keep at most 2 concurrent TTS requests; await oldest in strict FIFO order.
                            if in_flight.len() >= 2
                                && let Some(oldest) = in_flight.pop_front()
                            {
                                match drain_oldest(
                                    oldest,
                                    Arc::clone(&playback),
                                    voice_cfg.output_device_name.clone(),
                                    internal_tx.clone(),
                                )
                                .await
                                {
                                    Ok(true) => enqueued_any = true,
                                    Ok(false) => {}
                                    Err(err) => {
                                        if first_error.is_none() {
                                            first_error = Some(err);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Some(TtsPipelineMsg::Flush) | None => {
                        for sentence in chunker.flush() {
                            if cancel.is_cancelled() {
                                break;
                            }
                            in_flight.push_back(spawn_synth(sentence, &client, &voice_cfg, &cancel));
                        }
                        break;
                    }
                }
            }
        }
    }

    while let Some(oldest) = in_flight.pop_front() {
        if cancel.is_cancelled() {
            oldest.abort();
            continue;
        }
        match drain_oldest(
            oldest,
            Arc::clone(&playback),
            voice_cfg.output_device_name.clone(),
            internal_tx.clone(),
        )
        .await
        {
            Ok(true) => enqueued_any = true,
            Ok(false) => {}
            Err(err) => {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
        }
    }

    if !cancel.is_cancelled() {
        let _ = internal_tx
            .send(InternalEvent::VoiceTtsPipelineFinished {
                generation,
                enqueued_any,
                error: first_error,
            })
            .await;
    }
}

async fn run_one_shot_completion(
    client: &NcxClient,
    model_id: &str,
    messages: Vec<ChatMessage>,
    privacy_shield: crate::config::PrivacyShieldMode,
    cancel: &CancellationToken,
) -> Result<String> {
    let req = ChatCompletionRequest {
        model: model_id.to_owned(),
        messages,
        tools: None,
        tool_choice: None,
        stream: true,
        temperature: Some(0.3),
        top_p: Some(0.9),
        max_tokens: Some(4096),
        num_ctx: None,
        keep_alive: None,
        routing_mode: Some("auto".to_owned()),
        reasoning_effort: None,
        enable_thinking: None,
    };
    let req_id = format!("ncx-oneshot-{}", Uuid::new_v4());
    let mut out = String::new();
    client
        .stream_chat_completion(&req, privacy_shield, &req_id, cancel, |ev| {
            if let ChatStreamEvent::ContentDelta(chunk) = ev {
                out.push_str(&chunk);
            }
        })
        .await?;
    Ok(out.trim().to_owned())
}

fn format_ctx_label(ctx: u32) -> String {
    if ctx >= 1_000_000 {
        format!("{:.2}M", ctx as f64 / 1_000_000.0)
    } else if ctx >= 1_000 {
        format!("{}K", ctx / 1_000)
    } else {
        ctx.to_string()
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
