use egui::{Color32, CornerRadius, Frame, Margin, RichText, Stroke, Ui};
use egui_plot::{Legend, Line, Plot, PlotPoints};
use ncx_core::ncx::types::{InfraGroup, InfraNode};
use ncx_core::{StatsMetricsResponse, UiCommand, UsageQuery};

use crate::app::{NcxAgentApp, SettingsTab, UsagePeriodTab};
use crate::icons::{Icon, icon_button, paint_icon};
use crate::theme::{
    ThemePalette, format_tokens_short, full_width_card, hairline_divider, pill_badge,
    segmented_control, status_dot,
};

const PAGE_MAX_WIDTH: f32 = 960.0;

pub fn show(app: &mut NcxAgentApp, ui: &mut Ui) {
    let p = app.palette;
    let mut open_conn_settings = false;

    egui::ScrollArea::vertical()
        .id_salt("usage_dashboard_scroll")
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
                                RichText::new("Usage, Billing & Fleet Telemetry")
                                    .size(20.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            ui.label(
                                RichText::new(
                                    "Live account metering, billing receipt verification, and NCX GPU network health.",
                                )
                                .size(12.5)
                                .color(p.text_secondary),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_button(
                                ui,
                                Icon::Refresh,
                                14.0,
                                p.text_secondary,
                                p.bg_hover,
                                "Refresh usage, fleet telemetry & platform status",
                            )
                            .clicked()
                            {
                                trigger_usage_query(app);
                                app.usage_ui.loading_stats = true;
                                app.send(UiCommand::FetchStatsMetrics(
                                    app.usage_ui.stats_timespan.clone(),
                                ));
                                app.usage_ui.loading_status = true;
                                app.send(UiCommand::FetchPlatformStatus);
                            }
                        });
                    });

                    ui.add_space(16.0);

                    // 1. Account Usage & Metering (GET /v1/usage)
                    render_account_usage_card(app, ui, &p, &mut open_conn_settings);
                    ui.add_space(14.0);

                    // 2. Single-Call Billing Receipt Verifier
                    render_receipt_card(app, ui, &p);
                    ui.add_space(14.0);

                    // 3. NCX Fleet Telemetry & Live GPU Distribution (GET /v1/stats/metrics)
                    render_fleet_telemetry_card(app, ui, &p);
                    ui.add_space(14.0);

                    // 4. Platform Operational Status (GET /api/v1/status)
                    render_platform_status_card(app, ui, &p);
                    ui.add_space(14.0);

                    // 5. Active Conversation Local Ledger
                    render_local_ledger_card(app, ui, &p);
                    ui.add_space(28.0);
                });
            });
        });

    if open_conn_settings {
        app.open_settings(SettingsTab::Connection);
    }
}

fn trigger_usage_query(app: &mut NcxAgentApp) {
    app.usage_ui.loading_usage = true;
    let q = match app.usage_ui.period_tab {
        UsagePeriodTab::Days7 => UsageQuery::Days(7),
        UsagePeriodTab::Days30 => UsageQuery::Days(30),
        UsagePeriodTab::Month => UsageQuery::Month(app.usage_ui.month_input.trim().to_owned()),
        UsagePeriodTab::Range => UsageQuery::Range {
            from: app.usage_ui.from_input.trim().to_owned(),
            to: app.usage_ui.to_input.trim().to_owned(),
        },
    };
    app.send(UiCommand::FetchUsage(q));
}

fn render_account_usage_card(
    app: &mut NcxAgentApp,
    ui: &mut Ui,
    p: &ThemePalette,
    open_conn_settings: &mut bool,
) {
    full_width_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                paint_icon(ui, Icon::Chart, 15.0, p.accent);
                ui.label(
                    RichText::new("Account Usage & Metering")
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                );
                pill_badge(ui, "GET /v1/usage", p.bg_elevated, p.text_muted);
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if segmented_control(
                    ui,
                    p,
                    &mut app.usage_ui.period_tab,
                    &[
                        (UsagePeriodTab::Days7, "7d"),
                        (UsagePeriodTab::Days30, "30d"),
                        (UsagePeriodTab::Month, "UTC Month"),
                        (UsagePeriodTab::Range, "Range"),
                    ],
                ) && matches!(
                    app.usage_ui.period_tab,
                    UsagePeriodTab::Days7 | UsagePeriodTab::Days30
                ) {
                    trigger_usage_query(app);
                }
            });
        });

        // Secondary parameter bar only when Month or Custom Range is active
        match app.usage_ui.period_tab {
            UsagePeriodTab::Month => {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("UTC Month (YYYY-MM):")
                            .size(12.0)
                            .color(p.text_secondary),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut app.usage_ui.month_input)
                            .desired_width(100.0),
                    );
                    let btn = egui::Button::new(
                        RichText::new("Reconcile Month")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(p.accent)
                    .corner_radius(CornerRadius::same(7));
                    if ui.add(btn).clicked() {
                        trigger_usage_query(app);
                    }
                });
            }
            UsagePeriodTab::Range => {
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("From").size(12.0).color(p.text_secondary));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.usage_ui.from_input)
                            .desired_width(105.0),
                    );
                    ui.label(RichText::new("to").size(12.0).color(p.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.usage_ui.to_input).desired_width(105.0),
                    );
                    let btn = egui::Button::new(
                        RichText::new("Query Range")
                            .size(12.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(p.accent)
                    .corner_radius(CornerRadius::same(7));
                    if ui.add(btn).clicked() {
                        trigger_usage_query(app);
                    }
                });
            }
            _ => {}
        }

        ui.add_space(12.0);

        if app.usage_ui.loading_usage {
            ui.label(RichText::new("Fetching live account usage from NCX...").color(p.accent));
        } else if let Some(res) = &app.usage_ui.report {
            match res {
                Ok(rep) => {
                    let balance = rep
                        .balance_usd
                        .map(|v| format!("${v:.2}"))
                        .unwrap_or_else(|| "-".to_owned());
                    let tokens = rep
                        .total_tokens
                        .map(format_tokens_short)
                        .unwrap_or_else(|| "-".to_owned());
                    let spend = rep
                        .total_cost_usd
                        .map(|v| format!("${v:.4}"))
                        .unwrap_or_else(|| "-".to_owned());
                    let scope = rep.rig_scope.as_deref().unwrap_or("-");

                    kpi_row(
                        ui,
                        p,
                        &[
                            ("Period", &rep.period_label, p.accent),
                            ("Wallet Balance", &balance, p.success),
                            ("Total Tokens", &tokens, p.text_primary),
                            ("Period Spend", &spend, p.warning),
                            ("Rig Scope", scope, p.text_secondary),
                        ],
                    );

                    if !rep.daily_rows.is_empty() {
                        ui.add_space(12.0);
                        hairline_divider(ui, p);
                        ui.add_space(8.0);
                        egui::Grid::new("usage_daily_grid")
                            .striped(true)
                            .min_col_width(120.0)
                            .spacing([24.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("UTC Date")
                                        .size(11.5)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new("Tokens")
                                        .size(11.5)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new("Spend (USD)")
                                        .size(11.5)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.label(
                                    RichText::new("Requests")
                                        .size(11.5)
                                        .strong()
                                        .color(p.text_muted),
                                );
                                ui.end_row();

                                for row in &rep.daily_rows {
                                    ui.label(
                                        RichText::new(&row.date)
                                            .monospace()
                                            .size(12.0)
                                            .color(p.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(format_tokens_short(row.tokens))
                                            .size(12.0)
                                            .color(p.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(format!("${:.4}", row.cost_usd))
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.label(
                                        RichText::new(row.requests.to_string())
                                            .size(12.0)
                                            .color(p.text_secondary),
                                    );
                                    ui.end_row();
                                }
                            });
                    }

                    ui.add_space(10.0);
                    egui::CollapsingHeader::new(
                        RichText::new("Inspect Raw /v1/usage JSON")
                            .size(12.0)
                            .color(p.text_muted),
                    )
                    .id_salt("usage_raw_json")
                    .show(ui, |ui| {
                        let pretty = serde_json::to_string_pretty(&rep.raw).unwrap_or_default();
                        Frame::NONE
                            .fill(p.bg_code)
                            .stroke(Stroke::new(1.0, p.border_subtle))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(pretty)
                                        .monospace()
                                        .size(11.5)
                                        .color(p.text_secondary),
                                );
                            });
                    });
                }
                Err(err) => {
                    Frame::NONE
                        .fill(p.bg_canvas)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                status_dot(ui, p.warning);
                                ui.label(RichText::new(err).size(12.5).color(p.text_secondary));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let cfg_btn = egui::Button::new(
                                            RichText::new("Configure API Key")
                                                .size(12.0)
                                                .color(p.text_primary),
                                        )
                                        .fill(p.bg_active_row)
                                        .corner_radius(CornerRadius::same(7));
                                        if ui.add(cfg_btn).clicked() {
                                            *open_conn_settings = true;
                                        }
                                    },
                                );
                            });
                        });
                }
            }
        } else {
            ui.label(
                RichText::new("Select a period above to fetch account metering from NCX.")
                    .size(12.5)
                    .color(p.text_muted),
            );
        }
    });
}

fn render_receipt_card(app: &mut NcxAgentApp, ui: &mut Ui, p: &ThemePalette) {
    full_width_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Single-Call Billing Receipt Verifier")
                    .size(14.5)
                    .strong()
                    .color(p.text_primary),
            );
            pill_badge(
                ui,
                "GET /v1/usage?request_id=...",
                p.bg_elevated,
                p.text_muted,
            );
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 132.0).max(200.0);
            ui.add(
                egui::TextEdit::singleline(&mut app.usage_ui.receipt_input)
                    .hint_text("Paste X-Request-Id, chatcmpl-swarm-..., or receipt_hash")
                    .desired_width(input_w),
            );
            let verify_btn = egui::Button::new(
                RichText::new("Verify Receipt")
                    .size(12.0)
                    .strong()
                    .color(Color32::WHITE),
            )
            .fill(p.accent)
            .corner_radius(CornerRadius::same(7));
            if ui.add(verify_btn).clicked() && !app.usage_ui.receipt_input.trim().is_empty() {
                app.usage_ui.loading_receipt = true;
                app.send(UiCommand::LookupReceipt(
                    app.usage_ui.receipt_input.trim().to_owned(),
                ));
            }
        });

        if app.usage_ui.loading_receipt {
            ui.add_space(6.0);
            ui.label(RichText::new("Verifying cryptographic receipt...").color(p.accent));
        } else if let Some(res) = &app.usage_ui.receipt {
            ui.add_space(8.0);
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
                            ui.label(
                                RichText::new(format!("Model: {m}"))
                                    .size(12.5)
                                    .color(p.text_primary),
                            );
                        }
                        if let Some(t) = rec.total_tokens {
                            ui.label(
                                RichText::new(format!("Tokens: {}", format_tokens_short(t)))
                                    .size(12.5)
                                    .color(p.text_secondary),
                            );
                        }
                        if let Some(c) = rec.cost_usd {
                            ui.label(
                                RichText::new(format!("Cost: ${c:.4}"))
                                    .size(12.5)
                                    .color(p.success),
                            );
                        }
                    });
                }
                Err(e) => {
                    ui.label(RichText::new(e).size(12.0).color(p.danger));
                }
            }
        }
    });
}

fn render_fleet_telemetry_card(app: &mut NcxAgentApp, ui: &mut Ui, p: &ThemePalette) {
    full_width_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                paint_icon(ui, Icon::Server, 15.0, p.accent);
                ui.label(
                    RichText::new("NCX Fleet Telemetry & GPU Network")
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                );
                pill_badge(ui, "GET /v1/stats/metrics", p.bg_elevated, p.text_muted);
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut ts_idx: u8 = match app.usage_ui.stats_timespan.as_str() {
                    "24h" => 0,
                    "30d" => 2,
                    _ => 1,
                };
                if segmented_control(ui, p, &mut ts_idx, &[(0, "24h"), (1, "7d"), (2, "30d")]) {
                    let ts = match ts_idx {
                        0 => "24h",
                        2 => "30d",
                        _ => "7d",
                    };
                    app.usage_ui.stats_timespan = ts.to_owned();
                    app.usage_ui.loading_stats = true;
                    app.send(UiCommand::FetchStatsMetrics(ts.to_owned()));
                }
            });
        });

        ui.add_space(12.0);

        if app.usage_ui.loading_stats {
            ui.label(RichText::new("Loading live NCX fleet telemetry...").color(p.accent));
        } else if let Some(res) = &app.usage_ui.stats {
            match res {
                Ok(metrics) => {
                    let s = &metrics.summary;
                    let banned_count = hidden_banned_unit_count(metrics);
                    let visible_total_nodes = s
                        .total_compute_nodes
                        .saturating_sub(banned_count)
                        .max(s.online_nodes);
                    let nodes_str = format!("{}/{}", s.online_nodes, visible_total_nodes);
                    let units_str = s.total_active_units.to_string();
                    let tflops_str = format!("{:.1}", s.total_tflops_capacity);
                    let inf_str = s.total_inferences_24h.to_string();
                    let temp_str = format!("{:.1}°C", s.avg_gpu_temperature_c);
                    let pwr_str = format!("{:.0}W", s.avg_power_draw_w);

                    kpi_row(
                        ui,
                        p,
                        &[
                            ("Online Nodes", &nodes_str, p.success),
                            ("Active Units", &units_str, p.accent),
                            ("TFLOPS", &tflops_str, p.text_primary),
                            ("24h Inferences", &inf_str, p.accent),
                            ("Avg GPU Temp", &temp_str, p.warning),
                            ("Avg Power", &pwr_str, p.text_secondary),
                        ],
                    );

                    // Render live horizontal bar charts for distribution series (e.g. gpu_brand_distribution)
                    for chart in metrics.charts.values() {
                        if !chart.series.is_empty() && !chart.labels.is_empty() {
                            let visible = filter_visible_distribution(&chart.labels, &chart.series);
                            if visible.is_empty() {
                                continue;
                            }
                            ui.add_space(14.0);
                            hairline_divider(ui, p);
                            ui.add_space(10.0);
                            render_distribution_bars(ui, p, &chart.title, &visible);
                        }
                    }

                    // Render time-series line charts cleanly
                    let palette_colors = [
                        p.accent,
                        p.success,
                        p.warning,
                        Color32::from_rgb(56, 189, 248),
                    ];
                    for (key, chart) in &metrics.charts {
                        let visible_datasets: Vec<_> = chart
                            .datasets
                            .iter()
                            .filter(|ds| !is_hidden_metric_label(&ds.name))
                            .collect();
                        if visible_datasets.is_empty() {
                            continue;
                        }
                        let has_signal = visible_datasets
                            .iter()
                            .any(|ds| ds.data.iter().any(|&v| v.abs() > f64::EPSILON));

                        ui.add_space(14.0);
                        hairline_divider(ui, p);
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&chart.title)
                                    .size(13.0)
                                    .strong()
                                    .color(p.text_primary),
                            );
                            if !has_signal {
                                pill_badge(
                                    ui,
                                    "No activity in selected window",
                                    p.bg_elevated,
                                    p.text_muted,
                                );
                            }
                        });

                        if has_signal {
                            ui.add_space(6.0);
                            Frame::NONE
                                .fill(p.bg_canvas)
                                .stroke(Stroke::new(1.0, p.border_subtle))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::same(8))
                                .show(ui, |ui| {
                                    Plot::new(format!("ncx_plot_{key}"))
                                        .height(175.0)
                                        .include_y(0.0)
                                        .show_background(false)
                                        .legend(Legend::default())
                                        .show(ui, |plot_ui| {
                                            for (idx, ds) in visible_datasets.iter().enumerate() {
                                                let pts: PlotPoints<'_> = ds
                                                    .data
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(i, y)| [i as f64, *y])
                                                    .collect();
                                                let col =
                                                    palette_colors[idx % palette_colors.len()];
                                                plot_ui.line(
                                                    Line::new(&ds.name, pts).color(col).width(2.0),
                                                );
                                            }
                                        });
                                });
                        }
                    }
                }
                Err(err) => {
                    ui.label(RichText::new(err).size(12.5).color(p.warning));
                }
            }
        }
    });
}

/// Returns true for internal/moderation telemetry categories (such as "Banned" units)
/// that must not be displayed to end users in the Usage & Stats dashboard.
fn is_hidden_metric_label(label: &str) -> bool {
    label.to_ascii_lowercase().contains("banned")
}

/// Filters distribution chart `(label, value)` pairs to omit hidden categories before
/// computing totals, maxima, and percentages.
fn filter_visible_distribution<'a>(labels: &'a [String], values: &'a [f64]) -> Vec<(&'a str, f64)> {
    labels
        .iter()
        .zip(values.iter())
        .filter(|(label, _)| !is_hidden_metric_label(label))
        .map(|(label, &val)| (label.as_str(), val))
        .collect()
}

/// Extracts the hidden "Banned" unit count from fleet breakdown metrics (if present)
/// so the top summary total remains consistent with the visible breakdown without
/// exposing banned counts.
fn hidden_banned_unit_count(metrics: &StatsMetricsResponse) -> u64 {
    let chart = metrics.charts.get("fleet_status_breakdown").or_else(|| {
        metrics
            .charts
            .values()
            .find(|c| !c.series.is_empty() && c.labels.iter().any(|l| is_hidden_metric_label(l)))
    });
    let Some(chart) = chart else {
        return 0;
    };
    let sum: f64 = chart
        .labels
        .iter()
        .zip(chart.series.iter())
        .filter(|(label, _)| is_hidden_metric_label(label))
        .map(|(_, &val)| {
            if val.is_finite() && val > 0.0 {
                val
            } else {
                0.0
            }
        })
        .sum();
    sum.round() as u64
}

fn contains_hidden_backup_marker(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("offsite") || lower.contains("backup")
}

/// Returns true for internal encrypted offsite backup nodes that should not be advertised
/// to end users in the Platform Operational Status card.
fn is_hidden_infra_node(node: &InfraNode) -> bool {
    contains_hidden_backup_marker(&node.role)
        || contains_hidden_backup_marker(&node.name)
        || contains_hidden_backup_marker(&node.id)
}

/// Strips backup-vault suffixes (e.g. `" & Backup Vaults"`) from infrastructure group titles
/// so hidden offsite backups are not advertised in group headers.
fn sanitize_infra_group_title(title: &str) -> String {
    let mut current = title.trim().to_owned();
    loop {
        let lower = current.to_ascii_lowercase();
        let mut stripped = false;
        for sep in [" & ", " / ", " and ", ", "] {
            if let Some(pos) = lower.rfind(sep) {
                let tail = &lower[pos + sep.len()..];
                if tail.contains("offsite") || tail.contains("backup") {
                    current.truncate(pos);
                    current = current.trim_end().to_owned();
                    stripped = true;
                    break;
                }
            }
        }
        if !stripped {
            break;
        }
    }
    current
}

struct VisibleInfraGroup<'a> {
    id: &'a str,
    title: String,
    nodes: Vec<&'a InfraNode>,
}

/// Filters infrastructure status groups to hide encrypted offsite backup nodes, drops any
/// group left empty, sanitizes group titles, and recomputes visible online/total node counts.
fn filter_visible_infra_groups(groups: &[InfraGroup]) -> (Vec<VisibleInfraGroup<'_>>, u64, u64) {
    let mut visible = Vec::with_capacity(groups.len());
    let mut online_nodes: u64 = 0;
    let mut total_nodes: u64 = 0;

    for group in groups {
        let nodes: Vec<&InfraNode> = group
            .nodes
            .iter()
            .filter(|n| !is_hidden_infra_node(n))
            .collect();
        if nodes.is_empty() {
            continue;
        }
        total_nodes += nodes.len() as u64;
        online_nodes += nodes
            .iter()
            .filter(|n| n.status.eq_ignore_ascii_case("operational"))
            .count() as u64;
        visible.push(VisibleInfraGroup {
            id: &group.id,
            title: sanitize_infra_group_title(&group.title),
            nodes,
        });
    }

    (visible, online_nodes, total_nodes)
}

/// Custom painted sleek horizontal distribution bar chart (renders live NCX GPU fleet breakdown).
fn render_distribution_bars(ui: &mut Ui, p: &ThemePalette, title: &str, entries: &[(&str, f64)]) {
    let total: f64 = entries.iter().map(|(_, v)| *v).sum::<f64>().max(1.0);
    let max_val: f64 = entries
        .iter()
        .map(|(_, v)| *v)
        .fold(0.0_f64, f64::max)
        .max(1.0);

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(if title.is_empty() {
                "GPU Fleet Distribution"
            } else {
                title
            })
            .size(13.0)
            .strong()
            .color(p.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} total units reported", total as u64))
                    .size(11.5)
                    .color(p.text_muted),
            );
        });
    });
    ui.add_space(8.0);

    let bar_colors = [
        p.accent,
        Color32::from_rgb(56, 189, 248),
        p.success,
        Color32::from_rgb(168, 85, 247),
        p.warning,
    ];

    for (idx, &(label, val)) in entries.iter().enumerate() {
        let frac = (val / max_val) as f32;
        let pct = (val / total) * 100.0;
        let label_lower = label.to_ascii_lowercase();
        let col = if label_lower.contains("online") {
            p.success
        } else if label_lower.contains("offline") {
            p.text_muted
        } else if label_lower.contains("idle") || label_lower.contains("standby") {
            p.warning
        } else {
            bar_colors[idx % bar_colors.len()]
        };

        // Paint exact laser-aligned 3-column horizontal bar row directly via Painter
        let total_w = ui.available_width();
        let (row_rect, _) = ui.allocate_exact_size(egui::vec2(total_w, 22.0), egui::Sense::hover());
        let label_w = 196.0_f32.min(total_w * 0.34);
        let value_w = 92.0;
        let bar_left = row_rect.left() + label_w + 8.0;
        let bar_right = (row_rect.right() - value_w - 8.0).max(bar_left + 40.0);
        let bar_rect = egui::Rect::from_min_max(
            egui::pos2(bar_left, row_rect.center().y - 5.0),
            egui::pos2(bar_right, row_rect.center().y + 5.0),
        );

        let label_clip = egui::Rect::from_min_max(
            row_rect.min,
            egui::pos2(row_rect.left() + label_w, row_rect.bottom()),
        );
        ui.painter().with_clip_rect(label_clip).text(
            egui::pos2(row_rect.left(), row_rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.0),
            p.text_primary,
        );

        ui.painter().rect_filled(bar_rect, 5.0, p.bg_elevated);
        if val > 0.0 {
            let fill_w = (bar_rect.width() * frac).max(6.0);
            let fill_rect =
                egui::Rect::from_min_size(bar_rect.min, egui::vec2(fill_w, bar_rect.height()));
            ui.painter().rect_filled(fill_rect, 5.0, col);
        }

        ui.painter().text(
            egui::pos2(row_rect.right(), row_rect.center().y),
            egui::Align2::RIGHT_CENTER,
            format!("{} ({pct:.0}%)", val as u64),
            egui::FontId::monospace(11.5),
            p.text_secondary,
        );
        ui.add_space(3.0);
    }
}

fn render_platform_status_card(app: &mut NcxAgentApp, ui: &mut Ui, p: &ThemePalette) {
    full_width_card(ui, p, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Platform Operational Status")
                    .size(14.5)
                    .strong()
                    .color(p.text_primary),
            );
            pill_badge(ui, "GET /api/v1/status", p.bg_elevated, p.text_muted);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Refresh").clicked() {
                    app.usage_ui.loading_status = true;
                    app.send(UiCommand::FetchPlatformStatus);
                }
            });
        });

        ui.add_space(10.0);

        if app.usage_ui.loading_status {
            ui.label(RichText::new("Checking NCX gateway & fleet status...").color(p.accent));
        } else if let Some(res) = &app.usage_ui.status {
            match res {
                Ok(st) => {
                    let ok = st.overall.status.eq_ignore_ascii_case("operational");
                    let (visible_groups, visible_online, visible_total) =
                        filter_visible_infra_groups(&st.infrastructure.groups);
                    let (online_nodes, total_nodes) = if !st.infrastructure.groups.is_empty() {
                        (visible_online, visible_total)
                    } else {
                        (
                            st.infrastructure.summary.online_nodes,
                            st.infrastructure.summary.total_nodes,
                        )
                    };
                    Frame::NONE
                        .fill(p.bg_canvas)
                        .stroke(Stroke::new(1.0, p.border_subtle))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::symmetric(12, 9))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                status_dot(ui, if ok { p.success } else { p.warning });
                                ui.label(
                                    RichText::new(&st.overall.message)
                                        .size(13.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        pill_badge(
                                            ui,
                                            &format!(
                                                "{online_nodes}/{total_nodes} nodes · {:.1}% uptime",
                                                st.infrastructure.summary.uptime_pct
                                            ),
                                            p.bg_elevated,
                                            if ok { p.success } else { p.warning },
                                        );
                                    },
                                );
                            });
                        });

                    if !visible_groups.is_empty() {
                        ui.add_space(8.0);
                        for group in &visible_groups {
                            egui::CollapsingHeader::new(
                                RichText::new(format!(
                                    "{} ({} nodes)",
                                    group.title,
                                    group.nodes.len()
                                ))
                                .size(12.5)
                                .color(p.text_secondary),
                            )
                            .id_salt(("status_grp", group.id))
                            .show(ui, |ui| {
                                for node in &group.nodes {
                                    ui.horizontal(|ui| {
                                        let up = node.status.eq_ignore_ascii_case("operational");
                                        status_dot(ui, if up { p.success } else { p.danger });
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
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(&node.uptime)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(p.text_muted),
                                                );
                                            },
                                        );
                                    });
                                }
                            });
                        }
                    }
                }
                Err(e) => {
                    ui.label(RichText::new(e).size(12.5).color(p.warning));
                }
            }
        }
    });
}

fn render_local_ledger_card(app: &NcxAgentApp, ui: &mut Ui, p: &ThemePalette) {
    let totals = app.active_conversation.usage_totals();
    let total_str = format_tokens_short(totals.total_tokens);
    let prompt_str = format_tokens_short(totals.total_prompt_tokens);
    let comp_str = format_tokens_short(totals.total_completion_tokens);
    let cost_str = format!("${:.4}", totals.total_cost_usd);

    full_width_card(ui, p, |ui| {
        ui.label(
            RichText::new("Active Conversation Local Ledger")
                .size(14.5)
                .strong()
                .color(p.text_primary),
        );
        ui.add_space(10.0);
        kpi_row(
            ui,
            p,
            &[
                ("Session Tokens", &total_str, p.accent),
                ("Prompt Tokens", &prompt_str, p.text_primary),
                ("Completion Tokens", &comp_str, p.text_primary),
                ("Estimated Spend", &cost_str, p.success),
            ],
        );
    });
}

/// Equal-width horizontal KPI tile grid that always spans 100% of its parent card cleanly.
fn kpi_row(ui: &mut Ui, p: &ThemePalette, items: &[(&str, &str, Color32)]) {
    if items.is_empty() {
        return;
    }
    let gap = 10.0;
    let count = items.len() as f32;
    let total_w = ui.available_width().floor();
    let tile_w = ((total_w - gap * (count - 1.0)) / count).floor().max(80.0);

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
                        ui.set_width((tile_w - 26.0).max(56.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(RichText::new(label).size(11.0).color(p.text_muted));
                        ui.label(RichText::new(value).size(15.5).strong().color(val_col));
                    });
                });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ncx_core::ncx::types::{StatsChart, StatsSummary};
    use std::collections::BTreeMap;

    #[test]
    fn hides_banned_units_from_distribution_and_summary_total() {
        let labels = vec![
            "Online Active".to_owned(),
            "Idle Standby".to_owned(),
            "Offline".to_owned(),
            "Banned".to_owned(),
        ];
        let values = vec![37.0, 2.0, 24.0, 5.0];

        let visible = filter_visible_distribution(&labels, &values);
        assert_eq!(visible.len(), 3);
        assert!(
            visible
                .iter()
                .all(|(l, _)| !l.eq_ignore_ascii_case("banned"))
        );
        let visible_sum: f64 = visible.iter().map(|(_, v)| *v).sum();
        assert!((visible_sum - 63.0).abs() < f64::EPSILON);

        let mut charts = BTreeMap::new();
        charts.insert(
            "fleet_status_breakdown".to_owned(),
            StatsChart {
                title: "Fleet Node Status Breakdown".to_owned(),
                labels,
                datasets: Vec::new(),
                series: values,
            },
        );
        let metrics = StatsMetricsResponse {
            success: true,
            timestamp: None,
            timespan: Some("7d".to_owned()),
            summary: StatsSummary {
                total_compute_nodes: 68,
                online_nodes: 37,
                ..StatsSummary::default()
            },
            charts,
        };
        assert_eq!(hidden_banned_unit_count(&metrics), 5);
        assert_eq!(
            metrics
                .summary
                .total_compute_nodes
                .saturating_sub(hidden_banned_unit_count(&metrics)),
            63
        );
    }

    #[test]
    fn hides_encrypted_offsite_backup_vaults_and_recomputes_counts() {
        let mk = |id: &str, name: &str, role: &str, region: &str| InfraNode {
            id: id.to_owned(),
            name: name.to_owned(),
            role: role.to_owned(),
            region: region.to_owned(),
            region_code: region.to_owned(),
            status: "operational".to_owned(),
            uptime: "Active".to_owned(),
            last_heartbeat_sec_ago: Some(12),
        };

        let groups = vec![
            InfraGroup {
                id: "core".to_owned(),
                title: "Core Platform & Control Plane".to_owned(),
                nodes: vec![mk("ncx-lb-uk-1", "Anycast Load Balancer", "lb", "UK")],
            },
            InfraGroup {
                id: "storage".to_owned(),
                title: "Sovereign S3 Storage & Backup Vaults".to_owned(),
                nodes: vec![
                    mk(
                        "ncx-s3_storage-uk-1",
                        "Sovereign S3 Object Storage",
                        "s3_storage",
                        "UK",
                    ),
                    mk(
                        "ncx-s3_storage-us-1",
                        "Sovereign S3 Object Storage",
                        "s3_storage",
                        "US-E",
                    ),
                    mk(
                        "ncx-s3_storage-apac-1",
                        "Sovereign S3 Object Storage",
                        "s3_storage",
                        "APAC",
                    ),
                    mk(
                        "ncx-backup_vault-uk-1",
                        "Encrypted Offsite Backup Vault",
                        "backup_vault",
                        "UK",
                    ),
                    mk(
                        "ncx-backup_vault-us-1",
                        "Encrypted Offsite Backup Vault",
                        "backup_vault",
                        "US-E",
                    ),
                ],
            },
            InfraGroup {
                id: "dr_only".to_owned(),
                title: "Offsite Backups".to_owned(),
                nodes: vec![mk(
                    "ncx-offsite-eu-1",
                    "Cold Offsite Vault",
                    "offsite_dr",
                    "EU",
                )],
            },
        ];

        let (visible, online, total) = filter_visible_infra_groups(&groups);
        assert_eq!(visible.len(), 2);
        assert_eq!(visible[0].title, "Core Platform & Control Plane");
        assert_eq!(visible[1].title, "Sovereign S3 Storage");
        assert_eq!(visible[1].nodes.len(), 3);
        assert_eq!(online, 4);
        assert_eq!(total, 4);
        assert!(visible.iter().all(|g| {
            !g.title.to_ascii_lowercase().contains("backup")
                && g.nodes.iter().all(|n| {
                    !n.name.to_ascii_lowercase().contains("offsite")
                        && !n.name.to_ascii_lowercase().contains("backup")
                })
        }));
    }
}
