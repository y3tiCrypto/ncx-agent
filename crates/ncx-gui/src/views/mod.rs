pub mod chat;
pub mod inspector;
pub mod mcp;
pub mod memory;
pub mod settings;
pub mod sidebar;
pub mod skills;
pub mod usage;
pub mod workspace_panel;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{ApprovalPolicy, PrivacyShieldMode, UiCommand, VoiceState};

use crate::app::{ActiveTab, NcxAgentApp, SettingsTab};
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{pill_badge, status_dot};

pub fn show_top_bar(app: &mut NcxAgentApp, ctx: &egui::Context, ui: &mut Ui) {
    let p = app.palette;

    ui.centered_and_justified(|ui| {
        ui.horizontal(|ui| {
            // Left: Antigravity-style clean breadcrumb `Workspace / Title` + Git branch pill
            match app.active_tab {
                ActiveTab::Chat => {
                    if let Some(ws) = &app.config.workspace_path {
                        let name = ws
                            .file_name()
                            .and_then(|s| s.to_str())
                            .unwrap_or("Workspace");
                        ui.label(RichText::new(name).size(13.0).color(p.text_muted));
                        if let Some(git) = &app.git_status {
                            let badge = if git.dirty_count > 0 {
                                format!("{} · {}", git.branch, git.dirty_count)
                            } else {
                                git.branch.clone()
                            };
                            pill_badge(
                                ui,
                                &badge,
                                p.bg_elevated,
                                if git.dirty_count > 0 {
                                    p.warning
                                } else {
                                    p.text_muted
                                },
                            );
                        }
                        ui.label(RichText::new("/").size(13.0).color(p.text_muted));
                    }
                    ui.label(
                        RichText::new(&app.active_conversation.title)
                            .size(13.0)
                            .color(p.text_primary),
                    );
                }
                ActiveTab::Usage => {
                    ui.label(RichText::new("NCX").size(13.0).color(p.text_muted));
                    ui.label(RichText::new("/").size(13.0).color(p.text_muted));
                    ui.label(
                        RichText::new("Usage, Billing & Telemetry")
                            .size(13.0)
                            .color(p.text_primary),
                    );
                }
                ActiveTab::Skills => {
                    ui.label(RichText::new("Extensions").size(13.0).color(p.text_muted));
                    ui.label(RichText::new("/").size(13.0).color(p.text_muted));
                    ui.label(
                        RichText::new("Skills (SKILL.md)")
                            .size(13.0)
                            .color(p.text_primary),
                    );
                }
                ActiveTab::Mcp => {
                    ui.label(RichText::new("Extensions").size(13.0).color(p.text_muted));
                    ui.label(RichText::new("/").size(13.0).color(p.text_muted));
                    ui.label(
                        RichText::new("MCP Servers")
                            .size(13.0)
                            .color(p.text_primary),
                    );
                }
                ActiveTab::Memory => {
                    ui.label(RichText::new("Workspace").size(13.0).color(p.text_muted));
                    ui.label(RichText::new("/").size(13.0).color(p.text_muted));
                    ui.label(
                        RichText::new("Persistent Memory")
                            .size(13.0)
                            .color(p.text_primary),
                    );
                }
            }

            // Right: Clean subtle icon & status controls
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Right Inspector Toggle (on Chat tab)
                if app.active_tab == ActiveTab::Chat {
                    let tip = if app.config.show_inspector {
                        "Hide Workspace Panel (Changes, Files, Swarm, Web, Context)"
                    } else {
                        "Show Workspace Panel (Changes, Files, Swarm, Web, Context)"
                    };
                    if icon_button(
                        ui,
                        Icon::PanelRight,
                        15.0,
                        if app.config.show_inspector {
                            p.text_primary
                        } else {
                            p.text_secondary
                        },
                        p.bg_hover,
                        tip,
                    )
                    .clicked()
                    {
                        app.config.show_inspector = !app.config.show_inspector;
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }
                }

                // Instant Dark / Light Theme Icon Button
                let (theme_icon, theme_tip) = if app.config.theme.is_dark() {
                    (Icon::Sun, "Switch to Light Mode")
                } else {
                    (Icon::Moon, "Switch to Dark Mode")
                };
                if icon_button(
                    ui,
                    theme_icon,
                    15.0,
                    p.text_secondary,
                    p.bg_hover,
                    theme_tip,
                )
                .clicked()
                {
                    app.toggle_theme(ctx);
                }

                // Live Voice / Jarvis Status Pill (unmistakable live OS mic indicator whenever Voice != Off)
                if app.voice_status.state != VoiceState::Off {
                    let (v_icon, v_label, v_fg, v_bg, v_tip) = match app.voice_status.state {
                        VoiceState::Standby => (
                            Icon::Waveform,
                            "Jarvis: Standby".to_owned(),
                            p.success,
                            if p.is_dark {
                                Color32::from_rgba_unmultiplied(52, 211, 153, 22)
                            } else {
                                Color32::from_rgba_unmultiplied(16, 185, 129, 20)
                            },
                            format!(
                                "Offline Wake-Word Standby is ON (0 bytes sent over network until you say \"{}\"). Click to turn mic OFF.",
                                app.voice_status.wake_phrase_label
                            ),
                        ),
                        VoiceState::Listening => (
                            Icon::Mic,
                            if app.voice_status.push_to_talk_active {
                                "Mic: Recording".to_owned()
                            } else {
                                "Listening...".to_owned()
                            },
                            p.accent,
                            p.accent_card_bg,
                            "Microphone is actively listening. Click to end voice listening."
                                .to_owned(),
                        ),
                        VoiceState::Transcribing => (
                            Icon::Waveform,
                            "Transcribing...".to_owned(),
                            p.warning,
                            if p.is_dark {
                                Color32::from_rgba_unmultiplied(245, 158, 11, 24)
                            } else {
                                Color32::from_rgba_unmultiplied(217, 119, 6, 20)
                            },
                            "Transcribing speech via NCX Whisper Large v3 Turbo. Click to stop."
                                .to_owned(),
                        ),
                        VoiceState::Speaking => (
                            Icon::Volume,
                            "Speaking...".to_owned(),
                            p.accent,
                            p.accent_card_bg,
                            "NCX Neural TTS is speaking. Click (or press Esc) to stop playback."
                                .to_owned(),
                        ),
                        VoiceState::Enrolling { recorded, target } => (
                            Icon::Mic,
                            format!("Enrolling {recorded}/{target}"),
                            p.warning,
                            if p.is_dark {
                                Color32::from_rgba_unmultiplied(245, 158, 11, 24)
                            } else {
                                Color32::from_rgba_unmultiplied(217, 119, 6, 20)
                            },
                            format!(
                                "Recording offline wake-word samples ({recorded}/{target}). Click to cancel."
                            ),
                        ),
                        VoiceState::Off => unreachable!(),
                    };
                    let voice_resp = Frame::NONE
                        .fill(v_bg)
                        .stroke(Stroke::new(1.0, v_fg))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            // RTL row: label first renders `[Icon] Label` left-to-right.
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(RichText::new(v_label).size(11.5).strong().color(v_fg));
                                paint_icon(ui, v_icon, 12.0, v_fg);
                            });
                        })
                        .response;
                    if ui
                        .interact(
                            voice_resp.rect,
                            ui.make_persistent_id("top_voice_status_pill"),
                            egui::Sense::click(),
                        )
                        .on_hover_text(v_tip)
                        .clicked()
                    {
                        match app.voice_status.state {
                            VoiceState::Standby => {
                                app.send(UiCommand::SetWakeWordStandby(false));
                            }
                            VoiceState::Speaking => {
                                app.send(UiCommand::StopVoicePlayback);
                            }
                            VoiceState::Enrolling { .. } => {
                                app.send(UiCommand::CancelWakeEnrollment);
                            }
                            VoiceState::Listening | VoiceState::Transcribing => {
                                app.send(UiCommand::ToggleLiveVoice);
                            }
                            VoiceState::Off => {}
                        }
                    }
                }

                // Active Turbo Mode Indicator Pill (visible whenever Turbo auto-approve is ON)
                if app.config.approval_policy.is_turbo() {
                    let turbo_bg = if p.is_dark {
                        Color32::from_rgba_unmultiplied(245, 158, 11, 24)
                    } else {
                        Color32::from_rgba_unmultiplied(217, 119, 6, 22)
                    };
                    let turbo_resp = Frame::NONE
                        .fill(turbo_bg)
                        .stroke(Stroke::new(1.0, p.warning))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(9, 4))
                        .show(ui, |ui| {
                            // RTL layout: label before icon renders `[Bolt] Turbo` left-to-right.
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(
                                    RichText::new("Turbo")
                                        .size(11.5)
                                        .strong()
                                        .color(p.warning),
                                );
                                paint_icon(ui, Icon::Bolt, 12.0, p.warning);
                            });
                        })
                        .response;
                    if ui
                        .interact(
                            turbo_resp.rect,
                            ui.make_persistent_id("top_turbo_btn"),
                            egui::Sense::click(),
                        )
                        .on_hover_text(
                            "Turbo Mode is ON (standard edits, MCP tools, and safe shell commands auto-run; high-risk commands & sensitive files still prompt). Click to switch back to Auto-Read.",
                        )
                        .clicked()
                    {
                        app.config.approval_policy = ApprovalPolicy::AutoReadAskMutate;
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }
                }

                // Compact Privacy Shield Indicator (opens Security Settings on click)
                let (shield_col, shield_text) = match app.config.inference.privacy_shield {
                    PrivacyShieldMode::Redact => (p.success, "Shield: Redact"),
                    PrivacyShieldMode::Strict => (p.accent, "Shield: Strict"),
                    PrivacyShieldMode::Off => (p.danger, "Shield: OFF"),
                };
                let shield_resp = Frame::NONE
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(9, 4))
                    .show(ui, |ui| {
                        // Inside an RTL row, placing label before icon keeps the pill shrink-wrapped
                        // while rendering `[Shield] Shield: Redact` visually left-to-right.
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(
                                RichText::new(shield_text)
                                    .size(11.5)
                                    .color(p.text_secondary),
                            );
                            paint_icon(ui, Icon::Shield, 12.0, shield_col);
                        });
                    })
                    .response;
                if ui
                    .interact(
                        shield_resp.rect,
                        ui.make_persistent_id("top_shield_btn"),
                        egui::Sense::click(),
                    )
                    .on_hover_text("Configure NCX Privacy Shield")
                    .clicked()
                {
                    app.open_settings(SettingsTab::Security);
                }

                // Compact Live NCX Connection Pill (Cloud vs On-Prem)
                let conn_dot = if app.has_api_key || !app.status_snap.is_cloud {
                    p.success
                } else {
                    p.warning
                };
                let conn_text = if app.status_snap.is_cloud {
                    format!("Cloud: {}", app.status_snap.profile_name)
                } else {
                    format!("On-Prem: {}", app.status_snap.profile_name)
                };
                let conn_resp = Frame::NONE
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(9, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(RichText::new(conn_text).size(11.5).color(p.text_secondary));
                            status_dot(ui, conn_dot);
                        });
                    })
                    .response;
                if ui
                    .interact(
                        conn_resp.rect,
                        ui.make_persistent_id("top_conn_btn"),
                        egui::Sense::click(),
                    )
                    .on_hover_text("Configure NCX Cloud / On-Prem Connection")
                    .clicked()
                {
                    app.open_settings(SettingsTab::Connection);
                }

                // Subtle Cloud-Only Update Available pill (never shown on On-Prem profiles)
                if app.status_snap.is_cloud
                    && let Some(ncx_core::UpdateCheckOutcome::UpdateAvailable(upd)) =
                        &app.update_status
                {
                    let release_url = upd.release_url.clone();
                    let label = format!("Update v{}", upd.version);
                    let upd_btn = egui::Button::new(
                        RichText::new(label)
                            .size(11.5)
                            .strong()
                            .color(egui::Color32::WHITE),
                    )
                    .fill(p.accent)
                    .corner_radius(CornerRadius::same(12));
                    if ui
                        .add(upd_btn)
                        .on_hover_text("Open official NCX-Agent GitHub Release")
                        .clicked()
                    {
                        ctx.open_url(egui::OpenUrl::new_tab(release_url));
                    }
                }
            });
        });
    });
}
