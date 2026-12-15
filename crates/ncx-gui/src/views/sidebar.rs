use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::UiCommand;

use crate::app::{ActiveTab, NcxAgentApp, SettingsTab};
use crate::icons::{Icon, draw_icon_in_rect, icon_button, paint_icon};
use crate::theme::{hairline_divider, relative_time_short, sidebar_nav_row, status_dot};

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
    let mut switch_workspace = None;

    egui::ScrollArea::vertical()
        .id_salt("sidebar_tree_scroll")
        .max_height(scroll_h)
        .show(ui, |ui| {
            // Pinned Conversations
            let pinned_list: Vec<_> = app
                .summaries
                .iter()
                .filter(|s| app.config.pinned_conversations.contains(&s.id))
                .filter(|s| {
                    filter_lower.is_empty() || s.title.to_ascii_lowercase().contains(&filter_lower)
                })
                .collect();

            if !pinned_list.is_empty() {
                ui.label(RichText::new("Pinned").size(11.5).color(p.text_muted));
                ui.add_space(2.0);
                for summary in pinned_list {
                    let is_active = summary.id == active_id && app.active_tab == ActiveTab::Chat;
                    let age = relative_time_short(&summary.updated_utc);
                    let (clicked, pin_click, del_click) =
                        conversation_row(ui, &p, &summary.title, &age, is_active, true);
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
                ui.add_space(10.0);
            }

            // Projects (Workspaces) Section — mirrors Antigravity's Projects tree
            ui.horizontal(|ui| {
                ui.label(RichText::new("Projects").size(11.5).color(p.text_muted));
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

            if let Some(active_ws) = &app.config.workspace_path {
                let ws_name = active_ws
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Workspace");
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    paint_icon(ui, Icon::Folder, 13.0, p.text_secondary);
                    ui.label(
                        RichText::new(ws_name)
                            .size(12.5)
                            .strong()
                            .color(p.text_primary),
                    );
                });
            } else {
                let (r, resp) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 26.0),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    ui.painter().rect_filled(r, 6.0, p.bg_hover);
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
            }

            // Other recent workspaces
            for recent in &app.config.recent_workspaces {
                if app.config.workspace_path.as_ref() == Some(recent) {
                    continue;
                }
                let name = recent
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Folder");
                if sidebar_nav_row(ui, &p, Icon::Folder, name, false, None) {
                    switch_workspace = Some(recent.clone());
                }
            }

            ui.add_space(10.0);

            // Recent Conversations
            ui.label(
                RichText::new("Conversations")
                    .size(11.5)
                    .color(p.text_muted),
            );
            ui.add_space(2.0);

            let recent_list: Vec<_> = app
                .summaries
                .iter()
                .filter(|s| !app.config.pinned_conversations.contains(&s.id))
                .filter(|s| {
                    filter_lower.is_empty() || s.title.to_ascii_lowercase().contains(&filter_lower)
                })
                .collect();

            if recent_list.is_empty() {
                ui.add_space(4.0);
                ui.label(
                    RichText::new("No conversations yet")
                        .size(12.0)
                        .color(p.text_muted),
                );
            } else {
                for summary in recent_list {
                    let is_active = summary.id == active_id && app.active_tab == ActiveTab::Chat;
                    let age = relative_time_short(&summary.updated_utc);
                    let (clicked, pin_click, del_click) =
                        conversation_row(ui, &p, &summary.title, &age, is_active, false);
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
            }
        });

    if open_folder_clicked && let Some(folder) = rfd::FileDialog::new().pick_folder() {
        app.select_workspace(folder);
    }
    if let Some(ws) = switch_workspace {
        app.select_workspace(ws);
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

fn conversation_row(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    title: &str,
    age: &str,
    active: bool,
    is_pinned: bool,
) -> (bool, bool, bool) {
    let width = ui.available_width();
    let height = 28.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = resp.hovered() || ui.rect_contains_pointer(rect);

    if active {
        ui.painter().rect_filled(rect, 7.0, p.bg_active_row);
    } else if hovered {
        ui.painter().rect_filled(rect, 7.0, p.bg_hover);
    }

    let mut pin_clicked = false;
    let mut del_clicked = false;

    let right_reserve = if hovered { 48.0 } else { 36.0 };
    let text_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, rect.top()),
        egui::pos2(
            (rect.right() - right_reserve).max(rect.left() + 40.0),
            rect.bottom(),
        ),
    );
    let clipped = ui.painter().with_clip_rect(text_rect);
    clipped.text(
        egui::pos2(text_rect.left(), rect.center().y),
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
            egui::pos2(rect.right() - 30.0, rect.center().y),
            egui::vec2(18.0, 18.0),
        );
        let del_rect = egui::Rect::from_center_size(
            egui::pos2(rect.right() - 12.0, rect.center().y),
            egui::vec2(18.0, 18.0),
        );
        let pin_resp = ui.interact(
            pin_rect,
            ui.make_persistent_id(("conv_pin", title, rect.top().to_bits())),
            egui::Sense::click(),
        );
        let del_resp = ui.interact(
            del_rect,
            ui.make_persistent_id(("conv_del", title, rect.top().to_bits())),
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
            egui::pos2(rect.right() - 8.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            age,
            egui::FontId::proportional(11.0),
            p.text_muted,
        );
    }

    let main_clicked = resp.clicked() && !pin_clicked && !del_clicked;
    (main_clicked, pin_clicked, del_clicked)
}
