use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::config::{CLOUD_GATEWAY_PRESETS, ROUTING_MODES};
use ncx_core::{
    AgentMode, ApprovalPolicy, ConnectionProfile, MAX_NUM_CTX, MIN_NUM_CTX, MemoryBudgetPreset,
    MemorySavePolicy, PrivacyShieldMode, ProfileKind, ReasoningEffort, SecretString, ThemeMode,
    ToastLevel, UiCommand,
};
use uuid::Uuid;

use crate::app::{NcxAgentApp, SettingsTab};
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, format_tokens_short, hairline_divider, pill_badge,
    segmented_control, selectable_option_card, sidebar_nav_row, status_dot, styled_button,
};

struct SettingsNavEntry {
    tab: SettingsTab,
    icon: Icon,
    label: &'static str,
    keywords: &'static str,
}

const SETTINGS_NAV: &[SettingsNavEntry] = &[
    SettingsNavEntry {
        tab: SettingsTab::General,
        icon: Icon::Sliders,
        label: "General",
        keywords: "general mode agent plan chat approval permissions enter ctrl send input",
    },
    SettingsNavEntry {
        tab: SettingsTab::Connection,
        icon: Icon::Cloud,
        label: "NCX Connection",
        keywords: "connection cloud on-prem lan profile url gateway api key vault keychain tls pem test",
    },
    SettingsNavEntry {
        tab: SettingsTab::Models,
        icon: Icon::Sparkle,
        label: "Models & Inference",
        keywords: "models inference reasoning effort thinking routing keep alive vram ctx context temperature tokens steps memory persistent recall bm25 embeddings warm kv cache fold",
    },
    SettingsNavEntry {
        tab: SettingsTab::Security,
        icon: Icon::Shield,
        label: "Security & Privacy",
        keywords: "security privacy shield redact strict approval policy command timeout sandbox encryption wipe export",
    },
    SettingsNavEntry {
        tab: SettingsTab::Appearance,
        icon: Icon::Sun,
        label: "Appearance",
        keywords: "appearance theme dark light mode color zoom scale motion",
    },
    SettingsNavEntry {
        tab: SettingsTab::About,
        icon: Icon::Info,
        label: "About",
        keywords: "about version copyright zioteria nucompute license diagnostics",
    },
];

pub fn show_about_popup(app: &mut NcxAgentApp, ctx: &egui::Context) {
    let p = app.palette;
    let mut close_requested = false;
    let mut open_full_about = false;

    let backdrop_col = if p.is_dark {
        Color32::from_black_alpha(150)
    } else {
        Color32::from_black_alpha(70)
    };

    let popup_frame = Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(14))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 2,
            color: Color32::from_black_alpha(if p.is_dark { 160 } else { 45 }),
        })
        .inner_margin(Margin::same(22));

    let modal_resp = egui::Modal::new(egui::Id::NULL.with("ncx_about_copyright_modal"))
        .backdrop_color(backdrop_col)
        .frame(popup_frame)
        .show(ctx, |ui| {
            ui.set_width(390.0);

            // Top row: Icon + Title + Close X
            ui.horizontal(|ui| {
                if let Some(tex) = &app.app_icon_tex {
                    ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(42.0, 42.0)));
                    ui.add_space(10.0);
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("NCX-Agent")
                                .size(16.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        pill_badge(
                            ui,
                            &format!("v{}", ncx_core::APP_VERSION),
                            p.accent_card_bg,
                            p.accent,
                        );
                    });
                    ui.label(
                        RichText::new("AI Agent Workspace for NuCompute Exchange")
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if icon_button(
                        ui,
                        Icon::Close,
                        14.0,
                        p.text_muted,
                        p.bg_hover,
                        "Close (Esc)",
                    )
                    .clicked()
                    {
                        close_requested = true;
                    }
                });
            });

            ui.add_space(14.0);
            hairline_divider(ui, &p);
            ui.add_space(14.0);

            // Attribution & Copyright Box
            Frame::NONE
                .fill(p.bg_canvas)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 28.0).max(200.0));
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(
                                "Coded and Developed by Zioteria LTD on behalf of NuCompute Exchange",
                            )
                            .size(13.0)
                            .strong()
                            .color(p.text_primary),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("© Zioteria LTD • Licensed under the MIT License")
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    });
                });

            ui.add_space(16.0);

            // Footer Actions
            ui.horizontal(|ui| {
                let details_btn = styled_button(
                    &p,
                    "Diagnostics & Details",
                    ButtonTone::Secondary,
                    148.0,
                    BTN_HEIGHT_MD,
                );
                if ui.add(details_btn).clicked() {
                    open_full_about = true;
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let close_btn =
                        styled_button(&p, "Close", ButtonTone::Primary, 96.0, BTN_HEIGHT_MD);
                    if ui.add(close_btn).clicked() {
                        close_requested = true;
                    }
                });
            });
        });

    if open_full_about {
        app.show_about_popup = false;
        app.open_settings(SettingsTab::About);
    } else if modal_resp.should_close() || close_requested {
        app.show_about_popup = false;
    }
}

pub fn show_modal(app: &mut NcxAgentApp, ctx: &egui::Context) {
    let p = app.palette;
    let screen = ctx.content_rect();
    let mut close_requested = false;

    let backdrop_col = if p.is_dark {
        Color32::from_black_alpha(155)
    } else {
        Color32::from_black_alpha(75)
    };

    // Centered Antigravity-style Two-Column Floating Settings Modal.
    // Uses `egui::Modal` so the dimmed backdrop and modal card live in one unified modal layer,
    // making it impossible for the backdrop to rise above or dim the Settings dialog.
    let modal_w = (screen.width() - 64.0).clamp(620.0, 900.0);
    let modal_h = (screen.height() - 64.0).clamp(440.0, 640.0);

    let mut config_dirty = false;

    let modal_frame = Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(14))
        .shadow(egui::epaint::Shadow {
            offset: [0, 12],
            blur: 32,
            spread: 2,
            color: Color32::from_black_alpha(if p.is_dark { 160 } else { 45 }),
        })
        .inner_margin(Margin::same(0));

    let modal_resp = egui::Modal::new(egui::Id::NULL.with("ncx_settings_modal"))
        .backdrop_color(backdrop_col)
        .frame(modal_frame)
        .show(ctx, |ui| {
            ui.set_min_size(egui::vec2(modal_w, modal_h));
            ui.set_max_size(egui::vec2(modal_w, modal_h));

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);

                // LEFT NAVIGATION RAIL (204px) — explicit vertical layout inside Frame!
                let rail_w = 204.0;
                Frame::NONE
                    .fill(p.bg_sidebar)
                    .corner_radius(CornerRadius {
                        nw: 14,
                        sw: 14,
                        ne: 0,
                        se: 0,
                    })
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(rail_w - 24.0);
                            ui.set_height(modal_h - 24.0);
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                            render_settings_sidebar(app, ui);
                        });
                    });

                // Vertical 1px divider between rail and content
                let (div_rect, _) =
                    ui.allocate_exact_size(egui::vec2(1.0, modal_h), egui::Sense::hover());
                ui.painter().line_segment(
                    [div_rect.center_top(), div_rect.center_bottom()],
                    Stroke::new(1.0, p.border_subtle),
                );

                // RIGHT CONTENT PANE — explicit vertical layout inside Frame!
                let right_w = (modal_w - rail_w - 1.0).max(320.0);
                Frame::NONE
                    .fill(p.bg_surface)
                    .corner_radius(CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 14,
                        se: 14,
                    })
                    .inner_margin(Margin::symmetric(28, 22))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.set_width(right_w - 56.0);
                            ui.set_height(modal_h - 44.0);
                            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);

                            // Header row: Tab Title + Subtitle + Close X button
                            let (title, subtitle) = tab_header(app.settings_tab);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    ui.label(
                                        RichText::new(title)
                                            .size(18.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(subtitle).size(12.5).color(p.text_secondary),
                                    );
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::TOP),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            Icon::Close,
                                            14.0,
                                            p.text_secondary,
                                            p.bg_hover,
                                            "Close Settings (Esc)",
                                        )
                                        .clicked()
                                        {
                                            close_requested = true;
                                        }
                                    },
                                );
                            });

                            ui.add_space(16.0);

                            // Scrollable Settings Body
                            egui::ScrollArea::vertical()
                                .id_salt(("settings_body", app.settings_tab))
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    let body_w = ui.available_width();
                                    ui.set_width(body_w);
                                    match app.settings_tab {
                                        SettingsTab::General => {
                                            render_general_tab(app, ui, &mut config_dirty);
                                        }
                                        SettingsTab::Connection => {
                                            render_connection_tab(app, ui, &mut config_dirty);
                                        }
                                        SettingsTab::Models => {
                                            render_models_tab(app, ui, &mut config_dirty);
                                        }
                                        SettingsTab::Security => {
                                            render_security_tab(app, ui, &mut config_dirty);
                                        }
                                        SettingsTab::Appearance => {
                                            render_appearance_tab(app, ctx, ui, &mut config_dirty);
                                        }
                                        SettingsTab::About => {
                                            render_about_tab(app, ui);
                                        }
                                    }
                                    ui.add_space(12.0);
                                });
                        });
                    });
            });
        });

    if modal_resp.should_close() {
        close_requested = true;
    }

    if config_dirty {
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
    if close_requested {
        app.show_settings_modal = false;
    }
}

fn tab_header(tab: SettingsTab) -> (&'static str, &'static str) {
    match tab {
        SettingsTab::General => (
            "General",
            "Configure default agent workflow, tool permissions, and composer shortcuts.",
        ),
        SettingsTab::Connection => (
            "NCX Connection",
            "Switch between NCX Cloud gateways and On-Prem / LAN orchestrators with OS vault keys.",
        ),
        SettingsTab::Models => (
            "Models & Inference",
            "Tune NCX reasoning effort, routing engine, VRAM residency, and context limits.",
        ),
        SettingsTab::Security => (
            "Security & Privacy",
            "Control X-NCX-Privacy-Shield scrubbing, execution guardrails, and command timeouts.",
        ),
        SettingsTab::Appearance => (
            "Appearance",
            "Choose between Antigravity neutral-carbon Dark (Default) and crisp Light mode.",
        ),
        SettingsTab::About => (
            "About NCX-Agent",
            "AI Agent Workspace built directly for NuCompute Exchange.",
        ),
    }
}

fn render_settings_sidebar(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    // Search Settings input pill (Antigravity Settings left rail)
    Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                paint_icon(ui, Icon::Search, 12.0, p.text_muted);
                ui.add(
                    egui::TextEdit::singleline(&mut app.settings_search)
                        .hint_text("Search settings")
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width()),
                );
            });
        });

    ui.add_space(12.0);
    ui.label(RichText::new("Settings").size(11.5).color(p.text_muted));
    ui.add_space(4.0);

    let q = app.settings_search.trim().to_ascii_lowercase();
    let mut first_match = None;
    let mut current_matches = false;

    for entry in SETTINGS_NAV {
        let matches = q.is_empty()
            || entry.label.to_ascii_lowercase().contains(&q)
            || entry.keywords.contains(&q);
        if !matches {
            continue;
        }
        if first_match.is_none() {
            first_match = Some(entry.tab);
        }
        if entry.tab == app.settings_tab {
            current_matches = true;
        }
        if sidebar_nav_row(
            ui,
            &p,
            entry.icon,
            entry.label,
            app.settings_tab == entry.tab,
            None,
        ) {
            app.settings_tab = entry.tab;
        }
    }

    if !q.is_empty()
        && !current_matches
        && let Some(tab) = first_match
    {
        app.settings_tab = tab;
    }

    // Bottom pinned profile summary inside modal rail
    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        let dot = if app.has_api_key || !app.status_snap.is_cloud {
            p.success
        } else {
            p.warning
        };
        Frame::NONE
            .fill(p.bg_surface)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 20.0).max(80.0));
                ui.horizontal(|ui| {
                    status_dot(ui, dot);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            RichText::new(app.status_snap.profile_name.as_ref())
                                .size(12.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.label(
                            RichText::new(if app.status_snap.is_cloud {
                                "NCX Cloud"
                            } else {
                                "On-Prem / LAN"
                            })
                            .size(11.0)
                            .color(p.text_muted),
                        );
                    });
                });
            });
    });
}

fn grouped_settings_box(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    add_contents: impl FnOnce(&mut Ui),
) {
    let w = ui.available_width();
    Frame::NONE
        .fill(p.bg_canvas)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width((w - 32.0).max(160.0));
            add_contents(ui);
        });
}

fn setting_row(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    title: &str,
    description: &str,
    right_control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        let total_w = ui.available_width();
        let left_w = ((total_w - 20.0) * 0.50).max(150.0);
        ui.vertical(|ui| {
            ui.set_width(left_w);
            ui.set_max_width(left_w);
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .size(13.0)
                        .strong()
                        .color(p.text_primary),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(description)
                        .size(11.5)
                        .color(p.text_secondary),
                )
                .wrap(),
            );
        });
        ui.add_space(16.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            right_control(ui);
        });
    });
}

fn render_general_tab(app: &mut NcxAgentApp, ui: &mut Ui, config_dirty: &mut bool) {
    let p = app.palette;

    ui.label(
        RichText::new("Agent Mode")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(6.0);

    // Side-by-side selectable cards matching Antigravity's General -> Interface Layout cards
    let gap = 12.0;
    let card_w = ((ui.available_width() - gap * 2.0) / 3.0).max(140.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if selectable_option_card(
            ui,
            &p,
            card_w,
            app.config.agent_mode == AgentMode::Agent,
            Icon::Code,
            "Agent",
            "Full workspace tools, file diffs, shell commands, and MCP execution.",
        ) {
            app.config.agent_mode = AgentMode::Agent;
            *config_dirty = true;
        }
        if selectable_option_card(
            ui,
            &p,
            card_w,
            app.config.agent_mode == AgentMode::Plan,
            Icon::Layers,
            "Plan (Read-Only)",
            "Inspects files and maps out architecture without mutating workspace files.",
        ) {
            app.config.agent_mode = AgentMode::Plan;
            *config_dirty = true;
        }
        if selectable_option_card(
            ui,
            &p,
            card_w,
            app.config.agent_mode == AgentMode::Chat,
            Icon::Sparkle,
            "Direct Chat",
            "NCX LLM conversation with safe read-only web lookup; no filesystem or shell access.",
        ) {
            app.config.agent_mode = AgentMode::Chat;
            *config_dirty = true;
        }
    });

    ui.add_space(18.0);
    ui.label(
        RichText::new("Permissions")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(6.0);

    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "Tool Approval Policy",
            "Auto-Read runs read tools automatically; Turbo auto-approves safe edits, MCP tools, and standard commands.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.approval_policy,
                    &[
                        (ApprovalPolicy::AutoReadAskMutate, "Auto-Read"),
                        (ApprovalPolicy::Turbo, "Turbo"),
                        (ApprovalPolicy::AskAlways, "Ask Always"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );
        if app.config.approval_policy.is_turbo() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Turbo Mode active: standard workspace edits, trusted MCP tools, and safe shell commands run without prompting. High-risk commands (rm -rf, curl, sudo, git push, etc.) and sensitive files (.git, .env, keys) always still prompt.",
                )
                .size(11.5)
                .color(p.warning),
            );
        }
    });

    ui.add_space(18.0);
    ui.label(
        RichText::new("Input Box")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(6.0);

    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "Send message",
            "Choose which key combination submits a prompt in the chat composer.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.send_with_ctrl_enter,
                    &[(false, "Enter"), (true, "Ctrl+Enter")],
                ) {
                    *config_dirty = true;
                }
            },
        );
        ui.add_space(8.0);
        hairline_divider(ui, &p);
        ui.add_space(8.0);
        setting_row(
            ui,
            &p,
            "Context Inspector Panel",
            "Show the right-hand session telemetry and workspace files panel in Chat.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.show_inspector,
                    &[(false, "Hidden"), (true, "Visible")],
                ) {
                    *config_dirty = true;
                }
            },
        );
        ui.add_space(8.0);
        hairline_divider(ui, &p);
        ui.add_space(8.0);
        let is_cloud = app.status_snap.is_cloud;
        setting_row(
            ui,
            &p,
            "Cloud-Only Auto-Update Checks",
            if is_cloud {
                "Checks GitHub Releases on Cloud profiles (verified via hybrid Ed25519 + ML-DSA-65 manifests). Always disabled on On-Prem."
            } else {
                "Strictly disabled on On-Prem / LAN profiles (zero outbound update traffic)."
            },
            |ui| {
                if is_cloud {
                    if ui
                        .add(styled_button(
                            &p,
                            "Check Now",
                            ButtonTone::Secondary,
                            96.0,
                            BTN_HEIGHT_MD,
                        ))
                        .clicked()
                    {
                        app.send(UiCommand::CheckForUpdates);
                    }
                    if segmented_control(
                        ui,
                        &p,
                        &mut app.config.auto_check_updates,
                        &[(false, "Off"), (true, "Cloud Auto")],
                    ) {
                        *config_dirty = true;
                    }
                } else {
                    pill_badge(ui, "Disabled (On-Prem)", p.bg_elevated, p.text_muted);
                }
            },
        );
        if let Some(status) = &app.update_status {
            ui.add_space(4.0);
            let msg = match status {
                ncx_core::UpdateCheckOutcome::DisabledOnPrem => {
                    "Updates disabled for On-Prem profile (zero outbound network calls).".to_owned()
                }
                ncx_core::UpdateCheckOutcome::DisabledByUser => {
                    "Automatic update checks are turned off.".to_owned()
                }
                ncx_core::UpdateCheckOutcome::UpToDate { current } => {
                    format!("NCX-Agent v{current} is up to date.")
                }
                ncx_core::UpdateCheckOutcome::UpdateAvailable(u) => {
                    format!("New release v{} available: {}", u.version, u.notes_summary)
                }
                ncx_core::UpdateCheckOutcome::CheckFailed(e) => {
                    format!("Update check note: {e}")
                }
            };
            ui.label(RichText::new(msg).size(11.5).color(p.text_muted));
        }
    });

    ui.add_space(18.0);
    ui.label(
        RichText::new("Keyboard Shortcuts")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(6.0);

    grouped_settings_box(ui, &p, |ui| {
        for (idx, (label, keys)) in [
            ("Command Palette", "Ctrl+K"),
            ("New Conversation", "Ctrl+N"),
            ("Open Settings", "Ctrl+,"),
            ("Toggle Sidebar", "Ctrl+B"),
            ("Focus Composer", "Ctrl+L"),
            ("Dismiss Modal / Overlay", "Esc"),
        ]
        .into_iter()
        .enumerate()
        {
            if idx > 0 {
                ui.add_space(5.0);
                hairline_divider(ui, &p);
                ui.add_space(5.0);
            }
            ui.horizontal(|ui| {
                ui.label(RichText::new(label).size(12.5).color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_badge(ui, keys, p.bg_elevated, p.text_primary);
                });
            });
        }
    });
}

fn render_connection_tab(app: &mut NcxAgentApp, ui: &mut Ui, config_dirty: &mut bool) {
    let p = app.palette;

    // Top Deployment Mode Cards (Cloud vs On-Prem quick switch or indicator)
    let is_active_cloud = app.config.active_profile().is_some_and(|pr| pr.is_cloud());
    let first_cloud_id = app
        .config
        .profiles
        .iter()
        .find(|pr| pr.is_cloud())
        .map(|pr| pr.id);
    let first_onprem_id = app
        .config
        .profiles
        .iter()
        .find(|pr| !pr.is_cloud())
        .map(|pr| pr.id);

    let gap = 12.0;
    let half_w = ((ui.available_width() - gap) * 0.5).max(180.0);
    let mut switch_profile_to: Option<Uuid> = None;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if selectable_option_card(
            ui,
            &p,
            half_w,
            is_active_cloud,
            Icon::Cloud,
            "NCX Cloud",
            "Official HTTPS *.ncx.one regional gateways with verified TLS and metered billing.",
        ) && !is_active_cloud
            && let Some(id) = first_cloud_id
        {
            switch_profile_to = Some(id);
        }
        if selectable_option_card(
            ui,
            &p,
            half_w,
            !is_active_cloud,
            Icon::Server,
            "On-Prem / LAN Orchestrator",
            "Point directly to a local or private-network NCX orchestrator with optional Custom CA.",
        ) && is_active_cloud
            && let Some(id) = first_onprem_id
        {
            switch_profile_to = Some(id);
        }
    });

    ui.add_space(16.0);

    // Active Profile Header + Test Connection + Add Profile toggle
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Active Profile")
                .size(13.0)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let test_btn = styled_button(
                &p,
                if app.testing_connection {
                    "Testing..."
                } else {
                    "Test Connection"
                },
                ButtonTone::Primary,
                128.0,
                BTN_HEIGHT_MD,
            );
            if ui.add(test_btn).clicked() && !app.testing_connection {
                app.testing_connection = true;
                app.send(UiCommand::TestConnection);
            }

            let add_btn = styled_button(
                &p,
                if app.show_add_profile_form {
                    "Close Form"
                } else {
                    "+ New Profile"
                },
                ButtonTone::Secondary,
                128.0,
                BTN_HEIGHT_MD,
            );
            if ui.add(add_btn).clicked() {
                app.show_add_profile_form = !app.show_add_profile_form;
            }
        });
    });

    // Connection Probe Inline Result
    if let Some(probe) = &app.connection_probe {
        ui.add_space(6.0);
        match probe {
            Ok(ok) => {
                Frame::NONE
                    .fill(p.bg_canvas)
                    .stroke(Stroke::new(1.0, p.success))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            status_dot(ui, p.success);
                            ui.label(
                                RichText::new(format!(
                                    "Connected to {} — {} models in {}ms • {}{}",
                                    ok.endpoint_url,
                                    ok.model_count,
                                    ok.latency_ms,
                                    ok.tls_kx_label,
                                    ok.status_message
                                        .as_deref()
                                        .map(|s| format!(" ({s})"))
                                        .unwrap_or_default()
                                ))
                                .size(12.0)
                                .color(p.success),
                            );
                        });
                    });
            }
            Err(err) => {
                Frame::NONE
                    .fill(p.bg_canvas)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(format!("Connection failed: {err}"))
                                .size(12.0)
                                .color(p.danger),
                        );
                    });
            }
        }
    }

    ui.add_space(8.0);

    // Optional Add New Profile Drawer
    if app.show_add_profile_form {
        grouped_settings_box(ui, &p, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Create Connection Profile")
                        .size(13.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    segmented_control(
                        ui,
                        &p,
                        &mut app.new_profile_is_on_prem,
                        &[(false, "NCX Cloud"), (true, "On-Prem / LAN")],
                    );
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Name").size(12.0).color(p.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut app.new_profile_name)
                        .hint_text("e.g. Lab GPU Cluster")
                        .desired_width(180.0),
                );
                ui.label(RichText::new("URL").size(12.0).color(p.text_secondary));
                ui.add(
                    egui::TextEdit::singleline(&mut app.new_profile_url)
                        .desired_width((ui.available_width() - 135.0).max(160.0)),
                );
                let create_btn =
                    styled_button(&p, "Create", ButtonTone::Primary, 88.0, BTN_HEIGHT_MD);
                if ui.add(create_btn).clicked() && !app.new_profile_name.trim().is_empty() {
                    let id = Uuid::new_v4();
                    let kind = if app.new_profile_is_on_prem {
                        ProfileKind::OnPrem {
                            base_url: app.new_profile_url.trim().to_owned(),
                            custom_ca_pem_path: None,
                            auth_optional: true,
                            tls_pin_sha256: None,
                            allowed_hosts: Vec::new(),
                        }
                    } else {
                        ProfileKind::Cloud {
                            gateway_url: if app.new_profile_url.contains("ncx.one") {
                                app.new_profile_url.trim().to_owned()
                            } else {
                                "https://api.ncx.one/v1".to_owned()
                            },
                        }
                    };
                    app.config.profiles.push(ConnectionProfile {
                        id,
                        name: std::mem::take(&mut app.new_profile_name),
                        kind,
                    });
                    app.config.active_profile_id = id;
                    app.show_add_profile_form = false;
                    *config_dirty = true;
                }
            });
        });
        ui.add_space(10.0);
    }

    // Active Profile Details Card
    grouped_settings_box(ui, &p, |ui| {
        let active_name = app
            .config
            .active_profile()
            .map(|pr| pr.name.clone())
            .unwrap_or_else(|| "Select...".to_owned());

        setting_row(
            ui,
            &p,
            "Selected Profile",
            "Choose which saved NCX endpoint is active across Chat and Usage.",
            |ui| {
                if app.config.profiles.len() > 1 {
                    let del_btn =
                        styled_button(&p, "Delete", ButtonTone::Danger, 78.0, BTN_HEIGHT_SM);
                    if ui.add(del_btn).clicked() {
                        let del_id = app.config.active_profile_id;
                        app.config.profiles.retain(|pr| pr.id != del_id);
                        app.config.sanitize();
                        *config_dirty = true;
                    }
                }
                egui::ComboBox::from_id_salt("settings_profile_combo")
                    .selected_text(active_name)
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for prof in &app.config.profiles {
                            let sel = prof.id == app.config.active_profile_id;
                            let label = format!(
                                "{} ({})",
                                prof.name,
                                if prof.is_cloud() { "Cloud" } else { "On-Prem" }
                            );
                            if ui.selectable_label(sel, label).clicked() {
                                switch_profile_to = Some(prof.id);
                            }
                        }
                    });
            },
        );

        ui.add_space(8.0);
        hairline_divider(ui, &p);
        ui.add_space(8.0);

        let active_id = app.config.active_profile_id;
        if let Some(prof) = app.config.active_profile_mut() {
            setting_row(
                ui,
                &p,
                "Profile Label",
                "Friendly name displayed in the top bar and sidebar.",
                |ui| {
                    if ui
                        .add(egui::TextEdit::singleline(&mut prof.name).desired_width(230.0))
                        .changed()
                    {
                        *config_dirty = true;
                    }
                },
            );

            ui.add_space(8.0);
            hairline_divider(ui, &p);
            ui.add_space(8.0);

            match &mut prof.kind {
                ProfileKind::Cloud { gateway_url } => {
                    setting_row(
                        ui,
                        &p,
                        "Regional Gateway",
                        "Strict HTTPS certificate verification against official *.ncx.one hosts.",
                        |ui| {
                            egui::ComboBox::from_id_salt("cloud_gw_preset")
                                .selected_text(gateway_url.as_str())
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for (label, url) in CLOUD_GATEWAY_PRESETS {
                                        if ui
                                            .selectable_label(
                                                gateway_url == url,
                                                format!("{label} ({url})"),
                                            )
                                            .clicked()
                                        {
                                            *gateway_url = (*url).to_owned();
                                            *config_dirty = true;
                                        }
                                    }
                                });
                        },
                    );
                }
                ProfileKind::OnPrem {
                    base_url,
                    custom_ca_pem_path,
                    auth_optional,
                    tls_pin_sha256,
                    allowed_hosts,
                } => {
                    setting_row(
                        ui,
                        &p,
                        "Orchestrator Base URL",
                        "Local or LAN NCX OpenAI-compatible base endpoint (e.g. http://192.168.1.50:8080/v1).",
                        |ui| {
                            if ui
                                .add(egui::TextEdit::singleline(base_url).desired_width(260.0))
                                .changed()
                            {
                                *config_dirty = true;
                            }
                        },
                    );
                    ui.add_space(8.0);
                    hairline_divider(ui, &p);
                    ui.add_space(8.0);
                    setting_row(
                        ui,
                        &p,
                        "Custom Root CA / Self-Signed Cert (PEM)",
                        &custom_ca_pem_path
                            .as_ref()
                            .map(|pb| pb.display().to_string())
                            .unwrap_or_else(|| {
                                "Using OS System Trust Store (select internal CA or self-signed .pem/.crt for private HTTPS)"
                                    .to_owned()
                            }),
                        |ui| {
                            if custom_ca_pem_path.is_some()
                                && ui
                                    .add(styled_button(
                                        &p,
                                        "Clear",
                                        ButtonTone::Secondary,
                                        96.0,
                                        BTN_HEIGHT_SM,
                                    ))
                                    .clicked()
                            {
                                *custom_ca_pem_path = None;
                                *config_dirty = true;
                            }
                            if ui
                                .add(styled_button(
                                    &p,
                                    "Select PEM...",
                                    ButtonTone::Secondary,
                                    108.0,
                                    BTN_HEIGHT_SM,
                                ))
                                .clicked()
                                && let Some(file) = rfd::FileDialog::new()
                                    .add_filter("PEM Certificate", &["pem", "crt", "cer"])
                                    .pick_file()
                            {
                                *custom_ca_pem_path = Some(file);
                                *config_dirty = true;
                            }
                        },
                    );
                    ui.add_space(8.0);
                    if ui
                        .checkbox(
                            auth_optional,
                            "Allow unauthenticated LAN requests when no API key is stored",
                        )
                        .changed()
                    {
                        *config_dirty = true;
                    }
                    ui.add_space(8.0);
                    hairline_divider(ui, &p);
                    ui.add_space(8.0);
                    let mut hosts_csv = allowed_hosts.join(", ");
                    setting_row(
                        ui,
                        &p,
                        "Allowed Hosts Policy (Optional)",
                        "Comma-separated hostnames/IPs allowed for this On-Prem profile (empty = unrestricted).",
                        |ui| {
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut hosts_csv)
                                        .hint_text("e.g. 127.0.0.1, ncx.corp.local")
                                        .desired_width(240.0),
                                )
                                .changed()
                            {
                                *allowed_hosts = hosts_csv
                                    .split(',')
                                    .map(|s| s.trim().to_owned())
                                    .filter(|s| !s.is_empty())
                                    .collect();
                                *config_dirty = true;
                            }
                        },
                    );
                    ui.add_space(8.0);
                    let mut pin_str = tls_pin_sha256.clone().unwrap_or_default();
                    setting_row(
                        ui,
                        &p,
                        "Leaf TLS Cert SHA-256 Pin (Optional)",
                        "64-char hex SHA-256 leaf fingerprint for enterprise certificate pinning.",
                        |ui| {
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut pin_str)
                                        .hint_text("sha256:...")
                                        .desired_width(240.0),
                                )
                                .changed()
                            {
                                let t = pin_str.trim();
                                *tls_pin_sha256 = if t.is_empty() {
                                    None
                                } else {
                                    Some(t.to_owned())
                                };
                                *config_dirty = true;
                            }
                        },
                    );
                }
            }
        }

        ui.add_space(8.0);
        hairline_divider(ui, &p);
        ui.add_space(8.0);

        // OS Credential Vault API Key row
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("API Key (OS Credential Manager)")
                    .size(13.0)
                    .strong()
                    .color(p.text_primary),
            );
            pill_badge(
                ui,
                if app.has_api_key {
                    "Stored in OS Vault"
                } else {
                    "Not Set"
                },
                p.bg_elevated,
                if app.has_api_key {
                    p.success
                } else {
                    p.warning
                },
            );
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let input_w =
                (ui.available_width() - if app.has_api_key { 236.0 } else { 126.0 }).max(180.0);
            ui.add(
                egui::TextEdit::singleline(&mut app.api_key_input)
                    .password(true)
                    .hint_text("sk-mf-... or sk-ncx-... (never written to config.json)")
                    .desired_width(input_w),
            );
            let save_btn = styled_button(
                &p,
                "Save to Vault",
                ButtonTone::Primary,
                108.0,
                BTN_HEIGHT_MD,
            );
            if ui.add(save_btn).clicked() && !app.api_key_input.trim().is_empty() {
                let key = SecretString::new(std::mem::take(&mut app.api_key_input));
                app.send(UiCommand::SetProfileApiKey {
                    profile_id: active_id,
                    api_key: key,
                });
            }
            if app.has_api_key {
                let rm_btn = styled_button(&p, "Remove", ButtonTone::Danger, 108.0, BTN_HEIGHT_MD);
                if ui.add(rm_btn).clicked() {
                    app.send(UiCommand::ClearProfileApiKey(active_id));
                }
            }
        });
    });

    if let Some(pid) = switch_profile_to {
        app.send(UiCommand::SwitchProfile(pid));
    }
}

fn render_models_tab(app: &mut NcxAgentApp, ui: &mut Ui, config_dirty: &mut bool) {
    let p = app.palette;

    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "Reasoning Effort",
            "Controls thinking depth sent to NCX reasoning models (Auto / Off / Low / Medium / High).",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.inference.reasoning_effort,
                    &[
                        (ReasoningEffort::Auto, "Auto"),
                        (ReasoningEffort::None, "Off"),
                        (ReasoningEffort::Low, "Low"),
                        (ReasoningEffort::Medium, "Med"),
                        (ReasoningEffort::High, "High"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "NCX Routing Mode",
            "Select automatic routing, speculative decoding, consensus, or pipeline sharding.",
            |ui| {
                egui::ComboBox::from_id_salt("settings_routing_mode")
                    .selected_text(&app.config.inference.routing_mode)
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for rm in ROUTING_MODES {
                            if ui
                                .selectable_label(app.config.inference.routing_mode == *rm, *rm)
                                .clicked()
                            {
                                app.config.inference.routing_mode = (*rm).to_owned();
                                *config_dirty = true;
                            }
                        }
                    });
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "VRAM Keep-Alive",
            "Residency pinning on NCX inference workers (e.g. -1, 15m, 1h).",
            |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut app.config.inference.keep_alive)
                            .desired_width(90.0),
                    )
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        let active_model_info = app
            .active_model()
            .map(|m| (m.display_name().to_owned(), m.effective_context_window()));
        let active_max_ctx = active_model_info
            .as_ref()
            .and_then(|(_, limit)| *limit)
            .map(|c| c.clamp(MIN_NUM_CTX, MAX_NUM_CTX))
            .unwrap_or(MAX_NUM_CTX);
        let ctx_desc = match &active_model_info {
            Some((name, Some(limit))) => format!(
                "Requested token window on the NCX worker (max {} for {name}). Automatically clamped when switching to smaller models.",
                format_tokens_short(*limit as u64)
            ),
            _ => "Requested token window allocated on the NCX worker (up to 1M tokens for long-context models).".to_owned(),
        };
        let slider_min = if active_max_ctx > 4096 {
            4096
        } else {
            MIN_NUM_CTX.min(active_max_ctx)
        };

        // Full-width stacked block so Context Window preset pills never push the box wider.
        ui.vertical(|ui| {
            let block_w = ui.available_width();
            ui.set_max_width(block_w);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Context Window (num_ctx)")
                        .size(13.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    pill_badge(
                        ui,
                        &format!(
                            "{} tok",
                            format_tokens_short(app.config.inference.num_ctx as u64)
                        ),
                        p.bg_elevated,
                        p.accent,
                    );
                });
            });
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(RichText::new(&ctx_desc).size(11.5).color(p.text_secondary))
                    .wrap(),
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                for (val, label) in [
                    (16_384u32, "16K"),
                    (65_536, "64K"),
                    (131_072, "128K"),
                    (262_144, "256K"),
                    (MAX_NUM_CTX, "1M"),
                ] {
                    let allowed = val <= active_max_ctx;
                    let active = app.config.inference.num_ctx == val && allowed;
                    let btn = egui::Button::new(RichText::new(label).size(11.5).color(if active {
                        Color32::WHITE
                    } else if allowed {
                        p.text_secondary
                    } else {
                        p.text_muted
                    }))
                    .fill(if active { p.accent } else { p.bg_elevated })
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(6))
                    .min_size(egui::vec2(48.0, BTN_HEIGHT_SM));
                    let resp = ui.add_enabled(allowed, btn);
                    if !allowed {
                        resp.on_disabled_hover_text(format!(
                            "Exceeds active model max context window ({} tokens)",
                            format_tokens_short(active_max_ctx as u64)
                        ));
                    } else if resp.clicked() {
                        app.config.inference.num_ctx = val;
                        *config_dirty = true;
                    }
                }
                let at_max = app.config.inference.num_ctx == active_max_ctx;
                let max_btn = egui::Button::new(RichText::new("Max").size(11.5).color(if at_max {
                    Color32::WHITE
                } else {
                    p.accent
                }))
                .fill(if at_max { p.accent } else { p.accent_card_bg })
                .stroke(Stroke::new(1.0, p.accent_card_border))
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(48.0, BTN_HEIGHT_SM));
                if ui
                    .add(max_btn)
                    .on_hover_text(format!(
                        "Set to active model maximum ({} tokens)",
                        format_tokens_short(active_max_ctx as u64)
                    ))
                    .clicked()
                {
                    app.config.inference.num_ctx = active_max_ctx;
                    *config_dirty = true;
                }
            });
            ui.add_space(6.0);
            if active_max_ctx > slider_min {
                let step = if active_max_ctx >= 16_384 {
                    4096.0
                } else {
                    512.0
                };
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = (block_w - 104.0).clamp(140.0, 360.0);
                    if ui
                        .add(
                            egui::Slider::new(
                                &mut app.config.inference.num_ctx,
                                slider_min..=active_max_ctx,
                            )
                            .logarithmic(true)
                            .step_by(step),
                        )
                        .changed()
                    {
                        app.config.inference.num_ctx =
                            app.config.inference.num_ctx.min(active_max_ctx);
                        *config_dirty = true;
                    }
                });
            } else {
                ui.label(
                    RichText::new(format!("Fixed at {active_max_ctx} tokens for active model"))
                        .size(11.5)
                        .color(p.text_muted),
                );
            }
        });

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Temperature",
            "Lower values favor deterministic coding edits; higher values increase creativity.",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.inference.temperature,
                        0.0..=2.0,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Max Output Tokens",
            "Upper limit on completion tokens per model turn.",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.inference.max_tokens,
                        256..=32_768,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Max Agent Steps / Turn",
            "Hard cap on autonomous tool-call loops per user prompt to prevent runaway runs.",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.inference.max_agent_steps,
                        1..=30,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );
    });

    ui.add_space(14.0);
    grouped_settings_box(ui, &p, |ui| {
        ui.label(
            RichText::new("Persistent Memory & Token Savings")
                .size(12.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(8.0);

        setting_row(
            ui,
            &p,
            "Persistent Memory (Opt-In)",
            "Injects capped pinned facts and locally recalled workspace memories so you don't waste tokens re-explaining context.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.enabled,
                    &[(false, "Off"), (true, "On")],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Memory Token Budget",
            "Strict ceiling for Tier 1 Pinned + Tier 2 Recalled memory tokens per turn.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.budget_preset,
                    &[
                        (MemoryBudgetPreset::Compact, "Compact"),
                        (MemoryBudgetPreset::Balanced, "Balanced"),
                        (MemoryBudgetPreset::Rich, "Rich"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Agent Memory Save Policy",
            "Controls agent memory_save/memory_forget writes. Turns with untrusted tool output ALWAYS require explicit approval.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.save_policy,
                    &[
                        (MemorySavePolicy::AskBeforeSaving, "Ask"),
                        (MemorySavePolicy::AutoSaveFacts, "Auto-Save"),
                        (MemorySavePolicy::ManualOnly, "Manual"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Hybrid Semantic Recall (Opt-In)",
            "Off = 100% zero-token local BM25. On = blends NCX /v1/embeddings cosine similarity with BM25 (3s fallback).",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.hybrid_embeddings_enabled,
                    &[(false, "Local BM25"), (true, "Hybrid")],
                ) {
                    *config_dirty = true;
                }
            },
        );

        if app.config.memory.hybrid_embeddings_enabled {
            ui.add_space(8.0);
            setting_row(
                ui,
                &p,
                "Embedding Model ID",
                "NCX /v1/embeddings model used when Hybrid Semantic Recall is active.",
                |ui| {
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut app.config.memory.embedding_model)
                                .desired_width(210.0),
                        )
                        .changed()
                    {
                        *config_dirty = true;
                    }
                },
            );
        }

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "NCX Warm Context Pinning",
            "Sends an opaque SHA-256 X-NCX-Context-Pin header on NCX Cloud to reuse cached KV prefixes across Swarm nodes.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.warm_context_pin,
                    &[(true, "On"), (false, "Off")],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Fold Stale Tool Outputs",
            "Folds large tool outputs older than 3 turns into 1-line stubs before sending to NCX (full output stays visible in chat).",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.memory.fold_stale_tool_outputs,
                    &[(true, "On"), (false, "Off")],
                ) {
                    *config_dirty = true;
                }
            },
        );
    });

    ui.add_space(14.0);
    grouped_settings_box(ui, &p, |ui| {
        ui.label(
            RichText::new("Multi-Agent Swarm Mode (/swarm & /teamwork)")
                .size(12.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(8.0);

        setting_row(
            ui,
            &p,
            "Max Concurrent Workers",
            "Number of Swarm worker agents allowed to run simultaneously (default 4, max 8).",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.swarm.max_concurrent_workers,
                        ncx_core::MIN_SWARM_WORKERS..=ncx_core::MAX_SWARM_WORKERS,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Swarm Soft Spend Cap (USD)",
            "Pauses the Swarm and asks for confirmation before spending beyond this per-run limit.",
            |ui| {
                if ui
                    .add(
                        egui::Slider::new(&mut app.config.swarm.spend_cap_usd, 0.25..=25.0)
                            .step_by(0.25)
                            .prefix("$"),
                    )
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Max Steps / Worker",
            "Tool-call step ceiling for each spawned worker agent before reporting back to Coordinator.",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.swarm.max_steps_per_worker,
                        2..=30,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Specialist Model Routing",
            "Lets the Coordinator assign specialist live NCX models (coding, reasoning, fast) to workers.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.swarm.allow_specialist_models,
                    &[(true, "Auto"), (false, "Active Only")],
                ) {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Worker Workspace Isolation",
            "Shared workspace uses a per-file write mutex; Git Worktree isolates coding workers on separate branches.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.swarm.use_worktree_isolation,
                    &[(false, "Shared + Lock"), (true, "Git Worktree")],
                ) {
                    *config_dirty = true;
                }
            },
        );
    });
}

fn render_security_tab(app: &mut NcxAgentApp, ui: &mut Ui, config_dirty: &mut bool) {
    let p = app.palette;

    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "X-NCX-Privacy-Shield",
            "Gateway-level PII, secret, and prompt-injection protection applied before inference.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.inference.privacy_shield,
                    &[
                        (PrivacyShieldMode::Redact, "Redact"),
                        (PrivacyShieldMode::Strict, "Strict"),
                        (PrivacyShieldMode::Off, "Off"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );

        if app.config.inference.privacy_shield == PrivacyShieldMode::Off {
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Warning: Privacy Shield is OFF. Raw prompts will bypass automatic PII and credential scrubbing.",
                )
                .size(11.5)
                .color(p.danger),
            );
        }

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Tool Approval Policy",
            "High-risk shell commands and writes to .git / .env / keys ALWAYS require explicit approval — even in Turbo mode.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.approval_policy,
                    &[
                        (ApprovalPolicy::AutoReadAskMutate, "Auto-Read"),
                        (ApprovalPolicy::Turbo, "Turbo"),
                        (ApprovalPolicy::AskAlways, "Ask Always"),
                    ],
                ) {
                    *config_dirty = true;
                }
            },
        );
        if app.config.approval_policy.is_turbo() {
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Turbo Mode active: standard workspace edits, trusted MCP tools, and safe shell commands run automatically. High-risk commands and sensitive files still require confirmation.",
                )
                .size(11.5)
                .color(p.warning),
            );
        }

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Shell Command Timeout (s)",
            "Maximum duration allowed for an approved run_command invocation before termination.",
            |ui| {
                if ui
                    .add(egui::Slider::new(
                        &mut app.config.inference.command_timeout_secs,
                        5..=300,
                    ))
                    .changed()
                {
                    *config_dirty = true;
                }
            },
        );

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        setting_row(
            ui,
            &p,
            "Encrypt Local Conversations (At Rest)",
            "HKDF-SHA-512 + ChaCha20-Poly1305 (256-bit AEAD) keyed from the OS Credential Manager.",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.encrypt_local_conversations,
                    &[(false, "Off"), (true, "Encrypt")],
                ) {
                    *config_dirty = true;
                }
            },
        );
    });

    ui.add_space(14.0);

    // Live OS Sandbox & Post-Quantum Cryptography Posture Card
    let sandbox = ncx_core::active_sandbox_status();
    let pq_tls = ncx_core::ensure_pq_tls_provider();
    grouped_settings_box(ui, &p, |ui| {
        ui.label(
            RichText::new("Runtime Confinement & Post-Quantum Cryptography")
                .size(12.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("OS Process Sandbox")
                    .size(12.0)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                pill_badge(
                    ui,
                    &sandbox.label,
                    p.bg_elevated,
                    if sandbox.active { p.success } else { p.warning },
                );
            });
        });
        ui.label(
            RichText::new(&sandbox.details)
                .size(11.5)
                .color(p.text_muted),
        );
        ui.add_space(6.0);
        hairline_divider(ui, &p);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("In-Transit TLS Key Exchange")
                    .size(12.0)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let kx_badge = if pq_tls.pq_enabled {
                    format!("TLS 1.3 · {} (FIPS 203 Hybrid PQ)", pq_tls.preferred_kx)
                } else {
                    format!("TLS 1.3 · {}", pq_tls.preferred_kx)
                };
                pill_badge(
                    ui,
                    &kx_badge,
                    p.bg_elevated,
                    if pq_tls.pq_enabled {
                        p.success
                    } else {
                        p.accent
                    },
                );
            });
        });
        ui.label(
            RichText::new(
                "Protects Cloud & HTTPS On-Prem API keys and prompts against harvest-now, decrypt-later quantum attacks.",
            )
            .size(11.5)
            .color(p.text_muted),
        );
    });

    ui.add_space(14.0);

    // Local Data Governance: Export & Wipe
    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "Export Local Conversations",
            "Save all local conversations to portable JSON or readable Markdown.",
            |ui| {
                if ui
                    .add(styled_button(
                        &p,
                        "Export Markdown...",
                        ButtonTone::Secondary,
                        136.0,
                        BTN_HEIGHT_MD,
                    ))
                    .clicked()
                    && let Some(dest) = rfd::FileDialog::new()
                        .set_file_name("ncx-conversations.md")
                        .add_filter("Markdown", &["md"])
                        .save_file()
                {
                    app.send(UiCommand::ExportConversations {
                        path: dest,
                        markdown: true,
                    });
                }
                if ui
                    .add(styled_button(
                        &p,
                        "Export JSON...",
                        ButtonTone::Secondary,
                        136.0,
                        BTN_HEIGHT_MD,
                    ))
                    .clicked()
                    && let Some(dest) = rfd::FileDialog::new()
                        .set_file_name("ncx-conversations.json")
                        .add_filter("JSON", &["json"])
                        .save_file()
                {
                    app.send(UiCommand::ExportConversations {
                        path: dest,
                        markdown: false,
                    });
                }
            },
        );
        ui.add_space(8.0);
        hairline_divider(ui, &p);
        ui.add_space(8.0);
        setting_row(
            ui,
            &p,
            "Wipe All Local Data",
            "Permanently deletes all local conversation history, persistent memories, and diagnostic logs (OS vault keys remain intact).",
            |ui| {
                if app.confirm_wipe_local_data {
                    if ui
                        .add(styled_button(
                            &p,
                            "Cancel",
                            ButtonTone::Secondary,
                            112.0,
                            BTN_HEIGHT_MD,
                        ))
                        .clicked()
                    {
                        app.confirm_wipe_local_data = false;
                    }
                    let confirm = styled_button(
                        &p,
                        "Confirm Wipe",
                        ButtonTone::DangerSolid,
                        112.0,
                        BTN_HEIGHT_MD,
                    );
                    if ui.add(confirm).clicked() {
                        app.confirm_wipe_local_data = false;
                        app.send(UiCommand::WipeLocalData);
                    }
                } else {
                    let wipe_btn = styled_button(
                        &p,
                        "Wipe History & Logs",
                        ButtonTone::Danger,
                        152.0,
                        BTN_HEIGHT_MD,
                    );
                    if ui.add(wipe_btn).clicked() {
                        app.confirm_wipe_local_data = true;
                    }
                }
            },
        );
    });
}

fn render_appearance_tab(
    app: &mut NcxAgentApp,
    ctx: &egui::Context,
    ui: &mut Ui,
    config_dirty: &mut bool,
) {
    let p = app.palette;

    let gap = 14.0;
    let half_w = ((ui.available_width() - gap) * 0.5).max(180.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if selectable_option_card(
            ui,
            &p,
            half_w,
            app.config.theme == ThemeMode::Dark,
            Icon::Moon,
            "Dark Mode (Default)",
            "Pure neutral carbon canvas (#0A0A0C) with matte charcoal rails and quiet hairline depth.",
        ) {
            app.config.theme = ThemeMode::Dark;
            app.applied_theme = ThemeMode::Dark;
            app.palette = crate::theme::apply_theme(ctx, ThemeMode::Dark);
            *config_dirty = true;
        }
        if selectable_option_card(
            ui,
            &p,
            half_w,
            app.config.theme == ThemeMode::Light,
            Icon::Sun,
            "Light Mode",
            "Crisp studio white workspace with subtle zinc dividers and high-contrast typography.",
        ) {
            app.config.theme = ThemeMode::Light;
            app.applied_theme = ThemeMode::Light;
            app.palette = crate::theme::apply_theme(ctx, ThemeMode::Light);
            *config_dirty = true;
        }
    });

    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if selectable_option_card(
            ui,
            &p,
            half_w,
            app.config.theme == ThemeMode::HighContrastDark,
            Icon::Moon,
            "High-Contrast Dark (WCAG AAA)",
            "Pure black canvas (#000000), crisp white text, and high-visibility borders for maximum legibility.",
        ) {
            app.config.theme = ThemeMode::HighContrastDark;
            app.applied_theme = ThemeMode::HighContrastDark;
            app.palette = crate::theme::apply_theme(ctx, ThemeMode::HighContrastDark);
            *config_dirty = true;
        }
        if selectable_option_card(
            ui,
            &p,
            half_w,
            app.config.theme == ThemeMode::HighContrastLight,
            Icon::Sun,
            "High-Contrast Light (WCAG AAA)",
            "Pure white canvas with deep black ink and bold focus outlines for daylight accessibility.",
        ) {
            app.config.theme = ThemeMode::HighContrastLight;
            app.applied_theme = ThemeMode::HighContrastLight;
            app.palette = crate::theme::apply_theme(ctx, ThemeMode::HighContrastLight);
            *config_dirty = true;
        }
    });

    ui.add_space(16.0);
    grouped_settings_box(ui, &p, |ui| {
        setting_row(
            ui,
            &p,
            "UI Zoom Scale",
            "Scale typography and spacing between 85% and 150% for visual comfort.",
            |ui| {
                if ui
                    .add(styled_button(
                        &p,
                        "100%",
                        ButtonTone::Secondary,
                        56.0,
                        BTN_HEIGHT_SM,
                    ))
                    .clicked()
                {
                    app.config.ui_scale = 1.0;
                    crate::theme::apply_accessibility(
                        ctx,
                        app.config.ui_scale,
                        app.config.reduced_motion,
                    );
                    *config_dirty = true;
                }
                if ui
                    .add(
                        egui::Slider::new(&mut app.config.ui_scale, 0.85..=1.50)
                            .step_by(0.05)
                            .custom_formatter(|v, _| format!("{:.0}%", v * 100.0)),
                    )
                    .changed()
                {
                    crate::theme::apply_accessibility(
                        ctx,
                        app.config.ui_scale,
                        app.config.reduced_motion,
                    );
                    *config_dirty = true;
                }
            },
        );
        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);
        setting_row(
            ui,
            &p,
            "Reduced Motion",
            "Eliminates interface hover and collapse animations (OS screen readers supported natively).",
            |ui| {
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.reduced_motion,
                    &[(false, "Standard"), (true, "Reduced")],
                ) {
                    crate::theme::apply_accessibility(
                        ctx,
                        app.config.ui_scale,
                        app.config.reduced_motion,
                    );
                    *config_dirty = true;
                }
            },
        );
    });
}

fn render_about_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    grouped_settings_box(ui, &p, |ui| {
        ui.horizontal(|ui| {
            if let Some(tex) = &app.app_icon_tex {
                ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(44.0, 44.0)));
                ui.add_space(10.0);
            }
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("NCX-Agent v{}", ncx_core::APP_VERSION))
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    pill_badge(ui, "Cloud & On-Prem", p.accent_card_bg, p.accent);
                    pill_badge(ui, "Post-Quantum Ready", p.bg_elevated, p.success);
                });
                ui.label(
                    RichText::new(
                        "Native AI Agent Workspace for NuCompute Exchange (NCX API v4.2.5).",
                    )
                    .size(12.5)
                    .color(p.text_secondary),
                );
            });
        });

        ui.add_space(12.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        let sdk_summary = match &app.ncx_sdk_status {
            Some(st) => match (
                &st.installed_version,
                &st.latest_version,
                st.update_available,
            ) {
                (Some(inst), Some(lat), true) => format!("v{inst} (v{lat} available on PyPI)"),
                (Some(inst), _, _) => format!("v{inst} (Up to date)"),
                (None, Some(lat), _) => format!("Not installed (latest v{lat})"),
                (None, None, _) => {
                    if app.ncx_mcp_installed {
                        "Installed".to_owned()
                    } else {
                        "Not installed".to_owned()
                    }
                }
            },
            None => {
                if app.ncx_mcp_installed {
                    "Installed".to_owned()
                } else {
                    "Not detected".to_owned()
                }
            }
        };

        for (k, v) in [
            (
                "Developed By",
                "Coded and Developed by Zioteria LTD on behalf of NuCompute Exchange".to_owned(),
            ),
            ("Copyright", "© Zioteria LTD • MIT License".to_owned()),
            (
                "Platform",
                "NCX Cloud & On-Premises (API v4.2.5)".to_owned(),
            ),
            (
                "Security",
                "OS Credential Vault & Hybrid Post-Quantum TLS 1.3".to_owned(),
            ),
            ("NCX-SDK (ncx-mcp)", sdk_summary),
        ] {
            ui.horizontal(|ui| {
                ui.label(RichText::new(k).size(12.0).strong().color(p.text_secondary));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(v).size(12.0).color(p.text_muted));
                });
            });
            ui.add_space(4.0);
        }

        ui.add_space(10.0);
        hairline_divider(ui, &p);
        ui.add_space(10.0);

        ui.horizontal(|ui| {
            let text_w = (ui.available_width() - 136.0 - 24.0).max(160.0);
            ui.vertical(|ui| {
                ui.set_width(text_w);
                ui.set_max_width(text_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(
                    RichText::new("Redacted Diagnostics Bundle")
                        .size(12.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Copies version, OS/arch, active profile type, and last 40 redacted log lines (all keys scrubbed).",
                        )
                        .size(11.5)
                        .color(p.text_secondary),
                    )
                    .wrap(),
                );
            });
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn = styled_button(
                    &p,
                    "Copy Diagnostics",
                    ButtonTone::Primary,
                    136.0,
                    BTN_HEIGHT_MD,
                );
                if ui.add(btn).clicked() {
                    let bundle = ncx_core::build_redacted_diagnostics_bundle(
                        app.status_snap.profile_name.as_ref(),
                        app.status_snap.is_cloud,
                        app.models.len(),
                        Some(&app.logs_dir),
                    );
                    ui.ctx().copy_text(bundle);
                    app.push_toast(
                        ToastLevel::Success,
                        "Copied redacted diagnostics bundle to clipboard.",
                    );
                }
            });
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw_input_with(screen: egui::Rect, events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        }
    }

    #[test]
    fn shield_click_opens_settings_above_backdrop_and_stays_interactive() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));

        let run_frame = |app: &mut NcxAgentApp, events: Vec<egui::Event>| {
            let mut out = ctx.run_ui(raw_input_with(screen, events), |ui| {
                let c = ui.ctx().clone();
                egui::Panel::top("test_top")
                    .exact_size(44.0)
                    .show(ui, |ui| {
                        crate::views::show_top_bar(app, &c, ui);
                    });
                if app.show_settings_modal {
                    show_modal(app, &c);
                }
            });
            out.textures_delta.clear();
            out
        };

        let find_text_center = |out: &egui::FullOutput, needle: &str| -> Option<egui::Pos2> {
            for clipped in &out.shapes {
                if let egui::epaint::Shape::Text(t) = &clipped.shape
                    && t.galley.text().contains(needle)
                {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    return Some(r.center());
                }
            }
            None
        };

        // Frame 1: initial layout so we locate the exact rendered `Shield: Redact` pill center.
        let frame1 = run_frame(&mut app, vec![]);
        let shield_pos =
            find_text_center(&frame1, "Shield: Redact").expect("Shield: Redact pill should render");

        // Frame 2 & 3: real mouse click on `Shield: Redact` -> opens Settings (Security & Privacy).
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(shield_pos),
                egui::Event::PointerButton {
                    pos: shield_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run_frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: shield_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            app.show_settings_modal,
            "clicking Shield must open Settings modal"
        );
        assert_eq!(app.settings_tab, SettingsTab::Security);

        // Frame 4: settle frame after opening — verify modal card paints STRICTLY AFTER backdrop!
        let out = run_frame(&mut app, vec![egui::Event::PointerMoved(shield_pos)]);
        assert!(
            app.show_settings_modal,
            "Settings modal must stay open after pointer release on Shield pill"
        );

        fn flatten_shapes<'a>(
            shape: &'a egui::epaint::Shape,
            out: &mut Vec<&'a egui::epaint::Shape>,
        ) {
            match shape {
                egui::epaint::Shape::Vec(children) => {
                    for c in children {
                        flatten_shapes(c, out);
                    }
                }
                other => out.push(other),
            }
        }

        let mut flat = Vec::new();
        for clipped in &out.shapes {
            flatten_shapes(&clipped.shape, &mut flat);
        }

        let mut backdrop_idx: Option<usize> = None;
        let mut header_text_idx: Option<usize> = None;
        for (idx, shape) in flat.iter().enumerate() {
            match shape {
                egui::epaint::Shape::Rect(r)
                    if r.rect.width() >= 1200.0 && r.rect.height() >= 760.0 && r.fill.a() > 0 =>
                {
                    backdrop_idx = Some(idx);
                }
                egui::epaint::Shape::Text(t) if t.galley.text().contains("Security & Privacy") => {
                    header_text_idx = Some(idx);
                }
                _ => {}
            }
        }
        let b_idx = backdrop_idx.expect("dimmed backdrop rect should be painted");
        let h_idx = header_text_idx.expect("Security & Privacy header should be painted");
        assert!(
            h_idx > b_idx,
            "Settings modal content (shape #{h_idx}) MUST paint strictly AFTER dimmed backdrop (shape #{b_idx})"
        );

        // Frame 5 & 6: click `Strict` INSIDE the opened Settings modal to prove clicks are NOT blocked!
        let strict_pos =
            find_text_center(&out, "Strict").expect("Strict button should render inside Settings");
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(strict_pos),
                egui::Event::PointerButton {
                    pos: strict_pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run_frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: strict_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert_eq!(
            app.config.inference.privacy_shield,
            PrivacyShieldMode::Strict,
            "clicking Strict inside Settings modal must update PrivacyShieldMode"
        );
        assert!(
            app.show_settings_modal,
            "clicking inside Settings modal must NOT close it"
        );

        // Frame 7 & 8: clicking outside the Settings modal on the dimmed backdrop closes it cleanly.
        let outside = egui::pos2(12.0, 12.0);
        let _ = run_frame(
            &mut app,
            vec![
                egui::Event::PointerMoved(outside),
                egui::Event::PointerButton {
                    pos: outside,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        let _ = run_frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos: outside,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(
            !app.show_settings_modal,
            "clicking dimmed backdrop outside Settings modal must close it"
        );
    }

    #[test]
    fn models_and_about_tabs_respect_modal_width_and_button_gutter() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.show_settings_modal = true;
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 820.0));
        let expected_modal_w = (screen.width() - 96.0).clamp(640.0, 920.0);
        let modal_right_bound = (screen.width() + expected_modal_w) * 0.5;

        // 1) Models & Inference: Context Window presets must NOT push the settings box wider than modal.
        app.settings_tab = SettingsTab::Models;
        let mut max_text_right = 0.0f32;
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw_input_with(screen, Vec::new()), |ui| {
                show_modal(&mut app, ui.ctx());
            });
            for clipped in &out.shapes {
                if let egui::epaint::Shape::Text(ts) = &clipped.shape {
                    let t = ts.galley.text();
                    if matches!(t, "16K" | "64K" | "128K" | "256K" | "1M" | "Max") {
                        max_text_right = max_text_right.max(ts.visual_bounding_rect().right());
                    }
                }
            }
            out.textures_delta.clear();
        }
        assert!(
            max_text_right > 0.0 && max_text_right <= modal_right_bound - 20.0,
            "Context Window preset controls overflowed right modal edge: {max_text_right} vs bound {modal_right_bound}"
        );

        // 2) About tab: Copy Diagnostics button must have >= 16px clearance from diagnostics description text.
        app.settings_tab = SettingsTab::About;
        let mut desc_right = None;
        let mut btn_left = None;
        for _ in 0..2 {
            let mut out = ctx.run_ui(raw_input_with(screen, Vec::new()), |ui| {
                show_modal(&mut app, ui.ctx());
            });
            for clipped in &out.shapes {
                if let egui::epaint::Shape::Text(ts) = &clipped.shape {
                    let t = ts.galley.text();
                    if t.contains("Copies version") {
                        desc_right = Some(ts.visual_bounding_rect().right());
                    }
                    if t == "Copy Diagnostics" {
                        // Button label sits inside a 136px button centered around the text.
                        let center_x = ts.visual_bounding_rect().center().x;
                        btn_left = Some(center_x - 68.0);
                    }
                }
            }
            out.textures_delta.clear();
        }
        let d_right = desc_right.expect("Diagnostics description should render on About tab");
        let b_left = btn_left.expect("Copy Diagnostics button should render on About tab");
        assert!(
            b_left - d_right >= 16.0,
            "Expected >= 16px clearance between diagnostics description ({d_right}) and Copy Diagnostics button ({b_left}), got {:.1}px",
            b_left - d_right
        );
    }
}
