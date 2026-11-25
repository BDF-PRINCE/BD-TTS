//! Benchmark: what the last run cost, and how it compares with earlier runs.
//!
//! The numbers come from measured work only: per-chunk wall time, synthesis
//! seconds, the finished audio's duration and the operating system's CPU
//! counters. GPU utilisation is reported as not in use because the ONNX
//! execution provider in this build is CPU-only.

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::engine::export::{self, ExportStats};
use crate::engine::progress::format_seconds;
use crate::theme::{self, Theme};
use crate::ui::widgets;

const COLUMN_WIDTH: f32 = 960.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    theme::scroll_handles(ui, &theme);
    let head = widgets::page_header(ui, &theme, "Benchmark", |_| {});
    app.probe_note(|probe| probe.page_rule_y = Some(head.bottom() - 0.5));

    let output = egui::ScrollArea::vertical()
        .id_salt("benchmark_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::page_column(ui, COLUMN_WIDTH, |ui| {
                ui.add_space(theme::SPACE_4);
                let rect = run_card(app, ui, &theme);
                app.region("benchmark run", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = plots_card(app, ui, &theme);
                app.region("benchmark plots", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = system_card(app, ui, &theme);
                app.region("benchmark system", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = history_card(app, ui, &theme);
                app.region("benchmark history", rect, true);
                ui.add_space(theme::SPACE_4);
            });
        });
    app.probe_note(|probe| {
        probe.content_height = Some(output.content_size.y);
        probe.viewport_height = Some(output.inner_rect.height());
        probe.scroll_offset = Some(output.state.clamped_offset().y);
        probe.settings_inner = Some(output.inner_rect);
    });
}

fn run_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let has_live = app.live.is_some();
    let title = if has_live { "This run" } else { "Last run" };
    widgets::card_titled(
        ui,
        theme,
        title,
        Some(if has_live {
            "Live values, updated as each chunk finishes."
        } else {
            "Measured on this computer, with this model and these settings."
        }),
        |ui| {
            if let Some(live) = &app.live {
                let progress = &live.progress;
                form(ui, theme, "Stage", progress.stage.label());
                form(ui, theme, "Progress", &progress.percent_label());
                form(
                    ui,
                    theme,
                    "Elapsed",
                    &format_seconds(live.elapsed().as_secs_f64()),
                );
                if let Some(remaining) = progress.remaining_seconds() {
                    form(
                        ui,
                        theme,
                        "Remaining",
                        &format!(
                            "{} (ETA {})",
                            format_seconds(remaining),
                            crate::paths::clock_after(remaining.round() as u64)
                        ),
                    );
                }
                if let Some(average) = progress.average_chunk_seconds() {
                    form(ui, theme, "Average chunk", &format!("{average:.2} s"));
                }
                if let Some(rate) = progress.chars_per_second() {
                    form(ui, theme, "Text throughput", &format!("{rate:.0} chars/s"));
                }
                form(ui, theme, "GPU", "not in use (CPU execution provider)");
                return;
            }
            let Some(stats) = app.benchmarks.first() else {
                widgets::secondary(
                    ui,
                    theme,
                    "No export has run yet. Generate audio on Home and its measurements appear here.",
                );
                return;
            };
            stats_rows(ui, theme, stats);
        },
    )
}

fn stats_rows(ui: &mut egui::Ui, theme: &Theme, stats: &ExportStats) {
    form(
        ui,
        theme,
        "Chunks",
        &format!("{} chunks · {} segments", stats.chunks, stats.segments),
    );
    form(
        ui,
        theme,
        "Average chunk",
        &format!("{:.2} s", stats.avg_chunk_seconds),
    );
    form(
        ui,
        theme,
        "Text throughput",
        &format!("{:.0} chars/s", stats.chars_per_second),
    );
    form(
        ui,
        theme,
        "Realtime factor",
        &format!("{:.2}× realtime", stats.realtime_factor),
    );
    form(
        ui,
        theme,
        "Generation",
        &format!(
            "{:.1} s · {:.1} s audio",
            stats.generation_seconds, stats.audio_seconds
        ),
    );
    form(
        ui,
        theme,
        "Whole job",
        &format!("{:.1} s wall time", stats.total_seconds),
    );
    form(
        ui,
        theme,
        "CPU",
        &stats
            .cpu_percent
            .map(|value| format!("{value:.0}% average"))
            .unwrap_or_else(|| "not available on this platform".to_string()),
    );
    form(ui, theme, "GPU", "not in use (CPU execution provider)");
    form(
        ui,
        theme,
        "Configuration",
        if stats.configuration.is_empty() {
            "not recorded"
        } else {
            &stats.configuration
        },
    );
    form(
        ui,
        theme,
        "Loudness",
        &format!(
            "{:.1} LUFS · {:.1} dBTP",
            stats.final_lufs, stats.final_peak_dbtp
        ),
    );
}

fn plots_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let samples = app.telemetry.clone();
    widgets::card_titled(
        ui,
        theme,
        "Live efficiency",
        Some("One measured sample per second while the engine works. The x-axis is elapsed job time."),
        |ui| {
            if samples.is_empty() {
                widgets::secondary(
                    ui,
                    theme,
                    "Start an export to plot characters per second, chunk time, realtime factor, CPU load and memory.",
                );
                return;
            }
            metric_plot(
                ui,
                theme,
                "Inference speed",
                "chars/s",
                samples.iter().filter_map(|sample| sample.chars_per_second).collect(),
            );
            metric_plot(
                ui,
                theme,
                "Average chunk time",
                "s",
                samples.iter().filter_map(|sample| sample.avg_chunk_seconds).collect(),
            );
            metric_plot(
                ui,
                theme,
                "Realtime factor",
                "×",
                samples.iter().filter_map(|sample| sample.realtime_factor).collect(),
            );
            metric_plot(
                ui,
                theme,
                "CPU load",
                "%",
                samples.iter().filter_map(|sample| sample.cpu_percent).collect(),
            );
            metric_plot(
                ui,
                theme,
                "Working memory",
                "MB",
                samples.iter().filter_map(|sample| sample.memory_mb).collect(),
            );
            widgets::tiny(
                ui,
                theme,
                format!("{} samples · latest {}/{} chunks", samples.len(), samples.last().map(|sample| sample.done).unwrap_or(0), samples.last().map(|sample| sample.total).unwrap_or(0)),
            );
        },
    )
}

fn metric_plot(ui: &mut egui::Ui, theme: &Theme, label: &str, unit: &str, values: Vec<f64>) {
    let height = 54.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(120.0), height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(
        rect,
        egui::CornerRadius::same(theme::RADIUS_CONTROL),
        theme.bg_secondary,
    );
    let latest = values.last().copied().unwrap_or(0.0);
    ui.painter().text(
        egui::pos2(rect.left() + 8.0, rect.top() + 8.0),
        egui::Align2::LEFT_TOP,
        label,
        theme::font_regular(theme::TEXT_SECONDARY),
        theme.text_secondary,
    );
    ui.painter().text(
        egui::pos2(rect.right() - 8.0, rect.top() + 8.0),
        egui::Align2::RIGHT_TOP,
        format!("{latest:.1} {unit}"),
        theme::font_medium(theme::TEXT_SECONDARY),
        theme.text_primary,
    );
    if values.len() < 2 {
        response.on_hover_text("Waiting for more measured samples.");
        return;
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (max - min).max(0.0001);
    let plot = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 8.0, rect.top() + 24.0),
        egui::pos2(rect.right() - 8.0, rect.bottom() - 6.0),
    );
    let points: Vec<egui::Pos2> = values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = plot.left() + plot.width() * index as f32 / (values.len() - 1) as f32;
            let y = plot.bottom() - ((*value - min) / span) as f32 * plot.height();
            egui::pos2(x, y)
        })
        .collect();
    ui.painter().hline(
        plot.x_range(),
        plot.bottom(),
        egui::Stroke::new(1.0, theme.border),
    );
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(1.75, theme.accent),
    ));
    response.on_hover_text(format!(
        "{label}: minimum {min:.1} {unit} · maximum {max:.1} {unit}"
    ));
}

fn system_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let model = app
        .selected_model()
        .map(|model| model.display())
        .unwrap_or_else(|| "No model selected".to_string());
    let threads = app.cfg.performance.threads;
    let cores = crate::sys::physical_cores()
        .map(|cores| format!("{cores} physical cores"))
        .unwrap_or_else(|| "core count unavailable".to_string());
    widgets::card_titled(
        ui,
        theme,
        "System",
        Some("The hardware and provider every run above used."),
        |ui| {
            form(ui, theme, "Model", &model);
            form(ui, theme, "Provider", export::provider());
            form(
                ui,
                theme,
                "CPU threads",
                &format!("{threads} intra-op · {cores}"),
            );
            form(ui, theme, "GPU", "not in use (CPU execution provider)");
        },
    )
}

fn history_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    widgets::card_titled(
        ui,
        theme,
        "Recent runs",
        Some("The last ten exports, newest first."),
        |ui| {
            if app.benchmarks.is_empty() {
                widgets::secondary(ui, theme, "Nothing measured yet.");
                return;
            }
            // A seven-column table cannot fit a 150 % page. Below 620 pt each
            // run becomes a wrapped line with the same measured values.
            if ui.available_width() < 620.0 {
                for (index, stats) in app.benchmarks.iter().enumerate() {
                    let label = if index == 0 {
                        "Latest".to_string()
                    } else {
                        format!("{}", index + 1)
                    };
                    ui.add_space(theme::SPACE_1);
                    ui.horizontal_wrapped(|ui| {
                        widgets::secondary(ui, theme, label);
                        widgets::tiny(
                            ui,
                            theme,
                            format!(
                                "{} chunks · {:.1} s avg · {:.0} chars/s · RTF {:.2} · {:.1} s · CPU {} · {}",
                                stats.chunks,
                                stats.avg_chunk_seconds,
                                stats.chars_per_second,
                                stats.realtime_factor,
                                stats.total_seconds,
                                stats
                                    .cpu_percent
                                    .map(|value| format!("{value:.0}%"))
                                    .unwrap_or_else(|| "n/a".to_string()),
                                stats.configuration
                            ),
                        );
                    });
                }
                return;
            }
            egui::Grid::new("benchmark_history_grid")
                .num_columns(8)
                .spacing([theme::SPACE_3, theme::SPACE_2])
                .striped(true)
                .show(ui, |ui| {
                    for heading in [
                        "Run",
                        "Chunks",
                        "Avg s",
                        "Chars/s",
                        "RTF",
                        "Total s",
                        "CPU",
                        "Configuration",
                    ] {
                        ui.label(
                            RichText::new(heading)
                                .font(theme::font_medium(theme::TEXT_SECONDARY))
                                .color(theme.text_muted),
                        );
                    }
                    ui.end_row();
                    for (index, stats) in app.benchmarks.iter().enumerate() {
                        let label = if index == 0 {
                            "Latest".to_string()
                        } else {
                            format!("{}", index + 1)
                        };
                        for value in [
                            label,
                            stats.chunks.to_string(),
                            format!("{:.1}", stats.avg_chunk_seconds),
                            format!("{:.0}", stats.chars_per_second),
                            format!("{:.2}", stats.realtime_factor),
                            format!("{:.1}", stats.total_seconds),
                            stats
                                .cpu_percent
                                .map(|value| format!("{value:.0}%"))
                                .unwrap_or_else(|| "n/a".to_string()),
                            stats.configuration.clone(),
                        ] {
                            ui.label(
                                RichText::new(value)
                                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                                    .color(theme.text_primary),
                            );
                        }
                        ui.end_row();
                    }
                });
        },
    )
}

fn form(ui: &mut egui::Ui, theme: &Theme, label: &str, value: &str) {
    widgets::form_row(ui, theme, label, None, |ui| {
        ui.label(
            RichText::new(value)
                .font(theme::font_regular(theme::TEXT_SECONDARY))
                .color(theme.text_primary),
        );
    });
}
