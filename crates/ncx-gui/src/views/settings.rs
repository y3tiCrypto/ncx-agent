use egui::{Color32, Frame, Margin, RichText, Ui};
use ncx_core::config::{CLOUD_GATEWAY_PRESETS, ROUTING_MODES};
use ncx_core::{
    ApprovalPolicy, ConnectionProfile, PrivacyShieldMode, ProfileKind, SecretString, ThemeMode,
    UiCommand,
};
use uuid::Uuid;

use crate::app::NcxAgentApp;
use crate::theme::{card_frame, pill_badge, status_dot};

pub fn show(app: &mut NcxAgentApp, ctx: &egui::Context, ui: &mut Ui) {
    let p = app.palette;

    Frame::NONE
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("settings_scroll")
                .show(ui, |ui| {
                    let mut config_dirty = false;

                    // 1. Appearance (Dark Default / Light Mode)
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            RichText::new("Appearance")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.horizontal(|ui| {
                            if ui
                                .radio_value(&mut app.config.theme, ThemeMode::Dark, "Dark Mode (Default)")
                                .changed()
                            {
                                app.applied_theme = ThemeMode::Dark;
                                app.palette = crate::theme::apply_theme(ctx, ThemeMode::Dark);
                                config_dirty = true;
                            }
                            if ui
                                .radio_value(&mut app.config.theme, ThemeMode::Light, "Light Mode")
                                .changed()
                            {
                                app.applied_theme = ThemeMode::Light;
                                app.palette = crate::theme::apply_theme(ctx, ThemeMode::Light);
                                config_dirty = true;
                            }
                        });
                    });

                    ui.add_space(10.0);

                    // 2. NCX Connection Profiles (Cloud & On-Prem)
                    card_frame(&p).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("NCX Connection Profiles (Cloud & On-Prem)")
                                    .size(15.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let test_btn = egui::Button::new(
                                        RichText::new(if app.testing_connection {
                                            "Testing..."
                                        } else {
                                            "Test Connection"
                                        })
                                        .strong()
                                        .color(Color32::WHITE),
                                    )
                                    .fill(p.accent);
                                    if ui.add(test_btn).clicked() && !app.testing_connection {
                                        app.testing_connection = true;
                                        app.send(UiCommand::TestConnection);
                                    }
                                },
                            );
                        });

                        if let Some(probe) = &app.connection_probe {
                            match probe {
                                Ok(ok) => {
                                    ui.horizontal(|ui| {
                                        status_dot(ui, p.success);
                                        ui.label(
                                            RichText::new(format!(
                                                "Connected to {} — {} models loaded in {}ms{}",
                                                ok.endpoint_url,
                                                ok.model_count,
                                                ok.latency_ms,
                                                ok.status_message
                                                    .as_deref()
                                                    .map(|s| format!(" ({s})"))
                                                    .unwrap_or_default()
                                            ))
                                            .color(p.success),
                                        );
                                    });
                                }
                                Err(err) => {
                                    ui.label(RichText::new(format!("Connection failed: {err}")).color(p.danger));
                                }
                            }
                        }

                        ui.add_space(6.0);

                        // Active Profile Selector
                        let mut switch_to = None;
                        ui.horizontal(|ui| {
                            ui.label("Active Profile:");
                            let active_name = app
                                .config
                                .active_profile()
                                .map(|pr| pr.name.clone())
                                .unwrap_or_else(|| "Select...".to_owned());
                            egui::ComboBox::from_id_salt("settings_profile_combo")
                                .selected_text(active_name)
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for prof in &app.config.profiles {
                                        let sel = prof.id == app.config.active_profile_id;
                                        let label = format!(
                                            "{} [{}]",
                                            prof.name,
                                            if prof.is_cloud() { "Cloud" } else { "On-Prem" }
                                        );
                                        if ui.selectable_label(sel, label).clicked() {
                                            switch_to = Some(prof.id);
                                        }
                                    }
                                });
                            if app.config.profiles.len() > 1 && ui.button("Delete Profile").clicked() {
                                let del_id = app.config.active_profile_id;
                                app.config.profiles.retain(|pr| pr.id != del_id);
                                app.config.sanitize();
                                config_dirty = true;
                            }
                        });
                        if let Some(pid) = switch_to {
                            app.send(UiCommand::SwitchProfile(pid));
                        }

                        ui.add_space(6.0);

                        // Active Profile Details Editor
                        let active_id = app.config.active_profile_id;
                        if let Some(prof) = app.config.active_profile_mut() {
                            ui.horizontal(|ui| {
                                ui.label("Profile Name:");
                                if ui.text_edit_singleline(&mut prof.name).changed() {
                                    config_dirty = true;
                                }
                            });

                            match &mut prof.kind {
                                ProfileKind::Cloud { gateway_url } => {
                                    ui.horizontal(|ui| {
                                        ui.label("Regional Gateway (HTTPS *.ncx.one):");
                                        egui::ComboBox::from_id_salt("cloud_gw_preset")
                                            .selected_text(gateway_url.as_str())
                                            .width(340.0)
                                            .show_ui(ui, |ui| {
                                                for (label, url) in CLOUD_GATEWAY_PRESETS {
                                                    if ui
                                                        .selectable_label(
                                                            gateway_url == url,
                                                            format!("{label} — {url}"),
                                                        )
                                                        .clicked()
                                                    {
                                                        *gateway_url = (*url).to_owned();
                                                        config_dirty = true;
                                                    }
                                                }
                                            });
                                    });
                                    ui.label(
                                        RichText::new(
                                            "Cloud profiles strictly enforce HTTPS and verified certificates to official *.ncx.one endpoints.",
                                        )
                                        .size(11.5)
                                        .color(p.text_muted),
                                    );
                                }
                                ProfileKind::OnPrem {
                                    base_url,
                                    custom_ca_pem_path,
                                    allow_insecure_tls,
                                    auth_optional,
                                } => {
                                    ui.horizontal(|ui| {
                                        ui.label("On-Prem Orchestrator URL:");
                                        if ui
                                            .add(
                                                egui::TextEdit::singleline(base_url)
                                                    .desired_width(340.0),
                                            )
                                            .changed()
                                        {
                                            config_dirty = true;
                                        }
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label("Custom Root CA (PEM):");
                                        let ca_label = custom_ca_pem_path
                                            .as_ref()
                                            .map(|pb| pb.display().to_string())
                                            .unwrap_or_else(|| "(System Trust Store)".to_owned());
                                        ui.label(RichText::new(ca_label).monospace().size(11.5));
                                        if ui.button("Select PEM...").clicked()
                                            && let Some(file) = rfd::FileDialog::new()
                                                .add_filter("PEM Certificate", &["pem", "crt", "cer"])
                                                .pick_file()
                                        {
                                            *custom_ca_pem_path = Some(file);
                                            config_dirty = true;
                                        }
                                        if custom_ca_pem_path.is_some()
                                            && ui.button("Clear").clicked()
                                        {
                                            *custom_ca_pem_path = None;
                                            config_dirty = true;
                                        }
                                    });
                                    if ui
                                        .checkbox(
                                            auth_optional,
                                            "Allow unauthenticated LAN requests when no API key is stored",
                                        )
                                        .changed()
                                    {
                                        config_dirty = true;
                                    }
                                    if ui
                                        .checkbox(
                                            allow_insecure_tls,
                                            "Allow self-signed TLS certificates (On-Prem LAN only — prefer Custom Root CA)",
                                        )
                                        .changed()
                                    {
                                        config_dirty = true;
                                    }
                                    if *allow_insecure_tls {
                                        ui.label(
                                            RichText::new(
                                                "Warning: TLS certificate verification is disabled for this On-Prem profile. Only use on a trusted isolated LAN.",
                                            )
                                            .size(11.5)
                                            .color(p.warning),
                                        );
                                    }
                                }
                            }
                        }

                        ui.separator();

                        // OS Credential Manager API Key Entry
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("API Key (OS Credential Manager):").strong());
                            pill_badge(
                                ui,
                                if app.has_api_key {
                                    "Stored Securely in OS Vault"
                                } else {
                                    "Not Set"
                                },
                                p.bg_elevated,
                                if app.has_api_key { p.success } else { p.warning },
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut app.api_key_input)
                                    .password(true)
                                    .hint_text("sk-mf-... or sk-ncx-... (never written to config.json)")
                                    .desired_width(340.0),
                            );
                            if ui.button("Save Key to Vault").clicked()
                                && !app.api_key_input.trim().is_empty()
                            {
                                let key = SecretString::new(std::mem::take(&mut app.api_key_input));
                                app.send(UiCommand::SetProfileApiKey {
                                    profile_id: active_id,
                                    api_key: key,
                                });
                            }
                            if app.has_api_key && ui.button("Remove Key").clicked() {
                                app.send(UiCommand::ClearProfileApiKey(active_id));
                            }
                        });

                        ui.separator();

                        // Add New Profile Mini-Form
                        egui::CollapsingHeader::new("+ Add New Cloud or On-Prem Profile").show(
                            ui,
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.radio_value(
                                        &mut app.new_profile_is_on_prem,
                                        true,
                                        "On-Prem / LAN Orchestrator",
                                    );
                                    ui.radio_value(
                                        &mut app.new_profile_is_on_prem,
                                        false,
                                        "NCX Cloud Gateway",
                                    );
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Name:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_profile_name)
                                            .hint_text("e.g. Lab DGX Spark Cluster"),
                                    );
                                    ui.label("URL:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_profile_url)
                                            .desired_width(260.0),
                                    );
                                    if ui.button("Create & Activate").clicked()
                                        && !app.new_profile_name.trim().is_empty()
                                    {
                                        let id = Uuid::new_v4();
                                        let kind = if app.new_profile_is_on_prem {
                                            ProfileKind::OnPrem {
                                                base_url: app.new_profile_url.trim().to_owned(),
                                                custom_ca_pem_path: None,
                                                allow_insecure_tls: false,
                                                auth_optional: true,
                                            }
                                        } else {
                                            ProfileKind::Cloud {
                                                gateway_url: if app
                                                    .new_profile_url
                                                    .contains("ncx.one")
                                                {
                                                    app.new_profile_url.trim().to_owned()
                                                } else {
                                                    "https://api.ncx.one/v1".to_owned()
                                                },
                                            }
                                        };
                                        app.config.profiles.push(ConnectionProfile {
                                            id,
                                            name: std::mem::take(&mut app.new_profile_name),
                                            kind,
                                        });
                                        app.config.active_profile_id = id;
                                        config_dirty = true;
                                    }
                                });
                            },
                        );
                    });

                    ui.add_space(10.0);

                    // 3. NCX Inference & Privacy Shield Controls
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            RichText::new("NCX Inference & Privacy Shield")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(4.0);

                        ui.horizontal(|ui| {
                            ui.label("X-NCX-Privacy-Shield:");
                            egui::ComboBox::from_id_salt("settings_privacy_shield")
                                .selected_text(app.config.inference.privacy_shield.label())
                                .width(260.0)
                                .show_ui(ui, |ui| {
                                    for mode in [
                                        PrivacyShieldMode::Redact,
                                        PrivacyShieldMode::Strict,
                                        PrivacyShieldMode::Off,
                                    ] {
                                        if ui
                                            .selectable_value(
                                                &mut app.config.inference.privacy_shield,
                                                mode,
                                                mode.label(),
                                            )
                                            .changed()
                                        {
                                            config_dirty = true;
                                        }
                                    }
                                });
                        });
                        if app.config.inference.privacy_shield == PrivacyShieldMode::Off {
                            ui.label(
                                RichText::new(
                                    "Warning: Privacy Shield is OFF — raw prompts will bypass automatic PII & credential scrubbing on the NCX gateway.",
                                )
                                .size(11.5)
                                .color(p.danger),
                            );
                        }

                        ui.horizontal(|ui| {
                            ui.label("Routing Mode:");
                            egui::ComboBox::from_id_salt("settings_routing_mode")
                                .selected_text(&app.config.inference.routing_mode)
                                .width(200.0)
                                .show_ui(ui, |ui| {
                                    for rm in ROUTING_MODES {
                                        if ui
                                            .selectable_label(
                                                app.config.inference.routing_mode == *rm,
                                                *rm,
                                            )
                                            .clicked()
                                        {
                                            app.config.inference.routing_mode = (*rm).to_owned();
                                            config_dirty = true;
                                        }
                                    }
                                });
                            ui.label("VRAM Keep-Alive:");
                            if ui
                                .add(
                                    egui::TextEdit::singleline(&mut app.config.inference.keep_alive)
                                        .desired_width(70.0),
                                )
                                .changed()
                            {
                                config_dirty = true;
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label("Context Window (num_ctx):");
                            if ui
                                .add(
                                    egui::Slider::new(&mut app.config.inference.num_ctx, 4096..=131_072)
                                        .step_by(4096.0),
                                )
                                .changed()
                            {
                                config_dirty = true;
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label("Temperature:");
                            if ui
                                .add(egui::Slider::new(
                                    &mut app.config.inference.temperature,
                                    0.0..=2.0,
                                ))
                                .changed()
                            {
                                config_dirty = true;
                            }
                            ui.label("Max Tokens:");
                            if ui
                                .add(egui::Slider::new(
                                    &mut app.config.inference.max_tokens,
                                    256..=32_768,
                                ))
                                .changed()
                            {
                                config_dirty = true;
                            }
                        });

                        ui.horizontal(|ui| {
                            ui.label("Max Agent Steps / Turn:");
                            if ui
                                .add(egui::Slider::new(
                                    &mut app.config.inference.max_agent_steps,
                                    1..=30,
                                ))
                                .changed()
                            {
                                config_dirty = true;
                            }
                            ui.label("Command Timeout (s):");
                            if ui
                                .add(egui::Slider::new(
                                    &mut app.config.inference.command_timeout_secs,
                                    5..=300,
                                ))
                                .changed()
                            {
                                config_dirty = true;
                            }
                        });
                    });

                    ui.add_space(10.0);

                    // 4. Security & Tool Approval Policy
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            RichText::new("Security & Tool Execution Policy")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.horizontal(|ui| {
                            for pol in [
                                ApprovalPolicy::AutoReadAskMutate,
                                ApprovalPolicy::AskAlways,
                            ] {
                                if ui
                                    .radio_value(
                                        &mut app.config.approval_policy,
                                        pol,
                                        pol.label(),
                                    )
                                    .changed()
                                {
                                    config_dirty = true;
                                }
                            }
                        });
                        ui.label(
                            RichText::new(
                                "High-risk shell commands and writes to sensitive paths (.git/.env/keys) ALWAYS require explicit one-time user approval.",
                            )
                            .size(11.5)
                            .color(p.text_muted),
                        );
                    });

                    if config_dirty {
                        app.send(UiCommand::SaveConfig(Box::new(app.config.clone())));
                    }

                    ui.add_space(10.0);

                    // 5. About & Version Control Info
                    card_frame(&p).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("NCX-Agent v{}", ncx_core::APP_VERSION))
                                    .size(14.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            pill_badge(ui, "Pure Rust • Zero Unsafe", p.accent_soft, p.accent);
                        });
                        ui.label(
                            RichText::new(
                                "Semantic Versioning (SemVer 2.0) • Changelog: docs/CHANGE_LOG.md • Security Audit: docs/SECURITY_AUDIT.md",
                            )
                            .size(11.5)
                            .color(p.text_muted),
                        );
                    });
                });
        });
}
