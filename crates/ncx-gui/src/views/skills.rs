use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{SkillSource, UiCommand};

use crate::app::NcxAgentApp;
use crate::theme::{card_frame, pill_badge};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    Frame::NONE
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Discovered Skills")
                        .size(16.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let create_btn = egui::Button::new(
                        RichText::new("+ New Skill").strong().color(Color32::WHITE),
                    )
                    .fill(p.accent);
                    if ui.add(create_btn).clicked() {
                        app.new_skill.open = !app.new_skill.open;
                    }
                    if ui.button("Reload from Disk").clicked() {
                        app.send(UiCommand::RefreshSkills);
                    }
                });
            });

            ui.label(
                RichText::new(
                    "Skills are discovered from Global (~/.config/ncx-agent/skills/*/SKILL.md) and Workspace (.ncx-agent/skills/ or .agent/skills/). Workspace skills require explicit trust before activation.",
                )
                .size(12.5)
                .color(p.text_secondary),
            );
            ui.add_space(10.0);

            if app.new_skill.open {
                card_frame(&p).show(ui, |ui| {
                    ui.label(
                        RichText::new("Create New SKILL.md")
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Slug:");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.new_skill.slug)
                                .hint_text("e.g. rust-security-audit"),
                        );
                        ui.label("Name:");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.new_skill.name)
                                .hint_text("e.g. Rust Security Audit"),
                        );
                        ui.checkbox(&mut app.new_skill.workspace, "Save in Active Workspace");
                    });
                    ui.horizontal(|ui| {
                        ui.label("Description:");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.new_skill.description)
                                .hint_text("Short description of when the agent should use this skill")
                                .desired_width(ui.available_width()),
                        );
                    });
                    ui.add(
                        egui::TextEdit::multiline(&mut app.new_skill.body)
                            .hint_text("# Skill Instructions\nWrite step-by-step instructions for NCX-Agent...")
                            .desired_rows(5)
                            .desired_width(ui.available_width()),
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Create Skill").clicked() {
                            app.send(UiCommand::CreateSkill {
                                workspace: app.new_skill.workspace,
                                slug: app.new_skill.slug.clone(),
                                name: app.new_skill.name.clone(),
                                description: app.new_skill.description.clone(),
                                body: app.new_skill.body.clone(),
                            });
                            app.new_skill = Default::default();
                        }
                        if ui.button("Cancel").clicked() {
                            app.new_skill.open = false;
                        }
                    });
                });
                ui.add_space(10.0);
            }

            let mut trust_path = None;
            let mut toggle_skill = None;
            let mut inspect_path = None;

            egui::ScrollArea::vertical()
                .id_salt("skills_list_scroll")
                .show(ui, |ui| {
                    if app.skills.is_empty() {
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "No skills found yet. Click '+ New Skill' to create your first SKILL.md instruction module.",
                                )
                                .color(p.text_muted),
                            );
                        });
                    }

                    for skill in &app.skills {
                        card_frame(&p).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(skill.name.as_ref())
                                        .size(14.5)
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
                                    pill_badge(ui, "Untrusted Workspace Skill", p.bg_elevated, p.warning);
                                } else if skill.enabled {
                                    pill_badge(ui, "Active", p.accent_soft, p.success);
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Inspect").clicked() {
                                            inspect_path = Some(skill.path.clone());
                                        }
                                        if !skill.trusted {
                                            let btn = egui::Button::new(
                                                RichText::new("Trust Skill")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(p.warning);
                                            if ui.add(btn).clicked() {
                                                trust_path = Some(skill.path.clone());
                                            }
                                        } else {
                                            let label = if skill.enabled { "Disable" } else { "Enable" };
                                            if ui.button(label).clicked() {
                                                toggle_skill =
                                                    Some((skill.name.to_string(), !skill.enabled));
                                            }
                                        }
                                    },
                                );
                            });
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
                        });
                        ui.add_space(6.0);
                    }

                    if let Some((path, content)) = &app.inspected_skill {
                        ui.add_space(8.0);
                        card_frame(&p).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("Inspecting: {}", path.display()))
                                        .strong()
                                        .color(p.accent),
                                );
                            });
                            Frame::NONE
                                .fill(p.bg_code)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(content)
                                            .monospace()
                                            .size(12.0)
                                            .color(p.text_primary),
                                    );
                                });
                        });
                    }
                });

            if let Some(path) = trust_path {
                app.send(UiCommand::TrustWorkspaceSkill(path));
            }
            if let Some((name, enabled)) = toggle_skill {
                app.send(UiCommand::ToggleSkill { name, enabled });
            }
            if let Some(path) = inspect_path {
                app.send(UiCommand::InspectSkill(path));
            }
        });
}
