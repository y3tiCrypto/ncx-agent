use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{MemoryCategory, MemoryEntry, MemoryScope, RepoMemoryStatus, UiCommand};
use uuid::Uuid;

use crate::app::{MemoryScopeFilter, NcxAgentApp, SettingsTab};
use crate::icons::{Icon, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, ThemePalette, format_tokens_short, full_width_card,
    hairline_divider, pill_badge, segmented_control, styled_button,
};

const PAGE_MAX_WIDTH: f32 = 960.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    let mut save_config = false;
    let mut upsert_entry: Option<MemoryEntry> = None;
    let mut delete_target: Option<(MemoryScope, Uuid)> = None;
    let mut toggle_pin_target: Option<(MemoryScope, Uuid, bool)> = None;
    let mut trust_repo_path = None;
    let mut clear_scope: Option<MemoryScope> = None;
    let mut open_memory_settings = false;

    egui::ScrollArea::vertical()
        .id_salt("memory_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let avail = ui.available_width();
            let col_w = (avail - 48.0).clamp(480.0, PAGE_MAX_WIDTH);
            let side_pad = ((avail - col_w) * 0.5).max(16.0);

            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    ui.set_width(col_w);

                    // 1. Page Header Row
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Persistent Memory")
                                        .size(20.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                if app.config.memory.enabled {
                                    pill_badge(ui, "Enabled", p.bg_elevated, p.success);
                                } else {
                                    pill_badge(ui, "Off (Opt-In)", p.bg_elevated, p.text_muted);
                                }
                            });
                            ui.label(
                                RichText::new(
                                    "Store durable project architecture, workflows, and preferences locally to avoid burning tokens re-explaining context.",
                                )
                                .size(12.5)
                                .color(p.text_secondary),
                            );
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let add_btn = styled_button(
                                &p,
                                if app.memory_ui.editor_open {
                                    "Close Editor"
                                } else {
                                    "+ Add Memory"
                                },
                                ButtonTone::Primary,
                                124.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(add_btn).clicked() {
                                if app.memory_ui.editor_open {
                                    app.memory_ui.close_editor();
                                } else {
                                    app.memory_ui.open_new(app.config.workspace_path.is_some());
                                }
                            }

                            if segmented_control(
                                ui,
                                &p,
                                &mut app.config.memory.enabled,
                                &[(false, "Off"), (true, "On")],
                            ) {
                                save_config = true;
                            }
                        });
                    });

                    ui.add_space(16.0);

                    // 2. Token-Savings & Budget Overview Card
                    let totals = app.active_conversation.usage_totals();
                    let pinned_cap = app.config.memory.budget_preset.pinned_limit_tokens();
                    let recall_cap = app.config.memory.budget_preset.recall_limit_tokens();
                    let total_saved = totals
                        .total_cached_tokens
                        .saturating_add(app.session_folded_tokens_saved)
                        .saturating_add(app.session_recall_tokens_saved);

                    full_width_card(ui, &p, |ui| {
                        let pinned_str = format!(
                            "{} / {} tok",
                            app.memory_stats.pinned_tokens, pinned_cap
                        );
                        let recall_mode = if app.config.memory.hybrid_embeddings_enabled {
                            format!("{recall_cap} tok · Hybrid")
                        } else {
                            format!("{recall_cap} tok · Local BM25")
                        };
                        let stored_str = format!(
                            "{} ({} Project · {} Global)",
                            app.memory_stats.total_entries,
                            app.memory_stats.workspace_entries,
                            app.memory_stats.global_entries
                        );
                        let saved_str = format_tokens_short(total_saved);

                        memory_kpi_row(
                            ui,
                            &p,
                            &[
                                (
                                    "Pinned Core Budget",
                                    &pinned_str,
                                    if app.memory_stats.pinned_tokens > pinned_cap {
                                        p.warning
                                    } else {
                                        p.accent
                                    },
                                ),
                                ("Recall Budget & Engine", &recall_mode, p.text_primary),
                                ("Stored Memories", &stored_str, p.text_primary),
                                ("Session Tokens Saved", &saved_str, p.success),
                            ],
                        );

                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Save Policy: {}  ·  Warm Context Pin: {}  ·  Tool Folding: {}",
                                    app.config.memory.save_policy.label(),
                                    if app.config.memory.warm_context_pin {
                                        "On"
                                    } else {
                                        "Off"
                                    },
                                    if app.config.memory.fold_stale_tool_outputs {
                                        "On"
                                    } else {
                                        "Off"
                                    },
                                ))
                                .size(11.5)
                                .color(p.text_muted),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(styled_button(
                                            &p,
                                            "Configure in Settings",
                                            ButtonTone::Secondary,
                                            150.0,
                                            BTN_HEIGHT_SM,
                                        ))
                                        .clicked()
                                    {
                                        open_memory_settings = true;
                                    }
                                },
                            );
                        });
                    });

                    // Opt-in hint banner when Persistent Memory is Off
                    if !app.config.memory.enabled {
                        ui.add_space(12.0);
                        Frame::NONE
                            .fill(p.bg_surface)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    paint_icon(ui, Icon::Bookmark, 15.0, p.accent);
                                    ui.label(
                                        RichText::new(
                                            "Persistent Memory is Off by default. Enable it to inject pinned project context, recall relevant memories locally at zero token cost, and pin warm KV prefixes on NCX Cloud.",
                                        )
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let en_btn = styled_button(
                                                &p,
                                                "Enable Memory",
                                                ButtonTone::Primary,
                                                124.0,
                                                BTN_HEIGHT_MD,
                                            );
                                            if ui.add(en_btn).clicked() {
                                                app.config.memory.enabled = true;
                                                save_config = true;
                                            }
                                        },
                                    );
                                });
                            });
                    }

                    // 3. Optional Workspace .ncx-agent/MEMORY.md Trust Gate Banner
                    match &app.repo_memory_status {
                        RepoMemoryStatus::Untrusted {
                            path,
                            preview_bytes,
                        } => {
                            ui.add_space(12.0);
                            Frame::NONE
                                .fill(p.bg_surface)
                                .stroke(Stroke::new(1.0, p.warning))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(14, 10))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        paint_icon(ui, Icon::Shield, 15.0, p.warning);
                                        ui.vertical(|ui| {
                                            ui.label(
                                                RichText::new(
                                                    "Untrusted Workspace Memory File Detected (.ncx-agent/MEMORY.md)",
                                                )
                                                .size(12.5)
                                                .strong()
                                                .color(p.text_primary),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} ({} bytes) — Ignored until you explicitly inspect and trust it.",
                                                    path.display(),
                                                    preview_bytes
                                                ))
                                                .size(11.5)
                                                .color(p.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let btn = styled_button(
                                                    &p,
                                                    "Trust Repo Memory",
                                                    ButtonTone::WarningSolid,
                                                    138.0,
                                                    BTN_HEIGHT_MD,
                                                );
                                                if ui.add(btn).clicked() {
                                                    trust_repo_path = Some(path.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                        RepoMemoryStatus::Trusted {
                            path,
                            estimated_tokens,
                        } => {
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                pill_badge(
                                    ui,
                                    &format!(
                                        "Trusted .ncx-agent/MEMORY.md (~{estimated_tokens} tok)"
                                    ),
                                    p.bg_elevated,
                                    p.success,
                                );
                                ui.label(
                                    RichText::new(path.display().to_string())
                                        .size(11.0)
                                        .color(p.text_muted),
                                );
                            });
                        }
                        RepoMemoryStatus::None => {}
                    }

                    ui.add_space(14.0);

                    // 4. Slide-open Add / Edit Memory Card
                    if app.memory_ui.editor_open {
                        full_width_card(ui, &p, |ui| {
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Bookmark, 15.0, p.accent);
                                ui.label(
                                    RichText::new(if app.memory_ui.editing_id.is_some() {
                                        "Edit Persistent Memory"
                                    } else {
                                        "Create Persistent Memory"
                                    })
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        segmented_control(
                                            ui,
                                            &p,
                                            &mut app.memory_ui.draft_scope,
                                            &[
                                                (MemoryScope::Workspace, "Workspace"),
                                                (MemoryScope::Global, "Global"),
                                            ],
                                        );
                                    },
                                );
                            });

                            if app.memory_ui.draft_scope == MemoryScope::Workspace
                                && app.config.workspace_path.is_none()
                            {
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "No workspace folder is currently open — entry will be saved to Global scope.",
                                    )
                                    .size(11.5)
                                    .color(p.warning),
                                );
                            }

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Title").size(12.0).color(p.text_secondary));
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.memory_ui.draft_title)
                                        .hint_text("e.g. Build & Shell Conventions")
                                        .desired_width(280.0),
                                );
                                ui.label(
                                    RichText::new("Category").size(12.0).color(p.text_secondary),
                                );
                                egui::ComboBox::from_id_salt("mem_category_combo")
                                    .selected_text(app.memory_ui.draft_category.label())
                                    .width(120.0)
                                    .show_ui(ui, |ui| {
                                        for &cat in MemoryCategory::all() {
                                            ui.selectable_value(
                                                &mut app.memory_ui.draft_category,
                                                cat,
                                                cat.label(),
                                            );
                                        }
                                    });
                                ui.checkbox(
                                    &mut app.memory_ui.draft_pinned,
                                    "Pin to Core (Always Loaded)",
                                );
                            });

                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Tags (CSV)").size(12.0).color(p.text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.memory_ui.draft_tags_csv)
                                        .hint_text("rust, powershell, deploy")
                                        .desired_width(ui.available_width()),
                                );
                            });

                            ui.add_space(6.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut app.memory_ui.draft_content)
                                    .hint_text(
                                        "Concise, durable preference, architectural decision, or build rule (secrets are automatically redacted)...",
                                    )
                                    .desired_rows(4)
                                    .desired_width(ui.available_width()),
                            );

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let save_btn = styled_button(
                                    &p,
                                    "Save Memory",
                                    ButtonTone::Primary,
                                    112.0,
                                    BTN_HEIGHT_MD,
                                );
                                if ui.add(save_btn).clicked()
                                    && !app.memory_ui.draft_content.trim().is_empty()
                                {
                                    let tags: Vec<String> = app
                                        .memory_ui
                                        .draft_tags_csv
                                        .split(',')
                                        .map(|s| s.trim().to_owned())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    let mut entry = MemoryEntry::new(
                                        app.memory_ui.draft_scope,
                                        app.memory_ui.draft_category,
                                        app.memory_ui.draft_title.clone(),
                                        app.memory_ui.draft_content.clone(),
                                        tags,
                                        app.memory_ui.draft_pinned,
                                    );
                                    if let Some(existing_id) = app.memory_ui.editing_id {
                                        entry.id = existing_id;
                                    }
                                    upsert_entry = Some(entry);
                                    app.memory_ui.close_editor();
                                }
                                if ui
                                    .add(styled_button(
                                        &p,
                                        "Cancel",
                                        ButtonTone::Secondary,
                                        112.0,
                                        BTN_HEIGHT_MD,
                                    ))
                                    .clicked()
                                {
                                    app.memory_ui.close_editor();
                                }
                            });
                        });
                        ui.add_space(14.0);
                    }

                    // 5. Filter, Search & Governance Bar
                    ui.horizontal(|ui| {
                        segmented_control(
                            ui,
                            &p,
                            &mut app.memory_ui.scope_filter,
                            &[
                                (MemoryScopeFilter::All, "All"),
                                (MemoryScopeFilter::Workspace, "Workspace"),
                                (MemoryScopeFilter::Global, "Global"),
                            ],
                        );
                        ui.add_space(8.0);
                        let right_reserve = if app.memories.is_empty() { 116.0 } else { 324.0 };
                        ui.add(
                            egui::TextEdit::singleline(&mut app.memory_ui.search_query)
                                .hint_text("Filter memories by title, content, or tag...")
                                .desired_width((ui.available_width() - right_reserve).max(150.0)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(styled_button(
                                    &p,
                                    "Import JSON",
                                    ButtonTone::Secondary,
                                    96.0,
                                    BTN_HEIGHT_MD,
                                ))
                                .clicked()
                                && let Some(src) = rfd::FileDialog::new()
                                    .add_filter("JSON", &["json"])
                                    .pick_file()
                            {
                                app.send(UiCommand::ImportMemories { path: src });
                            }
                            if !app.memories.is_empty() {
                                if ui
                                    .add(styled_button(
                                        &p,
                                        "Export MD",
                                        ButtonTone::Secondary,
                                        96.0,
                                        BTN_HEIGHT_MD,
                                    ))
                                    .clicked()
                                    && let Some(dest) = rfd::FileDialog::new()
                                        .set_file_name("ncx-memories.md")
                                        .add_filter("Markdown", &["md"])
                                        .save_file()
                                {
                                    app.send(UiCommand::ExportMemories {
                                        path: dest,
                                        markdown: true,
                                    });
                                }
                                if ui
                                    .add(styled_button(
                                        &p,
                                        "Export JSON",
                                        ButtonTone::Secondary,
                                        96.0,
                                        BTN_HEIGHT_MD,
                                    ))
                                    .clicked()
                                    && let Some(dest) = rfd::FileDialog::new()
                                        .set_file_name("ncx-memories.json")
                                        .add_filter("JSON", &["json"])
                                        .save_file()
                                {
                                    app.send(UiCommand::ExportMemories {
                                        path: dest,
                                        markdown: false,
                                    });
                                }
                            }
                        });
                    });

                    ui.add_space(12.0);

                    // 6. Memory Entries List
                    let query_l = app.memory_ui.search_query.trim().to_ascii_lowercase();
                    let filtered: Vec<MemoryEntry> = app
                        .memories
                        .iter()
                        .filter(|e| match app.memory_ui.scope_filter {
                            MemoryScopeFilter::All => true,
                            MemoryScopeFilter::Workspace => e.scope == MemoryScope::Workspace,
                            MemoryScopeFilter::Global => e.scope == MemoryScope::Global,
                        })
                        .filter(|e| {
                            if query_l.is_empty() {
                                return true;
                            }
                            e.title.to_ascii_lowercase().contains(&query_l)
                                || e.content.to_ascii_lowercase().contains(&query_l)
                                || e.tags
                                    .iter()
                                    .any(|t| t.to_ascii_lowercase().contains(&query_l))
                        })
                        .cloned()
                        .collect();

                    if filtered.is_empty() {
                        full_width_card(ui, &p, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(16.0);
                                paint_icon(ui, Icon::Bookmark, 24.0, p.text_muted);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(if app.memories.is_empty() {
                                        "No persistent memories saved yet"
                                    } else {
                                        "No memories match this filter"
                                    })
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "Click '+ Add Memory' or type `/remember <note>` in chat to store reusable facts and preferences.",
                                    )
                                    .size(12.5)
                                    .color(p.text_muted),
                                );
                                ui.add_space(16.0);
                            });
                        });
                    } else {
                        full_width_card(ui, &p, |ui| {
                            for (idx, entry) in filtered.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(10.0);
                                    hairline_divider(ui, &p);
                                    ui.add_space(10.0);
                                }
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&entry.title)
                                            .size(13.5)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    pill_badge(
                                        ui,
                                        entry.scope.label(),
                                        p.bg_elevated,
                                        if entry.scope == MemoryScope::Workspace {
                                            p.accent
                                        } else {
                                            p.text_secondary
                                        },
                                    );
                                    pill_badge(
                                        ui,
                                        entry.category.label(),
                                        p.bg_elevated,
                                        p.text_secondary,
                                    );
                                    if entry.pinned {
                                        pill_badge(ui, "Pinned", p.accent_card_bg, p.accent);
                                    }
                                    if entry.embedding.is_some() {
                                        pill_badge(ui, "Semantic", p.bg_elevated, p.success);
                                    }
                                    pill_badge(
                                        ui,
                                        &format!("~{} tok", entry.estimated_tokens),
                                        p.bg_elevated,
                                        p.text_muted,
                                    );

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    "Delete",
                                                    ButtonTone::Danger,
                                                    66.0,
                                                    BTN_HEIGHT_SM,
                                                ))
                                                .clicked()
                                            {
                                                delete_target = Some((entry.scope, entry.id));
                                            }
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    "Edit",
                                                    ButtonTone::Secondary,
                                                    66.0,
                                                    BTN_HEIGHT_SM,
                                                ))
                                                .clicked()
                                            {
                                                app.memory_ui.open_edit(entry);
                                            }
                                            let pin_lbl = if entry.pinned { "Unpin" } else { "Pin" };
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    pin_lbl,
                                                    ButtonTone::Secondary,
                                                    66.0,
                                                    BTN_HEIGHT_SM,
                                                ))
                                                .clicked()
                                            {
                                                toggle_pin_target =
                                                    Some((entry.scope, entry.id, !entry.pinned));
                                            }
                                        },
                                    );
                                });
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(&entry.content)
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                                if !entry.tags.is_empty() || entry.use_count > 0 {
                                    ui.add_space(4.0);
                                    ui.horizontal_wrapped(|ui| {
                                        for tag in &entry.tags {
                                            pill_badge(
                                                ui,
                                                &format!("#{tag}"),
                                                p.bg_canvas,
                                                p.text_muted,
                                            );
                                        }
                                        if entry.use_count > 0 {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Recalled {}x",
                                                    entry.use_count
                                                ))
                                                .size(11.0)
                                                .color(p.text_muted),
                                            );
                                        }
                                    });
                                }
                            }
                        });

                        // Quick clear controls per scope
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if app.memory_stats.global_entries > 0
                                        && ui
                                            .add(styled_button(
                                                &p,
                                                "Clear Global Memories",
                                                ButtonTone::Danger,
                                                184.0,
                                                BTN_HEIGHT_MD,
                                            ))
                                            .clicked()
                                    {
                                        clear_scope = Some(MemoryScope::Global);
                                    }
                                    if app.memory_stats.workspace_entries > 0
                                        && ui
                                            .add(styled_button(
                                                &p,
                                                "Clear Workspace Memories",
                                                ButtonTone::Danger,
                                                184.0,
                                                BTN_HEIGHT_MD,
                                            ))
                                            .clicked()
                                    {
                                        clear_scope = Some(MemoryScope::Workspace);
                                    }
                                },
                            );
                        });
                    }

                    ui.add_space(28.0);
                });
            });
        });

    if save_config {
        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
    }
    if let Some(entry) = upsert_entry {
        app.send(UiCommand::UpsertMemory(entry));
    }
    if let Some((scope, id)) = delete_target {
        app.send(UiCommand::DeleteMemory { scope, id });
    }
    if let Some((scope, id, pinned)) = toggle_pin_target {
        app.send(UiCommand::ToggleMemoryPin { scope, id, pinned });
    }
    if let Some(path) = trust_repo_path {
        app.send(UiCommand::TrustWorkspaceMemoryFile(path));
    }
    if let Some(scope) = clear_scope {
        app.send(UiCommand::ClearMemories(scope));
    }
    if open_memory_settings {
        app.open_settings(SettingsTab::Models);
    }
}

fn memory_kpi_row(ui: &mut Ui, p: &ThemePalette, items: &[(&str, &str, Color32)]) {
    if items.is_empty() {
        return;
    }
    let gap = 10.0;
    let count = items.len() as f32;
    let total_w = ui.available_width().floor();
    let tile_w = ((total_w - gap * (count - 1.0)) / count).floor().max(90.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for &(label, value, val_col) in items {
            Frame::NONE
                .fill(p.bg_canvas)
                .stroke(Stroke::new(1.0, p.border_subtle))
                .corner_radius(CornerRadius::same(9))
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width((tile_w - 26.0).max(60.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(RichText::new(label).size(11.0).color(p.text_muted));
                        ui.label(RichText::new(value).size(14.5).strong().color(val_col));
                    });
                });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::ActiveTab;

    #[test]
    fn memory_view_renders_opt_in_default_entries_and_settings_cleanly() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        assert!(
            !app.config.memory.enabled,
            "Persistent Memory must default to Opt-In Off"
        );
        assert!(
            !app.config.memory.hybrid_embeddings_enabled,
            "Hybrid Embeddings must default to Opt-In Off"
        );
        assert_eq!(
            app.config.memory.save_policy,
            ncx_core::MemorySavePolicy::AskBeforeSaving
        );

        app.active_tab = ActiveTab::Memory;
        app.memories.push(MemoryEntry::new(
            MemoryScope::Global,
            MemoryCategory::Preference,
            "Concise Output",
            "Keep replies concise with file links.",
            vec!["style".to_owned()],
            true,
        ));
        app.memory_stats = ncx_core::MemoryStats::from_entries(&app.memories);
        app.memory_ui.open_new(false);

        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1280.0, 800.0));
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| {
                show(&mut app, ui);
            },
        );
        out.textures_delta.clear();

        let mut saw_title = false;
        let mut saw_entry = false;
        let mut rects = Vec::new();
        let mut texts = Vec::new();
        fn collect(
            shape: &egui::epaint::Shape,
            rects: &mut Vec<egui::Rect>,
            texts: &mut Vec<(String, egui::Rect)>,
        ) {
            match shape {
                egui::epaint::Shape::Vec(v) => {
                    for s in v {
                        collect(s, rects, texts);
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
        for clipped in &out.shapes {
            collect(&clipped.shape, &mut rects, &mut texts);
        }
        for (s, _) in &texts {
            if s.contains("Persistent Memory") {
                saw_title = true;
            }
            if s.contains("Concise Output") {
                saw_entry = true;
            }
        }
        assert!(saw_title, "Memory page heading should render");
        assert!(saw_entry, "Stored memory card should render");

        // Verify previously zero-padded `small_button` controls now have full vertical & horizontal padding.
        for label in ["Configure in Settings", "Import JSON"] {
            let (_, text_rect) = texts
                .iter()
                .find(|(s, _)| s.contains(label))
                .unwrap_or_else(|| panic!("expected button '{label}' to render"));
            let btn_rect = rects
                .iter()
                .copied()
                .filter(|r| r.contains(text_rect.center()) && r.height() <= 48.0)
                .min_by(|a, b| a.area().total_cmp(&b.area()))
                .unwrap_or_else(|| panic!("expected button frame for '{label}'"));
            assert!(
                btn_rect.height() >= 25.5,
                "Button '{label}' must have full vertical padding (height >= 25.5, got {})",
                btn_rect.height()
            );
            assert!(
                btn_rect.width() >= text_rect.width() + 16.0,
                "Button '{label}' must have generous horizontal padding (btn_w={} vs text_w={})",
                btn_rect.width(),
                text_rect.width()
            );
        }
    }
}
