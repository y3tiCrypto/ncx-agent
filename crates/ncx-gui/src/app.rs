use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{CornerRadius, Frame, Margin, RichText, Stroke};
use egui_commonmark::CommonMarkCache;
use ncx_core::{
    AppConfig, ApprovalRequest, AudioDeviceList, CapturedWindow, ConnectionProbe,
    ConnectionStatusSnapshot, Conversation, ConversationSummary, ConversationTurn, CoreEvent,
    GitRepoStatus, JarvisRoutine, McpServerSnapshot, MemoryCategory, MemoryEntry, MemoryScope,
    MemoryStats, ModelInfo, MonitorInfo, NcxRuntime, NcxSdkUpdateStatus, PlatformStatusResponse,
    PromptAttachment, QueuedPrompt, ReceiptLookup, RepoMemoryStatus, ScheduledJob, SkillSummary,
    StatsMetricsResponse, SwarmSnapshot, ThemeMode, ToastLevel, UiCommand, UpdateCheckOutcome,
    UsageQuery, UsageReport, VoiceState, VoiceStatusSnapshot, WebPageSnapshot, WorkspaceGitDiff,
};
use uuid::Uuid;

use crate::theme::{ThemePalette, apply_theme};
use crate::views;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Chat,
    Memory,
    Skills,
    Mcp,
    Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RightPanelTab {
    Changes,
    Files,
    Swarm,
    Web,
    Context,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangesFilter {
    ActiveTurn,
    WorkspaceGit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilesFilter {
    TouchedAndCreated,
    AllWorkspace,
}

#[derive(Default)]
pub struct WebPanelState {
    pub url_input: String,
    pub loading: bool,
    pub current: Option<std::result::Result<WebPageSnapshot, String>>,
    pub history: Vec<String>,
    pub history_index: usize,
}

pub type FilePreviewResult = std::result::Result<(String, usize, bool), String>;

pub struct BtwPanelState {
    pub question: String,
    pub loading: bool,
    pub answer: Option<std::result::Result<String, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillSourceFilter {
    All,
    Active,
    Custom,
    Bundled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryScopeFilter {
    All,
    Workspace,
    Global,
}

pub struct MemoryUiState {
    pub scope_filter: MemoryScopeFilter,
    pub search_query: String,
    pub editor_open: bool,
    pub editing_id: Option<Uuid>,
    pub draft_scope: MemoryScope,
    pub draft_category: MemoryCategory,
    pub draft_title: String,
    pub draft_content: String,
    pub draft_tags_csv: String,
    pub draft_pinned: bool,
}

impl Default for MemoryUiState {
    fn default() -> Self {
        Self {
            scope_filter: MemoryScopeFilter::All,
            search_query: String::new(),
            editor_open: false,
            editing_id: None,
            draft_scope: MemoryScope::Workspace,
            draft_category: MemoryCategory::Fact,
            draft_title: String::new(),
            draft_content: String::new(),
            draft_tags_csv: String::new(),
            draft_pinned: false,
        }
    }
}

impl MemoryUiState {
    pub fn open_new(&mut self, has_workspace: bool) {
        self.editor_open = true;
        self.editing_id = None;
        self.draft_scope = if has_workspace {
            MemoryScope::Workspace
        } else {
            MemoryScope::Global
        };
        self.draft_category = MemoryCategory::Fact;
        self.draft_title.clear();
        self.draft_content.clear();
        self.draft_tags_csv.clear();
        self.draft_pinned = false;
    }

    pub fn open_edit(&mut self, entry: &MemoryEntry) {
        self.editor_open = true;
        self.editing_id = Some(entry.id);
        self.draft_scope = entry.scope;
        self.draft_category = entry.category;
        self.draft_title = entry.title.clone();
        self.draft_content = entry.content.clone();
        self.draft_tags_csv = entry.tags.join(", ");
        self.draft_pinned = entry.pinned;
    }

    pub fn close_editor(&mut self) {
        self.editor_open = false;
        self.editing_id = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    General,
    Connection,
    Models,
    Voice,
    Routines,
    Security,
    Appearance,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPickerFilter {
    All,
    Vision,
    Coding,
    Reasoning,
    Frontier,
    FastEdge,
    ImageVideo,
}

impl ModelPickerFilter {
    pub const ALL: &'static [Self] = &[
        Self::All,
        Self::Vision,
        Self::Coding,
        Self::Reasoning,
        Self::Frontier,
        Self::FastEdge,
        Self::ImageVideo,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Vision => "Vision",
            Self::Coding => "Coding",
            Self::Reasoning => "Reasoning",
            Self::Frontier => "Frontier",
            Self::FastEdge => "Fast & Edge",
            Self::ImageVideo => "Image & Video",
        }
    }

    pub fn matches(self, model: &ModelInfo) -> bool {
        match self {
            Self::All => true,
            Self::Vision => model.supports_vision(),
            Self::Coding => model.catalog_category() == ncx_core::ModelCategory::CodingSwe,
            Self::Reasoning => model.catalog_category() == ncx_core::ModelCategory::DeepReasoning,
            Self::Frontier => model.catalog_category() == ncx_core::ModelCategory::FrontierMoe,
            Self::FastEdge => model.catalog_category() == ncx_core::ModelCategory::FastEdge,
            Self::ImageVideo => matches!(
                model.catalog_category(),
                ncx_core::ModelCategory::ImageGen | ncx_core::ModelCategory::TextToVideo
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UsagePeriodTab {
    Days7,
    Days30,
    Month,
    Range,
}

pub struct ToastItem {
    pub level: ToastLevel,
    pub message: String,
    pub created_at: Instant,
}

#[derive(Default)]
pub struct NewSkillDraft {
    pub open: bool,
    pub workspace: bool,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub body: String,
}

pub struct NewMcpDraft {
    pub open: bool,
    pub name: String,
    pub is_http: bool,
    pub command: String,
    pub args_csv: String,
    pub env_lines: String,
    pub url: String,
    pub auth_vault_key: String,
    pub trusted: bool,
    pub require_approval: bool,
}

impl Default for NewMcpDraft {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            is_http: false,
            command: String::new(),
            args_csv: String::new(),
            env_lines: String::new(),
            url: "http://127.0.0.1:8000/mcp".to_owned(),
            auth_vault_key: String::new(),
            trusted: false,
            require_approval: true,
        }
    }
}

pub struct UsageUiState {
    pub period_tab: UsagePeriodTab,
    pub month_input: String,
    pub from_input: String,
    pub to_input: String,
    pub receipt_input: String,
    pub stats_timespan: String,
    pub report: Option<std::result::Result<UsageReport, String>>,
    pub receipt: Option<std::result::Result<ReceiptLookup, String>>,
    pub stats: Option<std::result::Result<StatsMetricsResponse, String>>,
    pub status: Option<std::result::Result<PlatformStatusResponse, String>>,
    pub loading_usage: bool,
    pub loading_receipt: bool,
    pub loading_stats: bool,
    pub loading_status: bool,
}

impl Default for UsageUiState {
    fn default() -> Self {
        let today = jiff::Timestamp::now().to_string();
        let month_prefix = today.get(..7).unwrap_or("2026-12").to_owned();
        let day_prefix = today.get(..10).unwrap_or("2026-12-14").to_owned();
        Self {
            period_tab: UsagePeriodTab::Days30,
            month_input: month_prefix,
            from_input: day_prefix.clone(),
            to_input: day_prefix,
            receipt_input: String::new(),
            stats_timespan: "7d".to_owned(),
            report: None,
            receipt: None,
            stats: None,
            status: None,
            loading_usage: false,
            loading_receipt: false,
            loading_stats: false,
            loading_status: false,
        }
    }
}

pub struct NcxAgentApp {
    pub runtime: Option<NcxRuntime>,
    pub logs_dir: PathBuf,
    pub app_icon_tex: Option<egui::TextureHandle>,
    pub config: AppConfig,
    pub applied_theme: ThemeMode,
    pub palette: ThemePalette,
    pub active_tab: ActiveTab,
    pub sidebar_collapsed: bool,
    pub show_sidebar_search: bool,
    pub collapsed_projects: HashSet<String>,
    pub expanded_project_limits: HashSet<String>,

    // Antigravity-style floating Settings modal state
    pub show_settings_modal: bool,
    pub show_about_popup: bool,
    pub settings_tab: SettingsTab,
    pub settings_search: String,

    pub has_api_key: bool,
    pub status_snap: ConnectionStatusSnapshot,
    pub models: Arc<[ModelInfo]>,
    pub summaries: Vec<ConversationSummary>,
    pub active_conversation: Conversation,
    pub skills: Vec<SkillSummary>,
    pub skill_search: String,
    pub skill_source_filter: SkillSourceFilter,
    pub inspected_skill: Option<(PathBuf, String)>,
    pub memories: Vec<MemoryEntry>,
    pub suggested_memories: Vec<MemoryEntry>,
    pub repo_memory_status: RepoMemoryStatus,
    pub memory_stats: MemoryStats,
    pub last_turn_memory_pinned: usize,
    pub last_turn_memory_recalled: usize,
    pub session_folded_tokens_saved: u64,
    pub session_recall_tokens_saved: u64,
    pub memory_ui: MemoryUiState,
    pub mcp_servers: Vec<McpServerSnapshot>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub queued_prompts: Vec<QueuedPrompt>,
    pub workspace_files: Arc<[String]>,
    pub git_status: Option<GitRepoStatus>,
    pub pending_attachments: Vec<PromptAttachment>,
    pub connection_probe: Option<std::result::Result<ConnectionProbe, String>>,
    pub testing_connection: bool,
    pub update_status: Option<UpdateCheckOutcome>,

    // Bounded Markdown rendering cache (cleared when switching/clearing chats to cap RAM).
    pub markdown_cache: CommonMarkCache,
    // Bounded inline generated-media texture cache (max 16 textures, cleared on chat switch).
    pub media_textures: HashMap<Uuid, egui::TextureHandle>,
    pub media_texture_errors: HashMap<Uuid, String>,
    // Bounded inline attached/pasted image thumbnail cache (max 24 textures, cleared on chat switch).
    pub attachment_textures: HashMap<u64, egui::TextureHandle>,
    pub clipboard_paste_seq: u32,
    pub routed_model_badge: Option<Arc<str>>,
    pub active_turn_id: Option<Uuid>,
    pub active_turn_started_at: Option<Instant>,
    pub composer_text: String,
    pub chat_search: String,
    pub model_search: String,
    pub model_category_filter: ModelPickerFilter,
    pub show_model_picker: bool,
    pub show_command_palette: bool,
    pub command_palette_query: String,
    pub editing_turn: Option<(usize, String)>,
    pub expanded_review_turns: HashSet<Uuid>,
    pub right_panel_tab: RightPanelTab,
    pub changes_filter: ChangesFilter,
    pub review_turn_id: Option<Uuid>,
    pub loading_workspace_diff: bool,
    pub workspace_git_diff: Option<std::result::Result<WorkspaceGitDiff, String>>,
    pub files_filter: FilesFilter,
    pub files_panel_search: String,
    pub file_preview: Option<(String, FilePreviewResult)>,
    pub web_panel: WebPanelState,
    pub btw_panel: Option<BtwPanelState>,
    pub scheduled_jobs: Vec<ScheduledJob>,
    pub new_schedule_spec: String,
    pub new_schedule_prompt: String,
    pub swarm_goal_draft: String,
    pub swarm_board_input: String,
    pub swarm_snapshot: Option<SwarmSnapshot>,
    pub copied_tag: Option<(String, Instant)>,
    pub focus_composer_requested: bool,
    pub auto_scroll_chat: bool,

    // Settings & Forms state
    pub api_key_input: String,
    pub mcp_vault_name_input: String,
    pub mcp_vault_secret_input: String,
    pub installing_ncx_mcp: bool,
    pub ncx_mcp_installed: bool,
    pub checking_ncx_sdk_update: bool,
    pub ncx_sdk_status: Option<NcxSdkUpdateStatus>,
    pub new_profile_name: String,
    pub new_profile_url: String,
    pub new_profile_is_on_prem: bool,
    pub show_add_profile_form: bool,
    pub confirm_wipe_local_data: bool,
    pub new_skill: NewSkillDraft,
    pub new_mcp: NewMcpDraft,
    pub usage_ui: UsageUiState,

    // Hands-Free Voice Input & Output ("Jarvis Mode") UI state
    pub voice_status: VoiceStatusSnapshot,
    pub audio_devices: AudioDeviceList,
    pub audio_devices_loaded: bool,
    pub voice_phrases_input: String,

    // Jarvis Routines & Multi-Monitor Workspaces UI state
    pub routines: Vec<JarvisRoutine>,
    pub monitors: Vec<MonitorInfo>,
    pub monitors_loaded: bool,
    pub captured_windows_draft: Option<Vec<(bool, CapturedWindow)>>,
    pub capture_routine_name: String,
    pub capture_routine_phrase: String,
    pub editing_routine_id: Option<Uuid>,
    pub last_routine_summary: Option<(String, String)>,

    pub toasts: Vec<ToastItem>,
}

impl NcxAgentApp {
    pub fn new(
        ctx: &egui::Context,
        runtime: NcxRuntime,
        icon_data: Option<egui::IconData>,
        logs_dir: PathBuf,
    ) -> Self {
        let default_mode = ThemeMode::Dark;
        let palette = apply_theme(ctx, default_mode);
        let app_icon_tex = icon_data.map(|ic| {
            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [ic.width as usize, ic.height as usize],
                &ic.rgba,
            );
            ctx.load_texture("ncx_brand_icon", color_img, egui::TextureOptions::LINEAR)
        });
        Self {
            runtime: Some(runtime),
            logs_dir,
            app_icon_tex,
            config: AppConfig::default(),
            applied_theme: default_mode,
            palette,
            active_tab: ActiveTab::Chat,
            sidebar_collapsed: false,
            show_sidebar_search: false,
            collapsed_projects: HashSet::new(),
            expanded_project_limits: HashSet::new(),
            show_settings_modal: false,
            show_about_popup: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            has_api_key: false,
            status_snap: ConnectionStatusSnapshot::default(),
            models: Arc::from(Vec::new()),
            summaries: Vec::new(),
            active_conversation: Conversation::new(),
            skills: Vec::new(),
            skill_search: String::new(),
            skill_source_filter: SkillSourceFilter::All,
            inspected_skill: None,
            memories: Vec::new(),
            suggested_memories: Vec::new(),
            repo_memory_status: RepoMemoryStatus::None,
            memory_stats: MemoryStats::default(),
            last_turn_memory_pinned: 0,
            last_turn_memory_recalled: 0,
            session_folded_tokens_saved: 0,
            session_recall_tokens_saved: 0,
            memory_ui: MemoryUiState::default(),
            mcp_servers: Vec::new(),
            pending_approvals: Vec::new(),
            queued_prompts: Vec::new(),
            workspace_files: Arc::from(Vec::new()),
            git_status: None,
            pending_attachments: Vec::new(),
            connection_probe: None,
            testing_connection: false,
            update_status: None,
            markdown_cache: CommonMarkCache::default(),
            media_textures: HashMap::new(),
            media_texture_errors: HashMap::new(),
            attachment_textures: HashMap::new(),
            clipboard_paste_seq: 0,
            routed_model_badge: None,
            active_turn_id: None,
            active_turn_started_at: None,
            composer_text: String::new(),
            chat_search: String::new(),
            model_search: String::new(),
            model_category_filter: ModelPickerFilter::All,
            show_model_picker: false,
            show_command_palette: false,
            command_palette_query: String::new(),
            editing_turn: None,
            expanded_review_turns: HashSet::new(),
            right_panel_tab: RightPanelTab::Changes,
            changes_filter: ChangesFilter::ActiveTurn,
            review_turn_id: None,
            loading_workspace_diff: false,
            workspace_git_diff: None,
            files_filter: FilesFilter::TouchedAndCreated,
            files_panel_search: String::new(),
            file_preview: None,
            web_panel: WebPanelState::default(),
            btw_panel: None,
            scheduled_jobs: Vec::new(),
            new_schedule_spec: String::new(),
            new_schedule_prompt: String::new(),
            swarm_goal_draft: String::new(),
            swarm_board_input: String::new(),
            swarm_snapshot: None,
            copied_tag: None,
            focus_composer_requested: false,
            auto_scroll_chat: false,
            api_key_input: String::new(),
            mcp_vault_name_input: "mcp_ncx_api_key".to_owned(),
            mcp_vault_secret_input: String::new(),
            installing_ncx_mcp: false,
            ncx_mcp_installed: ncx_core::find_ncx_mcp_executable().is_some(),
            checking_ncx_sdk_update: false,
            ncx_sdk_status: None,
            new_profile_name: String::new(),
            new_profile_url: "http://192.168.1.50:8080/v1".to_owned(),
            new_profile_is_on_prem: true,
            show_add_profile_form: false,
            confirm_wipe_local_data: false,
            new_skill: NewSkillDraft::default(),
            new_mcp: NewMcpDraft::default(),
            usage_ui: UsageUiState::default(),
            voice_status: VoiceStatusSnapshot::default(),
            audio_devices: AudioDeviceList::default(),
            audio_devices_loaded: false,
            voice_phrases_input: "hi jarvis, hey jarvis, jarvis".to_owned(),
            routines: Vec::new(),
            monitors: Vec::new(),
            monitors_loaded: false,
            captured_windows_draft: None,
            capture_routine_name: "Morning Desk".to_owned(),
            capture_routine_phrase: "morning desk".to_owned(),
            editing_routine_id: None,
            last_routine_summary: None,
            toasts: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn new_for_test(ctx: &egui::Context) -> Self {
        let default_mode = ThemeMode::Dark;
        let palette = apply_theme(ctx, default_mode);
        Self {
            runtime: None,
            logs_dir: std::env::temp_dir(),
            app_icon_tex: None,
            config: AppConfig::default(),
            applied_theme: default_mode,
            palette,
            active_tab: ActiveTab::Chat,
            sidebar_collapsed: false,
            show_sidebar_search: false,
            collapsed_projects: HashSet::new(),
            expanded_project_limits: HashSet::new(),
            show_settings_modal: false,
            show_about_popup: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            has_api_key: false,
            status_snap: ConnectionStatusSnapshot::default(),
            models: Arc::from(Vec::new()),
            summaries: Vec::new(),
            active_conversation: Conversation::new(),
            skills: Vec::new(),
            skill_search: String::new(),
            skill_source_filter: SkillSourceFilter::All,
            inspected_skill: None,
            memories: Vec::new(),
            suggested_memories: Vec::new(),
            repo_memory_status: RepoMemoryStatus::None,
            memory_stats: MemoryStats::default(),
            last_turn_memory_pinned: 0,
            last_turn_memory_recalled: 0,
            session_folded_tokens_saved: 0,
            session_recall_tokens_saved: 0,
            memory_ui: MemoryUiState::default(),
            mcp_servers: Vec::new(),
            pending_approvals: Vec::new(),
            queued_prompts: Vec::new(),
            workspace_files: Arc::from(Vec::new()),
            git_status: None,
            pending_attachments: Vec::new(),
            connection_probe: None,
            testing_connection: false,
            update_status: None,
            markdown_cache: CommonMarkCache::default(),
            media_textures: HashMap::new(),
            media_texture_errors: HashMap::new(),
            attachment_textures: HashMap::new(),
            clipboard_paste_seq: 0,
            routed_model_badge: None,
            active_turn_id: None,
            active_turn_started_at: None,
            composer_text: String::new(),
            chat_search: String::new(),
            model_search: String::new(),
            model_category_filter: ModelPickerFilter::All,
            show_model_picker: false,
            show_command_palette: false,
            command_palette_query: String::new(),
            editing_turn: None,
            expanded_review_turns: HashSet::new(),
            right_panel_tab: RightPanelTab::Changes,
            changes_filter: ChangesFilter::ActiveTurn,
            review_turn_id: None,
            loading_workspace_diff: false,
            workspace_git_diff: None,
            files_filter: FilesFilter::TouchedAndCreated,
            files_panel_search: String::new(),
            file_preview: None,
            web_panel: WebPanelState::default(),
            btw_panel: None,
            scheduled_jobs: Vec::new(),
            new_schedule_spec: String::new(),
            new_schedule_prompt: String::new(),
            swarm_goal_draft: String::new(),
            swarm_board_input: String::new(),
            swarm_snapshot: None,
            copied_tag: None,
            focus_composer_requested: false,
            auto_scroll_chat: false,
            api_key_input: String::new(),
            mcp_vault_name_input: String::new(),
            mcp_vault_secret_input: String::new(),
            installing_ncx_mcp: false,
            ncx_mcp_installed: false,
            checking_ncx_sdk_update: false,
            ncx_sdk_status: None,
            new_profile_name: String::new(),
            new_profile_url: String::new(),
            new_profile_is_on_prem: true,
            show_add_profile_form: false,
            confirm_wipe_local_data: false,
            new_skill: NewSkillDraft::default(),
            new_mcp: NewMcpDraft::default(),
            usage_ui: UsageUiState::default(),
            voice_status: VoiceStatusSnapshot::default(),
            audio_devices: AudioDeviceList::default(),
            audio_devices_loaded: false,
            voice_phrases_input: "hi jarvis, hey jarvis, jarvis".to_owned(),
            routines: Vec::new(),
            monitors: Vec::new(),
            monitors_loaded: false,
            captured_windows_draft: None,
            capture_routine_name: "Morning Desk".to_owned(),
            capture_routine_phrase: "morning desk".to_owned(),
            editing_routine_id: None,
            last_routine_summary: None,
            toasts: Vec::new(),
        }
    }

    pub fn send(&self, cmd: UiCommand) {
        if let Some(rt) = &self.runtime {
            let _ = rt.send(cmd);
        }
    }

    pub fn open_settings(&mut self, tab: SettingsTab) {
        self.settings_tab = tab;
        self.show_settings_modal = true;
        if tab == SettingsTab::Voice {
            self.voice_phrases_input = self.config.voice.wake_phrases.join(", ");
            if !self.audio_devices_loaded {
                self.send(UiCommand::RefreshAudioDevices);
            }
        } else if tab == SettingsTab::Routines && !self.monitors_loaded {
            self.send(UiCommand::RefreshMonitors);
        }
    }

    pub fn open_right_panel(&mut self, tab: RightPanelTab) {
        self.active_tab = ActiveTab::Chat;
        self.right_panel_tab = tab;
        if !self.config.show_inspector {
            self.config.show_inspector = true;
            self.send(UiCommand::SaveConfig(Box::new(self.config.clone())));
        }
    }

    pub fn open_web_url(&mut self, url: String) {
        self.open_right_panel(RightPanelTab::Web);
        self.web_panel.url_input = url.clone();
        self.web_panel.loading = true;
        if self.web_panel.history.get(self.web_panel.history_index) != Some(&url) {
            if !self.web_panel.history.is_empty()
                && self.web_panel.history_index + 1 < self.web_panel.history.len()
            {
                self.web_panel
                    .history
                    .truncate(self.web_panel.history_index + 1);
            }
            self.web_panel.history.push(url.clone());
            if self.web_panel.history.len() > 24 {
                self.web_panel.history.remove(0);
            }
            self.web_panel.history_index = self.web_panel.history.len().saturating_sub(1);
        }
        self.send(UiCommand::FetchWebPage(url));
    }

    pub fn open_usage_and_fetch(&mut self) {
        self.active_tab = ActiveTab::Usage;
        if self.usage_ui.report.is_none() && !self.usage_ui.loading_usage {
            self.usage_ui.loading_usage = true;
            self.send(UiCommand::FetchUsage(UsageQuery::Days(30)));
        }
        if self.usage_ui.stats.is_none() && !self.usage_ui.loading_stats {
            self.usage_ui.loading_stats = true;
            self.send(UiCommand::FetchStatsMetrics(
                self.usage_ui.stats_timespan.clone(),
            ));
        }
        if self.usage_ui.status.is_none() && !self.usage_ui.loading_status {
            self.usage_ui.loading_status = true;
            self.send(UiCommand::FetchPlatformStatus);
        }
    }

    pub fn select_workspace(&mut self, folder: PathBuf) {
        let key = ncx_core::normalize_workspace_key(&folder);
        self.collapsed_projects.remove(&key);
        self.config.workspace_path = Some(folder.clone());
        self.config
            .recent_workspaces
            .retain(|p| ncx_core::normalize_workspace_key(p) != key);
        self.config.recent_workspaces.insert(0, folder);
        self.config.recent_workspaces.truncate(12);
        self.send(UiCommand::SaveConfig(Box::new(self.config.clone())));
    }

    pub fn push_toast(&mut self, level: ToastLevel, message: impl Into<String>) {
        self.toasts.push(ToastItem {
            level,
            message: message.into(),
            created_at: Instant::now(),
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn active_model(&self) -> Option<&ModelInfo> {
        self.config
            .selected_model_id
            .as_ref()
            .and_then(|id| self.models.iter().find(|m| &m.id == id))
            .or_else(|| self.models.first())
    }

    pub fn active_model_max_ctx(&self) -> Option<u32> {
        self.active_model()
            .and_then(|m| m.effective_context_window())
    }

    pub fn active_context_budget(&self) -> ncx_core::ContextBudget {
        let model_ctx = self.active_model_max_ctx();
        let active_skills = self
            .skills
            .iter()
            .filter(|s| s.trusted && s.enabled)
            .count();
        let mcp_tools: usize = self.mcp_servers.iter().map(|s| s.tools.len()).sum();
        let mem_tokens = if self.config.memory.enabled {
            self.memory_stats
                .pinned_tokens
                .min(self.config.memory.budget_preset.pinned_limit_tokens())
        } else {
            0
        };
        ncx_core::estimate_conversation_budget_with_memory(
            &self.active_conversation,
            &self.composer_text,
            &self.pending_attachments,
            model_ctx,
            self.config.inference.num_ctx,
            active_skills,
            mcp_tools,
            mem_tokens,
            self.config.memory.fold_stale_tool_outputs,
        )
    }

    pub fn selected_model_display(&self) -> String {
        if let Some(id) = &self.config.selected_model_id {
            if let Some(m) = self.models.iter().find(|m| &m.id == id) {
                return m.display_name().to_owned();
            }
            return id.to_string();
        }
        if let Some(m) = self.models.first() {
            return m.display_name().to_owned();
        }
        "Select Model".to_owned()
    }

    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.config.theme = self.config.theme.toggle_dark_light();
        self.applied_theme = self.config.theme;
        self.palette = apply_theme(ctx, self.config.theme);
        self.send(UiCommand::SaveConfig(Box::new(self.config.clone())));
    }

    pub fn reset_markdown_cache(&mut self) {
        self.markdown_cache = CommonMarkCache::default();
        self.media_textures.clear();
        self.media_texture_errors.clear();
        self.attachment_textures.clear();
    }

    /// Attaches an RGBA image (from `egui::Event::PasteImage` or explicit `arboard` clipboard read)
    /// into `pending_attachments` as a bounded, base64-encoded PNG `PromptAttachment::Image` and
    /// immediately primes its inline thumbnail texture.
    pub fn attach_clipboard_rgba_image(
        &mut self,
        ctx: &egui::Context,
        width: usize,
        height: usize,
        rgba_bytes: &[u8],
    ) {
        if self.pending_attachments.len() >= 8 {
            self.push_toast(
                ToastLevel::Warning,
                "Maximum of 8 attachments per message reached.",
            );
            return;
        }
        self.clipboard_paste_seq = self.clipboard_paste_seq.saturating_add(1);
        let name = format!("clipboard-image-{}.png", self.clipboard_paste_seq);
        match encode_rgba_to_image_attachment(width, height, rgba_bytes, name) {
            Ok((att, preview_img)) => {
                if let PromptAttachment::Image { data_uri, .. } = &att {
                    let key = attachment_cache_key(data_uri);
                    if self.attachment_textures.len() >= 24 {
                        self.attachment_textures.clear();
                    }
                    let tex = ctx.load_texture(
                        format!("ncx_att_thumb_{key}"),
                        preview_img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.attachment_textures.insert(key, tex);
                }
                self.active_tab = ActiveTab::Chat;
                self.pending_attachments.push(att);
                self.focus_composer_requested = true;
            }
            Err(err) => {
                self.push_toast(ToastLevel::Warning, err);
            }
        }
    }

    /// Reads an image (or copied file list) directly from the native OS clipboard via `arboard`
    /// and attaches it to the active chat composer.
    pub fn paste_image_from_os_clipboard(&mut self, ctx: &egui::Context) {
        let Ok(mut cb) = arboard::Clipboard::new() else {
            self.push_toast(ToastLevel::Warning, "Could not open the system clipboard.");
            return;
        };
        if let Ok(img) = cb.get_image() {
            self.attach_clipboard_rgba_image(ctx, img.width, img.height, img.bytes.as_ref());
            return;
        }
        if let Ok(files) = cb.get().file_list() {
            let valid_files: Vec<PathBuf> = files.into_iter().filter(|p| p.is_file()).collect();
            if !valid_files.is_empty() {
                let remaining = 8usize.saturating_sub(self.pending_attachments.len());
                if remaining == 0 {
                    self.push_toast(
                        ToastLevel::Warning,
                        "Maximum of 8 attachments per message reached.",
                    );
                    return;
                }
                for path in valid_files.into_iter().take(remaining) {
                    self.send(UiCommand::AttachLocalPath(path));
                }
                self.active_tab = ActiveTab::Chat;
                self.focus_composer_requested = true;
                return;
            }
        }
        self.push_toast(
            ToastLevel::Info,
            "No image or file found in your clipboard. Copy a screenshot, image, or file first.",
        );
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        if let Some(rt) = &self.runtime {
            self.status_snap = rt.status_snapshot();
        }

        for _ in 0..64 {
            let ev = self.runtime.as_mut().and_then(NcxRuntime::try_recv_event);
            let Some(event) = ev else {
                break;
            };
            self.handle_event(ctx, event);
        }

        let now = Instant::now();
        self.toasts
            .retain(|t| now.duration_since(t.created_at) < Duration::from_secs(5));
        if let Some((_, ts)) = &self.copied_tag
            && now.duration_since(*ts) >= Duration::from_secs(2)
        {
            self.copied_tag = None;
        }
        // Keep spinner animations and live elapsed timers ticking smoothly (~10 Hz) while a turn
        // or media generation call is active; drops back to 0 Hz when idle.
        let any_panel_loading = self.web_panel.loading
            || self.loading_workspace_diff
            || self.btw_panel.as_ref().is_some_and(|b| b.loading)
            || self
                .swarm_snapshot
                .as_ref()
                .is_some_and(|s| s.status.is_active());
        let voice_animating = matches!(
            self.voice_status.state,
            VoiceState::Listening
                | VoiceState::Transcribing
                | VoiceState::Speaking
                | VoiceState::Enrolling { .. }
        );
        if self.status_snap.is_streaming
            || self.routed_model_badge.is_some()
            || any_panel_loading
            || voice_animating
        {
            if self.status_snap.is_streaming || self.routed_model_badge.is_some() {
                self.active_turn_started_at.get_or_insert(now);
            }
            ctx.request_repaint_after(Duration::from_millis(80));
        } else {
            self.active_turn_id = None;
            self.active_turn_started_at = None;
        }
    }

    fn handle_event(&mut self, ctx: &egui::Context, event: CoreEvent) {
        match event {
            CoreEvent::Initialized {
                config,
                summaries,
                active_conversation,
                has_api_key,
                skills,
                mcp_servers,
            } => {
                self.config = *config;
                if self.applied_theme != self.config.theme {
                    self.applied_theme = self.config.theme;
                    self.palette = apply_theme(ctx, self.config.theme);
                }
                crate::theme::apply_accessibility(
                    ctx,
                    self.config.ui_scale,
                    self.config.reduced_motion,
                );
                self.summaries = summaries;
                self.active_conversation = *active_conversation;
                self.has_api_key = has_api_key;
                self.skills = skills;
                self.mcp_servers = mcp_servers;
                self.voice_phrases_input = self.config.voice.wake_phrases.join(", ");
                self.reset_markdown_cache();
            }
            CoreEvent::ConfigUpdated {
                config,
                has_api_key,
            } => {
                self.config = *config;
                if self.voice_phrases_input.trim().is_empty() {
                    self.voice_phrases_input = self.config.voice.wake_phrases.join(", ");
                }
                if self.applied_theme != self.config.theme {
                    self.applied_theme = self.config.theme;
                    self.palette = apply_theme(ctx, self.config.theme);
                }
                crate::theme::apply_accessibility(
                    ctx,
                    self.config.ui_scale,
                    self.config.reduced_motion,
                );
                self.has_api_key = has_api_key;
            }
            CoreEvent::ModelsLoaded(models) => {
                self.models = models;
            }
            CoreEvent::ConnectionTested(res) => {
                self.testing_connection = false;
                self.connection_probe = Some(res);
            }
            CoreEvent::ConversationSummaries(summaries) => {
                self.summaries = summaries;
            }
            CoreEvent::ConversationLoaded(conv) => {
                self.active_conversation = *conv;
                self.pending_approvals.clear();
                self.active_turn_id = None;
                self.active_turn_started_at = None;
                self.editing_turn = None;
                self.expanded_review_turns.clear();
                self.reset_markdown_cache();
                self.auto_scroll_chat = true;
            }
            CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id,
                queued_user_prompt,
            } => {
                self.active_turn_id = Some(turn_id);
                self.active_turn_started_at = Some(Instant::now());
                if self.active_conversation.id == conversation_id {
                    if let Some(prompt_text) = queued_user_prompt {
                        self.active_conversation.push_user(prompt_text);
                    }
                    let already_exists =
                        self.active_conversation.turns.iter().any(
                            |t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id),
                        );
                    if !already_exists {
                        self.active_conversation
                            .turns
                            .push(ConversationTurn::Assistant(Box::new(
                                ncx_core::AssistantTurn {
                                    id: turn_id,
                                    timestamp_utc: String::new(),
                                    model_id,
                                    reasoning: String::new(),
                                    content: String::new(),
                                    tool_invocations: Vec::new(),
                                    generated_media: Vec::new(),
                                    usage: None,
                                    meta: None,
                                    interrupted: false,
                                    files_changed: None,
                                },
                            )));
                    }
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::StreamDelta {
                turn_id,
                content,
                reasoning,
            } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .rev()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                {
                    if !reasoning.is_empty() {
                        a.reasoning.push_str(&reasoning);
                    }
                    if !content.is_empty() {
                        a.content.push_str(&content);
                    }
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::TurnContentReplaced { turn_id, content } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .rev()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                {
                    a.content = content;
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::ToolCallUpdated { turn_id, record } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .rev()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                {
                    if let Some(existing) = a
                        .tool_invocations
                        .iter_mut()
                        .find(|r| r.call_id == record.call_id)
                    {
                        *existing = record;
                    } else {
                        a.tool_invocations.push(record);
                    }
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::ToolOutputDelta {
                turn_id,
                call_id,
                chunk,
            } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .rev()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                    && let Some(existing) =
                        a.tool_invocations.iter_mut().find(|r| r.call_id == call_id)
                {
                    if existing.output.len() < 64 * 1024 {
                        existing.output.push_str(&chunk);
                    }
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::MediaGenerated { turn_id, media } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .rev()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                    && !a.generated_media.iter().any(|m| m.id == media.id)
                {
                    a.generated_media.push(media);
                    self.auto_scroll_chat = true;
                }
            }
            CoreEvent::TemporaryModelRoute(routed) => {
                self.routed_model_badge = routed;
            }
            CoreEvent::ApprovalRequired(req) => {
                self.pending_approvals.push(req);
                self.auto_scroll_chat = true;
            }
            CoreEvent::TurnFinished {
                conversation_id,
                turn_id,
                usage,
                meta,
                interrupted,
                touched_files,
                files_changed,
                generated_media,
            } => {
                self.pending_approvals.clear();
                self.routed_model_badge = None;
                self.active_turn_id = None;
                self.active_turn_started_at = None;
                if self.active_conversation.id == conversation_id {
                    if let Some(ConversationTurn::Assistant(a)) =
                        self.active_conversation.turns.iter_mut().rev().find(
                            |t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id),
                        )
                    {
                        a.usage = usage;
                        a.meta = meta;
                        a.interrupted = interrupted;
                        a.files_changed = files_changed;
                        if !generated_media.is_empty() {
                            a.generated_media = generated_media;
                        }
                    }
                    for f in touched_files {
                        self.active_conversation.record_touched_file(&f);
                    }
                }
            }
            CoreEvent::QueuedPromptsUpdated(items) => {
                self.queued_prompts = items;
            }
            CoreEvent::TurnReverted { turn_id, .. } => {
                if let Some(ConversationTurn::Assistant(a)) = self
                    .active_conversation
                    .turns
                    .iter_mut()
                    .find(|t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id))
                    && let Some(fc) = a.files_changed.as_mut()
                {
                    fc.reverted = true;
                }
            }
            CoreEvent::WorkspaceContextUpdated { files, git } => {
                self.workspace_files = files;
                self.git_status = git;
            }
            CoreEvent::AttachmentReady(att) => {
                if self.pending_attachments.len() < 8 {
                    self.pending_attachments.push(att);
                } else {
                    self.push_toast(
                        ToastLevel::Warning,
                        "Maximum of 8 attachments per message reached.",
                    );
                }
            }
            CoreEvent::McpPromptResolved { text, .. } => {
                self.active_tab = ActiveTab::Chat;
                if !self.composer_text.trim().is_empty() {
                    self.composer_text.push_str("\n\n");
                }
                self.composer_text.push_str(&text);
                self.focus_composer_requested = true;
            }
            CoreEvent::SkillsLoaded(skills) => {
                self.skills = skills;
            }
            CoreEvent::SkillContentLoaded { path, content } => {
                self.inspected_skill = Some((path, content));
            }
            CoreEvent::MemoriesLoaded {
                entries,
                repo_status,
                stats,
            } => {
                self.memories = entries;
                self.repo_memory_status = repo_status;
                self.memory_stats = stats;
            }
            CoreEvent::SuggestedMemories(entries) => {
                for entry in entries {
                    if self.suggested_memories.len() >= 6 {
                        break;
                    }
                    if !self
                        .suggested_memories
                        .iter()
                        .any(|e| e.title.eq_ignore_ascii_case(&entry.title))
                    {
                        self.suggested_memories.push(entry);
                    }
                }
            }
            CoreEvent::TurnMemoryMetrics {
                pinned_count,
                recalled_count,
                folded_tokens_saved,
                recall_tokens_saved,
            } => {
                self.last_turn_memory_pinned = pinned_count;
                self.last_turn_memory_recalled = recalled_count;
                self.session_folded_tokens_saved = self
                    .session_folded_tokens_saved
                    .saturating_add(folded_tokens_saved);
                self.session_recall_tokens_saved = self
                    .session_recall_tokens_saved
                    .saturating_add(recall_tokens_saved);
            }
            CoreEvent::McpSnapshots(snaps) => {
                self.mcp_servers = snaps;
            }
            CoreEvent::NcxMcpInstallFinished(res) => {
                self.installing_ncx_mcp = false;
                if res.is_ok() {
                    self.ncx_mcp_installed = true;
                }
            }
            CoreEvent::NcxSdkStatusUpdated(status) => {
                self.checking_ncx_sdk_update = false;
                if status.installed_version.is_some() {
                    self.ncx_mcp_installed = true;
                }
                self.ncx_sdk_status = Some(status);
            }
            CoreEvent::UsageLoaded(res) => {
                self.usage_ui.loading_usage = false;
                self.usage_ui.report = Some(res);
            }
            CoreEvent::ReceiptLoaded(res) => {
                self.usage_ui.loading_receipt = false;
                self.usage_ui.receipt = Some(res);
            }
            CoreEvent::StatsMetricsLoaded(res) => {
                self.usage_ui.loading_stats = false;
                self.usage_ui.stats = Some(res);
            }
            CoreEvent::PlatformStatusLoaded(res) => {
                self.usage_ui.loading_status = false;
                self.usage_ui.status = Some(res);
            }
            CoreEvent::UpdateStatusChanged(outcome) => {
                self.update_status = Some(outcome);
            }
            CoreEvent::LocalDataWiped => {
                self.summaries.clear();
                self.active_conversation = Conversation::new();
                self.reset_markdown_cache();
                self.queued_prompts.clear();
                self.pending_attachments.clear();
                self.memories.clear();
                self.memory_stats = MemoryStats::default();
                self.session_folded_tokens_saved = 0;
                self.session_recall_tokens_saved = 0;
                self.last_turn_memory_pinned = 0;
                self.last_turn_memory_recalled = 0;
                self.confirm_wipe_local_data = false;
                self.voice_status = VoiceStatusSnapshot::default();
                self.routines.clear();
                self.editing_routine_id = None;
                self.captured_windows_draft = None;
            }
            CoreEvent::NavigateToTab(tab) => match tab {
                "memory" => self.active_tab = ActiveTab::Memory,
                "skills" => self.active_tab = ActiveTab::Skills,
                "mcp" => self.active_tab = ActiveTab::Mcp,
                "usage" => self.open_usage_and_fetch(),
                "routines" => self.open_settings(SettingsTab::Routines),
                "settings" => self.open_settings(SettingsTab::General),
                _ => self.active_tab = ActiveTab::Chat,
            },
            CoreEvent::OpenRightPanelTab(tab) => {
                let target = match tab {
                    "changes" => RightPanelTab::Changes,
                    "files" => RightPanelTab::Files,
                    "swarm" => RightPanelTab::Swarm,
                    "web" => RightPanelTab::Web,
                    _ => RightPanelTab::Context,
                };
                self.open_right_panel(target);
            }
            CoreEvent::WebPageLoaded(res) => {
                self.web_panel.loading = false;
                if let Ok(ref page) = res {
                    self.web_panel.url_input = page.url.clone();
                    if self.web_panel.history.last() != Some(&page.url) {
                        self.web_panel.history.push(page.url.clone());
                        if self.web_panel.history.len() > 24 {
                            self.web_panel.history.remove(0);
                        }
                        self.web_panel.history_index =
                            self.web_panel.history.len().saturating_sub(1);
                    }
                }
                self.web_panel.current = Some(res);
            }
            CoreEvent::WorkspaceFilePreviewLoaded { rel_path, result } => {
                self.file_preview = Some((rel_path, result));
            }
            CoreEvent::WorkspaceDiffLoaded(res) => {
                self.loading_workspace_diff = false;
                self.workspace_git_diff = Some(res);
            }
            CoreEvent::BtwAnswerStarted { question } => {
                self.btw_panel = Some(BtwPanelState {
                    question,
                    loading: true,
                    answer: None,
                });
            }
            CoreEvent::BtwAnswerFinished { question, answer } => {
                self.btw_panel = Some(BtwPanelState {
                    question,
                    loading: false,
                    answer: Some(answer),
                });
            }
            CoreEvent::ScheduledJobsUpdated(jobs) => {
                self.scheduled_jobs = jobs;
            }
            CoreEvent::SwarmUpdated(snap) => {
                self.swarm_snapshot = Some(*snap);
            }
            CoreEvent::VoiceStatusUpdated(snap) => {
                self.voice_status = snap;
            }
            CoreEvent::AudioDevicesLoaded(devices) => {
                self.audio_devices = devices;
                self.audio_devices_loaded = true;
            }
            CoreEvent::VoiceTranscriptReady {
                text,
                auto_submitted,
            } => {
                if auto_submitted {
                    self.active_tab = ActiveTab::Chat;
                    self.auto_scroll_chat = true;
                } else {
                    self.active_tab = ActiveTab::Chat;
                    self.composer_text = text;
                    self.focus_composer_requested = true;
                }
            }
            CoreEvent::RoutinesLoaded(routines) => {
                self.routines = routines;
            }
            CoreEvent::MonitorsLoaded(monitors) => {
                self.monitors = monitors;
                self.monitors_loaded = true;
            }
            CoreEvent::DesktopLayoutCaptured(windows) => {
                if windows.is_empty() {
                    self.push_toast(
                        ToastLevel::Warning,
                        "No visible desktop windows were detected to capture.",
                    );
                } else {
                    self.captured_windows_draft =
                        Some(windows.into_iter().map(|w| (true, w)).collect());
                    self.open_settings(SettingsTab::Routines);
                }
            }
            CoreEvent::RoutineExecuted {
                routine_name,
                summary,
            } => {
                self.last_routine_summary = Some((routine_name, summary));
            }
            CoreEvent::Toast { level, message } => {
                self.push_toast(level, message);
            }
        }
    }

    fn render_toasts(&self, ctx: &egui::Context) {
        if self.toasts.is_empty() {
            return;
        }
        let p = &self.palette;
        egui::Area::new(egui::Id::NULL.with("ncx_toasts"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-18.0, -18.0))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 8.0;
                    for toast in &self.toasts {
                        let stripe = match toast.level {
                            ToastLevel::Info => p.accent,
                            ToastLevel::Success => p.success,
                            ToastLevel::Warning => p.warning,
                            ToastLevel::Error => p.danger,
                        };
                        Frame::NONE
                            .fill(p.bg_elevated)
                            .stroke(Stroke::new(1.0, stripe))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.set_max_width(380.0);
                                ui.horizontal_top(|ui| {
                                    ui.add_space(1.0);
                                    crate::theme::status_dot(ui, stripe);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(&toast.message)
                                                .size(12.5)
                                                .color(p.text_primary),
                                        )
                                        .wrap(),
                                    );
                                });
                            });
                    }
                });
            });
    }
}

impl eframe::App for NcxAgentApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);

        // Global Antigravity-style keyboard shortcuts
        let (esc, ctrl_k, ctrl_n, ctrl_comma, ctrl_b, ctrl_l, ctrl_shift_space) = ctx.input(|i| {
            let cmd = i.modifiers.ctrl || i.modifiers.command;
            (
                i.key_pressed(egui::Key::Escape),
                cmd && i.key_pressed(egui::Key::K),
                cmd && i.key_pressed(egui::Key::N),
                cmd && i.key_pressed(egui::Key::Comma),
                cmd && i.key_pressed(egui::Key::B),
                cmd && i.key_pressed(egui::Key::L),
                cmd && i.modifiers.shift && i.key_pressed(egui::Key::Space),
            )
        });

        if esc && !egui::Popup::is_any_open(ctx) {
            if self.show_about_popup {
                self.show_about_popup = false;
            } else if self.show_command_palette {
                self.show_command_palette = false;
            } else if self.show_settings_modal {
                self.show_settings_modal = false;
            } else if self.show_model_picker {
                self.show_model_picker = false;
            } else if self.editing_turn.is_some() {
                self.editing_turn = None;
            } else if self.voice_status.state == VoiceState::Speaking {
                self.send(UiCommand::StopVoicePlayback);
            }
        }
        if ctrl_shift_space {
            self.send(UiCommand::ToggleLiveVoice);
        }
        if ctrl_k {
            self.show_command_palette = !self.show_command_palette;
            self.command_palette_query.clear();
        }
        if ctrl_n {
            self.active_tab = ActiveTab::Chat;
            self.send(UiCommand::NewConversation);
        }
        if ctrl_comma {
            self.open_settings(SettingsTab::General);
        }
        if ctrl_b {
            self.sidebar_collapsed = !self.sidebar_collapsed;
        }
        if ctrl_l {
            self.active_tab = ActiveTab::Chat;
            self.focus_composer_requested = true;
        }

        // Handle Ctrl+V / Cmd+V clipboard image paste directly into the chat prompt (Antigravity parity),
        // plus Ctrl+Shift+V / Cmd+Shift+V explicit OS clipboard image/file paste.
        let no_modal_open = !self.show_settings_modal
            && !self.show_model_picker
            && !self.show_command_palette
            && !self.show_about_popup;
        if no_modal_open && self.active_tab == ActiveTab::Chat {
            let (pasted_images, force_paste_media) = ctx.input(|i| {
                let imgs = i
                    .events
                    .iter()
                    .filter_map(|ev| match ev {
                        egui::Event::PasteImage(img) => Some(Arc::clone(img)),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                let cmd = i.modifiers.ctrl || i.modifiers.command;
                let shift_v = cmd && i.modifiers.shift && i.key_pressed(egui::Key::V);
                (imgs, shift_v)
            });
            for img in pasted_images {
                let [w, h] = img.resolution();
                self.attach_clipboard_rgba_image(ctx, w, h, img.as_raw());
            }
            if force_paste_media {
                self.paste_image_from_os_clipboard(ctx);
            }
        }

        // Handle Drag-and-Drop images & workspace files directly into composer attachments
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for path in dropped {
            self.active_tab = ActiveTab::Chat;
            self.send(UiCommand::AttachLocalPath(path));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Left Navigation Rail (Antigravity matte charcoal sidebar)
        let sidebar_frame = Frame::NONE
            .fill(self.palette.bg_sidebar)
            .stroke(Stroke::new(1.0, self.palette.border_subtle))
            .inner_margin(Margin::symmetric(10, 10));

        if self.sidebar_collapsed {
            egui::Panel::left("ncx_sidebar_mini")
                .exact_size(52.0)
                .frame(sidebar_frame)
                .show(ui, |ui| {
                    views::sidebar::show_collapsed(self, ui);
                });
        } else {
            egui::Panel::left("ncx_sidebar")
                .resizable(true)
                .default_size(252.0)
                .min_size(216.0)
                .max_size(340.0)
                .frame(sidebar_frame)
                .show(ui, |ui| {
                    views::sidebar::show_expanded(self, ui);
                });
        }

        // Antigravity Right-Hand 5-Tab Workspace Panel (`Changes`, `Files`, `Swarm`, `Web`, `Context`)
        if self.active_tab == ActiveTab::Chat && self.config.show_inspector {
            let insp_frame = Frame::NONE
                .fill(self.palette.bg_sidebar)
                .stroke(Stroke::new(1.0, self.palette.border_subtle))
                .inner_margin(Margin::same(12));
            egui::Panel::right("ncx_workspace_panel_v2")
                .resizable(true)
                .default_size(340.0)
                .min_size(300.0)
                .max_size(560.0)
                .frame(insp_frame)
                .show(ui, |ui| {
                    views::workspace_panel::show(self, ui);
                });
        }

        // Main Center Workspace
        let main_frame = Frame::NONE
            .fill(self.palette.bg_canvas)
            .inner_margin(Margin::same(0));
        egui::CentralPanel::default()
            .frame(main_frame)
            .show(ui, |ui| {
                // Minimal Antigravity Top Breadcrumb Header
                egui::Panel::top("ncx_top_breadcrumb")
                    .exact_size(44.0)
                    .frame(
                        Frame::NONE
                            .fill(self.palette.bg_canvas)
                            .stroke(Stroke::new(1.0, self.palette.border_subtle))
                            .inner_margin(Margin::symmetric(16, 0)),
                    )
                    .show(ui, |ui| {
                        views::show_top_bar(self, &ctx, ui);
                    });

                // Central View Content
                match self.active_tab {
                    ActiveTab::Chat => views::chat::show(self, ui),
                    ActiveTab::Memory => views::memory::show(self, ui),
                    ActiveTab::Skills => views::skills::show(self, ui),
                    ActiveTab::Mcp => views::mcp::show(self, ui),
                    ActiveTab::Usage => views::usage::show(self, ui),
                }
            });

        // Antigravity-style Two-Column Floating Settings Modal Overlay
        if self.show_settings_modal {
            views::settings::show_modal(self, &ctx);
        }

        // Global Ctrl+K Command Palette Overlay
        if self.show_command_palette {
            views::chat::render_command_palette_modal(self, &ctx);
        }

        // Compact About & Copyright Popup Modal
        if self.show_about_popup {
            views::settings::show_about_popup(self, &ctx);
        }

        self.render_toasts(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(rt) = self.runtime.take() {
            rt.shutdown();
        }
    }
}

pub fn parse_env_lines(raw: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() {
                map.insert(key.to_owned(), val.to_owned());
            }
        }
    }
    map
}

const MAX_CLIPBOARD_IMAGE_DIM: u32 = 2048;
const MAX_CLIPBOARD_PNG_BYTES: usize = 10 * 1024 * 1024;

pub fn attachment_cache_key(data_uri: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    data_uri.len().hash(&mut hasher);
    // Hash prefix + suffix + length for O(1) cache key without hashing multi-MB base64 strings every frame.
    let head_end = data_uri.len().min(256);
    data_uri.as_bytes()[..head_end].hash(&mut hasher);
    if data_uri.len() > 256 {
        let tail_start = data_uri.len().saturating_sub(256);
        data_uri.as_bytes()[tail_start..].hash(&mut hasher);
    }
    hasher.finish()
}

pub fn encode_rgba_to_image_attachment(
    width: usize,
    height: usize,
    rgba_bytes: &[u8],
    name: String,
) -> Result<(PromptAttachment, egui::ColorImage), String> {
    if width == 0 || height == 0 {
        return Err("Clipboard image has zero dimensions.".to_owned());
    }
    if width > 16_384 || height > 16_384 {
        return Err("Clipboard image exceeds maximum safe dimensions (16,384 px).".to_owned());
    }
    let expected = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "Clipboard image dimensions overflow.".to_owned())?;
    if rgba_bytes.len() != expected {
        return Err("Clipboard image buffer size mismatch.".to_owned());
    }

    let mut img = image::RgbaImage::from_raw(width as u32, height as u32, rgba_bytes.to_vec())
        .ok_or_else(|| "Could not construct RGBA image from clipboard.".to_owned())?;

    if img.width() > MAX_CLIPBOARD_IMAGE_DIM || img.height() > MAX_CLIPBOARD_IMAGE_DIM {
        let resized = image::DynamicImage::ImageRgba8(img).resize(
            MAX_CLIPBOARD_IMAGE_DIM,
            MAX_CLIPBOARD_IMAGE_DIM,
            image::imageops::FilterType::Triangle,
        );
        img = resized.to_rgba8();
    }

    let mut png_bytes = Vec::with_capacity((img.len() / 4).min(2 * 1024 * 1024));
    {
        use image::ImageEncoder;
        let encoder = image::codecs::png::PngEncoder::new(&mut png_bytes);
        encoder
            .write_image(
                img.as_raw(),
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|e| format!("Failed encoding clipboard image as PNG: {e}"))?;
    }
    if png_bytes.len() > MAX_CLIPBOARD_PNG_BYTES {
        return Err(format!(
            "Clipboard image ({:.1} MB) exceeds the 10 MB attachment limit.",
            png_bytes.len() as f64 / (1024.0 * 1024.0)
        ));
    }

    let preview = egui::ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    );
    let bytes_len = png_bytes.len();
    let b64 = ncx_core::tools::encode_base64(&png_bytes);
    let att = PromptAttachment::Image {
        name,
        mime: "image/png".to_owned(),
        data_uri: format!("data:image/png;base64,{b64}"),
        bytes_len,
    };
    Ok((att, preview))
}

pub fn get_or_load_attachment_texture(
    ctx: &egui::Context,
    cache: &mut HashMap<u64, egui::TextureHandle>,
    data_uri: &str,
) -> Option<egui::TextureHandle> {
    let key = attachment_cache_key(data_uri);
    if let Some(handle) = cache.get(&key) {
        return Some(handle.clone());
    }
    let raw = ncx_core::tools::decode_base64(data_uri, MAX_CLIPBOARD_PNG_BYTES).ok()?;
    let dyn_img = image::load_from_memory(&raw).ok()?;
    if dyn_img.width() == 0
        || dyn_img.height() == 0
        || dyn_img.width() > 4096
        || dyn_img.height() > 4096
    {
        return None;
    }
    let rgba = dyn_img.to_rgba8();
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    if cache.len() >= 24 {
        cache.clear();
    }
    let handle = ctx.load_texture(
        format!("ncx_att_thumb_{key}"),
        color_img,
        egui::TextureOptions::LINEAR,
    );
    cache.insert(key, handle.clone());
    Some(handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_downscales_clipboard_rgba_image_to_png_attachment() {
        // 1) Normal 8x6 RGBA image encodes cleanly to a PNG data URI.
        let small = vec![128u8; 8 * 6 * 4];
        let (att, preview) =
            encode_rgba_to_image_attachment(8, 6, &small, "clipboard-image-1.png".to_owned())
                .expect("small clipboard image should encode cleanly");
        assert_eq!(preview.resolution(), [8, 6]);
        match att {
            PromptAttachment::Image {
                name,
                mime,
                data_uri,
                bytes_len,
            } => {
                assert_eq!(name, "clipboard-image-1.png");
                assert_eq!(mime, "image/png");
                assert!(data_uri.starts_with("data:image/png;base64,"));
                assert!(bytes_len > 20);
                let decoded = ncx_core::tools::decode_base64(&data_uri, 1024 * 1024).unwrap();
                assert!(decoded.starts_with(&[0x89, b'P', b'N', b'G']));
            }
            _ => panic!("expected PromptAttachment::Image"),
        }

        // 2) Oversized 3000x1500 screenshot automatically downscales proportionally <= 2048px.
        let large = vec![64u8; 3000 * 1500 * 4];
        let (_, scaled_preview) =
            encode_rgba_to_image_attachment(3000, 1500, &large, "wide.png".to_owned())
                .expect("oversized screenshot should downscale cleanly");
        assert_eq!(scaled_preview.resolution(), [2048, 1024]);
    }

    #[test]
    fn paste_image_event_attaches_clipboard_image_and_primes_thumbnail() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let pasted = egui::ColorImage::from_rgba_unmultiplied([4, 4], &[200u8; 4 * 4 * 4]);

        let [pw, ph] = pasted.resolution();
        app.attach_clipboard_rgba_image(&ctx, pw, ph, pasted.as_raw());
        assert_eq!(app.pending_attachments.len(), 1);
        assert_eq!(app.attachment_textures.len(), 1);
        assert!(app.focus_composer_requested);
        assert!(
            app.pending_attachments[0]
                .display_label()
                .starts_with("clipboard-image-1.png")
        );
    }
}
