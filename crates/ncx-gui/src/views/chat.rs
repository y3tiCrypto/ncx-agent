use std::sync::Arc;

use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use egui_commonmark::CommonMarkViewer;
use ncx_core::{
    AgentMode, ApprovalDecision, ConversationTurn, ReasoningEffort, RiskLevel, ToolStatus,
    UiCommand,
};

use crate::app::{ActiveTab, NcxAgentApp};
use crate::theme::{
    elevated_card_frame, format_ctx_short, format_tokens_short, pill_badge, render_diff_block,
    status_dot,
};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    // Reserve space cleanly at bottom for Approval Banner (if any) + Floating Composer Card.
    let approval_height = if app.pending_approvals.is_empty() {
        0.0
    } else {
        220.0
    };
    let composer_height = 148.0;
    let timeline_height =
        (ui.available_height() - composer_height - approval_height - 16.0).max(160.0);

    let mut receipt_to_lookup: Option<String> = None;
    let mut starter_prompt: Option<String> = None;

    // Scrollable Conversation Timeline
    egui::ScrollArea::vertical()
        .id_salt("chat_timeline")
        .max_height(timeline_height)
        .stick_to_bottom(app.auto_scroll_chat)
        .show(ui, |ui| {
            Frame::NONE
                .inner_margin(Margin::symmetric(24, 16))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());

                    if app.active_conversation.turns.is_empty() {
                        render_empty_hero(app, ui, &mut starter_prompt);
                    } else {
                        for turn in &app.active_conversation.turns {
                            match turn {
                                ConversationTurn::User {
                                    content,
                                    timestamp_utc,
                                    ..
                                } => {
                                    Frame::NONE
                                        .fill(p.bg_user_bubble)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin::same(14))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("You")
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.accent),
                                                );
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        ui.label(
                                                            RichText::new(timestamp_utc)
                                                                .size(11.0)
                                                                .color(p.text_muted),
                                                        );
                                                    },
                                                );
                                            });
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(content)
                                                    .size(14.0)
                                                    .color(p.text_primary),
                                            );
                                        });
                                    ui.add_space(10.0);
                                }
                                ConversationTurn::Assistant(a) => {
                                    Frame::NONE
                                        .fill(p.bg_surface)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin::same(14))
                                        .show(ui, |ui| {
                                            // Header: NCX-Agent + exact model pill used for this turn
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new("NCX-Agent")
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.text_primary),
                                                );
                                                pill_badge(
                                                    ui,
                                                    a.model_id.as_ref(),
                                                    p.accent_soft,
                                                    p.accent,
                                                );
                                                if a.interrupted {
                                                    pill_badge(
                                                        ui,
                                                        "Stopped",
                                                        p.bg_elevated,
                                                        p.warning,
                                                    );
                                                }
                                            });
                                            ui.add_space(6.0);

                                            // Collapsible Reasoning / Thought Process block
                                            if !a.reasoning.is_empty() {
                                                egui::CollapsingHeader::new(
                                                    RichText::new("Thought Process")
                                                        .size(12.5)
                                                        .strong()
                                                        .color(p.text_secondary),
                                                )
                                                .id_salt(("reason", a.id))
                                                .default_open(false)
                                                .show(ui, |ui| {
                                                    Frame::NONE
                                                        .fill(p.bg_code)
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

                                            // Tool Invocation Cards
                                            for inv in &a.tool_invocations {
                                                let (status_str, status_col) = match inv.status {
                                                    ToolStatus::PendingApproval => {
                                                        ("Awaiting Approval", p.warning)
                                                    }
                                                    ToolStatus::Running => ("Running...", p.accent),
                                                    ToolStatus::Succeeded => ("Done", p.success),
                                                    ToolStatus::Rejected => ("Rejected", p.warning),
                                                    ToolStatus::Failed => ("Failed", p.danger),
                                                };
                                                Frame::NONE
                                                    .fill(p.bg_elevated)
                                                    .stroke(Stroke::new(1.0, p.border_subtle))
                                                    .corner_radius(CornerRadius::same(8))
                                                    .inner_margin(Margin::same(10))
                                                    .show(ui, |ui| {
                                                        ui.horizontal(|ui| {
                                                            status_dot(ui, status_col);
                                                            ui.label(
                                                                RichText::new(&inv.tool_name)
                                                                    .monospace()
                                                                    .strong()
                                                                    .size(12.5)
                                                                    .color(p.text_primary),
                                                            );
                                                            pill_badge(
                                                                ui,
                                                                &inv.source_label,
                                                                p.bg_surface,
                                                                p.text_muted,
                                                            );
                                                            pill_badge(
                                                                ui,
                                                                status_str,
                                                                p.bg_surface,
                                                                status_col,
                                                            );
                                                            if inv.duration_ms > 0 {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "{}ms",
                                                                        inv.duration_ms
                                                                    ))
                                                                    .size(11.0)
                                                                    .color(p.text_muted),
                                                                );
                                                            }
                                                        });

                                                        if let Some(diff) = &inv.diff_preview
                                                            && !diff.is_empty()
                                                        {
                                                            ui.add_space(4.0);
                                                            render_diff_block(ui, &p, diff);
                                                        }

                                                        if !inv.output.is_empty() {
                                                            egui::CollapsingHeader::new(
                                                                RichText::new("Tool Output")
                                                                    .size(11.5)
                                                                    .color(p.text_muted),
                                                            )
                                                            .id_salt(("tool_out", a.id, &inv.call_id))
                                                            .default_open(false)
                                                            .show(ui, |ui| {
                                                                Frame::NONE
                                                                    .fill(p.bg_code)
                                                                    .corner_radius(CornerRadius::same(6))
                                                                    .inner_margin(Margin::same(8))
                                                                    .show(ui, |ui| {
                                                                        let preview: String = inv
                                                                            .output
                                                                            .chars()
                                                                            .take(4000)
                                                                            .collect();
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
                                                ui.add_space(6.0);
                                            }

                                            // Streaming Markdown Body (zero network fetch!)
                                            if !a.content.is_empty() {
                                                ui.push_id(("md", a.id), |ui| {
                                                    CommonMarkViewer::new().show(
                                                        ui,
                                                        &mut app.markdown_cache,
                                                        &a.content,
                                                    );
                                                });
                                            } else if app.status_snap.is_streaming {
                                                ui.label(
                                                    RichText::new("Thinking & streaming from NCX...")
                                                        .italics()
                                                        .color(p.text_muted),
                                                );
                                            }

                                            // Footer: Token & Cost Receipt Strip
                                            if a.usage.is_some() || a.meta.is_some() {
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    if let Some(u) = &a.usage {
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "Tokens: {} in / {} out ({} total)",
                                                                format_tokens_short(u.prompt_tokens),
                                                                format_tokens_short(
                                                                    u.completion_tokens
                                                                ),
                                                                format_tokens_short(u.total_tokens),
                                                            ))
                                                            .size(11.0)
                                                            .color(p.text_muted),
                                                        );
                                                    }
                                                    let cost = a
                                                        .usage
                                                        .as_ref()
                                                        .and_then(|u| u.cost_usd)
                                                        .or_else(|| {
                                                            a.meta.as_ref().and_then(|m| m.cost_usd)
                                                        });
                                                    if let Some(c) = cost {
                                                        pill_badge(
                                                            ui,
                                                            &format!("${c:.4}"),
                                                            p.bg_elevated,
                                                            p.success,
                                                        );
                                                    }
                                                    if let Some(meta) = &a.meta
                                                        && !meta.request_id.is_empty()
                                                        && ui
                                                            .small_button(format!(
                                                                "Verify Receipt ({})",
                                                                meta.request_id
                                                                    .chars()
                                                                    .take(18)
                                                                    .collect::<String>()
                                                            ))
                                                            .on_hover_text(
                                                                "Verify exact billing status via GET /v1/usage?request_id=...",
                                                            )
                                                            .clicked()
                                                    {
                                                        receipt_to_lookup =
                                                            Some(meta.request_id.clone());
                                                    }
                                                });
                                            }
                                        });
                                    ui.add_space(10.0);
                                }
                                ConversationTurn::SystemNotice { content, .. } => {
                                    Frame::NONE
                                        .fill(p.bg_elevated)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.label(
                                                RichText::new(content)
                                                    .size(12.5)
                                                    .color(p.text_secondary),
                                            );
                                        });
                                    ui.add_space(8.0);
                                }
                            }
                        }
                    }
                });
        });

    app.auto_scroll_chat = false;

    if let Some(req_id) = receipt_to_lookup {
        app.usage_ui.receipt_input = req_id.clone();
        app.usage_ui.loading_receipt = true;
        app.active_tab = ActiveTab::Usage;
        app.send(UiCommand::LookupReceipt(req_id));
    }

    if let Some(prompt) = starter_prompt {
        app.active_conversation.push_user(prompt.clone());
        app.send(UiCommand::SendPrompt(prompt));
    }

    // Interactive Security Approval Banner (renders above composer whenever a tool needs approval)
    if let Some(req) = app.pending_approvals.first().cloned() {
        let border_col = match req.risk {
            RiskLevel::HighRisk => p.danger,
            RiskLevel::Standard => p.warning,
            RiskLevel::ReadOnly => p.accent,
        };
        Frame::NONE
            .inner_margin(Margin::symmetric(20, 4))
            .show(ui, |ui| {
                Frame::NONE
                    .fill(p.bg_elevated)
                    .stroke(Stroke::new(1.5, border_col))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            pill_badge(ui, req.risk.label(), p.bg_surface, border_col);
                            ui.label(
                                RichText::new(&req.summary)
                                    .strong()
                                    .size(13.5)
                                    .color(p.text_primary),
                            );
                            pill_badge(ui, &req.source_label, p.bg_surface, p.text_secondary);
                        });

                        for w in &req.warnings {
                            ui.label(
                                RichText::new(format!("Warning: {w}"))
                                    .size(12.0)
                                    .color(p.danger),
                            );
                        }

                        ui.add_space(4.0);
                        if req.is_diff {
                            render_diff_block(ui, &p, &req.preview);
                        } else {
                            Frame::NONE
                                .fill(p.bg_code)
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    egui::ScrollArea::vertical()
                                        .max_height(80.0)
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

                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let approve_btn = egui::Button::new(
                                RichText::new("Approve Once").strong().color(Color32::WHITE),
                            )
                            .fill(p.success);
                            if ui.add(approve_btn).clicked() {
                                app.pending_approvals.remove(0);
                                app.send(UiCommand::ResolveApproval {
                                    request_id: req.id,
                                    decision: ApprovalDecision::ApproveOnce,
                                });
                            }

                            if req.risk != RiskLevel::HighRisk
                                && req.tool_name != "run_command"
                                && ui.button("Allow Tool for Session").clicked()
                            {
                                app.pending_approvals.remove(0);
                                app.send(UiCommand::ResolveApproval {
                                    request_id: req.id,
                                    decision: ApprovalDecision::ApproveSession,
                                });
                            }

                            let reject_btn = egui::Button::new(
                                RichText::new("Reject").strong().color(Color32::WHITE),
                            )
                            .fill(p.danger);
                            if ui.add(reject_btn).clicked() {
                                app.pending_approvals.remove(0);
                                app.send(UiCommand::ResolveApproval {
                                    request_id: req.id,
                                    decision: ApprovalDecision::Reject(
                                        "Denied by user in UI".to_owned(),
                                    ),
                                });
                            }
                        });
                    });
            });
    }

    // Floating Antigravity Composer Card
    render_composer(app, ui);
}

fn render_empty_hero(app: &NcxAgentApp, ui: &mut Ui, starter_prompt: &mut Option<String>) {
    let p = app.palette;
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        if let Some(tex) = &app.app_icon_tex {
            ui.add(egui::Image::new(tex).fit_to_exact_size(egui::vec2(64.0, 64.0)));
            ui.add_space(8.0);
        }
        ui.label(
            RichText::new("NCX-Agent")
                .size(26.0)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Pure-Rust AI Agent Harness • NCX Cloud & On-Prem • Skills • MCP • Zero-Trust Approvals",
            )
            .size(13.5)
            .color(p.text_secondary),
        );
        ui.add_space(16.0);

        if !app.has_api_key && app.status_snap.is_cloud {
            Frame::NONE
                .fill(p.bg_elevated)
                .stroke(Stroke::new(1.0, p.warning))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "No NCX API key stored yet for your active Cloud profile. Open Settings to save your key in the OS Credential Manager (or switch to an On-Prem profile).",
                        )
                        .size(12.5)
                        .color(p.warning),
                    );
                });
            ui.add_space(12.0);
        }

        ui.horizontal_wrapped(|ui| {
            for prompt in [
                "Inspect this workspace and summarize the architecture",
                "/plan Outline safe refactoring steps for this repo",
                "Explain how NCX speculative decoding and num_ctx scaling work",
            ] {
                if ui.button(prompt).clicked() {
                    *starter_prompt = Some(prompt.to_owned());
                }
            }
        });
    });
}

fn render_composer(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let is_streaming = app.status_snap.is_streaming;

    Frame::NONE
        .inner_margin(Margin::symmetric(20, 8))
        .show(ui, |ui| {
            elevated_card_frame(&p).show(ui, |ui| {
                // Slash command quick hint when user types `/`
                if app.composer_text.starts_with('/') {
                    ui.label(
                        RichText::new(
                            "Slash commands: /agent • /plan • /chat • /model <name> • /compact • /clear • /skills • /mcp • /stats",
                        )
                        .size(11.5)
                        .color(p.accent),
                    );
                }

                let enter_pressed = ui.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift);

                let text_edit = egui::TextEdit::multiline(&mut app.composer_text)
                    .hint_text("Ask NCX-Agent anything, or type / for commands... (Enter to send, Shift+Enter for newline)")
                    .desired_rows(3)
                    .desired_width(ui.available_width())
                    .frame(Frame::NONE);
                let resp = ui.add(text_edit);

                let mut trigger_send = false;
                if resp.has_focus() && enter_pressed && !is_streaming {
                    // Trim the newline inserted by Enter.
                    if app.composer_text.ends_with('\n') {
                        app.composer_text.pop();
                    }
                    if app.composer_text.ends_with('\r') {
                        app.composer_text.pop();
                    }
                    if !app.composer_text.trim().is_empty() {
                        trigger_send = true;
                    }
                }

                ui.add_space(4.0);
                ui.separator();
                ui.add_space(4.0);

                // Bottom Control Strip: Live Model Picker • Reasoning • Agent Mode • Send/Stop
                ui.horizontal(|ui| {
                    // On-the-Fly Model Picker Pill (Antigravity-style!)
                    let model_label = format!("Model: {} ▾", app.selected_model_display());
                    let model_btn = egui::Button::new(
                        RichText::new(model_label)
                            .size(12.5)
                            .strong()
                            .color(p.accent),
                    )
                    .fill(p.accent_soft)
                    .corner_radius(CornerRadius::same(14));
                    if ui.add(model_btn).clicked() {
                        app.show_model_picker = !app.show_model_picker;
                    }

                    // Reasoning Effort Selector
                    let mut reasoning_changed = false;
                    egui::ComboBox::from_id_salt("composer_reasoning")
                        .selected_text(format!(
                            "Think: {}",
                            app.config.inference.reasoning_effort.label()
                        ))
                        .width(115.0)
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
                                    reasoning_changed = true;
                                }
                            }
                        });
                    if reasoning_changed {
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }

                    // Agent Mode Selector
                    let mut mode_changed = false;
                    egui::ComboBox::from_id_salt("composer_mode")
                        .selected_text(app.config.agent_mode.label())
                        .width(130.0)
                        .show_ui(ui, |ui| {
                            for mode in [AgentMode::Agent, AgentMode::Plan, AgentMode::Chat] {
                                if ui
                                    .selectable_value(&mut app.config.agent_mode, mode, mode.label())
                                    .changed()
                                {
                                    mode_changed = true;
                                }
                            }
                        });
                    if mode_changed {
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }

                    // Right-aligned Send / Stop button
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if is_streaming {
                            let stop_btn = egui::Button::new(
                                RichText::new("Stop").strong().color(Color32::WHITE),
                            )
                            .fill(p.danger)
                            .corner_radius(CornerRadius::same(14));
                            if ui.add(stop_btn).clicked() {
                                app.send(UiCommand::CancelActiveTurn);
                            }
                        } else {
                            let send_btn = egui::Button::new(
                                RichText::new("Send").strong().color(Color32::WHITE),
                            )
                            .fill(p.accent)
                            .corner_radius(CornerRadius::same(14));
                            if ui.add(send_btn).clicked() && !app.composer_text.trim().is_empty() {
                                trigger_send = true;
                            }
                        }
                    });
                });

                if trigger_send {
                    let prompt = std::mem::take(&mut app.composer_text);
                    let trimmed = prompt.trim().to_owned();
                    if !trimmed.is_empty() {
                        if !trimmed.starts_with('/') {
                            app.active_conversation.push_user(trimmed.clone());
                            app.auto_scroll_chat = true;
                        }
                        app.send(UiCommand::SendPrompt(trimmed));
                    }
                }
            });
        });

    // Floating Searchable Model Picker Window (On-the-Fly Model Switching!)
    if app.show_model_picker {
        let mut open = app.show_model_picker;
        let mut chosen_model: Option<Arc<str>> = None;
        let mut trigger_refresh = false;

        egui::Window::new("Select NCX Model (Live Catalog)")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size([520.0, 420.0])
            .show(ui.ctx(), |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.model_search)
                            .hint_text("Search live NCX models (e.g. Qwen, DeepSeek, Nemotron, Tinfield)...")
                            .desired_width(ui.available_width() - 84.0),
                    );
                    if ui.button("Refresh").clicked() {
                        trigger_refresh = true;
                    }
                });
                ui.add_space(6.0);

                let q = app.model_search.to_ascii_lowercase();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if app.models.is_empty() {
                        ui.label(
                            RichText::new("No models loaded yet. Click Refresh or check your NCX profile.")
                                .color(p.text_muted),
                        );
                    }
                    for model in app.models.iter() {
                        if !q.is_empty()
                            && !model.id.to_ascii_lowercase().contains(&q)
                            && !model.display_name().to_ascii_lowercase().contains(&q)
                        {
                            continue;
                        }
                        let is_selected = app
                            .config
                            .selected_model_id
                            .as_ref()
                            .is_some_and(|id| id == &model.id);

                        Frame::NONE
                            .fill(if is_selected {
                                p.accent_soft
                            } else {
                                p.bg_surface
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if is_selected { p.accent } else { p.border_subtle },
                            ))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    status_dot(
                                        ui,
                                        if model.available {
                                            p.success
                                        } else {
                                            p.danger
                                        },
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(model.display_name())
                                                    .strong()
                                                    .color(p.text_primary),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        chosen_model = Some(Arc::clone(&model.id));
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if let Some(cost) = model.cost_per_1m_tokens {
                                                pill_badge(
                                                    ui,
                                                    &format!("${cost:.2}/1M"),
                                                    p.bg_elevated,
                                                    p.success,
                                                );
                                            }
                                            if let Some(ctx) = model.effective_context_window() {
                                                pill_badge(
                                                    ui,
                                                    &format_ctx_short(ctx),
                                                    p.bg_elevated,
                                                    p.text_secondary,
                                                );
                                            }
                                            if let Some(w) = model.available_workers {
                                                pill_badge(
                                                    ui,
                                                    &format!("{w} workers"),
                                                    p.bg_elevated,
                                                    p.accent,
                                                );
                                            }
                                        },
                                    );
                                });
                                ui.label(
                                    RichText::new(model.id.as_ref())
                                        .monospace()
                                        .size(11.0)
                                        .color(p.text_muted),
                                );
                            });
                        ui.add_space(4.0);
                    }
                });
            });

        app.show_model_picker = open;
        if trigger_refresh {
            app.send(UiCommand::RefreshModels);
        }
        if let Some(model_id) = chosen_model {
            app.config.selected_model_id = Some(model_id);
            app.show_model_picker = false;
            app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
        }
    }
}
