use std::collections::BTreeMap;

use egui::{Color32, Frame, Margin, RichText, Ui};
use ncx_core::{
    McpServerConfig, McpServerState, McpTransportConfig, SecretString, UiCommand,
    ncx_official_mcp_preset,
};

use crate::app::{NcxAgentApp, parse_env_lines};
use crate::theme::{card_frame, pill_badge, status_dot};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    Frame::NONE
        .inner_margin(Margin::same(20))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Model Context Protocol (MCP) Servers")
                        .size(16.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let add_btn = egui::Button::new(
                        RichText::new("+ Add MCP Server").strong().color(Color32::WHITE),
                    )
                    .fill(p.accent);
                    if ui.add(add_btn).clicked() {
                        app.new_mcp.open = !app.new_mcp.open;
                    }
                    if ui.button("+ Official NCX MCP Preset").clicked() {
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

            ui.label(
                RichText::new(
                    "Supports JSON-RPC 2.0 stdio (direct executable spawn, never via shell) and Streamable HTTP/SSE transports. Servers require explicit Trust before connecting.",
                )
                .size(12.5)
                .color(p.text_secondary),
            );
            ui.add_space(10.0);

            egui::ScrollArea::vertical()
                .id_salt("mcp_scroll")
                .show(ui, |ui| {
                    // Add New Server Form
                    if app.new_mcp.open {
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                RichText::new("Configure New MCP Server")
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.label("Server Name:");
                                ui.add(
                                    egui::TextEdit::singleline(&mut app.new_mcp.name)
                                        .hint_text("e.g. filesystem, github, ncx-compute"),
                                );
                                ui.radio_value(&mut app.new_mcp.is_http, false, "stdio (Local)");
                                ui.radio_value(&mut app.new_mcp.is_http, true, "HTTP / SSE");
                            });

                            if !app.new_mcp.is_http {
                                ui.horizontal(|ui| {
                                    ui.label("Executable:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.command)
                                            .hint_text("e.g. ncx-mcp or python"),
                                    );
                                    ui.label("Args (comma-separated):");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.args_csv)
                                            .hint_text("e.g. -m, ncx_mcp_server"),
                                    );
                                });
                                ui.label(
                                    RichText::new(
                                        "Environment overrides (KEY=VALUE per line; use ${keyring:secret_name} to pull secrets from OS Credential Manager):",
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
                                    ui.label("Endpoint URL:");
                                    ui.add(
                                        egui::TextEdit::singleline(&mut app.new_mcp.url)
                                            .desired_width(320.0),
                                    );
                                    ui.label("Auth Vault Key (optional):");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut app.new_mcp.auth_vault_key,
                                        )
                                        .hint_text("e.g. mcp_token"),
                                    );
                                });
                            }

                            ui.horizontal(|ui| {
                                ui.checkbox(
                                    &mut app.new_mcp.trusted,
                                    "I trust this MCP server executable/endpoint",
                                );
                                ui.checkbox(
                                    &mut app.new_mcp.require_approval,
                                    "Require approval before calling tools",
                                );
                            });

                            ui.horizontal(|ui| {
                                if ui.button("Save Server").clicked()
                                    && !app.new_mcp.name.trim().is_empty()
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
                                    let mut list: Vec<McpServerConfig> = app
                                        .mcp_servers
                                        .iter()
                                        .map(|s| s.config.clone())
                                        .collect();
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
                                if ui.button("Cancel").clicked() {
                                    app.new_mcp.open = false;
                                }
                            });
                        });
                        ui.add_space(10.0);
                    }

                    // Vault Helper for MCP Secrets (`${keyring:<name>}`)
                    card_frame(&p).show(ui, |ui| {
                        ui.label(
                            RichText::new("MCP Credential Vault Helper (No Plaintext Secrets in mcp.json)")
                                .size(13.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.horizontal(|ui| {
                            ui.label("Key Name:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.mcp_vault_name_input)
                                    .desired_width(160.0),
                            );
                            ui.label("Secret:");
                            ui.add(
                                egui::TextEdit::singleline(&mut app.mcp_vault_secret_input)
                                    .password(true)
                                    .desired_width(220.0),
                            );
                            if ui.button("Store in OS Keychain").clicked()
                                && !app.mcp_vault_name_input.trim().is_empty()
                                && !app.mcp_vault_secret_input.trim().is_empty()
                            {
                                let secret =
                                    SecretString::new(std::mem::take(&mut app.mcp_vault_secret_input));
                                app.send(UiCommand::SetVaultSecret {
                                    account: app.mcp_vault_name_input.trim().to_owned(),
                                    secret,
                                });
                            }
                        });
                    });

                    ui.add_space(10.0);

                    if app.mcp_servers.is_empty() {
                        card_frame(&p).show(ui, |ui| {
                            ui.label(
                                RichText::new(
                                    "No MCP servers configured yet. Add the Official NCX MCP preset or any custom stdio/HTTP MCP server.",
                                )
                                .color(p.text_muted),
                            );
                        });
                    }

                    let mut connect_name = None;
                    let mut disconnect_name = None;
                    let mut remove_name = None;
                    let mut updated_configs: Option<Vec<McpServerConfig>> = None;

                    let all_configs: Vec<McpServerConfig> =
                        app.mcp_servers.iter().map(|s| s.config.clone()).collect();

                    for (idx, snap) in app.mcp_servers.iter().enumerate() {
                        card_frame(&p).show(ui, |ui| {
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
                                        .size(14.5)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                pill_badge(ui, state_text, p.bg_elevated, dot);
                                if !snap.config.trusted {
                                    pill_badge(ui, "Untrusted", p.bg_elevated, p.warning);
                                }
                                if snap.config.require_approval {
                                    pill_badge(ui, "Ask on Tool Call", p.bg_elevated, p.text_secondary);
                                }

                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Remove").clicked() {
                                            remove_name = Some(snap.config.name.clone());
                                        }
                                        if matches!(snap.state, McpServerState::Connected) {
                                            if ui.button("Disconnect").clicked() {
                                                disconnect_name = Some(snap.config.name.clone());
                                            }
                                        } else if snap.config.trusted {
                                            let btn = egui::Button::new(
                                                RichText::new("Connect")
                                                    .strong()
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(p.accent);
                                            if ui.add(btn).clicked() {
                                                connect_name = Some(snap.config.name.clone());
                                            }
                                        } else if ui.button("Trust Server").clicked() {
                                            let mut next = all_configs.clone();
                                            next[idx].trusted = true;
                                            updated_configs = Some(next);
                                        }
                                    },
                                );
                            });

                            let transport_desc = match &snap.config.transport {
                                McpTransportConfig::Stdio { command, args, .. } => {
                                    format!("stdio: {} {}", command, args.join(" "))
                                }
                                McpTransportConfig::Http { url, .. } => format!("http: {url}"),
                            };
                            ui.label(
                                RichText::new(transport_desc)
                                    .monospace()
                                    .size(11.5)
                                    .color(p.text_muted),
                            );

                            if let McpServerState::Error(err) = &snap.state {
                                ui.label(RichText::new(err).size(12.0).color(p.danger));
                            }

                            if !snap.tools.is_empty() {
                                egui::CollapsingHeader::new(format!(
                                    "Exposed Tools ({})",
                                    snap.tools.len()
                                ))
                                .id_salt(("mcp_tools", &snap.config.name))
                                .show(ui, |ui| {
                                    for t in &snap.tools {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&t.name)
                                                    .monospace()
                                                    .strong()
                                                    .size(12.0)
                                                    .color(p.accent),
                                            );
                                            if let Some(d) = &t.description {
                                                ui.label(
                                                    RichText::new(d)
                                                        .size(12.0)
                                                        .color(p.text_secondary),
                                                );
                                            }
                                        });
                                    }
                                });
                            }
                        });
                        ui.add_space(6.0);
                    }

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
                });
        });
}
