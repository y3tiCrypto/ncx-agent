use std::collections::BTreeMap;

use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use ncx_core::{
    McpServerConfig, McpServerState, McpTransportConfig, SecretString, ToastLevel, UiCommand,
    ncx_official_mcp_preset,
};

use crate::app::{NcxAgentApp, parse_env_lines};
use crate::icons::{Icon, paint_icon};
use crate::theme::{
    BTN_HEIGHT_MD, BTN_HEIGHT_SM, ButtonTone, full_width_card, hairline_divider, pill_badge,
    segmented_control, status_dot, styled_button,
};

const PAGE_MAX_WIDTH: f32 = 960.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    let mut connect_name = None;
    let mut disconnect_name = None;
    let mut remove_name = None;
    let mut attach_resource: Option<(String, String)> = None;
    let mut invoke_prompt: Option<(String, String)> = None;
    let mut updated_configs: Option<Vec<McpServerConfig>> = None;
    let mut trigger_install_ncx_sdk = false;
    let mut trigger_check_ncx_sdk = false;
    let mut copy_active_key_account: Option<String> = None;
    let mut copy_pip_cmd = false;

    egui::ScrollArea::vertical()
        .id_salt("mcp_scroll")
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

                    // Page Header Row (title + right-aligned actions on Row 1, wrapped subtitle below)
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Model Context Protocol (MCP) Servers")
                                .size(20.0)
                                .strong()
                                .color(p.text_primary),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let add_btn = styled_button(
                                &p,
                                if app.new_mcp.open {
                                    "Close Form"
                                } else {
                                    "+ Add Server"
                                },
                                ButtonTone::Primary,
                                136.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(add_btn).clicked() {
                                app.new_mcp.open = !app.new_mcp.open;
                            }

                            let preset_btn = styled_button(
                                &p,
                                "+ NCX MCP Preset",
                                ButtonTone::Secondary,
                                136.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(preset_btn).clicked() {
                                let base = app.status_snap.endpoint_url.to_string();
                                let mut list: Vec<McpServerConfig> =
                                    app.mcp_servers.iter().map(|s| s.config.clone()).collect();
                                if !list.iter().any(|s| s.name == "ncx-compute") {
                                    list.push(ncx_official_mcp_preset(&base));
                                    app.send(UiCommand::SaveMcpServers(list));
                                }
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Connect local (stdio) and remote (HTTP/SSE) tool servers with explicit Trust approval.",
                            )
                            .size(12.5)
                            .color(p.text_secondary),
                        )
                        .wrap(),
                    );

                    ui.add_space(16.0);

                    // Slide-open Add New Server Card
                    if app.new_mcp.open {
                        full_width_card(ui, &p, |ui| {
                            ui.horizontal(|ui| {
                                paint_icon(ui, Icon::Plug, 15.0, p.accent);
                                ui.label(
                                    RichText::new("Configure New MCP Server")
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
                                            &mut app.new_mcp.is_http,
                                            &[(false, "stdio (Local)"), (true, "HTTP / SSE")],
                                        );
                                    },
                                );
                            });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Server Name")
                                        .size(12.0)
                                        .color(p.text_secondary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.new_mcp.name)
                                        .hint_text("filesystem, github, ncx-compute")
                                        .desired_width(240.0),
                                );
                            });

                            ui.add_space(6.0);
                            if !app.new_mcp.is_http {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Executable")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.command)
                                            .hint_text("ncx-mcp or python")
                                            .desired_width(180.0),
                                    );
                                    ui.label(
                                        RichText::new("Args (CSV)")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.args_csv)
                                            .hint_text("-m, ncx_mcp_server")
                                            .desired_width(ui.available_width()),
                                    );
                                });
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(
                                        "Environment overrides (KEY=VALUE per line; use ${keyring:secret_name} for OS Credential Vault secrets):",
                                    )
                                    .size(11.5)
                                    .color(p.text_muted),
                                );
                                ui.add(
                                    egui::TextEdit::multiline(&mut app.new_mcp.env_lines)
                                        .desired_rows(3)
                                        .desired_width(ui.available_width()),
                                );
                            } else {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("Endpoint URL")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.url)
                                            .desired_width(340.0),
                                    );
                                    ui.label(
                                        RichText::new("Vault Key")
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.auth_vault_key)
                                            .hint_text("optional")
                                            .desired_width(ui.available_width()),
                                    );
                                });
                            }

                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut app.new_mcp.trusted,
                                    "I trust this MCP executable / endpoint",
                                );
                                ui.checkbox(
                                    &mut app.new_mcp.require_approval,
                                    "Require user approval before calling tools",
                                );
                            });

                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let save_btn = styled_button(
                                    &p,
                                    "Save Server",
                                    ButtonTone::Primary,
                                    112.0,
                                    BTN_HEIGHT_MD,
                                );
                                if ui.add(save_btn).clicked() && !app.new_mcp.name.trim().is_empty()
                                {
                                    let transport = if app.new_mcp.is_http {
                                        McpTransportConfig::Http {
                                            url: app.new_mcp.url.trim().to_owned(),
                                            headers: BTreeMap::new(),
                                            auth_vault_key: if app
                                                .new_mcp
                                                .auth_vault_key
                                                .trim()
                                                .is_empty()
                                            {
                                                None
                                            } else {
                                                Some(app.new_mcp.auth_vault_key.trim().to_owned())
                                            },
                                        }
                                    } else {
                                        let args: Vec<String> = app
                                            .new_mcp
                                            .args_csv
                                            .split(',')
                                            .map(|s| s.trim().to_owned())
                                            .filter(|s| !s.is_empty())
                                            .collect();
                                        McpTransportConfig::Stdio {
                                            command: app.new_mcp.command.trim().to_owned(),
                                            args,
                                            env: parse_env_lines(&app.new_mcp.env_lines),
                                        }
                                    };
                                    let mut list: Vec<McpServerConfig> =
                                        app.mcp_servers.iter().map(|s| s.config.clone()).collect();
                                    let cfg = McpServerConfig {
                                        name: app.new_mcp.name.trim().to_owned(),
                                        enabled: true,
                                        trusted: app.new_mcp.trusted,
                                        require_approval: app.new_mcp.require_approval,
                                        transport,
                                    };
                                    list.retain(|s| s.name != cfg.name);
                                    list.push(cfg);
                                    app.send(UiCommand::SaveMcpServers(list));
                                    app.new_mcp = Default::default();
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
                                    app.new_mcp.open = false;
                                }
                            });
                        });
                        ui.add_space(14.0);
                    }

                    // OS Credential Vault Helper Card
                    full_width_card(ui, &p, |ui| {
                        ui.horizontal(|ui| {
                            paint_icon(ui, Icon::Shield, 14.0, p.success);
                            ui.label(
                                RichText::new("MCP Credential Vault Helper")
                                    .size(13.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new("Reference secrets via ${keyring:<key_name>} in mcp.json")
                                    .size(12.0)
                                    .color(p.text_muted),
                            );
                        });
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Key Name").size(12.0).color(p.text_secondary));
                            ui.add(
                                egui::TextEdit::singleline(&mut app.mcp_vault_name_input)
                                    .desired_width(165.0),
                            );
                            ui.label(RichText::new("Secret").size(12.0).color(p.text_secondary));
                            let btn_reserve = if app.has_api_key { 316.0 } else { 160.0 };
                            let sec_w = (ui.available_width() - btn_reserve).max(120.0);
                            ui.add(
                                egui::TextEdit::singleline(&mut app.mcp_vault_secret_input)
                                    .password(true)
                                    .hint_text("Stored only in OS Keychain")
                                    .desired_width(sec_w),
                            );
                            let store_btn = styled_button(
                                &p,
                                "Store in Vault",
                                ButtonTone::Secondary,
                                144.0,
                                BTN_HEIGHT_MD,
                            );
                            if ui.add(store_btn).clicked()
                                && !app.mcp_vault_name_input.trim().is_empty()
                                && !app.mcp_vault_secret_input.trim().is_empty()
                            {
                                let secret = SecretString::new(std::mem::take(
                                    &mut app.mcp_vault_secret_input,
                                ));
                                app.send(UiCommand::SetVaultSecret {
                                    account: app.mcp_vault_name_input.trim().to_owned(),
                                    secret,
                                });
                            }
                            if app.has_api_key {
                                let use_key_btn = styled_button(
                                    &p,
                                    "Use Active NCX Key",
                                    ButtonTone::AccentSoft,
                                    144.0,
                                    BTN_HEIGHT_MD,
                                );
                                if ui
                                    .add(use_key_btn)
                                    .on_hover_text(
                                        "Copies the active NCX profile API key into this OS MCP Vault key name",
                                    )
                                    .clicked()
                                    && !app.mcp_vault_name_input.trim().is_empty()
                                {
                                    copy_active_key_account =
                                        Some(app.mcp_vault_name_input.trim().to_owned());
                                }
                            }
                        });
                    });

                    ui.add_space(12.0);

                    // Official NCX-SDK (`ncx-mcp`) Version & Update Status Strip
                    full_width_card(ui, &p, |ui| {
                        ui.horizontal(|ui| {
                            let left_w = (ui.available_width() - 280.0).max(200.0);
                            ui.vertical(|ui| {
                                ui.set_max_width(left_w);
                                ui.horizontal_wrapped(|ui| {
                                    paint_icon(ui, Icon::Plug, 14.0, p.accent);
                                    ui.label(
                                        RichText::new("NCX-SDK (ncx-mcp)")
                                            .size(13.5)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    match &app.ncx_sdk_status {
                                        Some(st) => {
                                            if let Some(inst) = &st.installed_version {
                                                pill_badge(
                                                    ui,
                                                    &format!("v{inst}"),
                                                    p.bg_elevated,
                                                    p.text_primary,
                                                );
                                            } else if app.ncx_mcp_installed {
                                                pill_badge(
                                                    ui,
                                                    "Installed",
                                                    p.bg_elevated,
                                                    p.success,
                                                );
                                            } else {
                                                pill_badge(
                                                    ui,
                                                    "Not Installed",
                                                    p.bg_elevated,
                                                    p.warning,
                                                );
                                            }
                                            if st.update_available
                                                && let Some(lat) = &st.latest_version
                                            {
                                                pill_badge(
                                                    ui,
                                                    &format!("Update v{lat} available"),
                                                    p.accent_card_bg,
                                                    p.accent,
                                                );
                                            } else if st.checked_online
                                                && st.installed_version.is_some()
                                                && st.error.is_none()
                                            {
                                                pill_badge(
                                                    ui,
                                                    "Up to date",
                                                    p.bg_elevated,
                                                    p.success,
                                                );
                                            }
                                        }
                                        None => {
                                            if app.ncx_mcp_installed {
                                                pill_badge(
                                                    ui,
                                                    "Installed",
                                                    p.bg_elevated,
                                                    p.success,
                                                );
                                            } else {
                                                pill_badge(
                                                    ui,
                                                    "Not Detected",
                                                    p.bg_elevated,
                                                    p.text_muted,
                                                );
                                            }
                                        }
                                    }
                                });
                                let detail_text = match &app.ncx_sdk_status {
                                    Some(st) if st.error.is_some() => format!(
                                        "Update check warning: {}",
                                        st.error.as_deref().unwrap_or("")
                                    ),
                                    Some(st) if !app.status_snap.is_cloud && !st.checked_online => {
                                        "On-Prem profile active: local version detected offline (PyPI checks disabled)."
                                            .to_owned()
                                    }
                                    Some(st) if st.update_available => format!(
                                        "A newer ncx-sdk release (v{}) is available on PyPI. Click Update to upgrade and reconnect ncx-compute.",
                                        st.latest_version.as_deref().unwrap_or("")
                                    ),
                                    _ => {
                                        "Powers the official ncx-compute MCP server (GPU rentals, S3 routing, hardware telemetry, and NCX batch APIs)."
                                            .to_owned()
                                    }
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(detail_text)
                                            .size(11.5)
                                            .color(p.text_secondary),
                                    )
                                    .wrap(),
                                );
                            });

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let needs_upgrade = app
                                        .ncx_sdk_status
                                        .as_ref()
                                        .is_some_and(|s| s.update_available);
                                    let install_label = if app.installing_ncx_mcp {
                                        "Updating..."
                                    } else if needs_upgrade {
                                        "Update ncx-sdk"
                                    } else if app.ncx_mcp_installed {
                                        "Reinstall SDK"
                                    } else {
                                        "Install ncx-sdk"
                                    };
                                    let install_tone = if needs_upgrade || !app.ncx_mcp_installed {
                                        ButtonTone::Primary
                                    } else {
                                        ButtonTone::Secondary
                                    };
                                    if ui
                                        .add_enabled(
                                            !app.installing_ncx_mcp,
                                            styled_button(
                                                &p,
                                                install_label,
                                                install_tone,
                                                124.0,
                                                BTN_HEIGHT_SM,
                                            ),
                                        )
                                        .clicked()
                                    {
                                        trigger_install_ncx_sdk = true;
                                    }

                                    let check_label = if app.checking_ncx_sdk_update {
                                        "Checking..."
                                    } else {
                                        "Check Updates"
                                    };
                                    if ui
                                        .add_enabled(
                                            !app.checking_ncx_sdk_update,
                                            styled_button(
                                                &p,
                                                check_label,
                                                ButtonTone::Secondary,
                                                124.0,
                                                BTN_HEIGHT_SM,
                                            ),
                                        )
                                        .on_hover_text(if app.status_snap.is_cloud {
                                            "Check locally installed ncx-sdk version against PyPI"
                                        } else {
                                            "Re-detect locally installed ncx-sdk version (zero outbound traffic on On-Prem)"
                                        })
                                        .clicked()
                                    {
                                        trigger_check_ncx_sdk = true;
                                    }
                                },
                            );
                        });
                    });

                    ui.add_space(14.0);

                    // Configured MCP Servers List
                    if app.mcp_servers.is_empty() {
                        full_width_card(ui, &p, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(14.0);
                                paint_icon(ui, Icon::Plug, 24.0, p.text_muted);
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("No MCP servers configured yet")
                                        .size(14.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.label(
                                    RichText::new(
                                        "Click '+ NCX MCP Preset' or '+ Add Server' to attach external tools over stdio or HTTP/SSE.",
                                    )
                                    .size(12.5)
                                    .color(p.text_muted),
                                );
                                ui.add_space(14.0);
                            });
                        });
                    } else {
                        let all_configs: Vec<McpServerConfig> =
                            app.mcp_servers.iter().map(|s| s.config.clone()).collect();

                        full_width_card(ui, &p, |ui| {
                            for (idx, snap) in app.mcp_servers.iter().enumerate() {
                                if idx > 0 {
                                    ui.add_space(10.0);
                                    hairline_divider(ui, &p);
                                    ui.add_space(10.0);
                                }
                                let (dot, state_text) = match &snap.state {
                                    McpServerState::Connected => (p.success, "Connected"),
                                    McpServerState::Connecting => (p.accent, "Connecting..."),
                                    McpServerState::Disconnected => (p.text_muted, "Disconnected"),
                                    McpServerState::Error(_) => (p.danger, "Error"),
                                };
                                ui.horizontal(|ui| {
                                    status_dot(ui, dot);
                                    ui.label(
                                        RichText::new(&snap.config.name)
                                            .size(14.0)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    pill_badge(ui, state_text, p.bg_elevated, dot);
                                    if !snap.config.trusted {
                                        pill_badge(ui, "Untrusted", p.bg_elevated, p.warning);
                                    }
                                    if snap.config.require_approval {
                                        pill_badge(
                                            ui,
                                            "Ask on Call",
                                            p.bg_elevated,
                                            p.text_secondary,
                                        );
                                    }

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let rm_btn = styled_button(
                                                &p,
                                                "Remove",
                                                ButtonTone::Danger,
                                                96.0,
                                                BTN_HEIGHT_SM,
                                            );
                                            if ui.add(rm_btn).clicked() {
                                                remove_name = Some(snap.config.name.clone());
                                            }

                                            if matches!(snap.state, McpServerState::Connected) {
                                                if ui
                                                    .add(styled_button(
                                                        &p,
                                                        "Disconnect",
                                                        ButtonTone::Secondary,
                                                        96.0,
                                                        BTN_HEIGHT_SM,
                                                    ))
                                                    .clicked()
                                                {
                                                    disconnect_name =
                                                        Some(snap.config.name.clone());
                                                }
                                            } else if snap.config.trusted {
                                                let btn = styled_button(
                                                    &p,
                                                    "Connect",
                                                    ButtonTone::Primary,
                                                    96.0,
                                                    BTN_HEIGHT_SM,
                                                );
                                                if ui.add(btn).clicked() {
                                                    connect_name = Some(snap.config.name.clone());
                                                }
                                            } else {
                                                let btn = styled_button(
                                                    &p,
                                                    "Trust Server",
                                                    ButtonTone::WarningSolid,
                                                    96.0,
                                                    BTN_HEIGHT_SM,
                                                );
                                                if ui.add(btn).clicked() {
                                                    let mut next = all_configs.clone();
                                                    next[idx].trusted = true;
                                                    updated_configs = Some(next);
                                                }
                                            }
                                        },
                                    );
                                });

                                ui.add_space(3.0);
                                let transport_desc = match &snap.config.transport {
                                    McpTransportConfig::Stdio { command, args, .. } => {
                                        format!("stdio  {} {}", command, args.join(" "))
                                    }
                                    McpTransportConfig::Http { url, .. } => {
                                        format!("http   {url}")
                                    }
                                };
                                ui.label(
                                    RichText::new(transport_desc)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_muted),
                                );

                                if let McpServerState::Error(err) = &snap.state {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new(err).size(12.0).color(p.danger));
                                }

                                let is_ncx_mcp = matches!(
                                    &snap.config.transport,
                                    McpTransportConfig::Stdio { command, .. }
                                    if command.trim().eq_ignore_ascii_case("ncx-mcp")
                                        || command.trim().eq_ignore_ascii_case("ncx-mcp.exe")
                                );
                                let err_missing_bin = matches!(
                                    &snap.state,
                                    McpServerState::Error(err)
                                    if err.to_ascii_lowercase().contains("not installed")
                                        || err.to_ascii_lowercase().contains("program not found")
                                );
                                let err_missing_vault = matches!(
                                    &snap.state,
                                    McpServerState::Error(err)
                                    if err.to_ascii_lowercase().contains("vault key")
                                        || err.to_ascii_lowercase().contains("not set in the mcp vault")
                                );

                                if is_ncx_mcp
                                    && !matches!(snap.state, McpServerState::Connected)
                                    && (!app.ncx_mcp_installed || err_missing_bin || err_missing_vault)
                                {
                                    ui.add_space(8.0);
                                    Frame::NONE
                                        .fill(p.bg_canvas)
                                        .stroke(Stroke::new(1.0, p.border_subtle))
                                        .corner_radius(CornerRadius::same(8))
                                        .inner_margin(Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                if !app.ncx_mcp_installed || err_missing_bin {
                                                    ui.label(
                                                        RichText::new(
                                                            "Requires the official NCX SDK (`pip install ncx-sdk`).",
                                                        )
                                                        .size(12.0)
                                                        .color(p.text_secondary),
                                                    );
                                                    let install_btn = styled_button(
                                                        &p,
                                                        if app.installing_ncx_mcp {
                                                            "Installing ncx-sdk..."
                                                        } else {
                                                            "Install ncx-sdk"
                                                        },
                                                        ButtonTone::Primary,
                                                        136.0,
                                                        BTN_HEIGHT_SM,
                                                    );
                                                    if ui
                                                        .add_enabled(
                                                            !app.installing_ncx_mcp,
                                                            install_btn,
                                                        )
                                                        .clicked()
                                                    {
                                                        trigger_install_ncx_sdk = true;
                                                    }
                                                    let copy_btn = styled_button(
                                                        &p,
                                                        "Copy pip command",
                                                        ButtonTone::Secondary,
                                                        136.0,
                                                        BTN_HEIGHT_SM,
                                                    );
                                                    if ui.add(copy_btn).clicked() {
                                                        copy_pip_cmd = true;
                                                    }
                                                }
                                                if err_missing_vault && app.has_api_key {
                                                    let key_btn = styled_button(
                                                        &p,
                                                        "Use Active NCX Key",
                                                        ButtonTone::Primary,
                                                        136.0,
                                                        BTN_HEIGHT_SM,
                                                    );
                                                    if ui.add(key_btn).clicked() {
                                                        copy_active_key_account =
                                                            Some("mcp_ncx_api_key".to_owned());
                                                    }
                                                }
                                            });
                                        });
                                }

                                if !snap.tools.is_empty() {
                                    ui.add_space(4.0);
                                    let tools_outer_w = ui.available_width();
                                    egui::CollapsingHeader::new(
                                        RichText::new(format!(
                                            "Exposed Tools ({})",
                                            snap.tools.len()
                                        ))
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    )
                                    .id_salt(("mcp_tools", &snap.config.name))
                                    .show(ui, |ui| {
                                        let box_w = (tools_outer_w - 28.0).max(200.0);
                                        Frame::NONE
                                            .fill(p.bg_code)
                                            .stroke(Stroke::new(1.0, p.border_subtle))
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::same(10))
                                            .show(ui, |ui| {
                                                let inner_w = (box_w - 20.0).max(180.0);
                                                ui.set_width(inner_w);
                                                ui.set_max_width(inner_w);
                                                for (t_idx, t) in snap.tools.iter().enumerate() {
                                                    if t_idx > 0 {
                                                        ui.add_space(5.0);
                                                        hairline_divider(ui, &p);
                                                        ui.add_space(5.0);
                                                    }
                                                    ui.vertical(|ui| {
                                                        ui.set_width(inner_w);
                                                        ui.set_max_width(inner_w);
                                                        ui.spacing_mut().item_spacing.y = 2.0;
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(&t.name)
                                                                    .monospace()
                                                                    .strong()
                                                                    .size(12.0)
                                                                    .color(p.accent),
                                                            )
                                                            .wrap(),
                                                        );
                                                        if let Some(d) = &t.description {
                                                            let clean_desc = d.trim();
                                                            if !clean_desc.is_empty() {
                                                                ui.add(
                                                                    egui::Label::new(
                                                                        RichText::new(clean_desc)
                                                                            .size(11.5)
                                                                            .color(p.text_secondary),
                                                                    )
                                                                    .wrap(),
                                                                );
                                                            }
                                                        }
                                                    });
                                                }
                                            });
                                    });
                                }

                                if !snap.resources.is_empty() {
                                    ui.add_space(4.0);
                                    egui::CollapsingHeader::new(
                                        RichText::new(format!(
                                            "Exposed Resources ({})",
                                            snap.resources.len()
                                        ))
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    )
                                    .id_salt(("mcp_res", &snap.config.name))
                                    .show(ui, |ui| {
                                        for r in &snap.resources {
                                            ui.horizontal(|ui| {
                                                let lbl_w = (ui.available_width() - 124.0).max(120.0);
                                                ui.vertical(|ui| {
                                                    ui.set_max_width(lbl_w);
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&r.uri)
                                                                .monospace()
                                                                .size(11.5)
                                                                .color(p.accent),
                                                        )
                                                        .wrap(),
                                                    );
                                                });
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(styled_button(
                                                                &p,
                                                                "Attach to Chat",
                                                                ButtonTone::Secondary,
                                                                108.0,
                                                                BTN_HEIGHT_SM,
                                                            ))
                                                            .clicked()
                                                        {
                                                            attach_resource = Some((
                                                                snap.config.name.clone(),
                                                                r.uri.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            });
                                        }
                                    });
                                }

                                if !snap.prompts.is_empty() {
                                    ui.add_space(4.0);
                                    egui::CollapsingHeader::new(
                                        RichText::new(format!(
                                            "Exposed Prompts ({})",
                                            snap.prompts.len()
                                        ))
                                        .size(12.0)
                                        .color(p.text_secondary),
                                    )
                                    .id_salt(("mcp_prompts", &snap.config.name))
                                    .show(ui, |ui| {
                                        for (idx, pr) in snap.prompts.iter().enumerate() {
                                            if idx > 0 {
                                                ui.add_space(4.0);
                                            }
                                            ui.horizontal(|ui| {
                                                let lbl_w = (ui.available_width() - 124.0).max(140.0);
                                                ui.vertical(|ui| {
                                                    ui.set_max_width(lbl_w);
                                                    ui.spacing_mut().item_spacing.y = 2.0;
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&pr.name)
                                                                .monospace()
                                                                .size(11.5)
                                                                .color(p.success),
                                                        )
                                                        .wrap(),
                                                    );
                                                    if let Some(desc) = &pr.description
                                                        && !desc.trim().is_empty()
                                                    {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(desc)
                                                                    .size(11.0)
                                                                    .color(p.text_muted),
                                                            )
                                                            .wrap(),
                                                        );
                                                    }
                                                });
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if ui
                                                            .add(styled_button(
                                                                &p,
                                                                "Use in Chat",
                                                                ButtonTone::Secondary,
                                                                108.0,
                                                                BTN_HEIGHT_SM,
                                                            ))
                                                            .clicked()
                                                        {
                                                            invoke_prompt = Some((
                                                                snap.config.name.clone(),
                                                                pr.name.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            });
                                        }
                                    });
                                }
                            }
                        });
                    }

                    ui.add_space(28.0);
                });
            });
        });

    if let Some(cfgs) = updated_configs {
        app.send(UiCommand::SaveMcpServers(cfgs));
    }
    if let Some(name) = connect_name {
        app.send(UiCommand::ConnectMcpServer(name));
    }
    if let Some(name) = disconnect_name {
        app.send(UiCommand::DisconnectMcpServer(name));
    }
    if let Some(name) = remove_name {
        app.send(UiCommand::RemoveMcpServer(name));
    }
    if let Some((server, uri)) = attach_resource {
        app.active_tab = crate::app::ActiveTab::Chat;
        app.send(UiCommand::AttachMcpResource { server, uri });
    }
    if trigger_install_ncx_sdk && !app.installing_ncx_mcp {
        app.installing_ncx_mcp = true;
        app.send(UiCommand::InstallNcxMcpSdk);
    }
    if trigger_check_ncx_sdk && !app.checking_ncx_sdk_update {
        app.checking_ncx_sdk_update = true;
        app.send(UiCommand::CheckNcxSdkUpdate);
    }
    if let Some(account) = copy_active_key_account {
        app.send(UiCommand::CopyActiveKeyToMcpVault { account });
    }
    if copy_pip_cmd {
        ui.ctx().copy_text("pip install ncx-sdk".to_owned());
        app.push_toast(
            ToastLevel::Info,
            "Copied `pip install ncx-sdk` to clipboard.",
        );
    }
    if let Some((server, prompt_name)) = invoke_prompt {
        app.active_tab = crate::app::ActiveTab::Chat;
        app.send(UiCommand::InvokeMcpPrompt {
            server,
            prompt_name,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ncx_core::{McpServerSnapshot, McpToolDef};

    #[test]
    fn expanded_mcp_tools_wrap_vertically_without_widening_card() {
        let ctx = egui::Context::default();
        let mut app = NcxAgentApp::new_for_test(&ctx);
        app.mcp_servers = vec![McpServerSnapshot {
            config: McpServerConfig {
                name: "ncx-compute".to_owned(),
                enabled: true,
                trusted: true,
                require_approval: true,
                transport: McpTransportConfig::Stdio {
                    command: "ncx-mcp".to_owned(),
                    args: Vec::new(),
                    env: BTreeMap::new(),
                },
            },
            state: McpServerState::Connected,
            tools: vec![McpToolDef {
                name: "ncx_get_bmc_telemetry".to_owned(),
                description: Some(
                    "Retrieve strictly read-only Redfish BMC Bridge hardware telemetry (AC wattage, GPU core/mem temps, fan RPMs, chassis/BIOS) across all bound NCX Sovereign compute rigs and farms with full diagnostics output."
                        .to_owned(),
                ),
                input_schema: serde_json::json!({"type": "object"}),
            }],
            resources: Vec::new(),
            prompts: Vec::new(),
        }];

        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1040.0, 760.0));
        // Pre-open the collapsing header so Exposed Tools renders expanded on pass 1.
        let mut max_content_width = 0.0f32;
        for _ in 0..2 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let id = ui.make_persistent_id(("mcp_tools", "ncx-compute"));
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        ui.ctx(),
                        id,
                        true,
                    )
                    .set_open(true);
                    show(&mut app, ui);
                    max_content_width = ui.min_rect().width();
                });
            });
            out.textures_delta.clear();
        }
        assert!(
            max_content_width <= screen.width() + 2.0,
            "Expanded MCP Exposed Tools pushed container wider than viewport: {max_content_width} > {}",
            screen.width()
        );
    }
}
