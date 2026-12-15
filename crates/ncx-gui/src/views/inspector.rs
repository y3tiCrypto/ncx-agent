use egui::{RichText, Ui};
use ncx_core::UiCommand;

use crate::app::{NcxAgentApp, SettingsTab};
use crate::theme::{
    ButtonTone, format_tokens_short, full_width_button, hairline_divider, status_dot,
};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    ui.label(
        RichText::new("Context Inspector")
            .size(13.0)
            .strong()
            .color(p.text_primary),
    );
    ui.add_space(8.0);
    hairline_divider(ui, &p);
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            // Session Telemetry (clean borderless rows like Antigravity)
            let totals = app.active_conversation.usage_totals();
            ui.label(
                RichText::new("Session Usage")
                    .size(11.5)
                    .color(p.text_muted),
            );
            ui.add_space(4.0);
            kv_row(
                ui,
                &p,
                "Total Tokens",
                &format_tokens_short(totals.total_tokens),
            );
            kv_row(
                ui,
                &p,
                "Prompt",
                &format_tokens_short(totals.total_prompt_tokens),
            );
            kv_row(
                ui,
                &p,
                "Completion",
                &format_tokens_short(totals.total_completion_tokens),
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
            kv_row(
                ui,
                &p,
                "Session Spend",
                &format!("${:.4}", totals.total_cost_usd),
            );

            ui.add_space(12.0);
            hairline_divider(ui, &p);
            ui.add_space(10.0);

            // Context Window Budget Meter (supports up to 1M CTX models like Qwen 4 35B)
            let budget = app.active_context_budget();
            let bar_col = if budget.over_limit {
                p.danger
            } else if budget.warn_high {
                p.warning
            } else {
                p.accent
            };
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Context Budget")
                        .size(11.5)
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
            ui.add_space(4.0);
            let frac = (budget.utilization_pct / 100.0).clamp(0.0, 1.0);
            let (bar_rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width().max(80.0), 6.0),
                egui::Sense::hover(),
            );
            ui.painter()
                .rect_filled(bar_rect, egui::CornerRadius::same(3), p.bg_elevated);
            if frac > 0.0 {
                let fill_rect = egui::Rect::from_min_size(
                    bar_rect.min,
                    egui::vec2((bar_rect.width() * frac).max(3.0), bar_rect.height()),
                );
                ui.painter()
                    .rect_filled(fill_rect, egui::CornerRadius::same(3), bar_col);
            }
            ui.add_space(3.0);
            ui.label(
                RichText::new(format!(
                    "~{} / {} tokens",
                    format_tokens_short(budget.estimated_tokens),
                    format_tokens_short(budget.limit_tokens)
                ))
                .size(11.0)
                .color(p.text_muted),
            );

            ui.add_space(12.0);
            hairline_divider(ui, &p);
            ui.add_space(10.0);

            // Active Session Config
            ui.label(RichText::new("Runtime").size(11.5).color(p.text_muted));
            ui.add_space(4.0);
            kv_row(ui, &p, "Mode", app.config.agent_mode.label());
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
            kv_row(ui, &p, "Context", &ctx_label);
            kv_row(ui, &p, "Routing", &app.config.inference.routing_mode);
            kv_row(ui, &p, "Models", &format!("{} live", app.models.len()));
            let active_skills = app.skills.iter().filter(|s| s.trusted && s.enabled).count();
            let mcp_tools: usize = app.mcp_servers.iter().map(|s| s.tools.len()).sum();
            kv_row(ui, &p, "Active Skills", &active_skills.to_string());
            kv_row(ui, &p, "MCP Tools", &mcp_tools.to_string());
            let mem_val = if !app.config.memory.enabled {
                "Off (Opt-In)".to_owned()
            } else {
                format!(
                    "{} pin · {} rec",
                    app.last_turn_memory_pinned, app.last_turn_memory_recalled
                )
            };
            kv_row(ui, &p, "Memory", &mem_val);

            ui.add_space(12.0);
            hairline_divider(ui, &p);
            ui.add_space(10.0);

            // Workspace Files Touched
            ui.label(
                RichText::new("Files Touched")
                    .size(11.5)
                    .color(p.text_muted),
            );
            ui.add_space(4.0);
            if app.active_conversation.touched_files.is_empty() {
                ui.label(
                    RichText::new("No files read or edited yet.")
                        .size(12.0)
                        .color(p.text_muted),
                );
            } else {
                for path in &app.active_conversation.touched_files {
                    ui.horizontal(|ui| {
                        status_dot(ui, p.accent);
                        ui.label(
                            RichText::new(path)
                                .monospace()
                                .size(11.5)
                                .color(p.text_secondary),
                        );
                    });
                }
            }

            ui.add_space(14.0);
            hairline_divider(ui, &p);
            ui.add_space(10.0);

            if ui
                .add(full_width_button(
                    ui,
                    &p,
                    "Refresh NCX Models",
                    ButtonTone::Secondary,
                ))
                .clicked()
            {
                app.send(UiCommand::RefreshModels);
            }
            if app.active_conversation.turns.len() > 4
                && ui
                    .add(full_width_button(
                        ui,
                        &p,
                        "Compact Conversation",
                        ButtonTone::Secondary,
                    ))
                    .clicked()
            {
                app.send(UiCommand::CompactConversation);
            }
            if ui
                .add(full_width_button(
                    ui,
                    &p,
                    "NCX Connection Settings",
                    ButtonTone::Secondary,
                ))
                .clicked()
            {
                app.open_settings(SettingsTab::Connection);
            }
        });
}

fn kv_row(ui: &mut Ui, p: &crate::theme::ThemePalette, key: &str, val: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.0).color(p.text_secondary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(val).size(12.0).color(p.text_primary));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspector_action_buttons_share_uniform_full_width_and_height() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(280.0, 800.0));

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                ui.set_width(260.0);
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
                        && r.width() >= 150.0
                })
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap_or_else(|| panic!("expected enclosing button rect for '{needle}'"))
        };

        let refresh_rect = find_btn_rect("Refresh NCX Models");
        let settings_rect = find_btn_rect("NCX Connection Settings");
        assert!(
            (refresh_rect.width() - settings_rect.width()).abs() < 1.0,
            "Inspector buttons must share identical width: refresh={} vs settings={}",
            refresh_rect.width(),
            settings_rect.width()
        );
        assert!(
            (refresh_rect.height() - settings_rect.height()).abs() < 1.0,
            "Inspector buttons must share identical height: refresh={} vs settings={}",
            refresh_rect.height(),
            settings_rect.height()
        );
        assert!(
            refresh_rect.height() >= 31.0,
            "Inspector buttons must have comfortable padded height, got {}",
            refresh_rect.height()
        );
    }
}
