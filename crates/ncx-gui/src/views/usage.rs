use egui::{Color32, Frame, Margin, RichText, Ui};
use egui_plot::{Legend, Line, Plot, PlotPoints};
use ncx_core::{UiCommand, UsageQuery};

use crate::app::NcxAgentApp;
use crate::theme::{card_frame, format_tokens_short, pill_badge, status_dot};

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;

    Frame::NONE.inner_margin(Margin::same(20)).show(ui, |ui| {
        egui::ScrollArea::vertical()
            .id_salt("usage_dashboard_scroll")
            .show(ui, |ui| {
                // Section 1: Account Usage Metering (GET /v1/usage)
                card_frame(&p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("NCX Account Usage & Metering (GET /v1/usage)")
                                .size(15.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Fetch 30 UTC Days").clicked() {
                                app.usage_ui.days_choice = 30;
                                app.usage_ui.loading_usage = true;
                                app.send(UiCommand::FetchUsage(UsageQuery::Days(30)));
                            }
                            if ui.button("Fetch 7 UTC Days").clicked() {
                                app.usage_ui.days_choice = 7;
                                app.usage_ui.loading_usage = true;
                                app.send(UiCommand::FetchUsage(UsageQuery::Days(7)));
                            }
                        });
                    });

                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Exact UTC Month (YYYY-MM):");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.usage_ui.month_input)
                                .desired_width(90.0),
                        );
                        if ui.button("Reconcile Month").clicked() {
                            app.usage_ui.loading_usage = true;
                            app.send(UiCommand::FetchUsage(UsageQuery::Month(
                                app.usage_ui.month_input.trim().to_owned(),
                            )));
                        }

                        ui.separator();
                        ui.label("Range:");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.usage_ui.from_input)
                                .desired_width(96.0),
                        );
                        ui.label("→");
                        ui.add(
                            egui::TextEdit::singleline(&mut app.usage_ui.to_input)
                                .desired_width(96.0),
                        );
                        if ui.button("Query Range").clicked() {
                            app.usage_ui.loading_usage = true;
                            app.send(UiCommand::FetchUsage(UsageQuery::Range {
                                from: app.usage_ui.from_input.trim().to_owned(),
                                to: app.usage_ui.to_input.trim().to_owned(),
                            }));
                        }
                    });

                    ui.add_space(8.0);
                    if app.usage_ui.loading_usage {
                        ui.label(
                            RichText::new("Fetching live usage from NCX API...").color(p.accent),
                        );
                    } else if let Some(res) = &app.usage_ui.report {
                        match res {
                            Ok(rep) => {
                                ui.horizontal_wrapped(|ui| {
                                    kpi_tile(ui, &p, "Period", &rep.period_label, p.accent);
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Wallet Balance",
                                        &rep.balance_usd
                                            .map(|v| format!("${v:.2}"))
                                            .unwrap_or_else(|| "-".to_owned()),
                                        p.success,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Total Tokens",
                                        &rep.total_tokens
                                            .map(format_tokens_short)
                                            .unwrap_or_else(|| "-".to_owned()),
                                        p.text_primary,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Period Spend",
                                        &rep.total_cost_usd
                                            .map(|v| format!("${v:.4}"))
                                            .unwrap_or_else(|| "-".to_owned()),
                                        p.warning,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Rig Scope",
                                        rep.rig_scope.as_deref().unwrap_or("-"),
                                        p.accent,
                                    );
                                });

                                if !rep.daily_rows.is_empty() {
                                    ui.add_space(8.0);
                                    egui::Grid::new("usage_daily_grid")
                                        .striped(true)
                                        .spacing([20.0, 4.0])
                                        .show(ui, |ui| {
                                            ui.strong("UTC Date");
                                            ui.strong("Tokens");
                                            ui.strong("Spend (USD)");
                                            ui.strong("Requests");
                                            ui.end_row();
                                            for row in &rep.daily_rows {
                                                ui.label(&row.date);
                                                ui.label(format_tokens_short(row.tokens));
                                                ui.label(format!("${:.4}", row.cost_usd));
                                                ui.label(row.requests.to_string());
                                                ui.end_row();
                                            }
                                        });
                                }

                                ui.add_space(6.0);
                                egui::CollapsingHeader::new("Raw /v1/usage JSON Response").show(
                                    ui,
                                    |ui| {
                                        let pretty = serde_json::to_string_pretty(&rep.raw)
                                            .unwrap_or_default();
                                        ui.label(
                                            RichText::new(pretty)
                                                .monospace()
                                                .size(11.5)
                                                .color(p.text_secondary),
                                        );
                                    },
                                );
                            }
                            Err(err) => {
                                ui.label(RichText::new(err).color(p.warning));
                            }
                        }
                    } else {
                        ui.label(
                            RichText::new(
                                "Click a period button above to pull live usage from NCX API.",
                            )
                            .color(p.text_muted),
                        );
                    }
                });

                ui.add_space(10.0);

                // Section 2: Per-Call Billing Receipt Verifier (GET /v1/usage?request_id=...)
                card_frame(&p).show(ui, |ui| {
                    ui.label(
                        RichText::new(
                            "Single-Call Billing Receipt Verifier (GET /v1/usage?request_id=...)",
                        )
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                    );
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut app.usage_ui.receipt_input)
                                .hint_text(
                                    "Enter X-Request-Id, chatcmpl-swarm-..., or receipt_hash",
                                )
                                .desired_width(360.0),
                        );
                        let verify_btn = egui::Button::new(
                            RichText::new("Verify Receipt")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(p.accent);
                        if ui.add(verify_btn).clicked()
                            && !app.usage_ui.receipt_input.trim().is_empty()
                        {
                            app.usage_ui.loading_receipt = true;
                            app.send(UiCommand::LookupReceipt(
                                app.usage_ui.receipt_input.trim().to_owned(),
                            ));
                        }
                    });
                    if app.usage_ui.loading_receipt {
                        ui.label(RichText::new("Verifying receipt...").color(p.accent));
                    } else if let Some(res) = &app.usage_ui.receipt {
                        match res {
                            Ok(rec) => {
                                ui.horizontal_wrapped(|ui| {
                                    pill_badge(
                                        ui,
                                        if rec.billed {
                                            "BILLED"
                                        } else {
                                            "NOT BILLED ($0.00)"
                                        },
                                        p.bg_elevated,
                                        if rec.billed { p.success } else { p.warning },
                                    );
                                    if let Some(m) = &rec.model {
                                        ui.label(format!("Model: {m}"));
                                    }
                                    if let Some(t) = rec.total_tokens {
                                        ui.label(format!("Tokens: {t}"));
                                    }
                                    if let Some(c) = rec.cost_usd {
                                        ui.label(format!("Cost: ${c:.4}"));
                                    }
                                });
                            }
                            Err(e) => {
                                ui.label(RichText::new(e).color(p.danger));
                            }
                        }
                    }
                });

                ui.add_space(10.0);

                // Section 3: Ecosystem Telemetry Charts (GET /v1/stats/metrics)
                card_frame(&p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("NCX Fleet Telemetry & Graphs (GET /v1/stats/metrics)")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            for ts in ["30d", "7d", "24h"] {
                                if ui.button(ts).clicked() {
                                    app.usage_ui.stats_timespan = ts.to_owned();
                                    app.usage_ui.loading_stats = true;
                                    app.send(UiCommand::FetchStatsMetrics(ts.to_owned()));
                                }
                            }
                        });
                    });

                    if app.usage_ui.loading_stats {
                        ui.label(RichText::new("Loading telemetry metrics...").color(p.accent));
                    } else if let Some(res) = &app.usage_ui.stats {
                        match res {
                            Ok(metrics) => {
                                let s = &metrics.summary;
                                ui.horizontal_wrapped(|ui| {
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Online Nodes",
                                        &format!("{}/{}", s.online_nodes, s.total_compute_nodes),
                                        p.success,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Active Units",
                                        &s.total_active_units.to_string(),
                                        p.accent,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "TFLOPS Capacity",
                                        &format!("{:.1}", s.total_tflops_capacity),
                                        p.text_primary,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "24h Inferences",
                                        &s.total_inferences_24h.to_string(),
                                        p.accent,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Avg GPU Temp",
                                        &format!("{:.1}°C", s.avg_gpu_temperature_c),
                                        p.warning,
                                    );
                                    kpi_tile(
                                        ui,
                                        &p,
                                        "Avg Power",
                                        &format!("{:.0}W", s.avg_power_draw_w),
                                        p.text_secondary,
                                    );
                                });

                                for (key, chart) in &metrics.charts {
                                    if chart.datasets.is_empty() {
                                        continue;
                                    }
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new(&chart.title)
                                            .strong()
                                            .color(p.text_secondary),
                                    );
                                    Plot::new(format!("ncx_plot_{key}"))
                                        .height(180.0)
                                        .legend(Legend::default())
                                        .show(ui, |plot_ui| {
                                            for ds in &chart.datasets {
                                                let pts: PlotPoints<'_> = ds
                                                    .data
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(i, y)| [i as f64, *y])
                                                    .collect();
                                                plot_ui.line(Line::new(&ds.name, pts));
                                            }
                                        });
                                }
                            }
                            Err(err) => {
                                ui.label(RichText::new(err).color(p.warning));
                            }
                        }
                    }
                });

                ui.add_space(10.0);

                // Section 4: Gateway & Fleet Operational Status (GET /api/v1/status)
                card_frame(&p).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Platform Operational Status (GET /api/v1/status)")
                                .size(14.5)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Refresh Status").clicked() {
                                app.usage_ui.loading_status = true;
                                app.send(UiCommand::FetchPlatformStatus);
                            }
                        });
                    });
                    if app.usage_ui.loading_status {
                        ui.label(RichText::new("Checking platform status...").color(p.accent));
                    } else if let Some(res) = &app.usage_ui.status {
                        match res {
                            Ok(st) => {
                                ui.horizontal(|ui| {
                                    let ok = st.overall.status.eq_ignore_ascii_case("operational");
                                    status_dot(ui, if ok { p.success } else { p.warning });
                                    ui.label(
                                        RichText::new(&st.overall.message)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    pill_badge(
                                        ui,
                                        &format!(
                                            "{}/{} nodes • {:.1}% uptime",
                                            st.infrastructure.summary.online_nodes,
                                            st.infrastructure.summary.total_nodes,
                                            st.infrastructure.summary.uptime_pct
                                        ),
                                        p.bg_elevated,
                                        p.success,
                                    );
                                });
                                for group in &st.infrastructure.groups {
                                    egui::CollapsingHeader::new(&group.title)
                                        .id_salt(("status_grp", &group.id))
                                        .show(ui, |ui| {
                                            for node in &group.nodes {
                                                ui.horizontal(|ui| {
                                                    let up = node
                                                        .status
                                                        .eq_ignore_ascii_case("operational");
                                                    status_dot(
                                                        ui,
                                                        if up { p.success } else { p.danger },
                                                    );
                                                    ui.label(
                                                        RichText::new(&node.name)
                                                            .size(12.5)
                                                            .color(p.text_primary),
                                                    );
                                                    pill_badge(
                                                        ui,
                                                        &node.region_code,
                                                        p.bg_elevated,
                                                        p.text_secondary,
                                                    );
                                                    ui.label(
                                                        RichText::new(&node.uptime)
                                                            .size(11.5)
                                                            .color(p.text_muted),
                                                    );
                                                });
                                            }
                                        });
                                }
                            }
                            Err(e) => {
                                ui.label(RichText::new(e).color(p.warning));
                            }
                        }
                    }
                });

                ui.add_space(10.0);

                // Section 5: Local Session Ledger (Always available in Cloud & On-Prem)
                let totals = app.active_conversation.usage_totals();
                card_frame(&p).show(ui, |ui| {
                    ui.label(
                        RichText::new("Active Conversation Local Ledger")
                            .size(14.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.horizontal_wrapped(|ui| {
                        kpi_tile(
                            ui,
                            &p,
                            "Session Tokens",
                            &format_tokens_short(totals.total_tokens),
                            p.accent,
                        );
                        kpi_tile(
                            ui,
                            &p,
                            "Prompt / Completion",
                            &format!(
                                "{} / {}",
                                format_tokens_short(totals.total_prompt_tokens),
                                format_tokens_short(totals.total_completion_tokens)
                            ),
                            p.text_primary,
                        );
                        kpi_tile(
                            ui,
                            &p,
                            "Session Spend",
                            &format!("${:.4}", totals.total_cost_usd),
                            p.success,
                        );
                    });
                });
            });
    });
}

fn kpi_tile(
    ui: &mut Ui,
    p: &crate::theme::ThemePalette,
    label: &str,
    value: &str,
    val_color: Color32,
) {
    Frame::NONE
        .fill(p.bg_elevated)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new(label).size(11.0).color(p.text_muted));
                ui.label(RichText::new(value).size(15.5).strong().color(val_color));
            });
        });
}
