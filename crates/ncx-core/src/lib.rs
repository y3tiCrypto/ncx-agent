#![forbid(unsafe_code)]

/// Semantic version of NCX-Agent sourced directly from `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod agent;
pub mod config;
pub mod crypto;
pub mod diagnostics;
pub mod error;
pub mod mcp;
pub mod memory;
pub mod ncx;
pub mod routines;
pub mod runtime;
pub mod scheduler;
pub mod security;
pub mod skills;
pub mod storage;
pub mod swarm;
pub mod tools;
pub mod updater;
pub mod vault;
pub mod voice;
pub mod workflows;

pub use agent::{
    AgentEventSink, AgentTurnConfig, ApprovalBroker, AssistantTurn, CheckpointStore, ContextBudget,
    Conversation, ConversationSummary, ConversationTurn, FileChangeStat, FilesChangedSummary,
    GeneratedMedia, GeneratedMediaKind, MAX_SUPPORTED_CONTEXT_WINDOW, PromptAttachment,
    SessionUsageTotals, SlashCommand, ToolInvocationRecord, ToolStatus, detect_direct_media_intent,
    estimate_conversation_budget, estimate_conversation_budget_with_memory,
    normalize_workspace_key, parse_slash_command, run_agent_turn,
};
pub use config::{
    AgentMode, AppConfig, ApprovalPolicy, CURRENT_SCHEMA_VERSION, ConnectionProfile,
    DEFAULT_SWARM_MAX_STEPS_PER_WORKER, DEFAULT_SWARM_MAX_WORKERS, DEFAULT_SWARM_SPEND_CAP_USD,
    InferenceDefaults, MAX_NUM_CTX, MAX_SWARM_WORKERS, MIN_NUM_CTX, MIN_SWARM_WORKERS,
    McpServerConfig, McpTransportConfig, MemoryBudgetPreset, MemoryConfig, MemorySavePolicy,
    ModelSortOrder, PrivacyShieldMode, ProfileKind, ReasoningEffort, SwarmConfig, ThemeMode,
    VOICE_TTS_PRESETS, VoiceConfig,
};
pub use crypto::{
    ENVELOPE_ALG_V1, ENVELOPE_VERSION_V1, EncryptedEnvelope, LOCAL_MASTER_KEY_VAULT_ACCOUNT,
    decrypt_envelope, encrypt_envelope, get_or_create_local_master_key, normalize_sha256_pin,
    sha256_hex, try_get_local_master_key,
};
pub use diagnostics::{
    append_rotating_log, build_redacted_diagnostics_bundle, install_crash_hook, redact_secrets,
};
pub use error::{NcxError, Result};
pub use mcp::{
    McpManager, McpPromptDef, McpResourceDef, McpServerSnapshot, McpServerState, McpToolCallResult,
    McpToolDef, NcxSdkUpdateStatus, check_ncx_sdk_update, detect_installed_ncx_sdk_version,
    find_ncx_mcp_executable, install_ncx_mcp_sdk, is_ncx_sdk_update_available,
    ncx_official_mcp_preset, parse_pypi_latest_version,
};
pub use memory::{
    AutoCaptureOutcome, MemoryCategory, MemoryEntry, MemoryScope, MemoryStats,
    RecalledMemoryBundle, RepoMemoryStatus, compute_context_pin_key, sanitize_memory_text,
};
pub use ncx::{
    AudioSpeechRequest, AudioSpeechResponse, AudioTranscriptionResponse, ChatCompletionRequest,
    ChatMessage, ChatMessageContent, ChatStreamEvent, ConnectionProbe, ContentPart,
    ImageGenerationItem, ImageGenerationRequest, ImageGenerationResponse, ImageUrlPart,
    ModelCategory, ModelInfo, NcxClient, PlatformStatusResponse, ReceiptLookup, ResponseMeta,
    StatsMetricsResponse, TlsPqStatus, TokenUsage, ToolCall, ToolDefinition, UsageQuery,
    UsageReport, VideoGenerationItem, VideoGenerationRequest, VideoGenerationResponse,
    compare_models, ensure_pq_tls_provider, select_best_image_model, select_best_video_model,
    select_fallback_image_model, sort_models,
};
pub use ncx_sandbox::{
    CapturedWindow, MonitorInfo, SandboxKind, SandboxStatus, SingleInstanceGuard,
    SingleInstanceOutcome, WindowSnapZone, active_sandbox_status, capture_visible_windows,
    enumerate_monitors,
};
pub use routines::{
    BrowserTarget, CURRENT_ROUTINES_SCHEMA_VERSION, JarvisRoutine, MAX_ACTIONS_PER_ROUTINE,
    MAX_ROUTINES, RoutineAction, RoutineTrigger, RoutinesFile, ScriptPinCheck, WindowZone,
    blank_routine, build_routine_from_captured_windows, execute_verified_script,
    find_routine_by_query, hash_script_file, launch_app_action, launch_url_action,
    match_voice_routine, normalize_routine_phrase, position_self_action,
    preset_morning_workstation_routine, preset_open_email_routine, read_script_preview,
    resolve_browser_executable, sanitize_routines, today_date_string, validate_routine_url,
    verify_script_pin,
};

/// Acquires NCX-Agent's OS-level single-instance lock for the current user session.
pub fn acquire_single_instance() -> std::io::Result<SingleInstanceOutcome> {
    let lock_dir = dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("ncx-agent");
    SingleInstanceGuard::acquire(&lock_dir)
}
pub use runtime::{
    ConnectionStatusSnapshot, CoreEvent, NcxRuntime, QueuedPrompt, ToastLevel, UiCommand,
};
pub use scheduler::{
    JobSchedule, MAX_SCHEDULED_JOBS, ScheduledJob, SchedulesFile, cron_matches_timestamp,
    parse_duration_spec, parse_schedule_spec,
};
pub use security::{
    ApprovalDecision, ApprovalRequest, CommandAssessment, CommandOutput, PolicyVerdict, RiskLevel,
    WorkspacePathGuard, evaluate_tool_policy,
};
pub use skills::{
    SkillSource, SkillSummary, bundled_skill_raw, bundled_skill_raw_by_path, create_skill,
    discover_skills, discover_skills_async, format_skills_for_prompt, import_skill_from_path,
    load_skill_body, load_skill_raw_async, validate_skill_slug,
};
pub use storage::AppStorage;
pub use swarm::orchestrator::SwarmControlHandle;
pub use swarm::{
    MAX_BOARD_MESSAGES, SwarmBoard, SwarmBoardMessage, SwarmEventCallback, SwarmLaunchRequest,
    SwarmOrchestrator, SwarmRunStatus, SwarmSnapshot, SwarmWorkerSnapshot, SwarmWorkerState,
    WorkspaceFileLocks, sanitize_worker_name, select_swarm_worker_model,
};
pub use tools::{
    ExtractedHtml, GitRepoStatus, ToolExecutionOutcome, WebPageLink, WebPageSnapshot,
    WorkspaceGitDiff, builtin_tool_definitions, execute_builtin_tool, execute_web_tool,
    extract_html_links, extract_readable_html, fetch_public_url, fetch_public_web_page,
    inspect_git_status, inspect_workspace_git_diff, is_public_unicast_ip, is_web_tool,
    list_workspace_files, load_local_file_attachment, load_workspace_file_attachment,
    parse_and_prevalidate_public_url, parse_unified_git_diff, prepare_builtin_approval,
    prepare_web_tool_approval, read_workspace_file_preview, run_public_web_search,
    web_tool_definitions,
};
pub use updater::{
    ALLOWED_RELEASE_URL_PREFIX, HybridManifestSignature, ReleaseAsset, ReleaseManifest,
    UpdateCheckOutcome, VerifiedReleaseUpdate, check_for_cloud_update, is_allowed_release_url,
    is_strictly_newer_semver, manifest_digest_sha512, sign_hybrid_release_manifest,
    verify_asset_digests, verify_hybrid_release_manifest,
};
pub use vault::{InMemoryVault, OsKeyringVault, SecretString, SecretVault};
pub use voice::{
    AudioDeviceList, ChimeKind, JARVIS_WAKE_GREETING, MAX_WAKE_TEMPLATES, NUM_MFCC, PlaybackEvent,
    SpeechChunker, VOICE_SAMPLE_RATE, VadConfig, VoiceActivityDetector, VoiceCaptureController,
    VoiceCaptureEvent, VoicePlaybackController, VoiceState, VoiceStatusSnapshot,
    WAKE_ENROLLMENT_TARGET, WakeMatch, WakeTemplate, WakeTemplatesFile, build_wake_template,
    encode_pcm16_wav, enumerate_audio_devices, extract_mfcc_frames, is_sleep_phrase,
    match_wake_utterance, sanitize_markdown_for_speech, strip_wake_prefix,
    subsequence_dtw_similarity, synth_chime_samples,
};
pub use workflows::{
    DiscoveredWorkflow, MAX_WORKFLOW_STEPS, WorkflowMode, WorkflowSpec, WorkflowStep,
    discover_workflows, render_step_prompt, save_workflow, validate_workflow_spec,
};
