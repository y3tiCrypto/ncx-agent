use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{
    AgentMode, ApprovalDecision, ApprovalPolicy, ConversationTurn, GeneratedMedia,
    GeneratedMediaKind, ModelCategory, ModelSortOrder, PromptAttachment, ReasoningEffort,
    RiskLevel, ToastLevel, ToolStatus, UiCommand, VoiceState, compare_models,
};
use uuid::Uuid;

use crate::app::{
    ActiveTab, ChangesFilter, ModelPickerFilter, NcxAgentApp, RightPanelTab, SettingsTab,
    get_or_load_attachment_texture,
};
use crate::highlight::render_rich_markdown;
use crate::icons::{Icon, draw_icon_in_rect, icon_button, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, format_ctx_short, format_tokens_short,
    hairline_divider, pill_badge, render_diff_block, segmented_control, status_dot, styled_button,
};

const CHAT_MAX_WIDTH: f32 = 780.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    // 1. TRUE BOTTOM-PINNED COMPOSER + APPROVAL DOCK (seamless Antigravity floating dock)
    egui::Panel::bottom("ncx_composer_dock")
        .show_separator_line(false)
        .frame(
            Frame::NONE
                .fill(p.bg_canvas)
                .inner_margin(Margin::symmetric(20, 14)),
        )
        .show(ui, |ui| {
            let col_w = ui.available_width().min(CHAT_MAX_WIDTH);
            let side_pad = ((ui.available_width() - col_w) * 0.5).max(0.0);

            ui.horizontal(|ui| {
                if side_pad > 0.0 {
                    ui.add_space(side_pad);
                }
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    render_pending_approval_card(app, ui);
                    render_btw_side_card(app, ui, col_w);
                    render_suggested_memories_bar(app, ui, col_w);
                    render_queued_messages_tray(app, ui, col_w);
                    render_voice_hud_banner(app, ui, col_w);
                    render_floating_composer(app, ui, col_w);
                });
            });
        });

    // 2. CENTERED BORDERLESS READING TIMELINE (fills all remaining vertical space above composer!)
    let mut receipt_to_lookup: Option<String> = None;
    let mut starter_prompt: Option<String> = None;
    let mut open_conn_settings = false;

    egui::CentralPanel::default()
        .frame(Frame::NONE.fill(p.bg_canvas).inner_margin(Margin::same(0)))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("chat_timeline")
                .stick_to_bottom(app.auto_scroll_chat)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail = ui.available_width();
                    let col_w = (avail - 40.0).clamp(360.0, CHAT_MAX_WIDTH);
                    let side_pad = ((avail - col_w) * 0.5).max(16.0);

                    ui.add_space(20.0);
                    ui.horizontal(|ui| {
                        ui.add_space(side_pad);
                        ui.vertical(|ui| {
                            ui.set_width(col_w);

                            if app.active_conversation.turns.is_empty() {
                                render_empty_hero(
                                    app,
                                    ui,
                                    col_w,
                                    &mut starter_prompt,
                                    &mut open_conn_settings,
                                );
                            } else {
                                render_turns(app, ui, &mut receipt_to_lookup);
                            }
                        });
                    });
                    ui.add_space(24.0);
                });
        });

    app.auto_scroll_chat = false;

    if open_conn_settings {
        app.open_settings(SettingsTab::Connection);
    }
    if let Some(req_id) = receipt_to_lookup {
        app.usage_ui.receipt_input = req_id.clone();
        app.usage_ui.loading_receipt = true;
        app.active_tab = ActiveTab::Usage;
        app.send(UiCommand::LookupReceipt(req_id));
    }
    if let Some(prompt) = starter_prompt {
        if !prompt.starts_with('/') {
            app.active_conversation.push_user(prompt.clone());
        }
        app.auto_scroll_chat = true;
        app.send(UiCommand::SendPrompt(prompt));
    }

    render_model_picker_modal(app, ui.ctx());
}

fn render_btw_side_card(app: &mut NcxAgentApp, ui: &mut Ui, col_w: f32) {
    let Some(btw) = &app.btw_panel else {
        return;
    };
    let p = app.palette;
    let mut dismiss = false;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.accent_card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((col_w - 24.0).max(200.0));
            ui.horizontal(|ui| {
                pill_badge(ui, "/btw", p.accent_card_bg, p.accent);
                ui.add(
                    egui::Label::new(
                        RichText::new(&btw.question)
                            .size(12.0)
                            .strong()
                            .color(p.text_primary),
                    )
                    .wrap(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if icon_button(
                        ui,
                        Icon::Close,
                        12.0,
                        p.text_secondary,
                        p.bg_hover,
                        "Dismiss /btw answer",
                    )
                    .clicked()
                    {
                        dismiss = true;
                    }
                });
            });
            ui.add_space(4.0);
            if btw.loading {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                    ui.label(
                        RichText::new("Answering side question without interrupting chat...")
                            .size(11.5)
                            .color(p.text_secondary),
                    );
                });
            } else if let Some(res) = &btw.answer {
                match res {
                    Ok(ans) => {
                        ui.add(
                            egui::Label::new(RichText::new(ans).size(12.0).color(p.text_primary))
                                .wrap(),
                        );
                    }
                    Err(err) => {
                        ui.add(
                            egui::Label::new(RichText::new(err).size(11.5).color(p.danger)).wrap(),
                        );
                    }
                }
            }
        });
    ui.add_space(8.0);

    if dismiss {
        app.btw_panel = None;
    }
}

fn render_suggested_memories_bar(app: &mut NcxAgentApp, ui: &mut Ui, col_w: f32) {
    if app.suggested_memories.is_empty() {
        return;
    }
    let p = app.palette;
    let mut save_all = false;
    let mut dismiss_all = false;
    let mut save_single_idx: Option<usize> = None;
    let mut dismiss_single_idx: Option<usize> = None;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.accent_card_border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((col_w - 24.0).max(200.0));
            ui.horizontal(|ui| {
                paint_icon(ui, Icon::Bookmark, 13.0, p.accent);
                ui.label(
                    RichText::new(format!(
                        "Suggested Memories ({})",
                        app.suggested_memories.len()
                    ))
                    .size(12.5)
                    .strong()
                    .color(p.text_primary),
                );
                ui.label(
                    RichText::new("Confirm before saving after external data")
                        .size(11.0)
                        .color(p.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(styled_button(
                            &p,
                            "Dismiss",
                            ButtonTone::Secondary,
                            72.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        dismiss_all = true;
                    }
                    if ui
                        .add(styled_button(
                            &p,
                            "Save All",
                            ButtonTone::Primary,
                            76.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        save_all = true;
                    }
                });
            });
            ui.add_space(6.0);
            for (idx, mem) in app.suggested_memories.iter().enumerate() {
                ui.horizontal(|ui| {
                    let lbl_w = (ui.available_width() - 128.0).max(140.0);
                    ui.vertical(|ui| {
                        ui.set_max_width(lbl_w);
                        ui.horizontal_wrapped(|ui| {
                            pill_badge(ui, mem.category.label(), p.bg_elevated, p.accent);
                            ui.label(
                                RichText::new(&mem.title)
                                    .size(12.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(&mem.content)
                                    .size(11.5)
                                    .color(p.text_secondary),
                            )
                            .wrap(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(styled_button(
                                &p,
                                "×",
                                ButtonTone::Secondary,
                                28.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            dismiss_single_idx = Some(idx);
                        }
                        if ui
                            .add(styled_button(
                                &p,
                                "Save",
                                ButtonTone::AccentSoft,
                                56.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            save_single_idx = Some(idx);
                        }
                    });
                });
                if idx + 1 < app.suggested_memories.len() {
                    ui.add_space(4.0);
                }
            }
        });
    ui.add_space(8.0);

    if save_all {
        let all = std::mem::take(&mut app.suggested_memories);
        app.send(UiCommand::SaveSuggestedMemories(all));
    } else if dismiss_all {
        app.suggested_memories.clear();
    } else if let Some(i) = save_single_idx {
        let item = app.suggested_memories.remove(i);
        app.send(UiCommand::SaveSuggestedMemories(vec![item]));
    } else if let Some(i) = dismiss_single_idx {
        app.suggested_memories.remove(i);
    }
}

fn render_empty_hero(
    app: &NcxAgentApp,
    ui: &mut Ui,
    col_w: f32,
    starter_prompt: &mut Option<String>,
    open_conn_settings: &mut bool,
) {
    let p = app.palette;
    ui.add_space(56.0);
    ui.vertical_centered(|ui| {
        if let Some(tex) = &app.app_icon_tex {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(52.0, 52.0)));
            ui.add_space(12.0);
        }
        ui.label(
            RichText::new("What would you like to build?")
                .size(22.0)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new("AI Agent Workspace connected directly to NuCompute Exchange")
                .size(13.0)
                .color(p.text_muted),
        );
        ui.add_space(20.0);

        if !app.has_api_key && app.status_snap.is_cloud {
            Frame::NONE
                .fill(p.bg_surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_max_width(col_w);
                    ui.horizontal(|ui| {
                        status_dot(ui, p.warning);
                        ui.label(
                            RichText::new(
                                "Connect an NCX API key in OS Credential Manager (or switch to On-Prem).",
                            )
                            .size(12.5)
                            .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn = styled_button(
                                &p,
                                "Configure",
                                ButtonTone::Subtle,
                                96.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(btn).clicked() {
                                *open_conn_settings = true;
                            }
                        });
                    });
                });
            ui.add_space(16.0);
        }

        // Clean horizontal subtle starter chips
        ui.horizontal_wrapped(|ui| {
            for prompt in [
                "Inspect this workspace and map the architecture",
                "/plan Outline safe refactoring steps",
                "Compare live NCX reasoning and coding models",
            ] {
                let chip = egui::Button::new(
                    RichText::new(prompt).size(12.5).color(p.text_secondary),
                )
                .fill(p.bg_surface)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(18))
                .min_size(egui::vec2(0.0, 32.0));
                if ui.add(chip).clicked() {
                    *starter_prompt = Some(prompt.to_owned());
                }
            }
        });
    });
}

fn render_turns(app: &mut NcxAgentApp, ui: &mut Ui, receipt_to_lookup: &mut Option<String>) {
    let p = app.palette;
    let is_streaming = app.status_snap.is_streaming;
    let mut copy_action: Option<(String, String)> = None;
    let mut revert_turn_id: Option<Uuid> = None;
    let mut toggle_review_id: Option<Uuid> = None;
    let mut execute_plan_content: Option<String> = None;
    let mut cancel_running_cmd = false;
    let mut start_edit_turn: Option<(usize, String)> = None;
    let mut commit_fork: Option<(usize, String)> = None;
    let mut cancel_edit = false;
    let mut open_media_path: Option<PathBuf> = None;
    let mut save_media_src: Option<(PathBuf, GeneratedMediaKind)> = None;
    let mut copy_media_image_path: Option<PathBuf> = None;
    let copied_active = app.copied_tag.as_ref().map(|(k, _)| k.clone());
    let total_turns = app.active_conversation.turns.len();
    let active_elapsed_sec = app
        .active_turn_started_at
        .map(|ts| ts.elapsed().as_secs_f32());

    for (turn_idx, turn) in app.active_conversation.turns.iter().enumerate() {
        match turn {
            ConversationTurn::User {
                content,
                attachments,
                ..
            } => {
                let is_editing_this =
                    matches!(&app.editing_turn, Some((idx, _)) if *idx == turn_idx);
                Frame::NONE
                    .fill(p.bg_user_bubble)
                    .stroke(Stroke::new(
                        1.0,
                        if is_editing_this {
                            p.accent
                        } else {
                            p.border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 28.0).max(120.0));
                        if is_editing_this {
                            if let Some((_, draft)) = &mut app.editing_turn {
                                ui.add(
                                    egui::TextEdit::multiline(draft)
                                        .desired_rows(2)
                                        .desired_width(ui.available_width())
                                        .frame(Frame::NONE),
                                );
                                ui.add_space(6.0);
                                ui.horizontal(|ui| {
                                    let save_btn = styled_button(
                                        &p,
                                        "Save & Fork",
                                        ButtonTone::Primary,
                                        102.0,
                                        BTN_HEIGHT_SM,
                                    );
                                    if ui.add(save_btn).clicked() && !draft.trim().is_empty() {
                                        commit_fork = Some((turn_idx, draft.clone()));
                                    }
                                    if ui
                                        .add(styled_button(
                                            &p,
                                            "Cancel",
                                            ButtonTone::Secondary,
                                            102.0,
                                            BTN_HEIGHT_SM,
                                        ))
                                        .clicked()
                                    {
                                        cancel_edit = true;
                                    }
                                });
                            }
                        } else {
                            ui.horizontal(|ui| {
                                let text_w = (ui.available_width() - 28.0).max(120.0);
                                ui.allocate_ui_with_layout(
                                    egui::vec2(text_w, 0.0),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        if !attachments.is_empty() {
                                            let mut has_images = false;
                                            let mut non_images: Vec<&PromptAttachment> = Vec::new();
                                            ui.horizontal_wrapped(|ui| {
                                                for att in attachments {
                                                    if let PromptAttachment::Image {
                                                        name,
                                                        data_uri,
                                                        bytes_len,
                                                        ..
                                                    } = att
                                                    {
                                                        if let Some(tex) =
                                                            get_or_load_attachment_texture(
                                                                ui.ctx(),
                                                                &mut app.attachment_textures,
                                                                data_uri,
                                                            )
                                                        {
                                                            has_images = true;
                                                            let sz = tex.resolution_vec2();
                                                            let scale = (220.0 / sz.x.max(1.0))
                                                                .min(160.0 / sz.y.max(1.0))
                                                                .min(1.0);
                                                            let disp = egui::vec2(
                                                                (sz.x * scale).max(36.0),
                                                                (sz.y * scale).max(28.0),
                                                            );
                                                            let kb = (*bytes_len / 1024).max(1);
                                                            Frame::NONE
                                                                .fill(p.bg_code)
                                                                .stroke(Stroke::new(
                                                                    1.0,
                                                                    p.border_subtle,
                                                                ))
                                                                .corner_radius(CornerRadius::same(
                                                                    8,
                                                                ))
                                                                .inner_margin(Margin::same(3))
                                                                .show(ui, |ui| {
                                                                    ui.add(
                                                                        egui::Image::new(&tex)
                                                                            .fit_to_exact_size(disp)
                                                                            .corner_radius(
                                                                                CornerRadius::same(
                                                                                    6,
                                                                                ),
                                                                            ),
                                                                    )
                                                                    .on_hover_text(format!(
                                                                        "{name} ({kb} KB)"
                                                                    ));
                                                                });
                                                        } else {
                                                            non_images.push(att);
                                                        }
                                                    } else {
                                                        non_images.push(att);
                                                    }
                                                }
                                            });
                                            if !non_images.is_empty() {
                                                if has_images {
                                                    ui.add_space(4.0);
                                                }
                                                ui.horizontal_wrapped(|ui| {
                                                    for att in non_images {
                                                        pill_badge(
                                                            ui,
                                                            &att.display_label(),
                                                            p.bg_code,
                                                            p.accent,
                                                        );
                                                    }
                                                });
                                            }
                                            if !content.is_empty() {
                                                ui.add_space(6.0);
                                            }
                                        }
                                        if !content.is_empty() {
                                            ui.label(
                                                RichText::new(content)
                                                    .size(13.5)
                                                    .color(p.text_primary),
                                            );
                                        }
                                    },
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::TOP),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            Icon::Edit,
                                            12.0,
                                            p.text_muted,
                                            p.bg_hover,
                                            "Edit & fork conversation from this prompt",
                                        )
                                        .clicked()
                                        {
                                            start_edit_turn = Some((turn_idx, content.clone()));
                                        }
                                    },
                                );
                            });
                        }
                    });
                ui.add_space(16.0);
            }
            ConversationTurn::Assistant(a) => {
                let is_active_turn = is_streaming
                    && (app.active_turn_id == Some(a.id)
                        || (app.active_turn_id.is_none() && turn_idx + 1 == total_turns));
                // Antigravity borderless assistant flow directly on deep canvas!
                if !a.reasoning.is_empty() {
                    egui::CollapsingHeader::new(
                        RichText::new("Thought Process")
                            .size(12.0)
                            .color(p.text_muted),
                    )
                    .id_salt(("reason", a.id))
                    .default_open(false)
                    .show(ui, |ui| {
                        Frame::NONE
                            .fill(p.bg_surface)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&a.reasoning)
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                            });
                    });
                    ui.add_space(6.0);
                }

                // Compact hairline tool cards (with live animated spinner, elapsed timer & Stop button!)
                for inv in &a.tool_invocations {
                    let is_media_tool =
                        inv.tool_name == "generate_image" || inv.tool_name == "generate_video";
                    let is_web_tool = inv.tool_name == "fetch_url" || inv.tool_name == "web_search";
                    let is_running = inv.status == ToolStatus::Running;
                    let (status_str, status_col) = match inv.status {
                        ToolStatus::PendingApproval => ("Approval Needed", p.warning),
                        ToolStatus::Running => {
                            if is_media_tool {
                                ("Generating...", p.accent)
                            } else if inv.tool_name == "fetch_url" {
                                ("Fetching webpage...", p.accent)
                            } else if inv.tool_name == "web_search" {
                                ("Searching web...", p.accent)
                            } else {
                                ("Running", p.accent)
                            }
                        }
                        ToolStatus::Succeeded => ("Completed", p.success),
                        ToolStatus::Rejected => ("Rejected", p.warning),
                        ToolStatus::Failed => ("Failed", p.danger),
                    };
                    let is_running_cmd = is_running && inv.tool_name == "run_command";
                    let show_stop = is_running && (is_running_cmd || is_media_tool || is_web_tool);
                    Frame::NONE
                        .fill(p.bg_surface)
                        .stroke(Stroke::new(
                            1.0,
                            if is_running {
                                p.accent_card_border
                            } else {
                                p.border_subtle
                            },
                        ))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 24.0).max(120.0));
                            ui.horizontal(|ui| {
                                if is_running {
                                    ui.add(egui::Spinner::new().size(12.5).color(p.accent));
                                } else {
                                    status_dot(ui, status_col);
                                }
                                ui.label(
                                    RichText::new(&inv.tool_name)
                                        .monospace()
                                        .size(12.5)
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(&inv.source_label)
                                        .size(11.5)
                                        .color(p.text_muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if show_stop {
                                            let stop = styled_button(
                                                &p,
                                                "Stop",
                                                ButtonTone::DangerSolid,
                                                64.0,
                                                BTN_HEIGHT_SM,
                                            );
                                            if ui.add(stop).clicked() {
                                                cancel_running_cmd = true;
                                            }
                                        }
                                        if is_running
                                            && is_active_turn
                                            && let Some(secs) = active_elapsed_sec
                                        {
                                            ui.label(
                                                RichText::new(format!("{secs:.1}s"))
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text_muted),
                                            );
                                        } else if inv.duration_ms > 0 {
                                            let dur_lbl = if inv.duration_ms >= 1000 {
                                                format!("{:.1}s", inv.duration_ms as f64 / 1000.0)
                                            } else {
                                                format!("{}ms", inv.duration_ms)
                                            };
                                            ui.label(
                                                RichText::new(dur_lbl)
                                                    .monospace()
                                                    .size(11.0)
                                                    .color(p.text_muted),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(status_str).size(11.5).color(status_col),
                                        );
                                    },
                                );
                            });

                            if let Some(diff) = &inv.diff_preview
                                && !diff.is_empty()
                            {
                                ui.add_space(6.0);
                                render_diff_block(ui, &p, diff);
                            }

                            if is_running_cmd {
                                ui.add_space(6.0);
                                Frame::NONE
                                    .fill(p.bg_code)
                                    .stroke(Stroke::new(1.0, p.border_subtle))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::same(8))
                                    .show(ui, |ui| {
                                        ui.set_width((ui.available_width() - 16.0).max(120.0));
                                        egui::ScrollArea::vertical()
                                            .id_salt(("live_cmd", a.id, &inv.call_id))
                                            .max_height(180.0)
                                            .stick_to_bottom(true)
                                            .show(ui, |ui| {
                                                let body = if inv.output.is_empty() {
                                                    "Running command..."
                                                } else {
                                                    inv.output.as_str()
                                                };
                                                ui.label(
                                                    RichText::new(body)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(p.text_secondary),
                                                );
                                            });
                                    });
                            } else if inv.status == ToolStatus::Failed
                                && is_media_tool
                                && !inv.output.is_empty()
                            {
                                ui.add_space(6.0);
                                Frame::NONE
                                    .fill(p.bg_code)
                                    .stroke(Stroke::new(1.0, p.danger))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::same(8))
                                    .show(ui, |ui| {
                                        ui.set_width((ui.available_width() - 16.0).max(120.0));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&inv.output)
                                                    .size(11.5)
                                                    .color(p.danger),
                                            )
                                            .wrap(),
                                        );
                                        let lower_err = inv.output.to_ascii_lowercase();
                                        if lower_err.contains("timeout")
                                            || lower_err.contains("504")
                                            || lower_err.contains("502")
                                            || lower_err.contains("503")
                                        {
                                            ui.add_space(4.0);
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(
                                                        "Tip: Switch to a direct regional NCX gateway (e.g. api-lon-01 or api-us-01) in Settings → Connection for longer timeouts and lower latency.",
                                                    )
                                                    .size(11.0)
                                                    .color(p.text_muted),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                            } else if !inv.output.is_empty() {
                                egui::CollapsingHeader::new(
                                    RichText::new("Output").size(11.5).color(p.text_muted),
                                )
                                .id_salt(("tool_out", a.id, &inv.call_id))
                                .default_open(false)
                                .show(ui, |ui| {
                                    Frame::NONE
                                        .fill(p.bg_code)
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            let preview: String =
                                                inv.output.chars().take(4000).collect();
                                            ui.label(
                                                RichText::new(preview)
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                });
                            }
                        });
                    ui.add_space(8.0);
                }

                // Inline Generated Image & Video Cards (FLUX.2 / FLUX.1 / Wan 2.2 auto-routed media)
                if !a.generated_media.is_empty() {
                    for media in &a.generated_media {
                        render_generated_media_card(
                            ui,
                            &p,
                            media,
                            &mut app.media_textures,
                            &mut app.media_texture_errors,
                            &mut open_media_path,
                            &mut save_media_src,
                            &mut copy_media_image_path,
                            &mut copy_action,
                        );
                        ui.add_space(8.0);
                    }
                }

                // Assistant Markdown with zero-CVE syntax-highlighted copyable code cards
                if !a.content.is_empty() {
                    render_rich_markdown(
                        ui,
                        &mut app.markdown_cache,
                        &p,
                        a.id,
                        &a.content,
                        copied_active.as_deref(),
                        &mut copy_action,
                    );
                }
                // Live multi-step streaming indicator: stays visible both before first tokens
                // arrive AND during follow-up LLM steps while analyzing completed tool outputs.
                if is_active_turn && app.pending_approvals.is_empty() {
                    if !a.content.is_empty() {
                        ui.add_space(6.0);
                    }
                    let elapsed_suffix = active_elapsed_sec
                        .map(|s| format!(" ({s:.1}s)"))
                        .unwrap_or_default();
                    let status_msg = if let Some(routed) = &app.routed_model_badge {
                        format!("Generating with {routed}...{elapsed_suffix}")
                    } else if !a.tool_invocations.is_empty()
                        && a.tool_invocations.iter().all(|r| {
                            !matches!(r.status, ToolStatus::Running | ToolStatus::PendingApproval)
                        })
                    {
                        format!("Analyzing tool results...{elapsed_suffix}")
                    } else if !a.content.is_empty() {
                        format!("Streaming...{elapsed_suffix}")
                    } else {
                        format!("Streaming response from NCX...{elapsed_suffix}")
                    };
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                        ui.label(RichText::new(status_msg).size(12.5).color(p.text_secondary));
                    });
                }

                // Antigravity-style "N files changed +A -B  [Review] [Revert]" checkpoint bar
                if let Some(fc) = &a.files_changed
                    && !fc.is_empty()
                {
                    ui.add_space(8.0);
                    let review_open = app.expanded_review_turns.contains(&a.id);
                    Frame::NONE
                        .fill(p.bg_surface)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(Margin::symmetric(12, 7))
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 24.0).max(160.0));
                            ui.horizontal(|ui| {
                                let plural = if fc.files.len() == 1 { "file" } else { "files" };
                                ui.label(
                                    RichText::new(format!("{} {plural} changed", fc.files.len()))
                                        .size(12.0)
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(format!("+{}", fc.total_added))
                                        .monospace()
                                        .size(12.0)
                                        .color(p.success),
                                );
                                ui.label(
                                    RichText::new(format!("-{}", fc.total_removed))
                                        .monospace()
                                        .size(12.0)
                                        .color(p.danger),
                                );
                                if fc.reverted {
                                    pill_badge(ui, "Reverted", p.bg_elevated, p.warning);
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let rev_btn = styled_button(
                                            &p,
                                            if review_open { "Hide Diffs" } else { "Review" },
                                            ButtonTone::Secondary,
                                            82.0,
                                            BTN_HEIGHT_SM,
                                        );
                                        if ui.add(rev_btn).clicked() {
                                            toggle_review_id = Some(a.id);
                                        }

                                        if !fc.reverted {
                                            let undo_resp = Frame::NONE
                                                .fill(p.bg_elevated)
                                                .stroke(Stroke::new(1.0, p.border_subtle))
                                                .corner_radius(CornerRadius::same(6))
                                                .inner_margin(Margin::symmetric(8, 3))
                                                .show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 4.0;
                                                        ui.label(
                                                            RichText::new("Revert")
                                                                .size(11.5)
                                                                .color(p.warning),
                                                        );
                                                        paint_icon(ui, Icon::Undo, 11.0, p.warning);
                                                    });
                                                })
                                                .response;
                                            if ui
                                                .interact(
                                                    undo_resp.rect,
                                                    ui.make_persistent_id(("revert_btn", a.id)),
                                                    egui::Sense::click(),
                                                )
                                                .on_hover_text(
                                                    "Restore all files modified in this turn",
                                                )
                                                .clicked()
                                            {
                                                revert_turn_id = Some(a.id);
                                            }
                                        }
                                    },
                                );
                            });

                            if review_open {
                                for fstat in &fc.files {
                                    ui.add_space(6.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&fstat.rel_path)
                                                .monospace()
                                                .size(11.5)
                                                .color(p.text_secondary),
                                        );
                                        ui.label(
                                            RichText::new(format!("+{}", fstat.lines_added))
                                                .monospace()
                                                .size(11.0)
                                                .color(p.success),
                                        );
                                        ui.label(
                                            RichText::new(format!("-{}", fstat.lines_removed))
                                                .monospace()
                                                .size(11.0)
                                                .color(p.danger),
                                        );
                                    });
                                    render_diff_block(ui, &p, &fstat.diff);
                                }
                            }
                        });
                }

                // Quiet Antigravity metadata footer line + one-click Copy message
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let short_model = a.model_id.rsplit('/').next().unwrap_or(&a.model_id);
                    ui.label(RichText::new(short_model).size(11.0).color(p.text_muted));
                    if a.interrupted {
                        ui.label(RichText::new("· Stopped").size(11.0).color(p.warning));
                    }
                    if let Some(u) = &a.usage {
                        ui.label(
                            RichText::new(format!("· {} tok", format_tokens_short(u.total_tokens)))
                                .size(11.0)
                                .color(p.text_muted),
                        );
                    }
                    let cost = a
                        .usage
                        .as_ref()
                        .and_then(|u| u.cost_usd)
                        .or_else(|| a.meta.as_ref().and_then(|m| m.cost_usd));
                    if let Some(c) = cost {
                        ui.label(
                            RichText::new(format!("· ${c:.4}"))
                                .size(11.0)
                                .color(p.success),
                        );
                    }
                    if let Some(meta) = &a.meta
                        && !meta.request_id.is_empty()
                        && ui
                            .add(
                                egui::Button::new(
                                    RichText::new("· Receipt").size(11.0).color(p.text_muted),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Verify billing via GET /v1/usage?request_id=...")
                            .clicked()
                    {
                        *receipt_to_lookup = Some(meta.request_id.clone());
                    }
                    if !a.content.is_empty() {
                        let msg_key = format!("msg_{}", a.id);
                        let is_copied = copied_active.as_deref() == Some(msg_key.as_str());
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if is_copied { "· Copied" } else { "· Copy" })
                                        .size(11.0)
                                        .color(if is_copied { p.success } else { p.text_muted }),
                                )
                                .frame(false),
                            )
                            .on_hover_text("Copy assistant response")
                            .clicked()
                        {
                            copy_action = Some((msg_key, a.content.clone()));
                        }
                        let is_speaking_now = app.voice_status.state == VoiceState::Speaking;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(if is_speaking_now {
                                        "· Stop Audio"
                                    } else {
                                        "· Speak"
                                    })
                                    .size(11.0)
                                    .color(
                                        if is_speaking_now {
                                            p.accent
                                        } else {
                                            p.text_muted
                                        },
                                    ),
                                )
                                .frame(false),
                            )
                            .on_hover_text(if is_speaking_now {
                                "Stop neural voice playback (Esc)"
                            } else {
                                "Read this response aloud via NCX Neural TTS"
                            })
                            .clicked()
                        {
                            if is_speaking_now {
                                app.send(UiCommand::StopVoicePlayback);
                            } else {
                                app.send(UiCommand::SpeakMessage(a.content.clone()));
                            }
                        }
                        // One-click "Approve & Execute Plan" button when in Plan (Read-Only) mode.
                        if app.config.agent_mode == AgentMode::Plan
                            && !app.status_snap.is_streaming
                            && a.content.len() >= 60
                            && ui
                                .add(styled_button(
                                    &p,
                                    "Approve & Execute Plan",
                                    ButtonTone::Primary,
                                    148.0,
                                    24.0,
                                ))
                                .on_hover_text(
                                    "Switches to Agent mode and executes this plan step-by-step",
                                )
                                .clicked()
                        {
                            execute_plan_content = Some(a.content.clone());
                        }
                    }
                });
                ui.add_space(18.0);
            }
            ConversationTurn::SystemNotice { content, .. } => {
                Frame::NONE
                    .fill(p.bg_surface)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.label(RichText::new(content).size(12.0).color(p.text_secondary));
                    });
                ui.add_space(10.0);
            }
        }
    }

    if let Some((tag, text)) = copy_action {
        ui.ctx().copy_text(text);
        app.copied_tag = Some((tag, Instant::now()));
    }
    if let Some(path) = copy_media_image_path {
        match copy_local_image_to_clipboard(ui.ctx(), &path) {
            Ok(()) => app.push_toast(ToastLevel::Success, "Copied image to clipboard."),
            Err(e) => app.push_toast(ToastLevel::Error, format!("Could not copy image: {e}")),
        }
    }
    if let Some(path) = open_media_path {
        open_local_media_in_os(&path);
    }
    if let Some((src, kind)) = save_media_src {
        let default_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(match kind {
                GeneratedMediaKind::Image => "ncx-image.png",
                GeneratedMediaKind::Video => "ncx-video.mp4",
            })
            .to_owned();
        let (filter_name, exts): (&str, &[&str]) = match kind {
            GeneratedMediaKind::Image => ("Image", &["png", "jpg", "jpeg", "webp"]),
            GeneratedMediaKind::Video => ("Video", &["mp4"]),
        };
        if let Some(dest) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter(filter_name, exts)
            .save_file()
        {
            match std::fs::copy(&src, &dest) {
                Ok(_) => app.push_toast(
                    ToastLevel::Success,
                    format!("Saved generated media to {}", dest.display()),
                ),
                Err(e) => {
                    app.push_toast(ToastLevel::Error, format!("Could not save media copy: {e}"))
                }
            }
        }
    }
    if cancel_running_cmd {
        app.send(UiCommand::CancelActiveTurn);
    }
    if let Some(tid) = toggle_review_id {
        if !app.expanded_review_turns.remove(&tid) {
            app.expanded_review_turns.insert(tid);
        }
        // Also open the right-hand Workspace Panel directly to the `Changes` tab for this turn!
        app.review_turn_id = Some(tid);
        app.changes_filter = ChangesFilter::ActiveTurn;
        app.open_right_panel(RightPanelTab::Changes);
    }
    if let Some(plan_text) = execute_plan_content {
        app.send(UiCommand::ExecutePlanInAgentMode(plan_text));
    }
    if let Some(tid) = revert_turn_id {
        app.send(UiCommand::RevertTurn(tid));
    }
    if let Some((idx, content)) = start_edit_turn {
        app.editing_turn = Some((idx, content));
    }
    if cancel_edit {
        app.editing_turn = None;
    }
    if let Some((idx, edited)) = commit_fork {
        app.editing_turn = None;
        app.send(UiCommand::ForkFromTurn {
            turn_index: idx,
            edited_prompt: edited,
        });
    }
}

fn render_queued_messages_tray(app: &mut NcxAgentApp, ui: &mut Ui, col_w: f32) {
    if app.queued_prompts.is_empty() {
        return;
    }
    let p = app.palette;
    let mut remove_id: Option<Uuid> = None;
    let mut send_now_id: Option<Uuid> = None;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((col_w - 24.0).max(180.0));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Queued Messages")
                        .size(12.0)
                        .strong()
                        .color(p.text_primary),
                );
                pill_badge(
                    ui,
                    &app.queued_prompts.len().to_string(),
                    p.bg_elevated,
                    p.accent,
                );
                ui.label(
                    RichText::new("Will send automatically when the active turn finishes")
                        .size(11.5)
                        .color(p.text_muted),
                );
            });
            ui.add_space(6.0);
            for item in &app.queued_prompts {
                ui.horizontal(|ui| {
                    let preview = item.content.lines().next().unwrap_or(&item.content);
                    let snippet: String = preview.chars().take(88).collect();
                    let label_txt = if preview.chars().count() > 88 {
                        format!("{snippet}...")
                    } else {
                        snippet
                    };
                    ui.label(RichText::new(label_txt).size(12.0).color(p.text_secondary));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if icon_button(
                            ui,
                            Icon::Trash,
                            12.0,
                            p.text_muted,
                            p.bg_hover,
                            "Remove queued message",
                        )
                        .clicked()
                        {
                            remove_id = Some(item.id);
                        }
                        if icon_button(
                            ui,
                            Icon::ArrowUp,
                            12.0,
                            p.accent,
                            p.bg_hover,
                            "Interrupt active turn and send now",
                        )
                        .clicked()
                        {
                            send_now_id = Some(item.id);
                        }
                    });
                });
            }
        });
    ui.add_space(8.0);

    if let Some(id) = remove_id {
        app.send(UiCommand::RemoveQueuedPrompt(id));
    }
    if let Some(id) = send_now_id {
        app.send(UiCommand::SendQueuedNow(id));
    }
}

fn render_pending_approval_card(app: &mut NcxAgentApp, ui: &mut Ui) {
    let Some(req) = app.pending_approvals.first().cloned() else {
        return;
    };
    let p = app.palette;
    let border_col = match req.risk {
        RiskLevel::HighRisk => p.danger,
        RiskLevel::Standard => p.warning,
        RiskLevel::ReadOnly => p.accent,
    };

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.2, border_col))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(160.0));
            ui.horizontal(|ui| {
                pill_badge(ui, req.risk.label(), p.bg_elevated, border_col);
                ui.label(
                    RichText::new(&req.summary)
                        .strong()
                        .size(13.0)
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&req.source_label)
                            .size(11.5)
                            .color(p.text_muted),
                    );
                });
            });

            for w in &req.warnings {
                ui.label(
                    RichText::new(format!("Warning: {w}"))
                        .size(12.0)
                        .color(p.danger),
                );
            }

            ui.add_space(6.0);
            if req.is_diff {
                render_diff_block(ui, &p, &req.preview);
            } else {
                Frame::NONE
                    .fill(p.bg_code)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(88.0)
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&req.preview)
                                        .monospace()
                                        .size(12.0)
                                        .color(p.text_primary),
                                );
                            });
                    });
            }

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let approve_btn = styled_button(
                    &p,
                    "Approve Once",
                    ButtonTone::Primary,
                    120.0,
                    BTN_HEIGHT_MD,
                );
                if ui.add(approve_btn).clicked() {
                    app.pending_approvals.remove(0);
                    app.send(UiCommand::ResolveApproval {
                        request_id: req.id,
                        decision: ApprovalDecision::ApproveOnce,
                    });
                }

                if req.risk != RiskLevel::HighRisk && req.tool_name != "run_command" {
                    let sess_btn = styled_button(
                        &p,
                        "Allow for Session",
                        ButtonTone::Secondary,
                        120.0,
                        BTN_HEIGHT_MD,
                    );
                    if ui.add(sess_btn).clicked() {
                        app.pending_approvals.remove(0);
                        app.send(UiCommand::ResolveApproval {
                            request_id: req.id,
                            decision: ApprovalDecision::ApproveSession,
                        });
                    }
                }

                let reject_btn =
                    styled_button(&p, "Reject", ButtonTone::Danger, 120.0, BTN_HEIGHT_MD);
                if ui.add(reject_btn).clicked() {
                    app.pending_approvals.remove(0);
                    app.send(UiCommand::ResolveApproval {
                        request_id: req.id,
                        decision: ApprovalDecision::Reject("Denied by user".to_owned()),
                    });
                }
            });
        });

    ui.add_space(8.0);
}

fn render_voice_hud_banner(app: &mut NcxAgentApp, ui: &mut Ui, col_w: f32) {
    let state = &app.voice_status.state;
    if matches!(state, VoiceState::Off | VoiceState::Standby) {
        return;
    }

    let p = app.palette;
    let (accent, title, subtitle, stop_label) = match state {
        VoiceState::Listening => (
            p.accent,
            if app.voice_status.push_to_talk_active {
                "Recording voice prompt...".to_owned()
            } else {
                "Jarvis is listening...".to_owned()
            },
            if app.voice_status.push_to_talk_active {
                "Speak naturally, then pause or click Send Mic.".to_owned()
            } else {
                "Speak naturally, or say \"Thanks Jarvis\" to return to Standby.".to_owned()
            },
            if app.voice_status.push_to_talk_active {
                "Send Mic"
            } else {
                "End Voice"
            },
        ),
        VoiceState::Transcribing => (
            p.warning,
            "Transcribing via NCX Whisper v3 Turbo...".to_owned(),
            "Converting speech to text cleanly in RAM.".to_owned(),
            "Cancel",
        ),
        VoiceState::Speaking => (
            p.success,
            "Jarvis speaking...".to_owned(),
            if app.config.voice.headphone_barge_in {
                "Headphone Barge-In enabled — speak or press Esc to interrupt.".to_owned()
            } else {
                "Half-duplex echo guard active — press Esc or click Stop to interrupt.".to_owned()
            },
            "Stop Speaking",
        ),
        VoiceState::Enrolling { recorded, target } => (
            p.warning,
            format!(
                "Enrolling \"{}\" ({recorded}/{target})",
                app.voice_status.wake_phrase_label
            ),
            "Say your wake phrase clearly with a brief pause after each sample.".to_owned(),
            "Cancel",
        ),
        VoiceState::Off | VoiceState::Standby => return,
    };

    let t = ui.input(|i| i.time) as f32;
    let level = app.voice_status.audio_level;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, accent))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((col_w - 24.0).max(200.0));
            ui.horizontal(|ui| {
                // Live 7-bar audio level / speaking waveform
                let (wave_rect, _) =
                    ui.allocate_exact_size(egui::vec2(34.0, 20.0), egui::Sense::hover());
                let painter = ui.painter();
                for idx in 0..7usize {
                    let phase = t * 7.5 + idx as f32 * 0.72;
                    let amp = match state {
                        VoiceState::Listening | VoiceState::Enrolling { .. } => {
                            let wave = 0.25 + 0.75 * phase.sin().abs();
                            (0.18 + level * 1.15 * wave).clamp(0.16, 1.0)
                        }
                        VoiceState::Speaking => (0.28 + 0.65 * phase.sin().abs()).clamp(0.22, 0.95),
                        VoiceState::Transcribing => (0.22
                            + 0.45 * (t * 5.0 + idx as f32 * 0.55).sin().abs())
                        .clamp(0.20, 0.75),
                        VoiceState::Off | VoiceState::Standby => 0.15,
                    };
                    let x = wave_rect.left() + 3.0 + idx as f32 * 4.6;
                    let half_h = (wave_rect.height() * 0.46) * amp;
                    let cy = wave_rect.center().y;
                    painter.line_segment(
                        [egui::pos2(x, cy - half_h), egui::pos2(x, cy + half_h)],
                        Stroke::new(2.2, accent),
                    );
                }

                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(
                        RichText::new(title)
                            .size(12.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.label(RichText::new(subtitle).size(11.0).color(p.text_secondary));
                });

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn =
                        styled_button(&p, stop_label, ButtonTone::Secondary, 104.0, BTN_HEIGHT_SM);
                    if ui.add(btn).clicked() {
                        match app.voice_status.state {
                            VoiceState::Speaking => app.send(UiCommand::StopVoicePlayback),
                            VoiceState::Enrolling { .. } => {
                                app.send(UiCommand::CancelWakeEnrollment);
                            }
                            VoiceState::Listening if app.voice_status.push_to_talk_active => {
                                app.send(UiCommand::StopPushToTalk);
                            }
                            VoiceState::Listening | VoiceState::Transcribing => {
                                app.send(UiCommand::ToggleLiveVoice);
                            }
                            VoiceState::Off | VoiceState::Standby => {}
                        }
                    }
                });
            });
        });

    ui.add_space(8.0);
}

fn render_floating_composer(app: &mut NcxAgentApp, ui: &mut Ui, col_w: f32) {
    let p = app.palette;
    let is_streaming = app.status_snap.is_streaming;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width((col_w - 28.0).max(200.0));

            if app.composer_text.starts_with('/') {
                render_slash_popover_inline(app, ui);
                ui.add_space(4.0);
            } else if let Some(at_query) = trailing_at_mention(&app.composer_text) {
                render_at_mention_popover_inline(app, ui, &at_query);
                ui.add_space(4.0);
            }

            // Pending context & multimodal attachment chips/thumbnails above text box
            if !app.pending_attachments.is_empty() {
                let mut remove_idx: Option<usize> = None;
                {
                    let pending = &app.pending_attachments;
                    let att_textures = &mut app.attachment_textures;
                    ui.horizontal_wrapped(|ui| {
                        for (idx, att) in pending.iter().enumerate() {
                            match att {
                                PromptAttachment::Image {
                                    name,
                                    data_uri,
                                    bytes_len,
                                    ..
                                } => {
                                    let thumb = get_or_load_attachment_texture(
                                        ui.ctx(),
                                        att_textures,
                                        data_uri,
                                    );
                                    let kb = (*bytes_len / 1024).max(1);
                                    let short_name: String = if name.chars().count() > 22 {
                                        let prefix: String = name.chars().take(19).collect();
                                        format!("{prefix}...")
                                    } else {
                                        name.clone()
                                    };
                                    Frame::NONE
                                        .fill(p.bg_elevated)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(6, 5))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                if let Some(tex) = thumb {
                                                    let sz = tex.resolution_vec2();
                                                    let scale = (56.0 / sz.x.max(1.0))
                                                        .min(40.0 / sz.y.max(1.0))
                                                        .min(1.0);
                                                    let disp = egui::vec2(
                                                        (sz.x * scale).max(24.0),
                                                        (sz.y * scale).max(24.0),
                                                    );
                                                    ui.add(
                                                        egui::Image::new(&tex)
                                                            .fit_to_exact_size(disp)
                                                            .corner_radius(CornerRadius::same(6)),
                                                    );
                                                }
                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 1.0;
                                                    ui.label(
                                                        RichText::new(&short_name)
                                                            .size(11.5)
                                                            .strong()
                                                            .color(p.text_primary),
                                                    );
                                                    ui.label(
                                                        RichText::new(format!("Image · {kb} KB"))
                                                            .size(10.5)
                                                            .color(p.text_muted),
                                                    );
                                                });
                                                if icon_button(
                                                    ui,
                                                    Icon::Close,
                                                    10.0,
                                                    p.text_muted,
                                                    p.bg_hover,
                                                    "Remove image attachment",
                                                )
                                                .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            });
                                        })
                                        .response
                                        .on_hover_text(format!("{name} ({kb} KB)"));
                                }
                                _ => {
                                    Frame::NONE
                                        .fill(p.bg_elevated)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(8, 3))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 5.0;
                                                ui.label(
                                                    RichText::new(att.display_label())
                                                        .size(11.5)
                                                        .color(p.accent),
                                                );
                                                if icon_button(
                                                    ui,
                                                    Icon::Close,
                                                    10.0,
                                                    p.text_muted,
                                                    p.bg_hover,
                                                    "Remove attachment",
                                                )
                                                .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                            });
                                        });
                                }
                            }
                        }
                    });
                }
                if let Some(i) = remove_idx {
                    app.pending_attachments.remove(i);
                }
                ui.add_space(6.0);
            }

            let budget = app.active_context_budget();
            if budget.warn_high {
                let warn_col = if budget.over_limit {
                    p.danger
                } else {
                    p.warning
                };
                Frame::NONE
                    .fill(p.bg_code)
                    .stroke(Stroke::new(1.0, warn_col))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(10, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            status_dot(ui, warn_col);
                            ui.label(
                                RichText::new(format!(
                                    "Context budget at {:.0}% (~{} / {} tok)",
                                    budget.utilization_pct.min(999.0),
                                    format_tokens_short(budget.estimated_tokens),
                                    format_tokens_short(budget.limit_tokens)
                                ))
                                .size(11.5)
                                .color(warn_col),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let compact_btn = styled_button(
                                        &p,
                                        "Compact",
                                        ButtonTone::Secondary,
                                        80.0,
                                        BTN_HEIGHT_SM,
                                    );
                                    if ui.add(compact_btn).clicked() {
                                        app.send(UiCommand::CompactConversation);
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(6.0);
            }

            let send_hotkey = ui.input(|i| {
                if app.config.send_with_ctrl_enter {
                    i.key_pressed(egui::Key::Enter) && (i.modifiers.ctrl || i.modifiers.command)
                } else {
                    i.key_pressed(egui::Key::Enter) && !i.modifiers.shift
                }
            });

            let hint = if is_streaming {
                "Type a follow-up to queue while NCX is streaming..."
            } else if app.config.send_with_ctrl_enter {
                "Ask anything, @ files/MCP, / actions, Ctrl+V paste images (Ctrl+Enter to send)"
            } else {
                "Ask anything, @ files/MCP, / actions, Ctrl+V to paste images"
            };

            let resp = ui.add(
                egui::TextEdit::multiline(&mut app.composer_text)
                    .hint_text(hint)
                    .desired_rows(2)
                    .desired_width(ui.available_width())
                    .frame(Frame::NONE),
            );
            let mut pick_file_requested = false;
            let mut paste_clipboard_requested = false;
            let menu_frame = Frame::NONE
                .fill(p.bg_surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(6));
            egui::Popup::context_menu(&resp)
                .width(210.0)
                .frame(menu_frame)
                .show(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    if ui
                        .add(styled_button(
                            &p,
                            "Paste Image / File  (Ctrl+V)",
                            ButtonTone::Secondary,
                            198.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        paste_clipboard_requested = true;
                        ui.close();
                    }
                    if ui
                        .add(styled_button(
                            &p,
                            "Attach File or Image...",
                            ButtonTone::Secondary,
                            198.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        pick_file_requested = true;
                        ui.close();
                    }
                });
            if app.focus_composer_requested {
                resp.request_focus();
                app.focus_composer_requested = false;
            }

            let mut trigger_send = false;
            if resp.has_focus() && send_hotkey {
                if !app.config.send_with_ctrl_enter {
                    while app.composer_text.ends_with('\n') || app.composer_text.ends_with('\r') {
                        app.composer_text.pop();
                    }
                }
                if !app.composer_text.trim().is_empty() || !app.pending_attachments.is_empty() {
                    trigger_send = true;
                }
            }

            ui.add_space(8.0);

            // Antigravity Bottom Composer Control Strip:
            // Left: [+]  [✦ Model Name ⌄]   |   Right: [Think ⌄]  [Mode ⌄]  [(↑) Send / (■ Stop)]
            ui.horizontal(|ui| {
                // Quick '+' attachment menu (Attach File/Image or Paste Image from Clipboard)
                let (plus_rect, plus_resp) =
                    ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
                if plus_resp.hovered() {
                    ui.painter().rect_filled(plus_rect, 13.0, p.bg_hover);
                }
                draw_icon_in_rect(
                    ui.painter(),
                    egui::Rect::from_center_size(plus_rect.center(), egui::vec2(13.0, 13.0)),
                    Icon::Plus,
                    p.text_secondary,
                );
                let plus_resp = plus_resp.on_hover_text(
                    "Attach file or paste clipboard image (Ctrl+V, Ctrl+Shift+V, or drag & drop)",
                );
                egui::Popup::menu(&plus_resp)
                    .align(egui::RectAlign::TOP_START)
                    .gap(6.0)
                    .width(214.0)
                    .frame(menu_frame)
                    .show(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        if ui
                            .add(styled_button(
                                &p,
                                "Attach File or Image...",
                                ButtonTone::Secondary,
                                202.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            pick_file_requested = true;
                            ui.close();
                        }
                        if ui
                            .add(styled_button(
                                &p,
                                "Paste Image / File  (Ctrl+V)",
                                ButtonTone::Secondary,
                                202.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            paste_clipboard_requested = true;
                            ui.close();
                        }
                    });
                if pick_file_requested
                    && let Some(file) = rfd::FileDialog::new()
                        .add_filter(
                            "Code, Text & Images",
                            &[
                                "png", "jpg", "jpeg", "webp", "rs", "py", "ts", "tsx", "js", "jsx",
                                "json", "toml", "yaml", "yml", "md", "txt", "sql", "sh", "ps1",
                            ],
                        )
                        .pick_file()
                {
                    app.send(UiCommand::AttachLocalPath(file));
                }
                if paste_clipboard_requested {
                    app.paste_image_from_os_clipboard(ui.ctx());
                }

                // Clean Antigravity Model Picker Pill (`✦ Model Name ⌄` — pure vector icons, ZERO `▯`!)
                let model_text = app.selected_model_display();
                let model_resp = Frame::NONE
                    .fill(if app.show_model_picker {
                        p.bg_active_row
                    } else {
                        Color32::TRANSPARENT
                    })
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            paint_icon(ui, Icon::Sparkle, 13.0, p.accent);
                            ui.label(RichText::new(&model_text).size(12.5).color(p.text_primary));
                            paint_icon(ui, Icon::ChevronDown, 11.0, p.text_muted);
                        });
                    })
                    .response;
                let model_click = ui.interact(
                    model_resp.rect,
                    ui.make_persistent_id("composer_model_pill"),
                    egui::Sense::click(),
                );
                if model_click.hovered() && !app.show_model_picker {
                    ui.painter().rect_stroke(
                        model_resp.rect,
                        8.0,
                        Stroke::new(1.0, p.border_subtle),
                        egui::StrokeKind::Inside,
                    );
                }
                let model_hover = if let Some(m) = app.active_model() {
                    format!(
                        "{} · {}\n{}\n\nClick to switch NCX model on the fly",
                        m.display_name(),
                        m.category_badge(),
                        m.short_description(),
                    )
                } else {
                    "Switch NCX model on the fly".to_owned()
                };
                if model_click.on_hover_text(model_hover).clicked() {
                    app.show_model_picker = !app.show_model_picker;
                }

                if let Some(routed) = &app.routed_model_badge {
                    let secs_str = app
                        .active_turn_started_at
                        .map(|ts| format!(" · {:.0}s", ts.elapsed().as_secs_f32()))
                        .unwrap_or_default();
                    Frame::NONE
                        .fill(p.accent_card_bg)
                        .stroke(Stroke::new(1.0, p.accent_card_border))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(8, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.add(egui::Spinner::new().size(11.0).color(p.accent));
                                ui.label(
                                    RichText::new(format!("Auto-routing → {routed}{secs_str}"))
                                        .size(11.0)
                                        .color(p.accent),
                                );
                            });
                        });
                }

                // Right-aligned controls: Send/Stop circle + Mode + Think
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if is_streaming {
                        // Antigravity signature red Stop pill with square icon
                        let (stop_rect, stop_resp) =
                            ui.allocate_exact_size(egui::vec2(68.0, 28.0), egui::Sense::click());
                        ui.painter()
                            .rect_filled(stop_rect, CornerRadius::same(14), p.danger);
                        draw_icon_in_rect(
                            ui.painter(),
                            egui::Rect::from_center_size(
                                egui::pos2(stop_rect.left() + 18.0, stop_rect.center().y),
                                egui::vec2(10.0, 10.0),
                            ),
                            Icon::StopSquare,
                            Color32::WHITE,
                        );
                        ui.painter().text(
                            egui::pos2(stop_rect.left() + 30.0, stop_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "Stop",
                            egui::FontId::proportional(12.5),
                            Color32::WHITE,
                        );
                        if stop_resp.on_hover_text("Stop streaming").clicked() {
                            app.send(UiCommand::CancelActiveTurn);
                        }
                    } else {
                        // Antigravity signature circular electric-blue Up-Arrow Send button!
                        let can_send = !app.composer_text.trim().is_empty()
                            || !app.pending_attachments.is_empty();
                        let (btn_rect, send_resp) =
                            ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
                        let circle_fill = if can_send { p.accent } else { p.bg_active_row };
                        ui.painter()
                            .circle_filled(btn_rect.center(), 14.0, circle_fill);
                        draw_icon_in_rect(
                            ui.painter(),
                            egui::Rect::from_center_size(btn_rect.center(), egui::vec2(13.0, 13.0)),
                            Icon::ArrowUp,
                            if can_send {
                                Color32::WHITE
                            } else {
                                p.text_muted
                            },
                        );
                        if send_resp.on_hover_text("Send message").clicked() && can_send {
                            trigger_send = true;
                        }
                    }

                    // Agent Mode compact selector
                    let mut mode_changed = false;
                    egui::ComboBox::from_id_salt("composer_mode_clean")
                        .selected_text(
                            RichText::new(app.config.agent_mode.label())
                                .size(12.0)
                                .color(p.text_secondary),
                        )
                        .width(108.0)
                        .show_ui(ui, |ui| {
                            for mode in [AgentMode::Agent, AgentMode::Plan, AgentMode::Chat] {
                                if ui
                                    .selectable_value(
                                        &mut app.config.agent_mode,
                                        mode,
                                        mode.label(),
                                    )
                                    .changed()
                                {
                                    mode_changed = true;
                                }
                            }
                        });
                    if mode_changed {
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }

                    // Reasoning effort compact selector
                    let mut think_changed = false;
                    egui::ComboBox::from_id_salt("composer_think_clean")
                        .selected_text(
                            RichText::new(format!(
                                "Think: {}",
                                app.config.inference.reasoning_effort.label()
                            ))
                            .size(12.0)
                            .color(p.text_secondary),
                        )
                        .width(102.0)
                        .show_ui(ui, |ui| {
                            for effort in [
                                ReasoningEffort::Auto,
                                ReasoningEffort::None,
                                ReasoningEffort::Low,
                                ReasoningEffort::Medium,
                                ReasoningEffort::High,
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut app.config.inference.reasoning_effort,
                                        effort,
                                        effort.label(),
                                    )
                                    .changed()
                                {
                                    think_changed = true;
                                }
                            }
                        });
                    if think_changed {
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }

                    // Hands-Free Live Voice toggle (`Ctrl+Shift+Space`) & Push-to-Talk Mic button
                    let live_voice_active = app.voice_status.state.is_active_session();
                    let live_standby = app.voice_status.state == VoiceState::Standby;
                    let lv_fg = if live_voice_active {
                        p.accent
                    } else if live_standby {
                        p.success
                    } else {
                        p.text_muted
                    };
                    let lv_fill = if live_voice_active {
                        p.accent_card_bg
                    } else if live_standby {
                        if p.is_dark {
                            Color32::from_rgba_unmultiplied(52, 211, 153, 20)
                        } else {
                            Color32::from_rgba_unmultiplied(16, 185, 129, 18)
                        }
                    } else {
                        p.bg_elevated
                    };
                    let lv_stroke = if live_voice_active {
                        p.accent
                    } else if live_standby {
                        p.success
                    } else {
                        p.border_subtle
                    };
                    let lv_frame = Frame::NONE
                        .fill(lv_fill)
                        .stroke(Stroke::new(1.0, lv_stroke))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(7, 4))
                        .show(ui, |ui| {
                            paint_icon(ui, Icon::Waveform, 13.0, lv_fg);
                        })
                        .response;
                    let lv_tip = if live_voice_active {
                        "Hands-Free Live Voice is ACTIVE — click (or press Ctrl+Shift+Space) to stop."
                    } else if live_standby {
                        "Offline Wake-Word Standby is active — click (or press Ctrl+Shift+Space) to start Live Voice immediately."
                    } else {
                        "Start Hands-Free Live Voice (Jarvis Mode) — Ctrl+Shift+Space or `/voice`"
                    };
                    if ui
                        .interact(
                            lv_frame.rect,
                            ui.make_persistent_id("composer_live_voice_btn"),
                            egui::Sense::click(),
                        )
                        .on_hover_text(lv_tip)
                        .clicked()
                    {
                        app.send(UiCommand::ToggleLiveVoice);
                    }

                    let ptt_active = app.voice_status.push_to_talk_active
                        && app.voice_status.state == VoiceState::Listening;
                    let half_duplex_paused = app.voice_status.state == VoiceState::Speaking
                        && !app.config.voice.headphone_barge_in;
                    let mic_fg = if ptt_active { p.danger } else { p.text_muted };
                    let mic_fill = if ptt_active {
                        if p.is_dark {
                            Color32::from_rgba_unmultiplied(239, 68, 68, 28)
                        } else {
                            Color32::from_rgba_unmultiplied(220, 38, 38, 22)
                        }
                    } else {
                        p.bg_elevated
                    };
                    let mic_stroke = if ptt_active {
                        p.danger
                    } else {
                        p.border_subtle
                    };
                    let mic_icon = if half_duplex_paused {
                        Icon::MicOff
                    } else {
                        Icon::Mic
                    };
                    let mic_frame = Frame::NONE
                        .fill(mic_fill)
                        .stroke(Stroke::new(1.0, mic_stroke))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(7, 4))
                        .show(ui, |ui| {
                            paint_icon(ui, mic_icon, 13.0, mic_fg);
                        })
                        .response;
                    if ui
                        .interact(
                            mic_frame.rect,
                            ui.make_persistent_id("composer_ptt_mic_btn"),
                            egui::Sense::click(),
                        )
                        .on_hover_text(if ptt_active {
                            "Recording voice message — click again (or pause) to transcribe and send."
                        } else {
                            "Push-to-Talk — click to dictate a voice prompt via NCX Whisper v3 Turbo"
                        })
                        .clicked()
                    {
                        if ptt_active {
                            app.send(UiCommand::StopPushToTalk);
                        } else {
                            app.send(UiCommand::StartPushToTalk);
                        }
                    }

                    // One-click Antigravity-style Turbo mode pill (visible in Agent mode)
                    if app.config.agent_mode == AgentMode::Agent {
                        let is_turbo = app.config.approval_policy.is_turbo();
                        let turbo_fill = if is_turbo {
                            if p.is_dark {
                                Color32::from_rgba_unmultiplied(245, 158, 11, 28)
                            } else {
                                Color32::from_rgba_unmultiplied(217, 119, 6, 22)
                            }
                        } else {
                            p.bg_elevated
                        };
                        let turbo_stroke = if is_turbo { p.warning } else { p.border_subtle };
                        let turbo_fg = if is_turbo { p.warning } else { p.text_muted };
                        let turbo_frame = Frame::NONE
                            .fill(turbo_fill)
                            .stroke(Stroke::new(1.0, turbo_stroke))
                            .corner_radius(CornerRadius::same(7))
                            .inner_margin(Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                // RTL row: label first renders `[Bolt] Turbo` left-to-right cleanly.
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    ui.label(
                                        RichText::new(if is_turbo { "Turbo: On" } else { "Turbo" })
                                            .size(11.5)
                                            .color(turbo_fg),
                                    );
                                    paint_icon(ui, Icon::Bolt, 12.0, turbo_fg);
                                });
                            })
                            .response;
                        let turbo_tip = if is_turbo {
                            "Turbo Mode is ON — standard edits, trusted MCP tools, and safe shell commands run automatically (high-risk commands & sensitive files still prompt). Click to turn off."
                        } else {
                            "Enable Turbo Mode — auto-approve standard workspace edits, trusted MCP tools, and safe shell commands without prompting (high-risk commands & sensitive files still prompt)."
                        };
                        if ui
                            .interact(
                                turbo_frame.rect,
                                ui.make_persistent_id("composer_turbo_toggle"),
                                egui::Sense::click(),
                            )
                            .on_hover_text(turbo_tip)
                            .clicked()
                        {
                            app.config.approval_policy = if is_turbo {
                                ApprovalPolicy::AutoReadAskMutate
                            } else {
                                ApprovalPolicy::Turbo
                            };
                            app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                        }
                    }
                });
            });

            if trigger_send {
                let prompt = std::mem::take(&mut app.composer_text);
                let attachments = std::mem::take(&mut app.pending_attachments);
                let trimmed = prompt.trim().to_owned();
                if !trimmed.is_empty() || !attachments.is_empty() {
                    if is_streaming && !trimmed.starts_with('/') {
                        app.send(UiCommand::QueuePrompt(trimmed));
                    } else if attachments.is_empty() {
                        if !trimmed.starts_with('/') {
                            app.active_conversation.push_user(trimmed.clone());
                            app.auto_scroll_chat = true;
                        }
                        app.send(UiCommand::SendPrompt(trimmed));
                    } else {
                        app.active_conversation
                            .push_user_with_attachments(trimmed.clone(), attachments.clone());
                        app.auto_scroll_chat = true;
                        app.send(UiCommand::SendPromptWithAttachments {
                            text: trimmed,
                            attachments,
                        });
                    }
                }
            }
        });
}

fn trailing_at_mention(text: &str) -> Option<String> {
    let last_tok = text.split_whitespace().last()?;
    let rest = last_tok.strip_prefix('@')?;
    if rest.contains('\n') {
        return None;
    }
    Some(rest.to_owned())
}

fn strip_trailing_token(text: &mut String) {
    if let Some(pos) = text.rfind(char::is_whitespace) {
        text.truncate(pos + 1);
    } else {
        text.clear();
    }
}

fn parse_path_and_line_range(query: &str) -> (&str, Option<(usize, usize)>) {
    if let Some((path, range_str)) = query.rsplit_once(':')
        && let Some((a, b)) = range_str.split_once('-')
        && let (Ok(s), Ok(e)) = (a.parse::<usize>(), b.parse::<usize>())
    {
        return (path, Some((s, e)));
    }
    (query, None)
}

fn render_at_mention_popover_inline(app: &mut NcxAgentApp, ui: &mut Ui, raw_query: &str) {
    let p = app.palette;
    let (path_part, line_range) = parse_path_and_line_range(raw_query);
    let q = path_part.to_ascii_lowercase();

    let mut chosen_file: Option<(String, Option<(usize, usize)>)> = None;
    let mut chosen_mcp_res: Option<(String, String)> = None;

    Frame::NONE
        .fill(p.bg_code)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Attach context (@file or @file:10-40)")
                        .size(11.0)
                        .color(p.text_muted),
                );
            });
            ui.add_space(3.0);
            ui.horizontal_wrapped(|ui| {
                let mut shown = 0usize;
                for file in app.workspace_files.iter() {
                    if !q.is_empty() && !file.to_ascii_lowercase().contains(&q) {
                        continue;
                    }
                    let label = match line_range {
                        Some((s, e)) => format!("@{file}:{s}-{e}"),
                        None => format!("@{file}"),
                    };
                    let btn = egui::Button::new(RichText::new(label).size(11.5).color(p.accent))
                        .fill(p.bg_elevated)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(6));
                    if ui.add(btn).clicked() {
                        chosen_file = Some((file.clone(), line_range));
                    }
                    shown += 1;
                    if shown >= 8 {
                        break;
                    }
                }
                for srv in &app.mcp_servers {
                    for res in &srv.resources {
                        let tag = format!("mcp:{}/{}", srv.config.name, res.uri);
                        if !q.is_empty() && !tag.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        let btn = egui::Button::new(
                            RichText::new(format!("@{tag}")).size(11.5).color(p.success),
                        )
                        .fill(p.bg_elevated)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            chosen_mcp_res = Some((srv.config.name.clone(), res.uri.clone()));
                        }
                        shown += 1;
                        if shown >= 12 {
                            break;
                        }
                    }
                }
                if shown == 0 {
                    ui.label(
                        RichText::new(if app.config.workspace_path.is_none() {
                            "Open a workspace folder in the sidebar to mention project files."
                        } else {
                            "No matching files or MCP resources."
                        })
                        .size(11.5)
                        .color(p.text_muted),
                    );
                }
            });
        });

    if let Some((rel_path, range)) = chosen_file {
        strip_trailing_token(&mut app.composer_text);
        app.send(UiCommand::AttachWorkspaceFile {
            rel_path,
            line_range: range,
        });
    }
    if let Some((server, uri)) = chosen_mcp_res {
        strip_trailing_token(&mut app.composer_text);
        app.send(UiCommand::AttachMcpResource { server, uri });
    }
}

struct SlashMenuEntry {
    icon: Icon,
    name: &'static str,
    insert: &'static str,
    description: &'static str,
}

/// Full Antigravity-parity slash-command catalog (excluding `migrate-*` and `feedback`).
const SLASH_MENU_ITEMS: &[SlashMenuEntry] = &[
    SlashMenuEntry {
        icon: Icon::Info,
        name: "btw",
        insert: "/btw ",
        description: "Ask a quick question without interrupting the main conversation.",
    },
    SlashMenuEntry {
        icon: Icon::Sparkle,
        name: "goal",
        insert: "/goal ",
        description: "Run persistently until the specified goal is completely finished and verified.",
    },
    SlashMenuEntry {
        icon: Icon::Sliders,
        name: "compact",
        insert: "/compact",
        description: "Compact the conversation now (summarize history to free up the context window).",
    },
    SlashMenuEntry {
        icon: Icon::Refresh,
        name: "schedule",
        insert: "/schedule ",
        description: "Run an instruction on a recurring 5-field cron schedule or one-shot timer (e.g. 15m).",
    },
    SlashMenuEntry {
        icon: Icon::Refresh,
        name: "automation",
        insert: "/automation ",
        description: "Open Scheduled Automations or design a recurring background automation.",
    },
    SlashMenuEntry {
        icon: Icon::Cloud,
        name: "browser",
        insert: "/browser ",
        description: "Open the built-in SSRF-hardened Web Reader panel to browse or search a site.",
    },
    SlashMenuEntry {
        icon: Icon::Layers,
        name: "plan",
        insert: "/plan ",
        description: "Plan carefully in Read-Only mode before executing a task.",
    },
    SlashMenuEntry {
        icon: Icon::Search,
        name: "grill-me",
        insert: "/grill-me ",
        description: "Interview me with targeted design questions to align on a plan.",
    },
    SlashMenuEntry {
        icon: Icon::Layers,
        name: "teamwork",
        insert: "/teamwork ",
        description: "Invoke a team of agents (Architect + Builder + Reviewer) to tackle large projects.",
    },
    SlashMenuEntry {
        icon: Icon::Bookmark,
        name: "learn",
        insert: "/learn ",
        description: "Reflect on recent successes or corrections to capture reusable memories or skills.",
    },
    SlashMenuEntry {
        icon: Icon::Sparkle,
        name: "boost",
        insert: "/boost ",
        description: "Run parallel multi-perspective synthesis (Architect, Security, Implementer).",
    },
    SlashMenuEntry {
        icon: Icon::Layers,
        name: "swarm",
        insert: "/swarm ",
        description: "Run a multi-agent Swarm: Coordinator + parallel Workers collaborating on one goal.",
    },
    SlashMenuEntry {
        icon: Icon::Plug,
        name: "plugin",
        insert: "/plugin",
        description: "Manage Skills, Bundled Starter Packs, and MCP Server extensions.",
    },
    SlashMenuEntry {
        icon: Icon::Code,
        name: "run-workflow",
        insert: "/run-workflow ",
        description: "List or execute a declarative .ncx-agent/workflows/*.json pipeline or parallel workflow.",
    },
    SlashMenuEntry {
        icon: Icon::Sparkle,
        name: "model",
        insert: "/model ",
        description: "Switch the active live NCX model on the fly (e.g. /model qwen4).",
    },
    SlashMenuEntry {
        icon: Icon::Sparkle,
        name: "image",
        insert: "/image ",
        description: "Generate an image directly via NCX FLUX.2 / FLUX.1 auto-routing.",
    },
    SlashMenuEntry {
        icon: Icon::Sparkle,
        name: "video",
        insert: "/video ",
        description: "Generate an H.264 MP4 video clip via NCX Wan 2.2 auto-routing.",
    },
    SlashMenuEntry {
        icon: Icon::Bookmark,
        name: "remember",
        insert: "/remember ",
        description: "Save a durable note directly to Persistent Memory (add --global for cross-project).",
    },
    SlashMenuEntry {
        icon: Icon::Bookmark,
        name: "memory",
        insert: "/memory",
        description: "Open Persistent Memory storage and recall settings.",
    },
    SlashMenuEntry {
        icon: Icon::Code,
        name: "agent",
        insert: "/agent",
        description: "Switch to full Agent mode with workspace, web, media, and MCP tools.",
    },
    SlashMenuEntry {
        icon: Icon::Bolt,
        name: "turbo",
        insert: "/turbo",
        description: "Toggle Turbo mode (auto-approve safe edits, MCP tools, and standard shell commands).",
    },
    SlashMenuEntry {
        icon: Icon::Waveform,
        name: "voice",
        insert: "/voice",
        description: "Toggle Hands-Free Voice Mode (Jarvis): /voice [on|off|standby|stop|enroll].",
    },
    SlashMenuEntry {
        icon: Icon::Monitor,
        name: "routine",
        insert: "/routine ",
        description: "Open Jarvis Routines & Multi-Monitor Layouts, or run a named routine immediately.",
    },
    SlashMenuEntry {
        icon: Icon::Info,
        name: "chat",
        insert: "/chat",
        description: "Switch to lightweight Chat mode (read-only web lookup, no local file/shell access).",
    },
    SlashMenuEntry {
        icon: Icon::Layers,
        name: "skills",
        insert: "/skills",
        description: "Open the Skills (SKILL.md) library and 16-skill Starter Pack.",
    },
    SlashMenuEntry {
        icon: Icon::Plug,
        name: "mcp",
        insert: "/mcp",
        description: "Open MCP Servers & NCX-SDK update manager.",
    },
    SlashMenuEntry {
        icon: Icon::Chart,
        name: "stats",
        insert: "/stats",
        description: "Open live NCX usage, spend, billing receipts, and platform telemetry.",
    },
    SlashMenuEntry {
        icon: Icon::Trash,
        name: "clear",
        insert: "/clear",
        description: "Start a fresh conversation in the active workspace.",
    },
];

fn render_slash_popover_inline(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let q = app
        .composer_text
        .trim()
        .trim_start_matches('/')
        .to_ascii_lowercase();
    let mut set_cmd: Option<String> = None;
    let mut invoke_mcp: Option<(String, String)> = None;

    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(6, 6))
        .show(ui, |ui| {
            let pop_w = (ui.available_width() - 12.0).max(240.0);
            ui.set_width(pop_w);
            egui::ScrollArea::vertical()
                .id_salt("slash_menu_vertical")
                .max_height(260.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut rendered_any = false;
                    for item in SLASH_MENU_ITEMS {
                        if !q.is_empty()
                            && !item.name.contains(&q)
                            && !item.description.to_ascii_lowercase().contains(&q)
                        {
                            continue;
                        }
                        rendered_any = true;
                        let (row_rect, resp) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Sense::click(),
                        );
                        if resp.hovered() {
                            ui.painter()
                                .rect_filled(row_rect, CornerRadius::same(6), p.bg_hover);
                        }
                        let inner_rect = row_rect.shrink2(egui::vec2(8.0, 2.0));
                        let mut child = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner_rect)
                                .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        );
                        child.spacing_mut().item_spacing.x = 8.0;
                        paint_icon(&mut child, item.icon, 13.0, p.text_secondary);
                        child.label(
                            RichText::new(item.name)
                                .size(12.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        child.add(
                            egui::Label::new(
                                RichText::new(item.description)
                                    .size(11.5)
                                    .color(p.text_muted),
                            )
                            .truncate(),
                        );
                        if resp.clicked() {
                            set_cmd = Some(item.insert.to_owned());
                        }
                    }

                    for srv in &app.mcp_servers {
                        for prompt in &srv.prompts {
                            let slash = format!("mcp:{}:{}", srv.config.name, prompt.name);
                            if !q.is_empty() && !slash.to_ascii_lowercase().contains(&q) {
                                continue;
                            }
                            rendered_any = true;
                            let (row_rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), 28.0),
                                egui::Sense::click(),
                            );
                            if resp.hovered() {
                                ui.painter().rect_filled(
                                    row_rect,
                                    CornerRadius::same(6),
                                    p.bg_hover,
                                );
                            }
                            let inner_rect = row_rect.shrink2(egui::vec2(8.0, 2.0));
                            let mut child = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(inner_rect)
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                            );
                            child.spacing_mut().item_spacing.x = 8.0;
                            paint_icon(&mut child, Icon::Plug, 13.0, p.success);
                            child.label(RichText::new(&slash).size(12.0).strong().color(p.success));
                            if resp.clicked() {
                                invoke_mcp = Some((srv.config.name.clone(), prompt.name.clone()));
                            }
                        }
                    }

                    if !rendered_any {
                        ui.label(
                            RichText::new("No matching slash command.")
                                .size(11.5)
                                .color(p.text_muted),
                        );
                    }
                });
        });

    if let Some(cmd) = set_cmd {
        app.composer_text = cmd;
        app.focus_composer_requested = true;
    }
    if let Some((server, prompt_name)) = invoke_mcp {
        app.composer_text.clear();
        app.send(UiCommand::InvokeMcpPrompt {
            server,
            prompt_name,
        });
    }
}

fn render_model_picker_modal(app: &mut NcxAgentApp, ctx: &egui::Context) {
    if !app.show_model_picker {
        return;
    }
    let p = app.palette;
    let screen = ctx.content_rect();
    let modal_w = (screen.width() - 64.0).clamp(500.0, 700.0);
    let modal_h = (screen.height() - 88.0).clamp(420.0, 620.0);
    let mut close_requested = false;
    let mut chosen_model: Option<Arc<str>> = None;
    let mut trigger_refresh = false;
    let mut sort_changed = false;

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
        .inner_margin(Margin::same(16));

    let modal_resp = egui::Modal::new(egui::Id::NULL.with("ncx_model_picker_modal"))
        .backdrop_color(Color32::from_black_alpha(if p.is_dark { 145 } else { 70 }))
        .frame(modal_frame)
        .show(ctx, |ui| {
            ui.set_min_size(egui::vec2(modal_w - 32.0, modal_h - 32.0));
            ui.set_max_size(egui::vec2(modal_w - 32.0, modal_h - 32.0));

            // Header row: Title + Close X
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new("Select NCX Model")
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.label(
                        RichText::new(
                            "Browse by task or search by capability — each model shows what it is best suited for.",
                        )
                        .size(11.5)
                        .color(p.text_muted),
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
            ui.add_space(10.0);

            // Search + Refresh bar (matches model name, ID, category, and description)
            ui.horizontal(|ui| {
                Frame::NONE
                    .fill(p.bg_code)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            paint_icon(ui, Icon::Search, 13.0, p.text_muted);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.model_search)
                                    .hint_text(
                                        "Search by model name or task (coding, vision, math, image)...",
                                    )
                                    .frame(Frame::NONE)
                                    .desired_width((ui.available_width() - 96.0).max(160.0)),
                            );
                        });
                    });
                if ui
                    .add(styled_button(
                        &p,
                        "Refresh",
                        ButtonTone::Secondary,
                        84.0,
                        BTN_HEIGHT_MD,
                    ))
                    .clicked()
                {
                    trigger_refresh = true;
                }
            });
            ui.add_space(8.0);

            // Beginner-friendly Task / Category filter pills (matching ncx.one/models)
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                for &filter in ModelPickerFilter::ALL {
                    let selected = app.model_category_filter == filter;
                    let btn = egui::Button::new(
                        RichText::new(filter.label())
                            .size(11.5)
                            .color(if selected {
                                p.accent
                            } else {
                                p.text_secondary
                            }),
                    )
                    .fill(if selected {
                        p.accent_card_bg
                    } else {
                        p.bg_elevated
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if selected {
                            p.accent_card_border
                        } else {
                            p.border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(7))
                    .min_size(egui::vec2(0.0, 24.0));
                    if ui.add(btn).clicked() {
                        app.model_category_filter = filter;
                    }
                }
            });
            ui.add_space(8.0);

            let q = app.model_search.trim().to_ascii_lowercase();
            let active_filter = app.model_category_filter;
            let mut sorted_indices: Vec<usize> = (0..app.models.len())
                .filter(|&i| {
                    let m = &app.models[i];
                    if !active_filter.matches(m) {
                        return false;
                    }
                    if q.is_empty() {
                        return true;
                    }
                    m.id.to_ascii_lowercase().contains(&q)
                        || m.display_name().to_ascii_lowercase().contains(&q)
                        || m.category_badge().to_ascii_lowercase().contains(&q)
                        || m.short_description().to_ascii_lowercase().contains(&q)
                })
                .collect();
            sorted_indices.sort_by(|&a, &b| {
                compare_models(
                    &app.models[a],
                    &app.models[b],
                    app.config.model_sort_order,
                )
            });

            // Sort bar: Smallest->Largest (Params ↑), Largest->Smallest (Params ↓), or A–Z
            ui.horizontal(|ui| {
                ui.label(RichText::new("Sort").size(11.5).color(p.text_muted));
                if segmented_control(
                    ui,
                    &p,
                    &mut app.config.model_sort_order,
                    &[
                        (ModelSortOrder::ParamsAsc, "Params ↑"),
                        (ModelSortOrder::ParamsDesc, "Params ↓"),
                        (ModelSortOrder::NameAsc, "A–Z"),
                    ],
                ) {
                    sort_changed = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let count_lbl = if sorted_indices.len() == app.models.len() {
                        format!("{} live models", app.models.len())
                    } else {
                        format!("{} of {} live models", sorted_indices.len(), app.models.len())
                    };
                    ui.label(RichText::new(count_lbl).size(11.5).color(p.text_muted));
                });
            });
            ui.add_space(8.0);
            hairline_divider(ui, &p);
            ui.add_space(8.0);

            egui::ScrollArea::vertical()
                .id_salt("model_picker_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if app.models.is_empty() {
                        ui.label(
                            RichText::new(
                                "No models loaded yet. Click Refresh or check NCX Connection settings.",
                            )
                            .color(p.text_muted),
                        );
                    } else if sorted_indices.is_empty() {
                        ui.add_space(12.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("No models match your current filter or search.")
                                    .size(12.5)
                                    .color(p.text_muted),
                            );
                            ui.add_space(8.0);
                            if ui
                                .add(styled_button(
                                    &p,
                                    "Reset Filters",
                                    ButtonTone::Secondary,
                                    112.0,
                                    BTN_HEIGHT_SM,
                                ))
                                .clicked()
                            {
                                app.model_search.clear();
                                app.model_category_filter = ModelPickerFilter::All;
                            }
                        });
                    }

                    let mut saw_chat_model = false;
                    let mut showed_media_divider = false;
                    for idx in sorted_indices {
                        let model = &app.models[idx];
                        if model.is_chat_model() {
                            saw_chat_model = true;
                        } else if saw_chat_model && !showed_media_divider {
                            showed_media_divider = true;
                            ui.add_space(6.0);
                            hairline_divider(ui, &p);
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new("IMAGE & VIDEO MODELS")
                                    .size(10.5)
                                    .strong()
                                    .color(p.text_muted),
                            );
                            ui.add_space(4.0);
                        }

                        let is_selected = app
                            .config
                            .selected_model_id
                            .as_ref()
                            .is_some_and(|id| id == &model.id);

                        let category_col = match model.catalog_category() {
                            ModelCategory::MultimodalVision => p.accent,
                            ModelCategory::CodingSwe => p.success,
                            ModelCategory::DeepReasoning => p.warning,
                            ModelCategory::FrontierMoe => p.accent,
                            ModelCategory::FastEdge => p.text_secondary,
                            ModelCategory::ImageGen | ModelCategory::TextToVideo => p.warning,
                            ModelCategory::GeneralChat => p.text_secondary,
                        };
                        let badge_label = model.category_badge();
                        let description = model.short_description();

                        let row = Frame::NONE
                            .fill(if is_selected {
                                p.accent_card_bg
                            } else {
                                p.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if is_selected {
                                    p.accent_card_border
                                } else {
                                    p.border_subtle
                                },
                            ))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(12, 10))
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 24.0).max(160.0));
                                ui.horizontal(|ui| {
                                    status_dot(
                                        ui,
                                        if model.available {
                                            p.success
                                        } else {
                                            p.danger
                                        },
                                    );
                                    ui.label(
                                        RichText::new(model.display_name())
                                            .size(13.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(price_str) = model.formatted_price() {
                                                pill_badge(ui, &price_str, p.bg_code, p.success);
                                            }
                                            if let Some(c) = model.effective_context_window()
                                                && (model.is_chat_model() || c >= 4_096)
                                            {
                                                pill_badge(
                                                    ui,
                                                    &format_ctx_short(c),
                                                    p.bg_code,
                                                    p.text_secondary,
                                                );
                                            }
                                            if let Some(sz) = model.param_size_badge() {
                                                pill_badge(ui, &sz, p.bg_code, p.accent);
                                            }
                                            if let Some(w) = model.available_workers {
                                                pill_badge(
                                                    ui,
                                                    &format!("{w} nodes"),
                                                    p.bg_code,
                                                    p.text_muted,
                                                );
                                            }
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&description)
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(5.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    pill_badge(ui, &badge_label, p.bg_code, category_col);
                                    if model.supports_vision()
                                        && !badge_label.to_ascii_lowercase().contains("vision")
                                        && !badge_label.to_ascii_lowercase().contains("vl")
                                    {
                                        pill_badge(ui, "Vision", p.bg_code, p.accent);
                                    }
                                    ui.label(
                                        RichText::new(model.id.as_ref())
                                            .monospace()
                                            .size(10.5)
                                            .color(p.text_muted),
                                    );
                                });
                            })
                            .response;

                        if ui
                            .interact(
                                row.rect,
                                ui.make_persistent_id(("mdl_row", model.id.as_ref())),
                                egui::Sense::click(),
                            )
                            .clicked()
                        {
                            chosen_model = Some(Arc::clone(&model.id));
                        }
                        ui.add_space(6.0);
                    }
                });
        });

    if modal_resp.should_close() || close_requested {
        app.show_model_picker = false;
    }
    if trigger_refresh {
        app.send(UiCommand::RefreshModels);
    }
    if sort_changed {
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
    if let Some(model_id) = chosen_model {
        let chosen_meta = app
            .models
            .iter()
            .find(|m| m.id == model_id)
            .map(|m| (m.display_name().to_owned(), m.effective_context_window()));
        app.config.selected_model_id = Some(model_id);
        if let Some((model_name, model_ctx)) = chosen_meta
            && let Some((old_ctx, new_ctx)) = app.config.clamp_num_ctx_to_model(model_ctx)
        {
            app.push_toast(
                ToastLevel::Info,
                format!(
                    "Context window adjusted from {} to {} (max for {model_name}).",
                    format_tokens_short(old_ctx as u64),
                    format_tokens_short(new_ctx as u64),
                ),
            );
        }
        app.show_model_picker = false;
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
}

/// Global Antigravity-style `Ctrl+K` Command Palette overlay.
pub fn render_command_palette_modal(app: &mut NcxAgentApp, ctx: &egui::Context) {
    let p = app.palette;
    let screen = ctx.content_rect();
    let mut close = false;

    let pal_w = 520.0_f32.min(screen.width() - 40.0);
    let mut chosen_action: Option<&'static str> = None;

    let pal_frame = Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_strong))
        .corner_radius(CornerRadius::same(12))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 2,
            color: Color32::from_black_alpha(if p.is_dark { 150 } else { 40 }),
        })
        .inner_margin(Margin::same(12));

    let modal_id = egui::Id::NULL.with("ncx_cmd_palette");
    let modal_area =
        egui::Modal::default_area(modal_id).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 92.0));

    let modal_resp = egui::Modal::new(modal_id)
        .area(modal_area)
        .backdrop_color(Color32::from_black_alpha(if p.is_dark { 130 } else { 65 }))
        .frame(pal_frame)
        .show(ctx, |ui| {
            ui.set_width(pal_w - 24.0);
            Frame::NONE
                .fill(p.bg_code)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        paint_icon(ui, Icon::Search, 13.0, p.text_muted);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut app.command_palette_query)
                                .hint_text("Type a command...")
                                .frame(Frame::NONE)
                                .desired_width(ui.available_width()),
                        );
                        resp.request_focus();
                    });
                });

            ui.add_space(8.0);

            let actions: &[(&'static str, &'static str, &'static str)] = &[
                ("new_chat", "New Conversation", "Ctrl+N"),
                ("switch_model", "Switch Live NCX Model...", ""),
                ("open_settings", "Open Settings", "Ctrl+,"),
                ("open_about", "About & Copyright", ""),
                ("open_connection", "Configure NCX Cloud / On-Prem", ""),
                ("toggle_theme", "Toggle Dark / Light Theme", ""),
                ("open_usage", "Open Usage, Billing & Fleet Telemetry", ""),
                ("open_memory", "Open Persistent Memory", "/memory"),
                ("open_skills", "Open Skills (SKILL.md)", ""),
                ("open_mcp", "Open MCP Servers", ""),
                ("toggle_sidebar", "Toggle Sidebar", "Ctrl+B"),
                ("toggle_inspector", "Toggle Context Inspector", ""),
                ("compact_chat", "Compact Conversation Memory", "/compact"),
                ("mode_agent", "Switch to Agent Mode", "/agent"),
                (
                    "toggle_turbo",
                    "Toggle Turbo Mode (Auto-Approve Safe Tools)",
                    "/turbo",
                ),
                (
                    "toggle_voice",
                    "Toggle Hands-Free Live Voice (Jarvis Mode)",
                    "Ctrl+Shift+Space",
                ),
                (
                    "voice_settings",
                    "Voice & Audio Settings (Wake-Word & TTS)",
                    "",
                ),
                (
                    "open_routines",
                    "Open Jarvis Routines & Multi-Monitor Layouts",
                    "/routine",
                ),
                (
                    "capture_layout",
                    "Capture Current Multi-Monitor Desktop Layout",
                    "",
                ),
                ("stop_voice", "Stop Voice Playback", "Esc"),
                ("mode_plan", "Switch to Plan (Read-Only) Mode", "/plan"),
                ("mode_chat", "Switch to Direct Chat Mode", "/chat"),
            ];

            let q = app.command_palette_query.trim().to_ascii_lowercase();
            let enter_pressed = ctx.input(|i| i.key_pressed(egui::Key::Enter));
            let mut first_id: Option<&'static str> = None;

            egui::ScrollArea::vertical()
                .id_salt("cmd_pal_list")
                .max_height(320.0)
                .show(ui, |ui| {
                    for &(id, label, shortcut) in actions {
                        if !q.is_empty() && !label.to_ascii_lowercase().contains(&q) {
                            continue;
                        }
                        if first_id.is_none() {
                            first_id = Some(id);
                        }
                        let row_w = ui.available_width();
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(row_w, 30.0), egui::Sense::click());
                        if resp.hovered() || first_id == Some(id) && !q.is_empty() {
                            ui.painter().rect_filled(rect, 7.0, p.bg_active_row);
                        }
                        ui.painter().text(
                            egui::pos2(rect.left() + 10.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(13.0),
                            p.text_primary,
                        );
                        if !shortcut.is_empty() {
                            ui.painter().text(
                                egui::pos2(rect.right() - 10.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                shortcut,
                                egui::FontId::monospace(11.0),
                                p.text_muted,
                            );
                        }
                        if resp.clicked() {
                            chosen_action = Some(id);
                        }
                    }
                });

            if enter_pressed && chosen_action.is_none() {
                chosen_action = first_id;
            }
        });

    if modal_resp.should_close() {
        close = true;
    }

    if let Some(act) = chosen_action {
        close = true;
        match act {
            "new_chat" => {
                app.active_tab = ActiveTab::Chat;
                app.send(UiCommand::NewConversation);
            }
            "switch_model" => {
                app.active_tab = ActiveTab::Chat;
                app.show_model_picker = true;
            }
            "open_settings" => app.open_settings(SettingsTab::General),
            "open_about" => app.show_about_popup = true,
            "open_connection" => app.open_settings(SettingsTab::Connection),
            "toggle_theme" => app.toggle_theme(ctx),
            "open_usage" => app.open_usage_and_fetch(),
            "open_memory" => {
                app.active_tab = ActiveTab::Memory;
                app.send(UiCommand::RefreshMemories);
            }
            "open_skills" => app.active_tab = ActiveTab::Skills,
            "open_mcp" => app.active_tab = ActiveTab::Mcp,
            "toggle_sidebar" => app.sidebar_collapsed = !app.sidebar_collapsed,
            "toggle_inspector" => {
                app.config.show_inspector = !app.config.show_inspector;
                app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
            }
            "compact_chat" => app.send(UiCommand::CompactConversation),
            "mode_agent" => {
                app.config.agent_mode = AgentMode::Agent;
                app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
            }
            "toggle_turbo" => {
                app.config.approval_policy = if app.config.approval_policy.is_turbo() {
                    ApprovalPolicy::AutoReadAskMutate
                } else {
                    ApprovalPolicy::Turbo
                };
                app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
            }
            "toggle_voice" => {
                app.send(UiCommand::ToggleLiveVoice);
            }
            "voice_settings" => {
                app.open_settings(SettingsTab::Voice);
            }
            "open_routines" => {
                app.open_settings(SettingsTab::Routines);
            }
            "capture_layout" => {
                app.open_settings(SettingsTab::Routines);
                app.send(UiCommand::CaptureDesktopLayout);
            }
            "stop_voice" => {
                app.send(UiCommand::StopVoicePlayback);
            }
            "mode_plan" => {
                app.config.agent_mode = AgentMode::Plan;
                app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
            }
            "mode_chat" => {
                app.config.agent_mode = AgentMode::Chat;
                app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
            }
            _ => {}
        }
    }

    if close {
        app.show_command_palette = false;
        app.command_palette_query.clear();
    }
}

#[allow(clippy::too_many_arguments)]
fn render_generated_media_card(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    media: &GeneratedMedia,
    textures: &mut HashMap<Uuid, egui::TextureHandle>,
    tex_errors: &mut HashMap<Uuid, String>,
    open_media_path: &mut Option<PathBuf>,
    save_media_src: &mut Option<(PathBuf, GeneratedMediaKind)>,
    copy_media_image_path: &mut Option<PathBuf>,
    copy_action: &mut Option<(String, String)>,
) {
    let card_w = (ui.available_width() - 4.0).clamp(240.0, 560.0);
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width((card_w - 24.0).max(200.0));

            // Header pills: Kind + Model + Resolution / Duration
            ui.horizontal_wrapped(|ui| {
                pill_badge(
                    ui,
                    match media.kind {
                        GeneratedMediaKind::Image => "Generated Image",
                        GeneratedMediaKind::Video => "Generated Video",
                    },
                    p.accent_card_bg,
                    p.accent,
                );
                pill_badge(ui, media.model_id.as_ref(), p.bg_elevated, p.text_primary);
                if let (Some(w), Some(h)) = (media.width, media.height) {
                    pill_badge(ui, &format!("{w}×{h}"), p.bg_elevated, p.text_muted);
                }
                if let Some(dur) = media.duration_sec
                    && dur > 0.0
                {
                    let fps_str = media.fps.map(|f| format!(" · {f} fps")).unwrap_or_default();
                    pill_badge(
                        ui,
                        &format!("{dur:.1}s{fps_str}"),
                        p.bg_elevated,
                        p.text_muted,
                    );
                }
            });

            ui.add_space(8.0);

            match media.kind {
                GeneratedMediaKind::Image => {
                    if let Some(tex) =
                        load_media_texture_cached(ui.ctx(), textures, tex_errors, media)
                    {
                        let tex_sz = tex.resolution_vec2();
                        let max_w = (ui.available_width()).clamp(180.0, 520.0);
                        let max_h = 420.0_f32;
                        let scale = (max_w / tex_sz.x.max(1.0))
                            .min(max_h / tex_sz.y.max(1.0))
                            .min(1.0);
                        let disp_sz = egui::vec2(tex_sz.x * scale, tex_sz.y * scale);
                        ui.add(
                            egui::Image::new(&tex)
                                .fit_to_exact_size(disp_sz)
                                .corner_radius(CornerRadius::same(8)),
                        );
                    } else if let Some(err) = tex_errors.get(&media.id) {
                        ui.label(
                            RichText::new(format!(
                                "Image saved on disk (preview unavailable: {err})"
                            ))
                            .size(11.5)
                            .color(p.text_muted),
                        );
                    } else if let Some(url) = &media.remote_url {
                        ui.hyperlink_to(
                            RichText::new(format!("Open generated image URL: {url}"))
                                .size(12.0)
                                .color(p.accent),
                            url,
                        );
                    }
                }
                GeneratedMediaKind::Video => {
                    Frame::NONE
                        .fill(p.bg_code)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width((ui.available_width() - 24.0).max(160.0));
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Sparkle, 15.0, p.accent);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new("MP4 Video Clip Ready")
                                            .size(13.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    let snippet: String = media.prompt.chars().take(120).collect();
                                    ui.label(
                                        RichText::new(snippet).size(11.5).color(p.text_secondary),
                                    );
                                });
                            });
                        });
                }
            }

            // Footer action buttons (uniform size & comfortable padding)
            if let Some(path) = &media.local_path {
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let open_lbl = match media.kind {
                        GeneratedMediaKind::Image => "Open Image",
                        GeneratedMediaKind::Video => "Open Video",
                    };
                    if ui
                        .add(styled_button(
                            p,
                            open_lbl,
                            ButtonTone::Primary,
                            98.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        *open_media_path = Some(path.clone());
                    }
                    if ui
                        .add(styled_button(
                            p,
                            "Save As...",
                            ButtonTone::Secondary,
                            98.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        *save_media_src = Some((path.clone(), media.kind));
                    }
                    if media.kind == GeneratedMediaKind::Image
                        && ui
                            .add(styled_button(
                                p,
                                "Copy Image",
                                ButtonTone::Secondary,
                                98.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                    {
                        *copy_media_image_path = Some(path.clone());
                    }
                    if ui
                        .add(styled_button(
                            p,
                            "Copy Path",
                            ButtonTone::Secondary,
                            98.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        *copy_action =
                            Some((format!("media_{}", media.id), path.display().to_string()));
                    }
                });
            }
        });
}

fn load_media_texture_cached(
    ctx: &egui::Context,
    textures: &mut HashMap<Uuid, egui::TextureHandle>,
    tex_errors: &mut HashMap<Uuid, String>,
    media: &GeneratedMedia,
) -> Option<egui::TextureHandle> {
    if let Some(handle) = textures.get(&media.id) {
        return Some(handle.clone());
    }
    if tex_errors.contains_key(&media.id) {
        return None;
    }
    let path = media.local_path.as_ref()?;
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) => {
            tex_errors.insert(media.id, e.to_string());
            return None;
        }
    };
    if meta.len() > 32 * 1024 * 1024 {
        tex_errors.insert(media.id, "image exceeds 32 MiB preview limit".to_owned());
        return None;
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            tex_errors.insert(media.id, e.to_string());
            return None;
        }
    };
    let dyn_img = match image::load_from_memory(&bytes) {
        Ok(img) => img,
        Err(e) => {
            tex_errors.insert(media.id, e.to_string());
            return None;
        }
    };
    if dyn_img.width() == 0
        || dyn_img.height() == 0
        || dyn_img.width() > 4096
        || dyn_img.height() > 4096
    {
        tex_errors.insert(
            media.id,
            "image dimensions exceed safe preview bounds".to_owned(),
        );
        return None;
    }
    let rgba = dyn_img.to_rgba8();
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    if textures.len() >= 16 {
        textures.clear();
    }
    let handle = ctx.load_texture(
        format!("ncx_gen_media_{}", media.id),
        color_img,
        egui::TextureOptions::LINEAR,
    );
    textures.insert(media.id, handle.clone());
    Some(handle)
}

fn copy_local_image_to_clipboard(
    ctx: &egui::Context,
    path: &std::path::Path,
) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.len() > 32 * 1024 * 1024 {
        return Err("Image exceeds 32 MiB clipboard limit.".to_owned());
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let dyn_img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    if dyn_img.width() == 0
        || dyn_img.height() == 0
        || dyn_img.width() > 4096
        || dyn_img.height() > 4096
    {
        return Err("Image dimensions exceed safe clipboard bounds.".to_owned());
    }
    let rgba = dyn_img.to_rgba8();
    let color_img = egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    );
    ctx.copy_image(color_img);
    Ok(())
}

fn open_local_media_in_os(path: &std::path::Path) {
    if !path.is_file() {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = std::process::Command::new("xdg-open")
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ncx_core::ModelInfo;

    fn sample_model(id: &str, name: &str, ctx: u32, cost: f64, pricing_unit: &str) -> ModelInfo {
        ModelInfo {
            id: Arc::from(id),
            object: Some("model".to_owned()),
            created: None,
            owned_by: Some(Arc::from("ncx-swarm")),
            name: Some(Arc::from(name)),
            available: true,
            available_workers: Some(6),
            served_model: None,
            context_window: Some(ctx),
            max_context_length: Some(ctx),
            vram_required_gb: Some(24.0),
            cost_per_1m_tokens: Some(cost),
            pricing_unit: Some(pricing_unit.to_owned()),
            supports_system_role: true,
            description: None,
            category: None,
        }
    }

    #[test]
    fn model_picker_renders_descriptions_and_filters_by_task_category() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.models = Arc::from(vec![
            sample_model(
                "Qwen/Qwen4-35B-A3B",
                "Qwen 4 35B (A3B MoE)",
                1_048_576,
                0.12,
                "per_1m_tokens",
            ),
            sample_model(
                "Qwen/Qwen3-Coder-30B-A3B-Instruct",
                "Qwen 3 Coder 30B (A3B MoE)",
                262_144,
                0.24,
                "per_1m_tokens",
            ),
            sample_model(
                "deepseek-ai/DeepSeek-R1-Distill-Qwen-32B",
                "DeepSeek R1 Distill 32B",
                131_072,
                0.24,
                "per_1m_tokens",
            ),
            sample_model(
                "black-forest-labs/FLUX.2-klein-4B",
                "FLUX.2 Klein 4B",
                1024,
                0.01,
                "per_image",
            ),
            sample_model(
                "deepseek-ai/Janus-Pro-7B",
                "DeepSeek Janus Pro 7B",
                16_384,
                0.004,
                "per_image",
            ),
            sample_model(
                "Wan-AI/Wan2.2-T2V-A14B-Diffusers",
                "Wan 2.2 T2V A14B (Video MoE)",
                512,
                0.09,
                "per_second",
            ),
        ]);
        app.show_model_picker = true;

        // Verify category filter matching semantics
        let vision_matches: Vec<&str> = app
            .models
            .iter()
            .filter(|m| ModelPickerFilter::Vision.matches(m))
            .map(ModelInfo::display_name)
            .collect();
        assert_eq!(
            vision_matches,
            vec!["Qwen 4 35B (A3B MoE)", "DeepSeek Janus Pro 7B"]
        );

        let coding_matches: Vec<&str> = app
            .models
            .iter()
            .filter(|m| ModelPickerFilter::Coding.matches(m))
            .map(ModelInfo::display_name)
            .collect();
        assert_eq!(coding_matches, vec!["Qwen 3 Coder 30B (A3B MoE)"]);

        let media_matches: Vec<&str> = app
            .models
            .iter()
            .filter(|m| ModelPickerFilter::ImageVideo.matches(m))
            .map(ModelInfo::display_name)
            .collect();
        assert_eq!(
            media_matches,
            vec![
                "FLUX.2 Klein 4B",
                "DeepSeek Janus Pro 7B",
                "Wan 2.2 T2V A14B (Video MoE)"
            ]
        );

        // Verify Janus Pro 7B sorts cleanly inside the IMAGE & VIDEO MODELS section and renders
        // `$0.004/img` inside the visible Image & Video filter view.
        let mut all_sorted = app.models.to_vec();
        ncx_core::sort_models(&mut all_sorted, app.config.model_sort_order);
        let first_media_pos = all_sorted
            .iter()
            .position(|m| !m.is_chat_model())
            .expect("expected media models section");
        let janus_pos = all_sorted
            .iter()
            .position(|m| m.id.as_ref() == "deepseek-ai/Janus-Pro-7B")
            .expect("expected Janus Pro 7B");
        assert!(
            janus_pos >= first_media_pos && !all_sorted[janus_pos].is_chat_model(),
            "DeepSeek Janus Pro 7B must sort inside the IMAGE & VIDEO MODELS section"
        );

        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            ..Default::default()
        };
        let mut out1 = ctx.run_ui(raw.clone(), |ui| {
            render_model_picker_modal(&mut app, ui.ctx());
        });
        out1.textures_delta.clear();

        app.model_category_filter = ModelPickerFilter::ImageVideo;
        let mut out_media = ctx.run_ui(raw.clone(), |ui| {
            render_model_picker_modal(&mut app, ui.ctx());
        });
        out_media.textures_delta.clear();
        let saw_janus_name = out_media.shapes.iter().any(|c| {
            matches!(
                &c.shape,
                egui::epaint::Shape::Text(ts) if ts.galley.text() == "DeepSeek Janus Pro 7B"
            )
        });
        let saw_janus_price = out_media.shapes.iter().any(|c| {
            matches!(
                &c.shape,
                egui::epaint::Shape::Text(ts) if ts.galley.text() == "$0.004/img"
            )
        });
        assert!(
            saw_janus_name,
            "expected Janus Pro 7B under Image & Video filter"
        );
        assert!(
            saw_janus_price,
            "expected Janus Pro 7B to display `$0.004/img`"
        );

        app.model_category_filter = ModelPickerFilter::All;
        app.model_search = "screenshots".to_owned();
        let mut out2 = ctx.run_ui(raw, |ui| {
            render_model_picker_modal(&mut app, ui.ctx());
        });
        out2.textures_delta.clear();
        assert!(app.show_model_picker);
    }

    #[test]
    fn antigravity_vertical_slash_menu_includes_parity_commands_and_excludes_migrate_or_feedback() {
        let names: Vec<&str> = SLASH_MENU_ITEMS.iter().map(|i| i.name).collect();
        for required in [
            "btw",
            "goal",
            "compact",
            "schedule",
            "automation",
            "browser",
            "plan",
            "grill-me",
            "teamwork",
            "learn",
            "boost",
            "swarm",
            "plugin",
            "run-workflow",
            "turbo",
            "voice",
            "routine",
        ] {
            assert!(
                names.contains(&required),
                "slash menu missing Antigravity parity command `{required}`"
            );
        }
        assert!(!names.iter().any(|n| n.starts_with("migrate")));
        assert!(!names.contains(&"feedback"));

        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.composer_text = "/".to_owned();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(780.0, 480.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            ui.set_width(720.0);
            render_slash_popover_inline(&mut app, ui);
        });
        out.textures_delta.clear();
    }
}
