pub mod chat;
pub mod inspector;
pub mod mcp;
pub mod settings;
pub mod sidebar;
pub mod skills;
pub mod usage;

use egui::{Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{PrivacyShieldMode, ThemeMode, UiCommand};

use crate::app::{ActiveTab, NcxAgentApp};
use crate::theme::pill_badge;

pub fn show_top_bar(app: &mut NcxAgentApp, ctx: &egui::Context, ui: &mut Ui) {
    let p = app.palette;
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .inner_margin(Margin::symmetric(16, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let heading = match app.active_tab {
                    ActiveTab::Chat => app.active_conversation.title.as_str(),
                    ActiveTab::Skills => "Skills Manager (SKILL.md)",
                    ActiveTab::Mcp => "MCP Servers (JSON-RPC 2.0)",
                    ActiveTab::Usage => "NCX Usage, Billing Receipts & Telemetry",
                    ActiveTab::Settings => "Settings & NCX Connection Profiles",
                };
                ui.label(
                    RichText::new(heading)
                        .size(15.5)
                        .strong()
                        .color(p.text_primary),
                );

                if app.active_tab == ActiveTab::Chat
                    && let Some(ws) = &app.config.workspace_path
                {
                    let name = ws
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("workspace");
                    pill_badge(
                        ui,
                        &format!("Folder: {name}"),
                        p.bg_elevated,
                        p.text_secondary,
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Inspector toggle on Chat tab
                    if app.active_tab == ActiveTab::Chat {
                        let label = if app.config.show_inspector {
                            "Hide Panel"
                        } else {
                            "Inspector"
                        };
                        if ui.button(label).clicked() {
                            app.config.show_inspector = !app.config.show_inspector;
                            app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                        }
                    }

                    // Instant Dark / Light Mode Toggle
                    let theme_btn = match app.config.theme {
                        ThemeMode::Dark => "Light Mode",
                        ThemeMode::Light => "Dark Mode",
                    };
                    if ui.button(theme_btn).clicked() {
                        app.toggle_theme(ctx);
                    }

                    // Privacy Shield live indicator
                    let (shield_label, shield_fg) = match app.config.inference.privacy_shield {
                        PrivacyShieldMode::Redact => ("Shield: Redact", p.success),
                        PrivacyShieldMode::Strict => ("Shield: Strict", p.accent),
                        PrivacyShieldMode::Off => ("Shield: OFF", p.danger),
                    };
                    pill_badge(ui, shield_label, p.bg_elevated, shield_fg);

                    // Compact button on Chat tab
                    if app.active_tab == ActiveTab::Chat
                        && app.active_conversation.turns.len() > 4
                        && ui
                            .button("Compact")
                            .on_hover_text("Compact older turns to reclaim RAM and LLM context")
                            .clicked()
                    {
                        app.send(UiCommand::CompactConversation);
                    }
                });
            });
        });
}
