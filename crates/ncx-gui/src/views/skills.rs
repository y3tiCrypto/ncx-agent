use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{SkillSource, UiCommand};

use crate::app::{NcxAgentApp, SkillSourceFilter};
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, full_width_card, hairline_divider, pill_badge,
    segmented_control, styled_button,
};

const PAGE_MAX_WIDTH: f32 = 960.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    let mut trust_path = None;
    let mut toggle_skill = None;
    let mut inspect_path = None;
    let mut import_skill_req: Option<(std::path::PathBuf, bool)> = None;
    let mut close_inspector = false;

    egui::ScrollArea::vertical()
        .id_salt("skills_list_scroll")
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

                    // Page Header Row (title + right-aligned action buttons on Row 1, wrapped subtitle cleanly below)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Skills (SKILL.md)")
                                .size(20.0)
                                .strong()
                                .color(p.text_primary),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let create_btn = styled_button(
                                &p,
                                if app.new_skill.open {
                                    "Close Form"
                                } else {
                                    "+ New Skill"
                                },
                                ButtonTone::Primary,
                                110.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(create_btn).clicked() {
                                app.new_skill.open = !app.new_skill.open;
                            }

                            let import_btn = styled_button(
                                &p,
                                "Import Skill...",
                                ButtonTone::Secondary,
                                118.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui
                                .add(import_btn)
                                .on_hover_text(
                                    "Import a pure-Markdown SKILL.md file into your Global skills (any scripts are strictly stripped)",
                                )
                                .clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .set_title("Import SKILL.md (Pure Markdown Only)")
                                    .add_filter("Skill Markdown", &["md"])
                                    .pick_file()
                            {
                                import_skill_req = Some((path, false));
                            }

                            let reload_btn = styled_button(
                                &p,
                                "Reload",
                                ButtonTone::Secondary,
                                92.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(reload_btn).clicked() {
                                app.send(UiCommand::RefreshSkills);
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Reusable instruction modules from Global, Workspace, and the 16-skill Starter Pack (disabled by default = 0 tokens until enabled).",
                            )
                            .size(12.5)
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );

                    ui.add_space(12.0);

                    // Search + Filter Bar (All / Active / Custom / Starter Pack)
                    ui.horizontal(|ui| {
                        let search_w = (ui.available_width() - 330.0).max(180.0);
                        Frame::NONE
                            .fill(p.bg_elevated)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(search_w);
                                ui.horizontal(|ui| {
                                    paint_icon(ui, Icon::Search, 12.0, p.text_muted);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.skill_search)
                                            .hint_text("Search skills by name, category, or description...")
                                            .frame(Frame::NONE)
                                            .desired_width(ui.available_width()),
                                    );
                                });
                            });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            segmented_control(
                                ui,
                                &p,
                                &mut app.skill_source_filter,
                                &[
                                    (SkillSourceFilter::All, "All"),
                                    (SkillSourceFilter::Active, "Active"),
                                    (SkillSourceFilter::Custom, "Custom"),
                                    (SkillSourceFilter::Bundled, "Starter"),
                                ],
                            );
                        });
                    });

                    ui.add_space(14.0);

                    // Slide-open Create Skill Card
                    if app.new_skill.open {
                        full_width_card(ui, &p, |ui| {
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Layers, 15.0, p.accent);
                                ui.label(
                                    RichText::new("Create New SKILL.md Module")
                                        .size(14.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                            });
                            ui.add_space(10.0);

                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Slug").size(12.0).color(p.text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.new_skill.slug)
                                        .hint_text("code-review-checklist")
                                        .desired_width(180.0),
                                );
                                ui.label(
                                    RichText::new("Name").size(12.0).color(p.text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.new_skill.name)
                                        .hint_text("Code Review Checklist")
                                        .desired_width(200.0),
                                );
                                ui.checkbox(&mut app.new_skill.workspace, "Save in Active Workspace");
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Description")
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.new_skill.description)
                                        .hint_text(
                                            "When should NCX-Agent apply these instructions?",
                                        )
                                        .desired_width(ui.available_width()),
                                );
                            });
                            ui.add_space(6.0);
                            ui.add(
                                egui::TextEdit::multiline(&mut app.new_skill.body)
                                    .hint_text(
                                        "# Skill Instructions\nWrite clear step-by-step guidance...",
                                    )
                                    .desired_rows(6)
                                    .desired_width(ui.available_width()),
                            );
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let save_btn = styled_button(
                                    &p,
                                    "Create Skill",
                                    ButtonTone::Primary,
                                    112.0,
                                    BTN_HEIGHT_MD,
                                );
                                if ui.add(save_btn).clicked() {
                                    app.send(UiCommand::CreateSkill {
                                        workspace: app.new_skill.workspace,
                                        slug: app.new_skill.slug.clone(),
                                        name: app.new_skill.name.clone(),
                                        description: app.new_skill.description.clone(),
                                        body: app.new_skill.body.clone(),
                                    });
                                    app.new_skill = Default::default();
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
                                    app.new_skill.open = false;
                                }
                            });
                        });
                        ui.add_space(14.0);
                    }

                    // Discovered Skills List (Filtered)
                    let q = app.skill_search.trim().to_ascii_lowercase();
                    let filtered_skills: Vec<&ncx_core::SkillSummary> = app
                        .skills
                        .iter()
                        .filter(|s| match app.skill_source_filter {
                            SkillSourceFilter::All => true,
                            SkillSourceFilter::Active => s.trusted && s.enabled,
                            SkillSourceFilter::Custom => {
                                matches!(s.source, SkillSource::Global | SkillSource::Workspace)
                            }
                            SkillSourceFilter::Bundled => s.source == SkillSource::Bundled,
                        })
                        .filter(|s| {
                            q.is_empty()
                                || s.name.to_ascii_lowercase().contains(&q)
                                || s.slug.to_ascii_lowercase().contains(&q)
                                || s.description.to_ascii_lowercase().contains(&q)
                                || s.category
                                    .as_deref()
                                    .is_some_and(|c| c.to_ascii_lowercase().contains(&q))
                        })
                        .collect();

                    if filtered_skills.is_empty() {
                        full_width_card(ui, &p, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(14.0);
                                paint_icon(ui, Icon::Layers, 24.0, p.text_muted);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(if app.skills.is_empty() {
                                        "No skills discovered yet"
                                    } else {
                                        "No skills match this filter"
                                    })
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "Create a SKILL.md module above, click Import Skill..., or switch the filter to Starter.",
                                    )
                                    .size(12.5)
                                    .color(p.text_muted),
                                );
                                ui.add_space(14.0);
                            });
                        });
                    } else {
                        full_width_card(ui, &p, |ui| {
                            for (idx, skill) in filtered_skills.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(10.0);
                                    hairline_divider(ui, &p);
                                    ui.add_space(10.0);
                                }
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(skill.name.as_ref())
                                            .size(14.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    pill_badge(
                                        ui,
                                        skill.source.label(),
                                        p.bg_elevated,
                                        match skill.source {
                                            SkillSource::Global => p.accent,
                                            SkillSource::Workspace => p.text_secondary,
                                            SkillSource::Bundled => p.success,
                                        },
                                    );
                                    if let Some(cat) = &skill.category {
                                        pill_badge(ui, cat.as_ref(), p.bg_canvas, p.text_secondary);
                                    }
                                    if !skill.trusted {
                                        pill_badge(
                                            ui,
                                            "Untrusted Workspace",
                                            p.bg_elevated,
                                            p.warning,
                                        );
                                    } else if skill.enabled {
                                        pill_badge(ui, "Active", p.accent_card_bg, p.success);
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add(styled_button(
                                                    &p,
                                                    "Inspect",
                                                    ButtonTone::Secondary,
                                                    88.0,
                                                    BTN_HEIGHT_SM,
                                                ))
                                                .clicked()
                                            {
                                                inspect_path = Some(skill.path.clone());
                                            }
                                            if !skill.trusted {
                                                let btn = styled_button(
                                                    &p,
                                                    "Trust Skill",
                                                    ButtonTone::WarningSolid,
                                                    88.0,
                                                    BTN_HEIGHT_SM,
                                                );
                                                if ui.add(btn).clicked() {
                                                    trust_path = Some(skill.path.clone());
                                                }
                                            } else {
                                                let (label, tone) = if skill.enabled {
                                                    ("Disable", ButtonTone::Secondary)
                                                } else {
                                                    ("Enable", ButtonTone::Primary)
                                                };
                                                let btn = styled_button(
                                                    &p,
                                                    label,
                                                    tone,
                                                    88.0,
                                                    BTN_HEIGHT_SM,
                                                );
                                                if ui.add(btn).clicked() {
                                                    toggle_skill = Some((
                                                        skill.name.to_string(),
                                                        !skill.enabled,
                                                    ));
                                                }
                                            }
                                        },
                                    );
                                });
                                ui.add_space(3.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(skill.description.as_ref())
                                            .size(12.5)
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                                ui.label(
                                    RichText::new(if skill.source == SkillSource::Bundled {
                                        format!("Built-in Starter Skill ({})", skill.slug)
                                    } else {
                                        skill.path.display().to_string()
                                    })
                                    .monospace()
                                    .size(11.0)
                                    .color(p.text_muted),
                                );
                            }
                        });
                    }

                    // Inspected SKILL.md Viewer
                    if let Some((path, content)) = &app.inspected_skill {
                        ui.add_space(14.0);
                        full_width_card(ui, &p, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("Inspecting {}", path.display()))
                                        .size(13.0)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if icon_button(
                                            ui,
                                            Icon::Close,
                                            13.0,
                                            p.text_secondary,
                                            p.bg_hover,
                                            "Close Inspector",
                                        )
                                        .clicked()
                                        {
                                            close_inspector = true;
                                        }
                                    },
                                );
                            });
                            ui.add_space(8.0);
                            Frame::NONE
                                .fill(p.bg_code)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(12))
                                .show(ui, |ui| {
                                    ui.set_width((ui.available_width() - 24.0).max(160.0));
                                    ui.label(
                                        RichText::new(content)
                                            .monospace()
                                            .size(12.0)
                                            .color(p.text_primary),
                                    );
                                });
                        });
                    }

                    ui.add_space(28.0);
                });
            });
        });

    if close_inspector {
        app.inspected_skill = None;
    }
    if let Some(path) = trust_path {
        app.send(UiCommand::TrustWorkspaceSkill(path));
    }
    if let Some((name, enabled)) = toggle_skill {
        app.send(UiCommand::ToggleSkill { name, enabled });
    }
    if let Some((source_path, workspace)) = import_skill_req {
        app.send(UiCommand::ImportSkill {
            source_path,
            workspace,
        });
    }
    if let Some(path) = inspect_path {
        app.send(UiCommand::InspectSkill(path));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skills_header_subtitle_never_overlaps_action_buttons() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1000.0, 720.0));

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

        fn collect_texts(shape: &egui::epaint::Shape, texts: &mut Vec<(String, egui::Rect)>) {
            match shape {
                egui::epaint::Shape::Vec(v) => {
                    for s in v {
                        collect_texts(s, texts);
                    }
                }
                egui::epaint::Shape::Text(t) => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    texts.push((t.galley.text().to_owned(), r));
                }
                _ => {}
            }
        }

        let mut texts = Vec::new();
        for clipped in &out.shapes {
            collect_texts(&clipped.shape, &mut texts);
        }

        let (_, reload_rect) = texts
            .iter()
            .find(|(s, _)| s == "Reload")
            .expect("Reload button text must render");
        let (_, subtitle_rect) = texts
            .iter()
            .find(|(s, _)| s.contains("Reusable instruction modules"))
            .expect("Skills subtitle must render");

        assert!(
            subtitle_rect.top() >= reload_rect.bottom(),
            "Skills subtitle (top={}) must sit cleanly below header action buttons (bottom={})",
            subtitle_rect.top(),
            reload_rect.bottom()
        );
    }
}
