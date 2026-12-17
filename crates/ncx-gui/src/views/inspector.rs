use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::UiCommand;

use crate::app::{NcxAgentApp, RightPanelTab, SettingsTab};
use crate::theme::{ButtonTone, format_tokens_short, styled_button};

#[cfg(test)]
pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    ui.label(
        RichText::new("Context Inspector")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            show_body(app, ui);
        });
}

/// Renders the compact Context Inspector body inside the right-hand `Context` tab.
pub fn show_body(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let body_w = ui.available_width().max(180.0);
    let mut open_files_tab = false;

    // 1. Session Usage Card
    let totals = app.active_conversation.usage_totals();
    section_card(ui, &p, body_w, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Session Usage")
                    .size(11.5)
                    .strong()
                    .color(p.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("${:.4}", totals.total_cost_usd))
                        .size(12.0)
                        .strong()
                        .color(p.text_primary),
                );
            });
        });
        ui.add_space(6.0);
        kv_row(
            ui,
            &p,
            "Total Tokens",
            &format_tokens_short(totals.total_tokens),
        );
        kv_row(
            ui,
            &p,
            "Prompt / Completion",
            &format!(
                "{} / {}",
                format_tokens_short(totals.total_prompt_tokens),
                format_tokens_short(totals.total_completion_tokens)
            ),
        );
        if totals.total_cached_tokens > 0 {
            kv_row(
                ui,
                &p,
                "Cached Prefix",
                &format_tokens_short(totals.total_cached_tokens),
            );
        }
        let local_saved = app
            .session_folded_tokens_saved
            .saturating_add(app.session_recall_tokens_saved);
        if local_saved > 0 {
            kv_row(
                ui,
                &p,
                "Tokens Saved",
                &format!("~{}", format_tokens_short(local_saved)),
            );
        }
    });

    ui.add_space(8.0);

    // 2. Context Window Budget Meter (supports up to 1M CTX models like Qwen 4 35B)
    let budget = app.active_context_budget();
    let bar_col = if budget.over_limit {
        p.danger
    } else if budget.warn_high {
        p.warning
    } else {
        p.accent
    };
    let can_compact = app.active_conversation.turns.len() > 4;
    let mut trigger_compact = false;

    section_card(ui, &p, body_w, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Context Budget")
                    .size(11.5)
                    .strong()
                    .color(p.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.0}%", budget.utilization_pct.min(999.0)))
                        .size(11.5)
                        .strong()
                        .color(bar_col),
                );
            });
        });
        ui.add_space(5.0);
        let frac = (budget.utilization_pct / 100.0).clamp(0.0, 1.0);
        let bar_w = (ui.available_width() - 2.0).max(80.0);
        let (bar_rect, _) = ui.allocate_exact_size(egui::vec2(bar_w, 6.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(bar_rect, CornerRadius::same(3), p.bg_elevated);
        if frac > 0.0 {
            let fill_rect = egui::Rect::from_min_size(
                bar_rect.min,
                egui::vec2((bar_rect.width() * frac).max(3.0), bar_rect.height()),
            );
            ui.painter()
                .rect_filled(fill_rect, CornerRadius::same(3), bar_col);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "~{} / {} tokens",
                    format_tokens_short(budget.estimated_tokens),
                    format_tokens_short(budget.limit_tokens)
                ))
                .size(11.0)
                .color(p.text_muted),
            );
            if can_compact {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(styled_button(
                            &p,
                            "Compact",
                            ButtonTone::Secondary,
                            64.0,
                            22.0,
                        ))
                        .clicked()
                    {
                        trigger_compact = true;
                    }
                });
            }
        });
    });

    if trigger_compact {
        app.send(UiCommand::CompactConversation);
    }

    ui.add_space(8.0);

    // 3. Active Runtime Card (includes compact link to the dedicated `Files` tab)
    let active_skills = app.skills.iter().filter(|s| s.trusted && s.enabled).count();
    let mcp_tools: usize = app.mcp_servers.iter().map(|s| s.tools.len()).sum();
    let touched_count = app.active_conversation.touched_files.len();
    let ctx_label = match app.active_model_max_ctx() {
        Some(max_ctx) => format!(
            "{} / {}",
            format_tokens_short(app.config.inference.num_ctx as u64),
            format_tokens_short(max_ctx as u64)
        ),
        None => format!(
            "{} tok",
            format_tokens_short(app.config.inference.num_ctx as u64)
        ),
    };
    let mem_val = if !app.config.memory.enabled {
        "Off (Opt-In)".to_owned()
    } else {
        format!(
            "{} pin · {} rec",
            app.last_turn_memory_pinned, app.last_turn_memory_recalled
        )
    };

    section_card(ui, &p, body_w, |ui| {
        ui.label(
            RichText::new("Runtime")
                .size(11.5)
                .strong()
                .color(p.text_muted),
        );
        ui.add_space(6.0);
        let mode_label = if app.config.agent_mode == ncx_core::AgentMode::Agent
            && app.config.approval_policy.is_turbo()
        {
            "Agent · Turbo"
        } else {
            app.config.agent_mode.label()
        };
        kv_row(ui, &p, "Mode", mode_label);
        kv_row(ui, &p, "Context", &ctx_label);
        kv_row(ui, &p, "Routing", &app.config.inference.routing_mode);
        kv_row(ui, &p, "Models", &format!("{} live", app.models.len()));
        kv_row(
            ui,
            &p,
            "Skills / MCP",
            &format!("{active_skills} skills · {mcp_tools} tools"),
        );
        kv_row(ui, &p, "Memory", &mem_val);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Files Touched")
                    .size(11.5)
                    .color(p.text_secondary),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if touched_count == 0 {
                    "None".to_owned()
                } else {
                    format!("{touched_count} file(s) →")
                };
                if touched_count == 0 {
                    ui.label(RichText::new(label).size(11.5).color(p.text_muted));
                } else if ui
                    .link(RichText::new(label).size(11.5).color(p.accent))
                    .clicked()
                {
                    open_files_tab = true;
                }
            });
        });
    });

    if open_files_tab {
        app.right_panel_tab = RightPanelTab::Files;
    }

    ui.add_space(8.0);

    // 4. Compact Equal-Width Quick Actions Row
    let gap = 8.0;
    let half_w = ((body_w - gap) / 2.0).floor().max(80.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        if ui
            .add(styled_button(
                &p,
                "Refresh Models",
                ButtonTone::Secondary,
                half_w,
                32.0,
            ))
            .clicked()
        {
            app.send(UiCommand::RefreshModels);
        }
        if ui
            .add(styled_button(
                &p,
                "Connection",
                ButtonTone::Secondary,
                half_w,
                32.0,
            ))
            .clicked()
        {
            app.open_settings(SettingsTab::Connection);
        }
    });
}

fn section_card(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    outer_w: f32,
    add_contents: impl FnOnce(&mut Ui),
) {
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            let inner_w = (outer_w - 22.0).max(120.0);
            ui.set_width(inner_w);
            ui.set_max_width(inner_w);
            add_contents(ui);
        });
}

fn kv_row(ui: &mut Ui, p: &crate::theme::ThemePalette, key: &str, val: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(11.5).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(val).size(11.5).color(p.text_primary));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_action_buttons_share_uniform_width_and_height_within_panel() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(320.0, 800.0));

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                ui.set_width(300.0);
                show(&mut app, ui);
            },
        );
        out.textures_delta.clear();

        fn collect_rects(
            shape: &egui::epaint::Shape,
            rects: &mut Vec<egui::Rect>,
            texts: &mut Vec<(String, egui::Rect)>,
        ) {
            match shape {
                egui::epaint::Shape::Vec(v) => {
                    for s in v {
                        collect_rects(s, rects, texts);
                    }
                }
                egui::epaint::Shape::Rect(r) => rects.push(r.rect),
                egui::epaint::Shape::Text(t) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    texts.push((t.galley.text().to_owned(), r));
                }
                _ => {}
            }
        }

        let mut rects = Vec::new();
        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_rects(&clipped.shape, &mut rects, &mut texts);
        }

        let find_btn_rect = |needle: &str| -> egui::Rect {
            let (_, text_rect) = texts
                .iter()
                .find(|(s, _)| s.contains(needle))
                .unwrap_or_else(|| panic!("expected button text '{needle}' to render"));
            rects
                .iter()
                .copied()
                .filter(|r| {
                    r.contains(text_rect.center())
                        && r.height() >= 28.0
                        && r.height() <= 44.0
                        && r.width() >= 80.0
                })
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap_or_else(|| panic!("expected enclosing button rect for '{needle}'"))
        };

        let refresh_rect = find_btn_rect("Refresh Models");
        let conn_rect = find_btn_rect("Connection");
        assert!(
            (refresh_rect.width() - conn_rect.width()).abs() < 1.5,
            "Inspector quick-action buttons must share identical width: refresh={} vs conn={}",
            refresh_rect.width(),
            conn_rect.width()
        );
        assert!(
            (refresh_rect.height() - conn_rect.height()).abs() < 1.0,
            "Inspector quick-action buttons must share identical height: refresh={} vs conn={}",
            refresh_rect.height(),
            conn_rect.height()
        );
        assert!(
            refresh_rect.height() >= 31.0,
            "Inspector buttons must have comfortable padded height, got {}",
            refresh_rect.height()
        );
        assert!(
            conn_rect.right() <= 305.0,
            "Inspector action row must never overflow panel width, right={}",
            conn_rect.right()
        );
    }
}
