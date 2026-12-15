use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{UiCommand, UsageQuery};

use crate::app::{ActiveTab, NcxAgentApp};
use crate::theme::{pill_badge, status_dot};

pub fn show_collapsed(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    ui.vertical_centered(|ui| {
        if ui.button(">").on_hover_text("Expand sidebar").clicked() {
            app.sidebar_collapsed = false;
        }
        ui.add_space(10.0);
        if ui.button("+").on_hover_text("New Conversation").clicked() {
            app.active_tab = ActiveTab::Chat;
            app.send(UiCommand::NewConversation);
        }
        ui.separator();
        for (tab, short, tip) in [
            (ActiveTab::Chat, "C", "Agent Chat"),
            (ActiveTab::Skills, "S", "Skills"),
            (ActiveTab::Mcp, "M", "MCP Servers"),
            (ActiveTab::Usage, "U", "Usage & Stats"),
            (ActiveTab::Settings, "*", "Settings"),
        ] {
            let selected = app.active_tab == tab;
            let btn = egui::Button::new(RichText::new(short).strong().color(if selected {
                Color32::WHITE
            } else {
                p.text_primary
            }))
            .fill(if selected { p.accent } else { p.bg_elevated });
            if ui.add(btn).on_hover_text(tip).clicked() {
                app.active_tab = tab;
            }
        }
    });
}

pub fn show_expanded(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    // Brand Header
    ui.horizontal(|ui| {
        if let Some(tex) = &app.app_icon_tex {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(22.0, 22.0)));
        }
        ui.label(
            RichText::new("NCX-Agent")
                .size(17.0)
                .strong()
                .color(p.text_primary),
        );
        pill_badge(
            ui,
            &format!("v{}", ncx_core::APP_VERSION),
            p.accent_soft,
            p.accent,
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("<")
                .on_hover_text("Collapse sidebar")
                .clicked()
            {
                app.sidebar_collapsed = true;
            }
        });
    });

    ui.add_space(8.0);

    // Primary "+ New Conversation" CTA (Antigravity-style)
    let new_btn = egui::Button::new(
        RichText::new("+  New Conversation")
            .strong()
            .color(Color32::WHITE),
    )
    .fill(p.accent)
    .corner_radius(CornerRadius::same(8))
    .min_size(egui::vec2(ui.available_width(), 34.0));
    if ui.add(new_btn).clicked() {
        app.active_tab = ActiveTab::Chat;
        app.send(UiCommand::NewConversation);
    }

    ui.add_space(8.0);

    // Workspace Selector Card
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("WORKSPACE")
                        .size(10.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Open").clicked()
                        && let Some(folder) = rfd::FileDialog::new().pick_folder()
                    {
                        app.config.workspace_path = Some(folder);
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }
                    if app.config.workspace_path.is_some() && ui.small_button("Clear").clicked() {
                        app.config.workspace_path = None;
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }
                });
            });
            let ws_text = app
                .config
                .workspace_path
                .as_ref()
                .map(|path| path.display().to_string())
                .unwrap_or_else(|| "No folder selected (Chat/MCP only)".to_owned());
            ui.label(RichText::new(ws_text).size(12.0).color(p.text_secondary));
        });

    ui.add_space(8.0);

    // Navigation Tabs
    let enabled_skills = app.skills.iter().filter(|s| s.trusted && s.enabled).count();
    let connected_mcp = app.status_snap.connected_mcp_count;

    nav_item(app, ui, ActiveTab::Chat, "Agent Chat", None);
    nav_item(
        app,
        ui,
        ActiveTab::Skills,
        "Skills",
        Some(format!("{enabled_skills}/{}", app.skills.len())),
    );
    nav_item(
        app,
        ui,
        ActiveTab::Mcp,
        "MCP Servers",
        Some(format!("{connected_mcp}/{}", app.mcp_servers.len())),
    );
    if nav_item(app, ui, ActiveTab::Usage, "Usage & Stats", None)
        && app.usage_ui.report.is_none()
        && !app.usage_ui.loading_usage
    {
        app.usage_ui.loading_usage = true;
        app.usage_ui.loading_stats = true;
        app.usage_ui.loading_status = true;
        app.send(UiCommand::FetchUsage(UsageQuery::Days(
            app.usage_ui.days_choice,
        )));
        app.send(UiCommand::FetchStatsMetrics(
            app.usage_ui.stats_timespan.clone(),
        ));
        app.send(UiCommand::FetchPlatformStatus);
    }
    nav_item(app, ui, ActiveTab::Settings, "Settings", None);

    ui.add_space(6.0);
    ui.separator();

    // Conversations History Search & List
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("CONVERSATIONS")
                .size(10.5)
                .strong()
                .color(p.text_muted),
        );
    });
    ui.add(
        egui::TextEdit::singleline(&mut app.chat_search)
            .hint_text("Filter conversations...")
            .desired_width(ui.available_width()),
    );

    let reserve_bottom = 86.0;
    let list_height = (ui.available_height() - reserve_bottom).max(100.0);
    let filter_lower = app.chat_search.to_ascii_lowercase();
    let active_id = app.active_conversation.id;

    let mut load_id = None;
    let mut delete_id = None;

    egui::ScrollArea::vertical()
        .id_salt("sidebar_conv_list")
        .max_height(list_height)
        .show(ui, |ui| {
            if app.summaries.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("No saved conversations yet.")
                        .size(12.0)
                        .color(p.text_muted),
                );
            }
            for summary in &app.summaries {
                if !filter_lower.is_empty()
                    && !summary.title.to_ascii_lowercase().contains(&filter_lower)
                {
                    continue;
                }
                let is_active = summary.id == active_id && app.active_tab == ActiveTab::Chat;
                let bg = if is_active {
                    p.accent_soft
                } else {
                    Color32::TRANSPARENT
                };
                Frame::NONE
                    .fill(bg)
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let title_resp = ui.add(
                                egui::Button::new(
                                    RichText::new(summary.title.as_ref()).size(12.5).color(
                                        if is_active {
                                            p.text_primary
                                        } else {
                                            p.text_secondary
                                        },
                                    ),
                                )
                                .frame(false)
                                .truncate(),
                            );
                            if title_resp.clicked() {
                                load_id = Some(summary.id);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("x")
                                        .on_hover_text("Delete conversation")
                                        .clicked()
                                    {
                                        delete_id = Some(summary.id);
                                    }
                                },
                            );
                        });
                    });
            }
        });

    if let Some(id) = load_id {
        app.active_tab = ActiveTab::Chat;
        app.send(UiCommand::LoadConversation(id));
    }
    if let Some(id) = delete_id {
        app.send(UiCommand::DeleteConversation(id));
    }

    // Bottom NCX Profile Switcher Pill (Cloud vs On-Prem)
    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        Frame::NONE
            .fill(p.bg_surface)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                let dot_color = if app.has_api_key || !app.status_snap.is_cloud {
                    p.success
                } else {
                    p.warning
                };
                ui.horizontal(|ui| {
                    status_dot(ui, dot_color);
                    let mode_tag = if app.status_snap.is_cloud {
                        "CLOUD"
                    } else {
                        "ON-PREM"
                    };
                    pill_badge(
                        ui,
                        mode_tag,
                        if app.status_snap.is_cloud {
                            p.accent_soft
                        } else {
                            p.bg_elevated
                        },
                        if app.status_snap.is_cloud {
                            p.accent
                        } else {
                            p.success
                        },
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut switch_to = None;
                        egui::ComboBox::from_id_salt("sidebar_profile_switch")
                            .selected_text(app.status_snap.profile_name.as_ref())
                            .width(120.0)
                            .show_ui(ui, |ui| {
                                for prof in &app.config.profiles {
                                    let selected = prof.id == app.config.active_profile_id;
                                    let label = format!(
                                        "{} ({})",
                                        prof.name,
                                        if prof.is_cloud() { "Cloud" } else { "On-Prem" }
                                    );
                                    if ui.selectable_label(selected, label).clicked() {
                                        switch_to = Some(prof.id);
                                    }
                                }
                            });
                        if let Some(pid) = switch_to {
                            app.send(UiCommand::SwitchProfile(pid));
                        }
                    });
                });
                ui.label(
                    RichText::new(app.status_snap.endpoint_url.as_ref())
                        .size(11.0)
                        .color(p.text_muted),
                );
            });
    });
}

fn nav_item(
    app: &mut NcxAgentApp,
    ui: &mut Ui,
    tab: ActiveTab,
    label: &str,
    badge: Option<String>,
) -> bool {
    let p = app.palette;
    let active = app.active_tab == tab;
    let mut clicked = false;

    Frame::NONE
        .fill(if active {
            p.accent_soft
        } else {
            Color32::TRANSPARENT
        })
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let resp = ui.add(
                    egui::Button::new(RichText::new(label).size(13.5).strong().color(if active {
                        p.accent
                    } else {
                        p.text_primary
                    }))
                    .frame(false),
                );
                if resp.clicked() {
                    app.active_tab = tab;
                    clicked = true;
                }
                if let Some(b) = badge {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        pill_badge(ui, &b, p.bg_elevated, p.text_secondary);
                    });
                }
            });
        });

    clicked
}
