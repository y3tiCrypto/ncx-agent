use egui::{RichText, Ui};
use ncx_core::UiCommand;

use crate::app::{ActiveTab, NcxAgentApp};
use crate::theme::{card_frame, format_tokens_short, pill_badge, status_dot};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    ui.label(
        RichText::new("INSPECTOR")
            .size(11.0)
            .strong()
            .color(p.text_muted),
    );
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            // Session Telemetry Card
            let totals = app.active_conversation.usage_totals();
            card_frame(&p).show(ui, |ui| {
                ui.label(
                    RichText::new("Session Telemetry")
                        .size(13.5)
                        .strong()
                        .color(p.text_primary),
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
                kv_row(
                    ui,
                    &p,
                    "Cached Prompt",
                    &format_tokens_short(totals.total_cached_tokens),
                );
                kv_row(
                    ui,
                    &p,
                    "Session Spend",
                    &format!("${:.4}", totals.total_cost_usd),
                );

                if !totals.by_model.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("By Model").size(11.5).color(p.text_muted));
                    for (model, (toks, cost)) in &totals.by_model {
                        let short = model.rsplit('/').next().unwrap_or(model);
                        kv_row(
                            ui,
                            &p,
                            short,
                            &format!("{} (${:.4})", format_tokens_short(*toks), cost),
                        );
                    }
                }
            });

            ui.add_space(8.0);

            // Active Context Card
            card_frame(&p).show(ui, |ui| {
                ui.label(
                    RichText::new("Active Context")
                        .size(13.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                kv_row(ui, &p, "Mode", app.config.agent_mode.label());
                kv_row(ui, &p, "Approval", app.config.approval_policy.label());
                kv_row(
                    ui,
                    &p,
                    "Context Window",
                    &format!("{} tokens", app.config.inference.num_ctx),
                );
                kv_row(ui, &p, "Routing", &app.config.inference.routing_mode);
                kv_row(
                    ui,
                    &p,
                    "Live Models",
                    &format!("{} available", app.models.len()),
                );

                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let active_skills =
                        app.skills.iter().filter(|s| s.trusted && s.enabled).count();
                    pill_badge(
                        ui,
                        &format!("{active_skills} Skills"),
                        p.accent_soft,
                        p.accent,
                    );
                    let mcp_tools: usize = app.mcp_servers.iter().map(|s| s.tools.len()).sum();
                    pill_badge(
                        ui,
                        &format!("{mcp_tools} MCP Tools"),
                        p.bg_elevated,
                        p.text_secondary,
                    );
                });
            });

            ui.add_space(8.0);

            // Touched Workspace Files Card
            card_frame(&p).show(ui, |ui| {
                ui.label(
                    RichText::new("Workspace Files Touched")
                        .size(13.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                if app.active_conversation.touched_files.is_empty() {
                    ui.label(
                        RichText::new("No files read or modified in this chat yet.")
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
                                    .size(12.0)
                                    .color(p.text_secondary),
                            );
                        });
                    }
                }
            });

            ui.add_space(8.0);

            // Quick Actions
            card_frame(&p).show(ui, |ui| {
                ui.label(
                    RichText::new("Quick Actions")
                        .size(13.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(4.0);
                if ui.button("Refresh NCX Models").clicked() {
                    app.send(UiCommand::RefreshModels);
                }
                if ui.button("Open Usage & Stats").clicked() {
                    app.active_tab = ActiveTab::Usage;
                }
                if ui.button("Configure Cloud / On-Prem").clicked() {
                    app.active_tab = ActiveTab::Settings;
                }
            });
        });
}

fn kv_row(ui: &mut Ui, p: &crate::theme::ThemePalette, key: &str, val: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(12.0).color(p.text_muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(val).size(12.0).strong().color(p.text_primary));
        });
    });
}
