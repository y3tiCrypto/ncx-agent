use std::collections::HashSet;
use std::path::PathBuf;

use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{ConversationSummary, UiCommand, normalize_workspace_key};

use crate::app::{ActiveTab, NcxAgentApp, SettingsTab};
use crate::icons::{Icon, draw_icon_in_rect, icon_button};
use crate::theme::{hairline_divider, relative_time_short, sidebar_nav_row, status_dot};

const PROJECT_VISIBLE_LIMIT: usize = 6;

pub fn show_collapsed(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    ui.vertical_centered(|ui| {
        if let Some(tex) = &app.app_icon_tex {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(22.0, 22.0)));
            ui.add_space(6.0);
        }
        if icon_button(
            ui,
            Icon::Sidebar,
            15.0,
            p.text_secondary,
            p.bg_hover,
            "Expand sidebar",
        )
        .clicked()
        {
            app.sidebar_collapsed = false;
        }
        ui.add_space(6.0);
        if icon_button(
            ui,
            Icon::Plus,
            15.0,
            p.text_primary,
            p.bg_hover,
            "New Conversation",
        )
        .clicked()
        {
            app.active_tab = ActiveTab::Chat;
            app.send(UiCommand::NewConversation);
        }
        ui.add_space(6.0);
        if icon_button(
            ui,
            Icon::Chart,
            15.0,
            if app.active_tab == ActiveTab::Usage {
                p.text_primary
            } else {
                p.text_secondary
            },
            p.bg_hover,
            "Usage & Stats",
        )
        .clicked()
        {
            app.open_usage_and_fetch();
        }
        if icon_button(
            ui,
            Icon::Layers,
            15.0,
            if app.active_tab == ActiveTab::Skills {
                p.text_primary
            } else {
                p.text_secondary
            },
            p.bg_hover,
            "Skills",
        )
        .clicked()
        {
            app.active_tab = ActiveTab::Skills;
        }
        if icon_button(
            ui,
            Icon::Plug,
            15.0,
            if app.active_tab == ActiveTab::Mcp {
                p.text_primary
            } else {
                p.text_secondary
            },
            p.bg_hover,
            "MCP Servers",
        )
        .clicked()
        {
            app.active_tab = ActiveTab::Mcp;
        }
        if icon_button(
            ui,
            Icon::Bookmark,
            15.0,
            if app.active_tab == ActiveTab::Memory {
                p.text_primary
            } else {
                p.text_secondary
            },
            p.bg_hover,
            "Persistent Memory",
        )
        .clicked()
        {
            app.active_tab = ActiveTab::Memory;
            app.send(UiCommand::RefreshMemories);
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::Info,
                15.0,
                if app.show_about_popup {
                    p.accent
                } else {
                    p.text_secondary
                },
                p.bg_hover,
                "About & Copyright",
            )
            .clicked()
            {
                app.show_about_popup = true;
            }
            if icon_button(
                ui,
                Icon::Gear,
                15.0,
                p.text_secondary,
                p.bg_hover,
                "Settings",
            )
            .clicked()
            {
                app.open_settings(SettingsTab::General);
            }
        });
    });
}

pub fn show_expanded(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    // 1. Minimal Antigravity Top Icon Bar (Brand logo + Collapse + Search toggle)
    ui.horizontal(|ui| {
        if let Some(tex) = &app.app_icon_tex {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(20.0, 20.0)));
        }
        ui.label(
            RichText::new("NCX-Agent")
                .size(14.0)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::Search,
                14.0,
                if app.show_sidebar_search {
                    p.text_primary
                } else {
                    p.text_secondary
                },
                p.bg_hover,
                "Search conversations",
            )
            .clicked()
            {
                app.show_sidebar_search = !app.show_sidebar_search;
                if !app.show_sidebar_search {
                    app.chat_search.clear();
                }
            }
            if icon_button(
                ui,
                Icon::Sidebar,
                14.0,
                p.text_secondary,
                p.bg_hover,
                "Collapse sidebar",
            )
            .clicked()
            {
                app.sidebar_collapsed = true;
            }
        });
    });

    ui.add_space(6.0);

    // 2. Subtle Matte "+ New Conversation" Pill (Antigravity aesthetic — NO garish neon blue)
    let new_w = ui.available_width();
    let (new_rect, new_resp) =
        ui.allocate_exact_size(egui::vec2(new_w, 32.0), egui::Sense::click());
    let new_bg = if new_resp.hovered() {
        p.bg_active_row
    } else {
        p.bg_elevated
    };
    ui.painter().rect(
        new_rect,
        CornerRadius::same(8),
        new_bg,
        Stroke::new(1.0, p.border_subtle),
        egui::StrokeKind::Inside,
    );
    draw_icon_in_rect(
        ui.painter(),
        egui::Rect::from_center_size(
            egui::pos2(new_rect.left() + 16.0, new_rect.center().y),
            egui::vec2(13.0, 13.0),
        ),
        Icon::Plus,
        p.text_primary,
    );
    ui.painter().text(
        egui::pos2(new_rect.left() + 32.0, new_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "New Conversation",
        egui::FontId::proportional(13.0),
        p.text_primary,
    );
    if new_resp.clicked() {
        app.active_tab = ActiveTab::Chat;
        app.send(UiCommand::NewConversation);
    }

    ui.add_space(6.0);

    // 3. Quiet Primary Navigation Items
    let enabled_skills = app.skills.iter().filter(|s| s.trusted && s.enabled).count();
    let skills_hint = if app.skills.is_empty() {
        None
    } else {
        Some(format!("{enabled_skills}/{}", app.skills.len()))
    };
    let mcp_hint = if app.mcp_servers.is_empty() {
        None
    } else {
        Some(format!(
            "{}/{}",
            app.status_snap.connected_mcp_count,
            app.mcp_servers.len()
        ))
    };
    let memory_hint = if !app.config.memory.enabled {
        Some("Off".to_owned())
    } else if app.memory_stats.total_entries == 0 {
        Some("On".to_owned())
    } else {
        Some(app.memory_stats.total_entries.to_string())
    };

    if sidebar_nav_row(
        ui,
        &p,
        Icon::Chart,
        "Usage & Stats",
        app.active_tab == ActiveTab::Usage,
        None,
    ) {
        app.open_usage_and_fetch();
    }
    if sidebar_nav_row(
        ui,
        &p,
        Icon::Bookmark,
        "Memory",
        app.active_tab == ActiveTab::Memory,
        memory_hint.as_deref(),
    ) {
        app.active_tab = ActiveTab::Memory;
        app.send(UiCommand::RefreshMemories);
    }
    if sidebar_nav_row(
        ui,
        &p,
        Icon::Layers,
        "Skills",
        app.active_tab == ActiveTab::Skills,
        skills_hint.as_deref(),
    ) {
        app.active_tab = ActiveTab::Skills;
    }
    if sidebar_nav_row(
        ui,
        &p,
        Icon::Plug,
        "MCP Servers",
        app.active_tab == ActiveTab::Mcp,
        mcp_hint.as_deref(),
    ) {
        app.active_tab = ActiveTab::Mcp;
    }

    if app.show_sidebar_search {
        ui.add_space(4.0);
        Frame::NONE
            .fill(p.bg_code)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.chat_search)
                        .hint_text("Filter conversations...")
                        .frame(Frame::NONE)
                        .desired_width(ui.available_width()),
                );
            });
    }

    ui.add_space(8.0);

    // 4. Scrollable Pinned + Projects + Conversations Section
    let footer_reserve = 74.0;
    let scroll_h = (ui.available_height() - footer_reserve).max(120.0);
    let filter_lower = app.chat_search.to_ascii_lowercase();
    let active_id = app.active_conversation.id;

    let mut load_id = None;
    let mut delete_id = None;
    let mut toggle_pin_id = None;
    let mut open_folder_clicked = false;
    let mut switch_workspace: Option<PathBuf> = None;
    let mut new_conv_in_project: Option<PathBuf> = None;
    let mut toggle_collapse_key: Option<String> = None;
    let mut toggle_expand_limit_key: Option<String> = None;

    // Build deduplicated ordered list of project containers:
    // 1) Active project, 2) Recent workspaces, 3) Any project referenced by saved conversations.
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut project_containers: Vec<(String, PathBuf)> = Vec::new();
    let mut push_project = |path: &PathBuf| {
        let key = normalize_workspace_key(path);
        if seen_keys.insert(key.clone()) {
            project_containers.push((key, path.clone()));
        }
    };
    if let Some(active_ws) = &app.config.workspace_path {
        push_project(active_ws);
    }
    for recent in &app.config.recent_workspaces {
        push_project(recent);
    }
    for summary in &app.summaries {
        if let Some(ws) = &summary.workspace_path {
            push_project(ws);
        }
    }

    let active_ws_key = app
        .config
        .workspace_path
        .as_deref()
        .map(normalize_workspace_key);

    egui::ScrollArea::vertical()
        .id_salt("sidebar_tree_scroll")
        .max_height(scroll_h)
        .show(ui, |ui| {
            // 4a. Pinned Conversations (always quick-accessible at top, matching Antigravity)
            let pinned_list: Vec<&ConversationSummary> = app
                .summaries
                .iter()
                .filter(|s| app.config.pinned_conversations.contains(&s.id))
                .filter(|s| {
                    filter_lower.is_empty() || s.title.to_ascii_lowercase().contains(&filter_lower)
                })
                .collect();

            if !pinned_list.is_empty() {
                ui.label(
                    RichText::new("Pinned")
                        .size(11.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.add_space(3.0);
                for summary in pinned_list {
                    let is_active = summary.id == active_id && app.active_tab == ActiveTab::Chat;
                    let age = relative_time_short(&summary.updated_utc);
                    let (clicked, pin_click, del_click) = conversation_row(
                        ui,
                        &p,
                        summary.id,
                        &summary.title,
                        &age,
                        is_active,
                        true,
                        0.0,
                    );
                    if clicked {
                        load_id = Some(summary.id);
                    }
                    if pin_click {
                        toggle_pin_id = Some(summary.id);
                    }
                    if del_click {
                        delete_id = Some(summary.id);
                    }
                }
                ui.add_space(12.0);
            }

            // 4b. Projects & Nested Conversations (Antigravity-style Project Containers)
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Projects")
                        .size(11.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        Icon::Plus,
                        12.0,
                        p.text_muted,
                        p.bg_hover,
                        "Open project workspace folder",
                    )
                    .clicked()
                    {
                        open_folder_clicked = true;
                    }
                });
            });
            ui.add_space(3.0);

            if project_containers.is_empty() {
                let (r, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 28.0),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    ui.painter().rect_filled(r, 7.0, p.bg_hover);
                }
                ui.painter().text(
                    egui::pos2(r.left() + 8.0, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    "+ Open workspace folder...",
                    egui::FontId::proportional(12.0),
                    p.text_muted,
                );
                if resp.clicked() {
                    open_folder_clicked = true;
                }
            } else {
                for (proj_key, proj_path) in &project_containers {
                    let proj_name = proj_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| proj_path.display().to_string());

                    let name_matches_filter = !filter_lower.is_empty()
                        && proj_name.to_ascii_lowercase().contains(&filter_lower);

                    let proj_convs: Vec<&ConversationSummary> = app
                        .summaries
                        .iter()
                        .filter(|s| !app.config.pinned_conversations.contains(&s.id))
                        .filter(|s| {
                            s.workspace_path
                                .as_deref()
                                .map(normalize_workspace_key)
                                .as_deref()
                                == Some(proj_key.as_str())
                        })
                        .filter(|s| {
                            filter_lower.is_empty()
                                || name_matches_filter
                                || s.title.to_ascii_lowercase().contains(&filter_lower)
                        })
                        .collect();

                    if !filter_lower.is_empty() && proj_convs.is_empty() && !name_matches_filter {
                        continue;
                    }

                    let is_active_proj = active_ws_key.as_deref() == Some(proj_key.as_str());
                    let is_collapsed =
                        filter_lower.is_empty() && app.collapsed_projects.contains(proj_key);

                    let (header_clicked, new_chat_clicked) = project_header_row(
                        ui,
                        &p,
                        proj_key,
                        &proj_name,
                        &proj_path.display().to_string(),
                        Icon::Folder,
                        is_active_proj,
                        is_collapsed,
                        proj_convs.len(),
                        true,
                    );

                    if new_chat_clicked {
                        new_conv_in_project = Some(proj_path.clone());
                    } else if header_clicked {
                        if is_active_proj {
                            toggle_collapse_key = Some(proj_key.clone());
                        } else {
                            switch_workspace = Some(proj_path.clone());
                        }
                    }

                    if !is_collapsed {
                        if proj_convs.is_empty() {
                            if is_active_proj && filter_lower.is_empty() {
                                ui.horizontal(|ui| {
                                    ui.add_space(26.0);
                                    ui.label(
                                        RichText::new("No conversations yet")
                                            .size(11.5)
                                            .color(p.text_muted),
                                    );
                                });
                            }
                        } else {
                            let expanded = !filter_lower.is_empty()
                                || app.expanded_project_limits.contains(proj_key);
                            let visible_count = if expanded {
                                proj_convs.len()
                            } else {
                                proj_convs.len().min(PROJECT_VISIBLE_LIMIT)
                            };
                            for summary in &proj_convs[..visible_count] {
                                let is_active =
                                    summary.id == active_id && app.active_tab == ActiveTab::Chat;
                                let age = relative_time_short(&summary.updated_utc);
                                let (clicked, pin_click, del_click) = conversation_row(
                                    ui,
                                    &p,
                                    summary.id,
                                    &summary.title,
                                    &age,
                                    is_active,
                                    false,
                                    14.0,
                                );
                                if clicked {
                                    load_id = Some(summary.id);
                                }
                                if pin_click {
                                    toggle_pin_id = Some(summary.id);
                                }
                                if del_click {
                                    delete_id = Some(summary.id);
                                }
                            }
                            if filter_lower.is_empty() && proj_convs.len() > PROJECT_VISIBLE_LIMIT {
                                let remaining = proj_convs.len() - PROJECT_VISIBLE_LIMIT;
                                let label = if expanded {
                                    "Show Less".to_owned()
                                } else {
                                    format!("Show {remaining} More")
                                };
                                if show_more_row(ui, &p, proj_key, &label, 14.0) {
                                    toggle_expand_limit_key = Some(proj_key.clone());
                                }
                            }
                        }
                    }

                    ui.add_space(6.0);
                }
            }

            // 4c. General container (ONLY displayed when unassigned/legacy conversations exist)
            let general_convs: Vec<&ConversationSummary> = app
                .summaries
                .iter()
                .filter(|s| !app.config.pinned_conversations.contains(&s.id))
                .filter(|s| s.workspace_path.is_none())
                .filter(|s| {
                    filter_lower.is_empty() || s.title.to_ascii_lowercase().contains(&filter_lower)
                })
                .collect();

            if !general_convs.is_empty() {
                const GENERAL_KEY: &str = "__general__";
                let is_collapsed =
                    filter_lower.is_empty() && app.collapsed_projects.contains(GENERAL_KEY);
                let (header_clicked, _) = project_header_row(
                    ui,
                    &p,
                    GENERAL_KEY,
                    "General",
                    "Conversations not linked to a project folder",
                    Icon::Sparkle,
                    app.config.workspace_path.is_none(),
                    is_collapsed,
                    general_convs.len(),
                    false,
                );
                if header_clicked {
                    toggle_collapse_key = Some(GENERAL_KEY.to_owned());
                }
                if !is_collapsed {
                    let expanded = !filter_lower.is_empty()
                        || app.expanded_project_limits.contains(GENERAL_KEY);
                    let visible_count = if expanded {
                        general_convs.len()
                    } else {
                        general_convs.len().min(PROJECT_VISIBLE_LIMIT)
                    };
                    for summary in &general_convs[..visible_count] {
                        let is_active =
                            summary.id == active_id && app.active_tab == ActiveTab::Chat;
                        let age = relative_time_short(&summary.updated_utc);
                        let (clicked, pin_click, del_click) = conversation_row(
                            ui,
                            &p,
                            summary.id,
                            &summary.title,
                            &age,
                            is_active,
                            false,
                            14.0,
                        );
                        if clicked {
                            load_id = Some(summary.id);
                        }
                        if pin_click {
                            toggle_pin_id = Some(summary.id);
                        }
                        if del_click {
                            delete_id = Some(summary.id);
                        }
                    }
                    if filter_lower.is_empty() && general_convs.len() > PROJECT_VISIBLE_LIMIT {
                        let remaining = general_convs.len() - PROJECT_VISIBLE_LIMIT;
                        let label = if expanded {
                            "Show Less".to_owned()
                        } else {
                            format!("Show {remaining} More")
                        };
                        if show_more_row(ui, &p, GENERAL_KEY, &label, 14.0) {
                            toggle_expand_limit_key = Some(GENERAL_KEY.to_owned());
                        }
                    }
                }
            }
        });

    if open_folder_clicked && let Some(folder) = rfd::FileDialog::new().pick_folder() {
        app.select_workspace(folder);
    }
    if let Some(ws) = switch_workspace {
        app.select_workspace(ws);
    }
    if let Some(ws) = new_conv_in_project {
        let key = normalize_workspace_key(&ws);
        app.collapsed_projects.remove(&key);
        app.active_tab = ActiveTab::Chat;
        app.send(UiCommand::NewConversationInWorkspace(ws));
    }
    if let Some(key) = toggle_collapse_key
        && !app.collapsed_projects.remove(&key)
    {
        app.collapsed_projects.insert(key);
    }
    if let Some(key) = toggle_expand_limit_key
        && !app.expanded_project_limits.remove(&key)
    {
        app.expanded_project_limits.insert(key);
    }
    if let Some(id) = load_id {
        app.active_tab = ActiveTab::Chat;
        app.send(UiCommand::LoadConversation(id));
    }
    if let Some(id) = toggle_pin_id {
        if let Some(pos) = app
            .config
            .pinned_conversations
            .iter()
            .position(|x| *x == id)
        {
            app.config.pinned_conversations.remove(pos);
        } else {
            app.config.pinned_conversations.push(id);
        }
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
    if let Some(id) = delete_id {
        app.config.pinned_conversations.retain(|x| *x != id);
        app.send(UiCommand::DeleteConversation(id));
    }

    // 5. Pinned Bottom Footer: Settings Trigger + Quiet NCX Profile Line
    ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
        // Quiet NCX Connection Footer Row
        let dot_col = if app.has_api_key || !app.status_snap.is_cloud {
            p.success
        } else {
            p.warning
        };
        let mut open_about_clicked = false;
        let conn_row = Frame::NONE
            .fill(p.bg_surface)
            .stroke(Stroke::new(1.0, p.border_subtle))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_width((ui.available_width() - 16.0).max(80.0));
                ui.horizontal(|ui| {
                    status_dot(ui, dot_col);
                    ui.label(
                        RichText::new(app.status_snap.profile_name.as_ref())
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let ver_resp = ui
                            .add(
                                egui::Label::new(
                                    RichText::new(format!("v{}", ncx_core::APP_VERSION))
                                        .size(10.5)
                                        .color(p.text_muted),
                                )
                                .sense(egui::Sense::click()),
                            )
                            .on_hover_text("About & Copyright");
                        if ver_resp.clicked() {
                            open_about_clicked = true;
                        }
                    });
                });
            })
            .response;
        if open_about_clicked {
            app.show_about_popup = true;
        } else if ui
            .interact(
                conn_row.rect,
                ui.make_persistent_id("sidebar_conn_footer"),
                egui::Sense::click(),
            )
            .on_hover_text("Switch Cloud / On-Prem profile in Settings")
            .clicked()
        {
            app.open_settings(SettingsTab::Connection);
        }

        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let settings_w = (ui.available_width() - 32.0).max(100.0);
            ui.allocate_ui_with_layout(
                egui::vec2(settings_w, 30.0),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    if sidebar_nav_row(
                        ui,
                        &p,
                        Icon::Gear,
                        "Settings",
                        app.show_settings_modal,
                        None,
                    ) {
                        app.open_settings(SettingsTab::General);
                    }
                },
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icon_button(
                    ui,
                    Icon::Info,
                    14.5,
                    if app.show_about_popup {
                        p.accent
                    } else {
                        p.text_muted
                    },
                    p.bg_hover,
                    "About & Copyright",
                )
                .clicked()
                {
                    app.show_about_popup = true;
                }
            });
        });

        hairline_divider(ui, &p);
    });
}

#[allow(clippy::too_many_arguments)]
fn project_header_row(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    key: &str,
    name: &str,
    tooltip_path: &str,
    icon: Icon,
    is_active: bool,
    is_collapsed: bool,
    conv_count: usize,
    allow_new_chat: bool,
) -> (bool, bool) {
    let width = ui.available_width();
    let height = 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);

    if hovered {
        ui.painter().rect_filled(rect, 7.0, p.bg_hover);
    }

    let icon_col = if is_active {
        p.text_secondary
    } else {
        p.text_muted
    };
    let name_col = if is_active {
        p.text_primary
    } else {
        p.text_secondary
    };

    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + 11.0, rect.center().y),
        egui::vec2(13.0, 13.0),
    );
    draw_icon_in_rect(ui.painter(), icon_rect, icon, icon_col);

    let right_reserve = if hovered && allow_new_chat {
        28.0
    } else if is_collapsed && conv_count > 0 {
        26.0
    } else {
        8.0
    };
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 24.0, rect.top()),
        egui::pos2(
            (rect.right() - right_reserve).max(rect.left() + 48.0),
            rect.bottom(),
        ),
    );
    ui.painter().with_clip_rect(text_rect).text(
        egui::pos2(text_rect.left(), rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(12.5),
        name_col,
    );

    let mut new_chat_clicked = false;
    if hovered && allow_new_chat {
        let plus_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 13.0, rect.center().y),
            egui::vec2(20.0, 20.0),
        );
        let plus_resp = ui
            .interact(
                plus_rect,
                ui.make_persistent_id(("proj_new_chat", key)),
                egui::Sense::click(),
            )
            .on_hover_text(format!("New conversation in {name}"));
        if plus_resp.hovered() {
            ui.painter()
                .rect_filled(plus_rect, CornerRadius::same(5), p.bg_active_row);
        }
        draw_icon_in_rect(
            ui.painter(),
            egui::Rect::from_center_size(plus_rect.center(), egui::vec2(11.0, 11.0)),
            Icon::Plus,
            if plus_resp.hovered() {
                p.text_primary
            } else {
                p.text_muted
            },
        );
        new_chat_clicked = plus_resp.clicked();
    } else if is_collapsed && conv_count > 0 {
        ui.painter().text(
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            conv_count.to_string(),
            egui::FontId::proportional(11.0),
            p.text_muted,
        );
    }

    let tip = if is_active {
        if is_collapsed {
            format!("{tooltip_path}\nClick to expand conversations")
        } else {
            format!("{tooltip_path}\nClick to collapse conversations")
        }
    } else {
        format!("{tooltip_path}\nClick to switch active project")
    };
    let header_clicked = resp.on_hover_text(tip).clicked() && !new_chat_clicked;
    (header_clicked, new_chat_clicked)
}

fn show_more_row(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    key: &str,
    label: &str,
    indent: f32,
) -> bool {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 24.0), egui::Sense::click());
    let _ = key;
    let col = if resp.hovered() {
        p.text_secondary
    } else {
        p.text_muted
    };
    ui.painter().text(
        egui::pos2(rect.left() + indent + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(11.5),
        col,
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn conversation_row(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    conv_id: uuid::Uuid,
    title: &str,
    age: &str,
    active: bool,
    is_pinned: bool,
    indent: f32,
) -> (bool, bool, bool) {
    let width = ui.available_width();
    let height = 30.0;
    let (outer_rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let pill_rect = egui::Rect::from_min_max(
        egui::pos2(outer_rect.left() + indent, outer_rect.top() + 1.0),
        egui::pos2(outer_rect.right(), outer_rect.bottom() - 1.0),
    );
    let hovered = resp.hovered() || ui.rect_contains_pointer(pill_rect);

    if active {
        ui.painter().rect(
            pill_rect,
            CornerRadius::same(8),
            p.bg_active_row,
            Stroke::new(1.0, p.border_strong),
            egui::StrokeKind::Inside,
        );
    } else if hovered {
        ui.painter()
            .rect_filled(pill_rect, CornerRadius::same(8), p.bg_hover);
    }

    let mut pin_clicked = false;
    let mut del_clicked = false;

    let right_reserve = if hovered { 48.0 } else { 36.0 };
    let text_pad_left = if indent > 0.0 { 12.0 } else { 10.0 };
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(pill_rect.left() + text_pad_left, pill_rect.top()),
        egui::pos2(
            (pill_rect.right() - right_reserve).max(pill_rect.left() + 40.0),
            pill_rect.bottom(),
        ),
    );
    let clipped = ui.painter().with_clip_rect(text_rect);
    clipped.text(
        egui::pos2(text_rect.left(), pill_rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(12.5),
        if active {
            p.text_primary
        } else {
            p.text_secondary
        },
    );

    if hovered {
        let pin_rect = egui::Rect::from_center_size(
            egui::pos2(pill_rect.right() - 30.0, pill_rect.center().y),
            egui::vec2(18.0, 18.0),
        );
        let del_rect = egui::Rect::from_center_size(
            egui::pos2(pill_rect.right() - 12.0, pill_rect.center().y),
            egui::vec2(18.0, 18.0),
        );
        let pin_resp = ui.interact(
            pin_rect,
            ui.make_persistent_id(("conv_pin", conv_id)),
            egui::Sense::click(),
        );
        let del_resp = ui.interact(
            del_rect,
            ui.make_persistent_id(("conv_del", conv_id)),
            egui::Sense::click(),
        );
        draw_icon_in_rect(
            ui.painter(),
            egui::Rect::from_center_size(pin_rect.center(), egui::vec2(11.0, 11.0)),
            Icon::Pin,
            if is_pinned || pin_resp.hovered() {
                p.accent
            } else {
                p.text_muted
            },
        );
        draw_icon_in_rect(
            ui.painter(),
            egui::Rect::from_center_size(del_rect.center(), egui::vec2(11.0, 11.0)),
            Icon::Trash,
            if del_resp.hovered() {
                p.danger
            } else {
                p.text_muted
            },
        );
        pin_clicked = pin_resp.clicked();
        del_clicked = del_resp.clicked();
    } else if !age.is_empty() {
        ui.painter().text(
            egui::pos2(pill_rect.right() - 10.0, pill_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            age,
            egui::FontId::proportional(11.0),
            p.text_muted,
        );
    }

    let main_clicked = resp.clicked() && !pin_clicked && !del_clicked;
    (main_clicked, pin_clicked, del_clicked)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn mk_summary(title: &str, ws: Option<&str>) -> ConversationSummary {
        ConversationSummary {
            id: uuid::Uuid::new_v4(),
            title: Arc::from(title),
            updated_utc: jiff::Timestamp::now().to_string(),
            last_model_id: None,
            turn_count: 2,
            total_tokens: 100,
            total_cost_usd: 0.0,
            workspace_path: ws.map(PathBuf::from),
        }
    }

    #[test]
    fn sidebar_nests_conversations_under_project_containers_with_indentation_and_pagination() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let proj_a = PathBuf::from("workspace").join("ProjectAlpha");
        let proj_b = PathBuf::from("workspace").join("NCX");
        let proj_a_str = proj_a.to_string_lossy().into_owned();
        let proj_b_str = proj_b.to_string_lossy().into_owned();
        app.config.workspace_path = Some(proj_a.clone());
        app.config.recent_workspaces = vec![proj_a.clone(), proj_b.clone()];

        app.summaries = vec![
            mk_summary("NCX-Agent Rust Application Plan", Some(&proj_a_str)),
            mk_summary("NCX AI Models Re-evaluation Plan", Some(&proj_b_str)),
            mk_summary("NCX Security Incident Response Plan", Some(&proj_b_str)),
            mk_summary("Testing Mac Installer And Agent", Some(&proj_b_str)),
            mk_summary("NCX x Plugilo", Some(&proj_b_str)),
            mk_summary("HydraHost API CronJob Endpoints", Some(&proj_b_str)),
            mk_summary("Interactive Three.js Server", Some(&proj_b_str)),
            mk_summary("Older Chat 7", Some(&proj_b_str)),
            mk_summary("Older Chat 8", Some(&proj_b_str)),
        ];

        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(260.0, 900.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                ui.set_width(240.0);
                show_expanded(&mut app, ui);
            },
        );
        out.textures_delta.clear();

        let mut positions: Vec<(String, egui::Pos2)> = Vec::new();
        fn collect_text(shape: &egui::epaint::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::epaint::Shape::Vec(v) => {
                    for s in v {
                        collect_text(s, out);
                    }
                }
                egui::epaint::Shape::Text(t) => {
                    out.push((t.galley.text().to_owned(), t.pos));
                }
                _ => {}
            }
        }
        for clipped in &out.shapes {
            collect_text(&clipped.shape, &mut positions);
        }

        let pos_of = |exact: &str| -> egui::Pos2 {
            positions
                .iter()
                .rev()
                .find(|(s, _)| s == exact)
                .map(|(_, p)| *p)
                .unwrap_or_else(|| panic!("expected sidebar label '{exact}' to render"))
        };

        // No separate legacy "Conversations" section should render when all chats belong to projects.
        assert!(
            !positions.iter().any(|(s, _)| s == "Conversations"),
            "Separate Conversations header must not render when conversations belong to projects"
        );

        let proj_a_pos = pos_of("ProjectAlpha");
        let conv_a_pos = pos_of("NCX-Agent Rust Application Plan");
        let proj_b_pos = pos_of("NCX");
        let conv_b_pos = pos_of("NCX AI Models Re-evaluation Plan");
        let show_more_pos = pos_of("Show 2 More");

        // Strict vertical nesting: Project A -> Chat A -> Project B -> Chat B -> Show 2 More
        assert!(proj_a_pos.y < conv_a_pos.y);
        assert!(conv_a_pos.y < proj_b_pos.y);
        assert!(proj_b_pos.y < conv_b_pos.y);
        assert!(conv_b_pos.y < show_more_pos.y);

        // Conversations are indented cleanly under their parent project container.
        assert!(
            conv_a_pos.x >= proj_a_pos.x,
            "nested conversation should align/indent under parent project"
        );
        assert!(
            conv_b_pos.x >= proj_b_pos.x,
            "nested conversation should align/indent under parent project"
        );
    }
}
