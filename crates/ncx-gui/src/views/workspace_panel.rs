use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{ConversationTurn, SwarmRunStatus, SwarmWorkerState, ToastLevel, UiCommand};
use uuid::Uuid;

use crate::app::{ChangesFilter, FilesFilter, NcxAgentApp, RightPanelTab};
use crate::highlight::render_rich_markdown;
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{
    BTN_HEIGHT_SM, ButtonTone, hairline_divider, pill_badge, render_diff_block, segmented_control,
    status_dot, styled_button,
};

/// Antigravity-style 5-tab right-hand workspace drawer (`Changes`, `Files`, `Swarm`, `Web`, `Context`).
pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let panel_w = ui.available_width().max(240.0);
    ui.set_max_width(panel_w);
    let mut close_panel = false;

    // Top 5-Tab Navigation Bar + Close Button
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let tabs = [
            (RightPanelTab::Changes, "Changes"),
            (RightPanelTab::Files, "Files"),
            (RightPanelTab::Swarm, "Swarm"),
            (RightPanelTab::Web, "Web"),
            (RightPanelTab::Context, "Context"),
        ];
        for (tab, label) in tabs {
            let active = app.right_panel_tab == tab;
            let btn =
                egui::Button::new(RichText::new(label).size(11.0).strong().color(if active {
                    p.text_primary
                } else {
                    p.text_secondary
                }))
                .fill(if active {
                    p.bg_elevated
                } else {
                    egui::Color32::TRANSPARENT
                })
                .stroke(if active {
                    Stroke::new(1.0, p.border_subtle)
                } else {
                    Stroke::NONE
                })
                .corner_radius(CornerRadius::same(6))
                .min_size(egui::vec2(42.0, 26.0));
            if ui.add(btn).clicked() {
                app.right_panel_tab = tab;
                if tab == RightPanelTab::Changes && app.workspace_git_diff.is_none() {
                    app.loading_workspace_diff = true;
                    app.send(UiCommand::RefreshWorkspaceDiff);
                }
            }
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::Close,
                13.0,
                p.text_secondary,
                p.bg_hover,
                "Close Workspace Panel",
            )
            .clicked()
            {
                close_panel = true;
            }
        });
    });

    ui.add_space(6.0);
    hairline_divider(ui, &p);
    ui.add_space(8.0);

    match app.right_panel_tab {
        RightPanelTab::Changes => render_changes_tab(app, ui),
        RightPanelTab::Files => render_files_tab(app, ui),
        RightPanelTab::Swarm => render_swarm_tab(app, ui),
        RightPanelTab::Web => render_web_tab(app, ui),
        RightPanelTab::Context => render_context_tab(app, ui),
    }

    if close_panel {
        app.config.show_inspector = false;
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
}

fn render_changes_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let mut trigger_refresh_diff = false;
    let mut revert_turn: Option<Uuid> = None;

    ui.horizontal(|ui| {
        if segmented_control(
            ui,
            &p,
            &mut app.changes_filter,
            &[
                (ChangesFilter::ActiveTurn, "For Turn"),
                (ChangesFilter::WorkspaceGit, "Workspace Git"),
            ],
        ) && app.changes_filter == ChangesFilter::WorkspaceGit
            && app.workspace_git_diff.is_none()
        {
            trigger_refresh_diff = true;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(
                ui,
                Icon::Refresh,
                13.0,
                p.text_secondary,
                p.bg_hover,
                "Refresh Workspace Git Diff",
            )
            .clicked()
            {
                app.changes_filter = ChangesFilter::WorkspaceGit;
                trigger_refresh_diff = true;
            }
        });
    });
    ui.add_space(8.0);

    egui::ScrollArea::vertical()
        .id_salt("right_changes_scroll")
        .max_width(ui.available_width())
        .auto_shrink([false, false])
        .show(ui, |ui| match app.changes_filter {
            ChangesFilter::ActiveTurn => {
                // Find either the explicitly reviewed turn or the latest assistant turn with file changes.
                let target_turn = app
                    .review_turn_id
                    .and_then(|tid| {
                        app.active_conversation.turns.iter().find_map(|t| match t {
                            ConversationTurn::Assistant(a)
                                if a.id == tid && a.files_changed.is_some() =>
                            {
                                Some((a.id, a.files_changed.clone().unwrap()))
                            }
                            _ => None,
                        })
                    })
                    .or_else(|| {
                        app.active_conversation
                            .turns
                            .iter()
                            .rev()
                            .find_map(|t| match t {
                                ConversationTurn::Assistant(a) if a.files_changed.is_some() => {
                                    Some((a.id, a.files_changed.clone().unwrap()))
                                }
                                _ => None,
                            })
                    });

                let Some((turn_id, fc)) = target_turn else {
                    empty_panel_hint(
                        ui,
                        &p,
                        Icon::Code,
                        "No turn file edits yet",
                        "File diffs appear here whenever NCX edits or creates workspace files. Switch to Workspace Git to inspect all uncommitted repo changes.",
                    );
                    return;
                };

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{} file(s) changed", fc.files.len()))
                            .size(12.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    pill_badge(
                        ui,
                        &format!("+{}", fc.total_added),
                        p.bg_elevated,
                        p.success,
                    );
                    pill_badge(
                        ui,
                        &format!("-{}", fc.total_removed),
                        p.bg_elevated,
                        p.danger,
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if fc.reverted {
                            pill_badge(ui, "Reverted", p.bg_elevated, p.text_muted);
                        } else if ui
                            .add(styled_button(
                                &p,
                                "Revert Turn",
                                ButtonTone::Danger,
                                88.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            revert_turn = Some(turn_id);
                        }
                    });
                });
                ui.add_space(8.0);
                for stat in &fc.files {
                    render_file_diff_card(ui, &p, stat, ChangesFilter::ActiveTurn);
                    ui.add_space(8.0);
                }
            }
            ChangesFilter::WorkspaceGit => {
                if app.loading_workspace_diff {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0).color(p.accent));
                        ui.label(
                            RichText::new("Inspecting workspace git diff...")
                                .size(12.0)
                                .color(p.text_secondary),
                        );
                    });
                    return;
                }
                match &app.workspace_git_diff {
                    None => {
                        empty_panel_hint(
                            ui,
                            &p,
                            Icon::Code,
                            "Workspace Git Diff",
                            "Click Refresh above to inspect uncommitted edits and new files in this workspace.",
                        );
                    }
                    Some(Err(err)) => {
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(p.warning)).wrap(),
                        );
                    }
                    Some(Ok(diff)) if diff.files.is_empty() => {
                        empty_panel_hint(
                            ui,
                            &p,
                            Icon::Check,
                            "Working tree clean",
                            "No uncommitted changes or untracked files in the active workspace.",
                        );
                    }
                    Some(Ok(diff)) => {
                        ui.horizontal(|ui| {
                            if let Some(br) = &diff.branch {
                                pill_badge(ui, br, p.bg_elevated, p.accent);
                            }
                            ui.label(
                                RichText::new(format!("{} file(s)", diff.files.len()))
                                    .size(12.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            pill_badge(
                                ui,
                                &format!("+{}", diff.total_added),
                                p.bg_elevated,
                                p.success,
                            );
                            pill_badge(
                                ui,
                                &format!("-{}", diff.total_removed),
                                p.bg_elevated,
                                p.danger,
                            );
                        });
                        ui.add_space(8.0);
                        for stat in &diff.files {
                            render_file_diff_card(ui, &p, stat, ChangesFilter::WorkspaceGit);
                            ui.add_space(8.0);
                        }
                    }
                }
            }
        });

    if trigger_refresh_diff {
        app.loading_workspace_diff = true;
        app.send(UiCommand::RefreshWorkspaceDiff);
    }
    if let Some(tid) = revert_turn {
        app.send(UiCommand::RevertTurn(tid));
    }
}

fn render_file_diff_card(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    stat: &ncx_core::FileChangeStat,
    scope: ChangesFilter,
) {
    Frame::NONE
        .fill(p.bg_surface)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 20.0).max(160.0));
            egui::CollapsingHeader::new(
                RichText::new(format!(
                    "{}  +{} -{}",
                    stat.rel_path, stat.lines_added, stat.lines_removed
                ))
                .monospace()
                .size(11.5)
                .color(p.text_primary),
            )
            .id_salt((scope, &stat.rel_path))
            .default_open(true)
            .show(ui, |ui| {
                render_diff_block(ui, p, &stat.diff);
            });
        });
}

fn render_files_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let mut select_file: Option<String> = None;
    let mut attach_file: Option<String> = None;
    let mut copy_path: Option<String> = None;

    ui.horizontal(|ui| {
        segmented_control(
            ui,
            &p,
            &mut app.files_filter,
            &[
                (FilesFilter::TouchedAndCreated, "Created & Touched"),
                (FilesFilter::AllWorkspace, "All Files"),
            ],
        );
    });
    ui.add_space(6.0);

    // Quick Search Box
    Frame::NONE
        .fill(p.bg_elevated)
        .stroke(Stroke::new(1.0, p.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let search_w = (ui.available_width() - 24.0).max(80.0);
            ui.horizontal(|ui| {
                paint_icon(ui, Icon::Search, 12.0, p.text_muted);
                ui.add(
                    egui::TextEdit::singleline(&mut app.files_panel_search)
                        .hint_text("Filter files...")
                        .frame(Frame::NONE)
                        .desired_width(search_w),
                );
            });
        });
    ui.add_space(8.0);

    let q = app.files_panel_search.trim().to_ascii_lowercase();
    let candidate_files: Vec<String> = match app.files_filter {
        FilesFilter::TouchedAndCreated => app
            .active_conversation
            .touched_files
            .iter()
            .filter(|f| q.is_empty() || f.to_ascii_lowercase().contains(&q))
            .cloned()
            .collect(),
        FilesFilter::AllWorkspace => app
            .workspace_files
            .iter()
            .filter(|f| q.is_empty() || f.to_ascii_lowercase().contains(&q))
            .take(160)
            .cloned()
            .collect(),
    };

    egui::ScrollArea::vertical()
        .id_salt("right_files_scroll")
        .max_width(ui.available_width())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if candidate_files.is_empty() {
                empty_panel_hint(
                    ui,
                    &p,
                    Icon::Folder,
                    if app.files_filter == FilesFilter::TouchedAndCreated {
                        "No files created or touched yet"
                    } else if app.config.workspace_path.is_none() {
                        "No workspace folder open"
                    } else {
                        "No matching files"
                    },
                    "Files created or modified by NCX appear here automatically. Click any file to inspect its syntax-highlighted preview.",
                );
            } else {
                let row_w = (ui.available_width() - 4.0).max(120.0);
                for rel in &candidate_files {
                    let selected = app
                        .file_preview
                        .as_ref()
                        .is_some_and(|(cur, _)| cur == rel);
                    let row_btn = egui::Button::new(
                        RichText::new(rel)
                            .monospace()
                            .size(11.5)
                            .color(if selected {
                                p.accent
                            } else {
                                p.text_primary
                            }),
                    )
                    .truncate()
                    .fill(if selected {
                        p.bg_elevated
                    } else {
                        egui::Color32::TRANSPARENT
                    })
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(5))
                    .min_size(egui::vec2(row_w, 24.0));
                    if ui.add_sized([row_w, 24.0], row_btn).on_hover_text(rel).clicked() {
                        select_file = Some(rel.clone());
                    }
                }
            }

            // Inline Syntax-Highlighted File Preview
            if let Some((rel_path, preview_res)) = &app.file_preview {
                ui.add_space(10.0);
                hairline_divider(ui, &p);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(rel_path)
                                .monospace()
                                .strong()
                                .size(11.5)
                                .color(p.accent),
                        )
                        .truncate(),
                    )
                    .on_hover_text(rel_path);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(styled_button(
                                &p,
                                "@ Attach",
                                ButtonTone::AccentSoft,
                                68.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            attach_file = Some(rel_path.clone());
                        }
                        if ui
                            .add(styled_button(
                                &p,
                                "Copy",
                                ButtonTone::Secondary,
                                50.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                        {
                            copy_path = Some(rel_path.clone());
                        }
                    });
                });
                ui.add_space(6.0);
                match preview_res {
                    Ok((content, total_bytes, truncated)) => {
                        if *truncated {
                            ui.label(
                                RichText::new(format!(
                                    "Showing first 256 KiB of {:.1} KiB",
                                    *total_bytes as f64 / 1024.0
                                ))
                                .size(10.5)
                                .color(p.warning),
                            );
                        }
                        let ext = rel_path.rsplit('.').next().unwrap_or("");
                        let fenced = format!("```{ext}\n{content}\n```");
                        let mut cache = egui_commonmark::CommonMarkCache::default();
                        let mut block_copy: Option<(String, String)> = None;
                        render_rich_markdown(
                            ui,
                            &mut cache,
                            &p,
                            rel_path.as_str(),
                            &fenced,
                            None,
                            &mut block_copy,
                        );
                        if let Some((_, code_txt)) = block_copy {
                            ui.ctx().copy_text(code_txt);
                        }
                    }
                    Err(err) => {
                        ui.add(
                            egui::Label::new(RichText::new(err).size(11.5).color(p.danger)).wrap(),
                        );
                    }
                }
            }
        });

    if let Some(rel) = select_file {
        app.send(UiCommand::PreviewWorkspaceFile(rel));
    }
    if let Some(rel) = attach_file {
        app.send(UiCommand::AttachWorkspaceFile {
            rel_path: rel,
            line_range: None,
        });
    }
    if let Some(rel) = copy_path {
        ui.ctx().copy_text(rel);
        app.push_toast(ToastLevel::Info, "Copied file path to clipboard.");
    }
}

fn render_swarm_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let mut launch_swarm_goal: Option<String> = None;
    let mut stop_swarm = false;
    let mut continue_over_budget = false;
    let mut post_board_msg: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt("right_swarm_scroll")
        .max_width(ui.available_width())
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Live Swarm Session Monitor (Coordinator + Workers + Shared @mention Board)
            if let Some(snap) = app.swarm_snapshot.clone() {
                Frame::NONE
                    .fill(p.bg_surface)
                    .stroke(Stroke::new(1.0, p.border_strong))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 20.0).max(160.0));
                        ui.horizontal(|ui| {
                            if snap.status.is_active() {
                                ui.add(egui::Spinner::new().size(13.0).color(p.accent));
                            } else {
                                paint_icon(ui, Icon::Layers, 14.0, p.accent);
                            }
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&snap.title)
                                        .size(13.0)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .wrap(),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if snap.status.is_active()
                                    && ui
                                        .add(styled_button(
                                            &p,
                                            "Stop Swarm",
                                            ButtonTone::Danger,
                                            88.0,
                                            24.0,
                                        ))
                                        .clicked()
                                {
                                    stop_swarm = true;
                                }
                                let st_col = match snap.status {
                                    SwarmRunStatus::Completed => p.success,
                                    SwarmRunStatus::PausedSpendCap => p.warning,
                                    SwarmRunStatus::Failed(_) | SwarmRunStatus::Cancelled => {
                                        p.danger
                                    }
                                    SwarmRunStatus::Planning | SwarmRunStatus::Running => p.accent,
                                };
                                pill_badge(ui, snap.status.label(), p.bg_elevated, st_col);
                            });
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            pill_badge(
                                ui,
                                &format!(
                                    "Spend ${:.4} / ${:.2}",
                                    snap.total_cost_usd, snap.spend_cap_usd
                                ),
                                p.bg_elevated,
                                if snap.total_cost_usd > snap.spend_cap_usd {
                                    p.warning
                                } else {
                                    p.success
                                },
                            );
                            pill_badge(
                                ui,
                                &format!("{} tok", crate::theme::format_tokens_short(snap.total_tokens)),
                                p.bg_elevated,
                                p.text_secondary,
                            );
                            pill_badge(
                                ui,
                                &format!("{} max concurrent", snap.max_concurrent_workers),
                                p.bg_elevated,
                                p.text_muted,
                            );
                        });

                        if snap.status == SwarmRunStatus::PausedSpendCap {
                            ui.add_space(8.0);
                            Frame::NONE
                                .fill(p.bg_canvas)
                                .stroke(Stroke::new(1.0, p.warning))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(
                                                "Swarm paused because cumulative spend exceeded the soft spend cap.",
                                            )
                                            .size(11.5)
                                            .color(p.warning),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(4.0);
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add(styled_button(
                                                &p,
                                                "Continue Over Cap",
                                                ButtonTone::Primary,
                                                126.0,
                                                BTN_HEIGHT_SM,
                                            ))
                                            .clicked()
                                        {
                                            continue_over_budget = true;
                                        }
                                        if ui
                                            .add(styled_button(
                                                &p,
                                                "Stop Swarm",
                                                ButtonTone::Danger,
                                                92.0,
                                                BTN_HEIGHT_SM,
                                            ))
                                            .clicked()
                                        {
                                            stop_swarm = true;
                                        }
                                    });
                                });
                        }
                    });

                ui.add_space(10.0);

                // Worker Roster Cards
                if !snap.workers.is_empty() {
                    ui.label(
                        RichText::new(format!("Workers ({})", snap.workers.len()))
                            .size(11.5)
                            .strong()
                            .color(p.text_muted),
                    );
                    ui.add_space(4.0);
                    for w in &snap.workers {
                        Frame::NONE
                            .fill(p.bg_surface)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_width((ui.available_width() - 16.0).max(150.0));
                                ui.horizontal(|ui| {
                                    if w.state == SwarmWorkerState::Working {
                                        ui.add(egui::Spinner::new().size(12.0).color(p.accent));
                                    } else {
                                        status_dot(
                                            ui,
                                            match w.state {
                                                SwarmWorkerState::Done => p.success,
                                                SwarmWorkerState::Failed
                                                | SwarmWorkerState::Cancelled => p.danger,
                                                SwarmWorkerState::Working => p.accent,
                                                SwarmWorkerState::Queued
                                                | SwarmWorkerState::Waiting => p.text_muted,
                                            },
                                        );
                                    }
                                    ui.label(
                                        RichText::new(format!("@{}", w.name))
                                            .monospace()
                                            .strong()
                                            .size(12.0)
                                            .color(p.accent),
                                    );
                                    ui.label(
                                        RichText::new(&w.role)
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            pill_badge(
                                                ui,
                                                w.state.label(),
                                                p.bg_elevated,
                                                match w.state {
                                                    SwarmWorkerState::Done => p.success,
                                                    SwarmWorkerState::Working => p.accent,
                                                    SwarmWorkerState::Failed => p.danger,
                                                    _ => p.text_muted,
                                                },
                                            );
                                        },
                                    );
                                });
                                ui.horizontal_wrapped(|ui| {
                                    let short_m = w
                                        .model_id
                                        .rsplit('/')
                                        .next()
                                        .unwrap_or(&w.model_id);
                                    pill_badge(ui, short_m, p.bg_canvas, p.text_muted);
                                    if w.tokens_used > 0 {
                                        ui.label(
                                            RichText::new(format!(
                                                "{} tok · ${:.4}",
                                                crate::theme::format_tokens_short(w.tokens_used),
                                                w.cost_usd
                                            ))
                                            .size(10.5)
                                            .color(p.text_muted),
                                        );
                                    }
                                });
                                if !w.touched_files.is_empty() {
                                    ui.label(
                                        RichText::new(format!(
                                            "Files: {}",
                                            w.touched_files.join(", ")
                                        ))
                                        .monospace()
                                        .size(10.5)
                                        .color(p.text_muted),
                                    );
                                }
                                if !w.transcript_preview.is_empty() {
                                    egui::CollapsingHeader::new(
                                        RichText::new("Worker Output")
                                            .size(11.0)
                                            .color(p.text_secondary),
                                    )
                                    .id_salt(("swarm_worker_out", snap.run_id, &w.name))
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&w.transcript_preview)
                                                    .size(11.0)
                                                    .color(p.text_secondary),
                                            )
                                            .wrap(),
                                        );
                                    });
                                }
                            });
                        ui.add_space(6.0);
                    }
                }

                // Shared @mention Message Board
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("Message Board ({})", snap.board.len()))
                        .size(11.5)
                        .strong()
                        .color(p.text_muted),
                );
                ui.add_space(4.0);
                Frame::NONE
                    .fill(p.bg_code)
                    .stroke(Stroke::new(1.0, p.border_subtle))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 16.0).max(150.0));
                        for msg in snap.board.iter().rev().take(24).rev() {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("@{}", msg.author))
                                        .monospace()
                                        .strong()
                                        .size(11.0)
                                        .color(if msg.author == "coordinator" {
                                            p.accent
                                        } else if msg.author == "user" {
                                            p.success
                                        } else {
                                            p.warning
                                        }),
                                );
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&msg.body)
                                            .size(11.5)
                                            .color(p.text_primary),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.add_space(4.0);
                        }
                    });

                // Interactive User Steering Input on Active Swarm Board
                if snap.status.is_active() {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 72.0).max(80.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut app.swarm_board_input)
                                .hint_text("@coordinator or @worker steer...")
                                .desired_width(w),
                        );
                        if resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !app.swarm_board_input.trim().is_empty()
                        {
                            post_board_msg = Some(app.swarm_board_input.trim().to_owned());
                        }
                        if ui
                            .add(styled_button(
                                &p,
                                "Post",
                                ButtonTone::AccentSoft,
                                48.0,
                                BTN_HEIGHT_SM,
                            ))
                            .clicked()
                            && !app.swarm_board_input.trim().is_empty()
                        {
                            post_board_msg = Some(app.swarm_board_input.trim().to_owned());
                        }
                    });
                }

                ui.add_space(12.0);
                hairline_divider(ui, &p);
                ui.add_space(10.0);
            }

            // Swarm Launcher Card
            Frame::NONE
                .fill(p.bg_surface)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 20.0).max(160.0));
                    ui.horizontal(|ui| {
                        paint_icon(ui, Icon::Layers, 14.0, p.accent);
                        ui.label(
                            RichText::new("Launch Multi-Agent Swarm")
                                .size(13.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            pill_badge(
                                ui,
                                &format!("{} Workers Max", app.config.swarm.max_concurrent_workers),
                                p.bg_elevated,
                                p.accent,
                            );
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Coordinator + parallel Workers collaborating on a shared @mention board. Soft spend guard: ${:.2}/run ({}).",
                                app.config.swarm.spend_cap_usd,
                                if app.config.swarm.use_worktree_isolation {
                                    "Git Worktree"
                                } else {
                                    "Shared + File Lock"
                                }
                            ))
                            .size(11.5)
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::TextEdit::multiline(&mut app.swarm_goal_draft)
                            .hint_text("Describe a multi-file goal to run with /swarm...")
                            .desired_rows(3)
                            .desired_width((ui.available_width() - 16.0).max(100.0)),
                    );
                    ui.add_space(6.0);
                    let swarm_busy = app
                        .swarm_snapshot
                        .as_ref()
                        .is_some_and(|s| s.status.is_active());
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                !swarm_busy,
                                styled_button(
                                    &p,
                                    "Launch /swarm",
                                    ButtonTone::Primary,
                                    110.0,
                                    BTN_HEIGHT_SM,
                                ),
                            )
                            .clicked()
                            && !app.swarm_goal_draft.trim().is_empty()
                        {
                            launch_swarm_goal = Some(format!(
                                "/swarm {}",
                                app.swarm_goal_draft.trim()
                            ));
                        }
                        if ui
                            .add_enabled(
                                !swarm_busy,
                                styled_button(
                                    &p,
                                    "Teamwork Preset",
                                    ButtonTone::Secondary,
                                    118.0,
                                    BTN_HEIGHT_SM,
                                ),
                            )
                            .clicked()
                            && !app.swarm_goal_draft.trim().is_empty()
                        {
                            launch_swarm_goal = Some(format!(
                                "/teamwork {}",
                                app.swarm_goal_draft.trim()
                            ));
                        }
                    });
                });
        });

    if stop_swarm {
        app.send(UiCommand::StopSwarm);
    }
    if continue_over_budget {
        app.send(UiCommand::ContinueSwarmOverBudget);
    }
    if let Some(msg) = post_board_msg {
        app.swarm_board_input.clear();
        app.send(UiCommand::PostSwarmBoardMessage(msg));
    }
    if let Some(cmd) = launch_swarm_goal {
        app.swarm_goal_draft.clear();
        app.send(UiCommand::SendPrompt(cmd));
    }
}

fn render_web_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let mut navigate_to: Option<String> = None;
    let mut summarize_page: Option<(String, String)> = None;
    let mut attach_page: Option<(String, String)> = None;

    // Top Browser Navigation Strip (Back, Forward, Reload, URL Input)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let can_back = app.web_panel.history_index > 0;
        if ui
            .add_enabled(
                can_back,
                styled_button(&p, "←", ButtonTone::Secondary, 26.0, BTN_HEIGHT_SM),
            )
            .clicked()
            && can_back
        {
            app.web_panel.history_index -= 1;
            if let Some(u) = app
                .web_panel
                .history
                .get(app.web_panel.history_index)
                .cloned()
            {
                app.web_panel.url_input = u.clone();
                navigate_to = Some(u);
            }
        }
        let can_fwd = app.web_panel.history_index + 1 < app.web_panel.history.len();
        if ui
            .add_enabled(
                can_fwd,
                styled_button(&p, "→", ButtonTone::Secondary, 26.0, BTN_HEIGHT_SM),
            )
            .clicked()
            && can_fwd
        {
            app.web_panel.history_index += 1;
            if let Some(u) = app
                .web_panel
                .history
                .get(app.web_panel.history_index)
                .cloned()
            {
                app.web_panel.url_input = u.clone();
                navigate_to = Some(u);
            }
        }
        let go_w = (ui.available_width() - 64.0).max(80.0);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.web_panel.url_input)
                .hint_text("https://nucomputex.com")
                .desired_width(go_w),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            let target = app.web_panel.url_input.trim().to_owned();
            if !target.is_empty() {
                navigate_to = Some(target);
            }
        }
        if ui
            .add(styled_button(
                &p,
                "Go",
                ButtonTone::Primary,
                38.0,
                BTN_HEIGHT_SM,
            ))
            .clicked()
        {
            let target = app.web_panel.url_input.trim().to_owned();
            if !target.is_empty() {
                navigate_to = Some(target);
            }
        }
    });

    ui.add_space(6.0);
    if app.web_panel.loading {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.accent));
            ui.label(
                RichText::new("Fetching via SSRF-hardened Web Reader...")
                    .size(11.5)
                    .color(p.text_secondary),
            );
        });
        ui.add_space(6.0);
    }

    egui::ScrollArea::vertical()
        .id_salt("right_web_scroll")
        .max_width(ui.available_width())
        .auto_shrink([false, false])
        .show(ui, |ui| match &app.web_panel.current {
            None => {
                empty_panel_hint(
                    ui,
                    &p,
                    Icon::Cloud,
                    "Built-In Safe Web Reader",
                    "Enter any public https:// URL above or run `/browser https://example.com`. All requests enforce strict anti-SSRF IP pinning with zero credentials or browser bloat.",
                );
            }
            Some(Err(err)) => {
                Frame::NONE
                    .fill(p.bg_surface)
                    .stroke(Stroke::new(1.0, p.danger))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(RichText::new(err).size(12.0).color(p.danger)).wrap(),
                        );
                    });
            }
            Some(Ok(page)) => {
                ui.horizontal_wrapped(|ui| {
                    pill_badge(
                        ui,
                        &format!("HTTP {}", page.status),
                        p.bg_elevated,
                        p.success,
                    );
                    if ui
                        .add(styled_button(
                            &p,
                            "Summarize in Chat",
                            ButtonTone::AccentSoft,
                            118.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        summarize_page = Some((page.url.clone(), page.body.clone()));
                    }
                    if ui
                        .add(styled_button(
                            &p,
                            "Attach",
                            ButtonTone::Secondary,
                            62.0,
                            BTN_HEIGHT_SM,
                        ))
                        .clicked()
                    {
                        attach_page = Some((page.url.clone(), page.body.clone()));
                    }
                    if page.url.starts_with("http://") || page.url.starts_with("https://") {
                        ui.hyperlink_to(
                            RichText::new("Open External ↗").size(11.5).color(p.accent),
                            &page.url,
                        );
                    }
                });
                ui.add_space(8.0);
                if let Some(title) = &page.title {
                    ui.add(
                        egui::Label::new(
                            RichText::new(title)
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        )
                        .wrap(),
                    );
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(&page.url)
                            .monospace()
                            .size(10.5)
                            .color(p.text_muted),
                    )
                    .wrap(),
                );
                if let Some(desc) = &page.description {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(desc).size(11.5).italics().color(p.text_secondary),
                        )
                        .wrap(),
                    );
                }
                ui.add_space(8.0);
                hairline_divider(ui, &p);
                ui.add_space(8.0);

                ui.add(
                    egui::Label::new(
                        RichText::new(&page.body)
                            .size(12.0)
                            .color(p.text_primary),
                    )
                    .wrap(),
                );

                if !page.links.is_empty() {
                    ui.add_space(12.0);
                    egui::CollapsingHeader::new(
                        RichText::new(format!("Page Links ({})", page.links.len()))
                            .size(12.0)
                            .strong()
                            .color(p.text_secondary),
                    )
                    .id_salt(("web_links", &page.url))
                    .show(ui, |ui| {
                        ui.scope(|ui| {
                            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                            for link in &page.links {
                                if ui
                                    .link(RichText::new(&link.text).size(11.5).color(p.accent))
                                    .on_hover_text(&link.url)
                                    .clicked()
                                {
                                    navigate_to = Some(link.url.clone());
                                }
                            }
                        });
                    });
                }

                if app.web_panel.history.len() > 1 {
                    ui.add_space(12.0);
                    hairline_divider(ui, &p);
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Session History")
                            .size(11.0)
                            .color(p.text_muted),
                    );
                    ui.scope(|ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                        for hist_url in app.web_panel.history.iter().rev().take(8) {
                            if ui
                                .link(
                                    RichText::new(hist_url)
                                        .monospace()
                                        .size(10.5)
                                        .color(p.text_secondary),
                                )
                                .on_hover_text(hist_url)
                                .clicked()
                            {
                                navigate_to = Some(hist_url.clone());
                            }
                        }
                    });
                }
            }
        });

    if let Some(url) = navigate_to {
        app.open_web_url(url);
    }
    if let Some((url, body)) = summarize_page {
        let snippet: String = body.chars().take(6000).collect();
        let prompt = format!("Summarize the key points from {url}:\n\n{snippet}");
        app.active_conversation
            .push_user(format!("Summarize {url}"));
        app.auto_scroll_chat = true;
        app.send(UiCommand::SendPrompt(prompt));
    }
    if let Some((url, body)) = attach_page {
        let snippet: String = body.chars().take(6000).collect();
        if !app.composer_text.trim().is_empty() {
            app.composer_text.push_str("\n\n");
        }
        app.composer_text
            .push_str(&format!("[Web Reference: {url}]\n{snippet}"));
        app.focus_composer_requested = true;
    }
}

fn render_context_tab(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let panel_w = ui.available_width().max(200.0);
    let mut toggle_job: Option<(Uuid, bool)> = None;
    let mut run_job_now: Option<Uuid> = None;
    let mut delete_job: Option<Uuid> = None;
    let mut create_job: Option<(String, String)> = None;

    egui::ScrollArea::vertical()
        .id_salt("right_context_scroll")
        .max_width(panel_w)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_max_width(panel_w);
            crate::views::inspector::show_body(app, ui);

            ui.add_space(10.0);

            // Compact Collapsible Scheduled Automations Card (collapsed when empty so Context stays sleek)
            Frame::NONE
                .fill(p.bg_surface)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    let card_inner_w = (panel_w - 22.0).max(160.0);
                    ui.set_width(card_inner_w);
                    ui.set_max_width(card_inner_w);

                    egui::CollapsingHeader::new(
                        RichText::new(format!(
                            "Scheduled Automations ({})",
                            app.scheduled_jobs.len()
                        ))
                        .size(11.5)
                        .strong()
                        .color(p.text_muted),
                    )
                    .id_salt("context_scheduled_automations")
                    .default_open(!app.scheduled_jobs.is_empty())
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        let inner_w = ui.available_width().min(card_inner_w).max(140.0);
                        ui.set_max_width(inner_w);

                        if app.scheduled_jobs.is_empty() {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "No schedules yet. Use /schedule 15m <task> (read-only).",
                                    )
                                    .size(11.0)
                                    .color(p.text_muted),
                                )
                                .wrap(),
                            );
                        } else {
                            for job in &app.scheduled_jobs {
                                Frame::NONE
                                    .fill(p.bg_elevated)
                                    .stroke(Stroke::new(1.0, p.border_subtle))
                                    .corner_radius(CornerRadius::same(6))
                                    .inner_margin(Margin::same(8))
                                    .show(ui, |ui| {
                                        let job_w = (inner_w - 18.0).max(120.0);
                                        ui.set_width(job_w);
                                        ui.set_max_width(job_w);
                                        ui.horizontal(|ui| {
                                            status_dot(
                                                ui,
                                                if job.paused { p.text_muted } else { p.success },
                                            );
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&job.name)
                                                        .size(11.5)
                                                        .strong()
                                                        .color(p.text_primary),
                                                )
                                                .wrap(),
                                            );
                                        });
                                        ui.horizontal_wrapped(|ui| {
                                            pill_badge(
                                                ui,
                                                &job.schedule.display_label(),
                                                p.bg_surface,
                                                p.accent,
                                            );
                                            ui.label(
                                                RichText::new(format!("{} run(s)", job.run_count))
                                                    .size(10.5)
                                                    .color(p.text_muted),
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    if job.paused { "Resume" } else { "Pause" },
                                                    ButtonTone::Secondary,
                                                    58.0,
                                                    24.0,
                                                ))
                                                .clicked()
                                            {
                                                toggle_job = Some((job.id, !job.paused));
                                            }
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    "Run Now",
                                                    ButtonTone::AccentSoft,
                                                    62.0,
                                                    24.0,
                                                ))
                                                .clicked()
                                            {
                                                run_job_now = Some(job.id);
                                            }
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    "Delete",
                                                    ButtonTone::Danger,
                                                    52.0,
                                                    24.0,
                                                ))
                                                .clicked()
                                            {
                                                delete_job = Some(job.id);
                                            }
                                        });
                                    });
                                ui.add_space(6.0);
                            }
                        }

                        // Compact 2-Row Stacked Schedule Creator (never forces SidePanel wider)
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let spec_w = (inner_w - 72.0).max(80.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.new_schedule_spec)
                                    .hint_text("15m or */30 * * * *")
                                    .desired_width(spec_w),
                            );
                            if ui
                                .add(styled_button(
                                    &p,
                                    "+ Add",
                                    ButtonTone::Primary,
                                    48.0,
                                    BTN_HEIGHT_SM,
                                ))
                                .clicked()
                                && !app.new_schedule_spec.trim().is_empty()
                                && !app.new_schedule_prompt.trim().is_empty()
                            {
                                create_job = Some((
                                    app.new_schedule_spec.trim().to_owned(),
                                    app.new_schedule_prompt.trim().to_owned(),
                                ));
                            }
                        });
                        ui.add_space(4.0);
                        let prompt_w = (inner_w - 16.0).max(80.0);
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut app.new_schedule_prompt)
                                .hint_text("Task instruction (read-only)...")
                                .desired_width(prompt_w),
                        );
                        if resp.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                            && !app.new_schedule_spec.trim().is_empty()
                            && !app.new_schedule_prompt.trim().is_empty()
                        {
                            create_job = Some((
                                app.new_schedule_spec.trim().to_owned(),
                                app.new_schedule_prompt.trim().to_owned(),
                            ));
                        }
                    });
                });
        });

    if let Some((id, paused)) = toggle_job {
        app.send(UiCommand::ToggleScheduledJob { id, paused });
    }
    if let Some(id) = run_job_now {
        app.send(UiCommand::RunScheduledJobNow(id));
    }
    if let Some(id) = delete_job {
        app.send(UiCommand::DeleteScheduledJob(id));
    }
    if let Some((spec, prompt)) = create_job {
        app.new_schedule_spec.clear();
        app.new_schedule_prompt.clear();
        app.send(UiCommand::CreateScheduledJob { spec, prompt });
    }
}

fn empty_panel_hint(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    icon: Icon,
    title: &str,
    body: &str,
) {
    ui.add_space(18.0);
    ui.vertical_centered(|ui| {
        paint_icon(ui, icon, 22.0, p.text_muted);
        ui.add_space(6.0);
        ui.label(
            RichText::new(title)
                .size(13.0)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(4.0);
        ui.add(egui::Label::new(RichText::new(body).size(11.5).color(p.text_muted)).wrap());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn right_workspace_panel_renders_all_five_tabs_cross_platform() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.config.workspace_path = Some(PathBuf::from("workspace").join("demo-repo"));
        app.active_conversation.record_touched_file("src/main.rs");
        app.web_panel.current = Some(Ok(ncx_core::WebPageSnapshot {
            url: "https://nucomputex.com".to_owned(),
            status: 200,
            content_type: "text/html".to_owned(),
            title: Some("NuCompute Exchange".to_owned()),
            description: Some("Distributed AI compute".to_owned()),
            body: "Sovereign AI compute network.".to_owned(),
            links: vec![ncx_core::WebPageLink {
                text: "Docs".to_owned(),
                url: "https://ncx.one/api-docs".to_owned(),
            }],
            fetched_utc: "2026-12-15T22:00:00Z".to_owned(),
        }));

        app.swarm_snapshot = Some(ncx_core::SwarmSnapshot {
            run_id: Uuid::new_v4(),
            title: "Build & Review Demo".to_owned(),
            goal: "Implement module and audit security".to_owned(),
            status: SwarmRunStatus::Running,
            max_concurrent_workers: 4,
            spend_cap_usd: 1.0,
            total_tokens: 1200,
            total_cost_usd: 0.012,
            workers: vec![ncx_core::SwarmWorkerSnapshot {
                name: "builder".to_owned(),
                role: "Implementer".to_owned(),
                brief: "Write code".to_owned(),
                model_id: std::sync::Arc::from("Qwen/Qwen4-35B-A3B"),
                state: SwarmWorkerState::Working,
                tokens_used: 800,
                cost_usd: 0.008,
                steps_completed: 2,
                touched_files: vec!["src/main.rs".to_owned()],
                summary: None,
                transcript_preview: "Editing src/main.rs...".to_owned(),
                worktree_path: None,
            }],
            board: vec![ncx_core::SwarmBoardMessage {
                id: Uuid::new_v4(),
                seq: 1,
                author: "coordinator".to_owned(),
                mentions: vec!["builder".to_owned()],
                body: "@builder implement feature".to_owned(),
                timestamp_utc: "2026-12-15T22:00:00Z".to_owned(),
            }],
            final_report: None,
        });

        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(420.0, 760.0));
        for tab in [
            RightPanelTab::Changes,
            RightPanelTab::Files,
            RightPanelTab::Swarm,
            RightPanelTab::Web,
            RightPanelTab::Context,
        ] {
            app.right_panel_tab = tab;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(400.0);
                    show(&mut app, ui);
                },
            );
            out.textures_delta.clear();
        }
    }

    #[test]
    fn right_panel_never_auto_expands_across_all_five_tabs() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.config.workspace_path = Some(PathBuf::from("workspace").join("demo-repo"));
        app.active_conversation.record_touched_file(
            "crates/ncx-core/src/very/deeply/nested/workspace/module_file_name.rs",
        );
        app.scheduled_jobs.push(
            ncx_core::ScheduledJob::from_spec(
                "*/30 * * * *",
                "Inspect repository health and summarize any lint warnings",
                jiff::Timestamp::now(),
            )
            .expect("valid cron schedule"),
        );
        app.web_panel.history = vec![
            "https://nucomputex.com/documentation/very/long/reference/path/that/must/truncate/cleanly".to_owned(),
            "https://ncx.one/api-docs".to_owned(),
        ];
        app.web_panel.current = Some(Ok(ncx_core::WebPageSnapshot {
            url: "https://ncx.one/api-docs".to_owned(),
            status: 200,
            content_type: "text/html".to_owned(),
            title: Some("NCX API Documentation".to_owned()),
            description: Some("Unified AI compute inference & storage API.".to_owned()),
            body: "Detailed reference content.".to_owned(),
            links: vec![ncx_core::WebPageLink {
                text: "A very long navigation link title that must truncate instead of widening the side panel".to_owned(),
                url: "https://ncx.one/models".to_owned(),
            }],
            fetched_utc: "2026-12-16T00:00:00Z".to_owned(),
        }));
        app.swarm_snapshot = Some(ncx_core::SwarmSnapshot {
            run_id: Uuid::new_v4(),
            title: "Build & Review".to_owned(),
            goal: "Implement module".to_owned(),
            status: SwarmRunStatus::Running,
            max_concurrent_workers: 4,
            spend_cap_usd: 1.0,
            total_tokens: 1200,
            total_cost_usd: 0.012,
            workers: vec![],
            board: vec![],
            final_report: None,
        });

        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));
        for tab in [
            RightPanelTab::Context,
            RightPanelTab::Changes,
            RightPanelTab::Files,
            RightPanelTab::Swarm,
            RightPanelTab::Web,
            RightPanelTab::Context,
        ] {
            app.right_panel_tab = tab;
            let mut measured_w = 0.0f32;
            for _frame in 0..10 {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        ..Default::default()
                    },
                    |ui| {
                        let resp = egui::Panel::right("ncx_workspace_panel_v2")
                            .resizable(true)
                            .default_size(340.0)
                            .min_size(300.0)
                            .max_size(560.0)
                            .frame(
                                Frame::NONE
                                    .fill(app.palette.bg_sidebar)
                                    .stroke(Stroke::new(1.0, app.palette.border_subtle))
                                    .inner_margin(Margin::same(12)),
                            )
                            .show(ui, |ui| {
                                show(&mut app, ui);
                            });
                        measured_w = resp.response.rect.width();
                        egui::CentralPanel::default().show(ui, |_ui| {});
                    },
                );
                out.textures_delta.clear();
            }
            assert!(
                measured_w <= 342.0,
                "Right workspace panel auto-expanded on tab {:?}: width={}px (expected <= 342px)",
                tab,
                measured_w
            );
        }
    }
}
