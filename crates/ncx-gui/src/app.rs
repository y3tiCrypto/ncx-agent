use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{CornerRadius, Frame, Margin, RichText, Stroke};
use egui_commonmark::CommonMarkCache;
use ncx_core::{
    AppConfig, ApprovalRequest, ConnectionProbe, ConnectionStatusSnapshot, Conversation,
    ConversationSummary, ConversationTurn, CoreEvent, McpServerSnapshot, ModelInfo, NcxRuntime,
    PlatformStatusResponse, ReceiptLookup, SkillSummary, StatsMetricsResponse, ThemeMode,
    ToastLevel, UiCommand, UsageQuery, UsageReport,
};

use crate::theme::{ThemePalette, apply_theme};
use crate::views;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Chat,
    Skills,
    Mcp,
    Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsTab {
    General,
    Connection,
    Models,
    Security,
    Appearance,
    About,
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
    pub app_icon_tex: Option<egui::TextureHandle>,
    pub config: AppConfig,
    pub applied_theme: ThemeMode,
    pub palette: ThemePalette,
    pub active_tab: ActiveTab,
    pub sidebar_collapsed: bool,
    pub show_sidebar_search: bool,

    // Antigravity-style floating Settings modal state
    pub show_settings_modal: bool,
    pub settings_tab: SettingsTab,
    pub settings_search: String,

    pub has_api_key: bool,
    pub status_snap: ConnectionStatusSnapshot,
    pub models: Arc<[ModelInfo]>,
    pub summaries: Vec<ConversationSummary>,
    pub active_conversation: Conversation,
    pub skills: Vec<SkillSummary>,
    pub inspected_skill: Option<(PathBuf, String)>,
    pub mcp_servers: Vec<McpServerSnapshot>,
    pub pending_approvals: Vec<ApprovalRequest>,
    pub connection_probe: Option<std::result::Result<ConnectionProbe, String>>,
    pub testing_connection: bool,

    // Bounded Markdown rendering cache (cleared when switching/clearing chats to cap RAM).
    pub markdown_cache: CommonMarkCache,
    pub composer_text: String,
    pub chat_search: String,
    pub model_search: String,
    pub show_model_picker: bool,
    pub auto_scroll_chat: bool,

    // Settings & Forms state
    pub api_key_input: String,
    pub mcp_vault_name_input: String,
    pub mcp_vault_secret_input: String,
    pub new_profile_name: String,
    pub new_profile_url: String,
    pub new_profile_is_on_prem: bool,
    pub show_add_profile_form: bool,
    pub new_skill: NewSkillDraft,
    pub new_mcp: NewMcpDraft,
    pub usage_ui: UsageUiState,

    pub toasts: Vec<ToastItem>,
}

impl NcxAgentApp {
    pub fn new(
        ctx: &egui::Context,
        runtime: NcxRuntime,
        icon_data: Option<egui::IconData>,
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
            app_icon_tex,
            config: AppConfig::default(),
            applied_theme: default_mode,
            palette,
            active_tab: ActiveTab::Chat,
            sidebar_collapsed: false,
            show_sidebar_search: false,
            show_settings_modal: false,
            settings_tab: SettingsTab::General,
            settings_search: String::new(),
            has_api_key: false,
            status_snap: ConnectionStatusSnapshot::default(),
            models: Arc::from(Vec::new()),
            summaries: Vec::new(),
            active_conversation: Conversation::new(),
            skills: Vec::new(),
            inspected_skill: None,
            mcp_servers: Vec::new(),
            pending_approvals: Vec::new(),
            connection_probe: None,
            testing_connection: false,
            markdown_cache: CommonMarkCache::default(),
            composer_text: String::new(),
            chat_search: String::new(),
            model_search: String::new(),
            show_model_picker: false,
            auto_scroll_chat: false,
            api_key_input: String::new(),
            mcp_vault_name_input: "mcp_ncx_api_key".to_owned(),
            mcp_vault_secret_input: String::new(),
            new_profile_name: String::new(),
            new_profile_url: "http://192.168.1.50:8080/v1".to_owned(),
            new_profile_is_on_prem: true,
            show_add_profile_form: false,
            new_skill: NewSkillDraft::default(),
            new_mcp: NewMcpDraft::default(),
            usage_ui: UsageUiState::default(),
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
        self.config.workspace_path = Some(folder.clone());
        self.config.recent_workspaces.retain(|p| p != &folder);
        self.config.recent_workspaces.insert(0, folder);
        self.config.recent_workspaces.truncate(6);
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
        self.config.theme = match self.config.theme {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        self.applied_theme = self.config.theme;
        self.palette = apply_theme(ctx, self.config.theme);
        self.send(UiCommand::SaveConfig(Box::new(self.config.clone())));
    }

    pub fn reset_markdown_cache(&mut self) {
        self.markdown_cache = CommonMarkCache::default();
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
                self.summaries = summaries;
                self.active_conversation = *active_conversation;
                self.has_api_key = has_api_key;
                self.skills = skills;
                self.mcp_servers = mcp_servers;
                self.reset_markdown_cache();
            }
            CoreEvent::ConfigUpdated {
                config,
                has_api_key,
            } => {
                self.config = *config;
                if self.applied_theme != self.config.theme {
                    self.applied_theme = self.config.theme;
                    self.palette = apply_theme(ctx, self.config.theme);
                }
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
                self.reset_markdown_cache();
                self.auto_scroll_chat = true;
            }
            CoreEvent::TurnStarted {
                conversation_id,
                turn_id,
                model_id,
            } => {
                if self.active_conversation.id == conversation_id {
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
                                    usage: None,
                                    meta: None,
                                    interrupted: false,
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
            } => {
                self.pending_approvals.clear();
                if self.active_conversation.id == conversation_id {
                    if let Some(ConversationTurn::Assistant(a)) =
                        self.active_conversation.turns.iter_mut().rev().find(
                            |t| matches!(t, ConversationTurn::Assistant(a) if a.id == turn_id),
                        )
                    {
                        a.usage = usage;
                        a.meta = meta;
                        a.interrupted = interrupted;
                    }
                    for f in touched_files {
                        self.active_conversation.record_touched_file(&f);
                    }
                }
            }
            CoreEvent::SkillsLoaded(skills) => {
                self.skills = skills;
            }
            CoreEvent::SkillContentLoaded { path, content } => {
                self.inspected_skill = Some((path, content));
            }
            CoreEvent::McpSnapshots(snaps) => {
                self.mcp_servers = snaps;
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
            CoreEvent::NavigateToTab(tab) => match tab {
                "skills" => self.active_tab = ActiveTab::Skills,
                "mcp" => self.active_tab = ActiveTab::Mcp,
                "usage" => self.open_usage_and_fetch(),
                "settings" => self.open_settings(SettingsTab::General),
                _ => self.active_tab = ActiveTab::Chat,
            },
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
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-16.0, 52.0))
            .show(ctx, |ui| {
                ui.vertical(|ui| {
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
                                ui.set_max_width(360.0);
                                ui.horizontal(|ui| {
                                    crate::theme::status_dot(ui, stripe);
                                    ui.label(
                                        RichText::new(&toast.message)
                                            .size(12.5)
                                            .color(p.text_primary),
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
        if self.show_settings_modal && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.show_settings_modal = false;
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

        // Optional Right Contextual Panel (closed by default for uncluttered Antigravity feel)
        if self.active_tab == ActiveTab::Chat && self.config.show_inspector {
            let insp_frame = Frame::NONE
                .fill(self.palette.bg_sidebar)
                .stroke(Stroke::new(1.0, self.palette.border_subtle))
                .inner_margin(Margin::same(14));
            egui::Panel::right("ncx_inspector")
                .resizable(true)
                .default_size(280.0)
                .min_size(230.0)
                .max_size(380.0)
                .frame(insp_frame)
                .show(ui, |ui| {
                    views::inspector::show(self, ui);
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
                    ActiveTab::Skills => views::skills::show(self, ui),
                    ActiveTab::Mcp => views::mcp::show(self, ui),
                    ActiveTab::Usage => views::usage::show(self, ui),
                }
            });

        // Antigravity-style Two-Column Floating Settings Modal Overlay
        if self.show_settings_modal {
            views::settings::show_modal(self, &ctx);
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
