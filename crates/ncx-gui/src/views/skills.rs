use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{SkillSource, UiCommand};

use crate::app::NcxAgentApp;
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, full_width_card, hairline_divider, pill_badge,
    styled_button,
};

const PAGE_MAX_WIDTH: f32 = 960.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    let mut trust_path = None;
    let mut toggle_skill = None;
    let mut inspect_path = None;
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

                    // Page Header Row
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new("Skills (SKILL.md)")
                                    .size(20.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Reusable instruction modules loaded from Global (~/.config/ncx-agent/skills) and trusted Workspace folders.",
                                )
                                .size(12.5)
                                .color(p.text_secondary),
                            );
                        });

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

                            let reload_btn = styled_button(
                                &p,
                                "Reload",
                                ButtonTone::Secondary,
                                110.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(reload_btn).clicked() {
                                app.send(UiCommand::RefreshSkills);
                            }
                        });
                    });

                    ui.add_space(16.0);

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

                    // Discovered Skills List
                    if app.skills.is_empty() {
                        full_width_card(ui, &p, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(14.0);
                                paint_icon(ui, Icon::Layers, 24.0, p.text_muted);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("No skills discovered yet")
                                        .size(14.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "Create a SKILL.md module above or open a workspace containing .ncx-agent/skills/ or .agent/skills/.",
                                    )
                                    .size(12.5)
                                    .color(p.text_muted),
                                );
                                ui.add_space(14.0);
                            });
                        });
                    } else {
                        full_width_card(ui, &p, |ui| {
                            for (idx, skill) in app.skills.iter().enumerate() {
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
                                        if skill.source == SkillSource::Global {
                                            p.accent
                                        } else {
                                            p.text_secondary
                                        },
                                    );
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
                                ui.label(
                                    RichText::new(skill.description.as_ref())
                                        .size(12.5)
                                        .color(p.text_secondary),
                                );
                                ui.label(
                                    RichText::new(skill.path.display().to_string())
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
    if let Some(path) = inspect_path {
        app.send(UiCommand::InspectSkill(path));
    }
}
