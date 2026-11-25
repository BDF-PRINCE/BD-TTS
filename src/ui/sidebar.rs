//! Left sidebar: wordmark, tabs and the engine status card.

use eframe::egui::{self, Align2, Color32, CornerRadius, RichText, Sense, Stroke};
use eframe::epaint::Shape;

use crate::app::{App, Tab};
use crate::engine::progress::JobProgress;
use crate::engine::worker::EngineStatus;
use crate::problem::Problem;
use crate::theme::{self, Theme};
use crate::ui::widgets;

/// Hover text with the full model description.
pub const MODEL_TOOLTIP: &str = "Kokoro 82M Full Precision · v1.0.0 · CPU · 337 MB";

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    header(app, ui, &theme);

    // The status card is pinned before the navigation is laid out. Reserving
    // its real measured height first means a fifth nav item or a 150 % zoom
    // can only clip navigation, never push the pinned card off the window.
    let status = egui::Panel::bottom("sidebar_status")
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            left: theme::SPACE_3 as i8,
            right: theme::SPACE_3 as i8,
            bottom: theme::SPACE_4 as i8,
            top: 0,
        }))
        .show(ui, |ui| status_card(app, ui, &theme));
    app.probe_note(|probe| probe.status_card = Some(status.inner.rect));

    ui.add_space(theme::SPACE_5);
    // At a 150 % scale on the minimum window the sidebar has about 400 pt of
    // logical height. Tighten the rows there so all five destinations remain
    // reachable instead of the last one disappearing under the status card.
    let compact = ui.available_height() < 280.0;
    nav_item(app, ui, Tab::Home, "Home", Icon::Home, compact);
    ui.add_space(theme::SPACE_1);
    nav_item(app, ui, Tab::Captions, "Captions", Icon::Captions, compact);
    ui.add_space(theme::SPACE_1);
    nav_item(
        app,
        ui,
        Tab::Production,
        "Production",
        Icon::Production,
        compact,
    );
    ui.add_space(theme::SPACE_1);
    nav_item(
        app,
        ui,
        Tab::Benchmark,
        "Benchmark",
        Icon::Benchmark,
        compact,
    );
    ui.add_space(theme::SPACE_1);
    nav_item(app, ui, Tab::Settings, "Settings", Icon::Sliders, compact);
}

fn header(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    // The wordmark starts where the nav icons start: item inset plus icon inset.
    let left = ui.max_rect().left() + theme::SPACE_3 + theme::SPACE_4;
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), theme::HEADER_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter();
    // One mark, no tagline, vertically centred in the shared 72 px header.
    painter.text(
        egui::pos2(left, row.center().y),
        Align2::LEFT_CENTER,
        "BD-TTS",
        theme::font_serif(22.0),
        theme.text_primary,
    );
    painter.hline(
        row.x_range(),
        row.bottom() - 0.5,
        Stroke::new(1.0, theme.border),
    );
    app.probe_note(|probe| probe.sidebar_rule_y = Some(row.bottom() - 0.5));
}

#[derive(Clone, Copy)]
enum Icon {
    Home,
    Captions,
    Production,
    Benchmark,
    Sliders,
}

fn nav_item(app: &mut App, ui: &mut egui::Ui, tab: Tab, label: &str, icon: Icon, compact: bool) {
    let theme = app.theme;
    let active = app.tab == tab;
    let row_height = if compact {
        theme::CONTROL_HEIGHT - 6.0
    } else {
        theme::CONTROL_HEIGHT + theme::SPACE_1
    };
    let (row, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_height), Sense::click());
    let item = egui::Rect::from_min_max(
        egui::pos2(row.left() + theme::SPACE_3, row.top()),
        egui::pos2(row.right() - theme::SPACE_3, row.bottom()),
    );

    // The active page is an accent tint with accent text: no extra marker bar.
    if active {
        ui.painter().rect_filled(
            item,
            CornerRadius::same(theme::RADIUS_CONTROL),
            theme.accent_bg,
        );
    } else if response.hovered() {
        ui.painter().rect_filled(
            item,
            CornerRadius::same(theme::RADIUS_CONTROL),
            theme.surface_hover,
        );
    }

    let fg = if active {
        // The accent tint is the surface; the label is the accent lightened
        // just enough to stay readable on it.
        theme.accent_text
    } else if response.hovered() {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let icon_center = egui::pos2(item.left() + theme::SPACE_4 + 9.0, item.center().y);
    match icon {
        Icon::Home => home_icon(ui.painter(), icon_center, fg),
        Icon::Captions => captions_icon(ui.painter(), icon_center, fg),
        Icon::Production => production_icon(ui.painter(), icon_center, fg),
        Icon::Benchmark => benchmark_icon(ui.painter(), icon_center, fg),
        Icon::Sliders => sliders_icon(ui.painter(), icon_center, fg, theme.bg_sidebar),
    }
    ui.painter().text(
        egui::pos2(icon_center.x + 22.0, item.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::font_medium(theme::TEXT_BODY),
        fg,
    );

    if response.has_focus() {
        ui.painter().rect_stroke(
            item.shrink(1.0),
            CornerRadius::same(theme::RADIUS_CONTROL),
            Stroke::new(1.5, theme.accent),
            egui::StrokeKind::Inside,
        );
    }

    // The custom-painted row is still a real selectable control for assistive
    // technology, and Enter/Space activate it when it has keyboard focus.
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, active, label));
    let activated = response.clicked()
        || (response.has_focus()
            && ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Space)));
    if activated {
        app.set_tab(tab);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Lucide-style house: roof and walls as one outline, plus a door.
fn home_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.75, color);
    let (x, y) = (center.x, center.y);
    let outline = vec![
        egui::pos2(x - 9.0, y - 0.5),
        egui::pos2(x, y - 9.0),
        egui::pos2(x + 9.0, y - 0.5),
        egui::pos2(x + 9.0, y + 8.5),
        egui::pos2(x - 9.0, y + 8.5),
        egui::pos2(x - 9.0, y - 0.5),
    ];
    painter.add(Shape::line(outline, stroke));
    let door = vec![
        egui::pos2(x - 2.5, y + 8.5),
        egui::pos2(x - 2.5, y + 3.0),
        egui::pos2(x + 2.5, y + 3.0),
        egui::pos2(x + 2.5, y + 8.5),
    ];
    painter.add(Shape::line(door, stroke));
}

/// Lucide-style captions: a rounded frame with two subtitle lines.
fn captions_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.75, color);
    let frame = egui::Rect::from_center_size(center, egui::vec2(19.0, 15.0));
    painter.rect_stroke(
        frame,
        CornerRadius::same(3),
        stroke,
        egui::StrokeKind::Inside,
    );
    for (offset_y, width) in [(3.0, 11.0), (-3.0, 7.0)] {
        painter.line_segment(
            [
                egui::pos2(center.x - width * 0.5, center.y + offset_y),
                egui::pos2(center.x + width * 0.5, center.y + offset_y),
            ],
            Stroke::new(1.5, color),
        );
    }
}

/// Lucide-style layers: production as three stacked, staggered plates.
fn production_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.75, color);
    for (offset_y, inset) in [(-5.0, 0.0), (1.0, 2.5), (7.0, 5.0)] {
        let rect = egui::Rect::from_center_size(
            egui::pos2(center.x, center.y + offset_y),
            egui::vec2(18.0 - inset * 2.0, 7.0),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(2),
            stroke,
            egui::StrokeKind::Inside,
        );
    }
}

/// Lucide-style bar chart: three measured bars on a baseline.
fn benchmark_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32) {
    let stroke = Stroke::new(1.75, color);
    let base = center.y + 8.0;
    painter.line_segment(
        [
            egui::pos2(center.x - 9.0, base),
            egui::pos2(center.x + 9.0, base),
        ],
        stroke,
    );
    for (offset, height) in [(-5.0, 9.0), (0.0, 15.0), (5.0, 6.0)] {
        let x = center.x + offset;
        painter.line_segment(
            [egui::pos2(x, base), egui::pos2(x, base - height)],
            Stroke::new(3.0, color),
        );
    }
}

/// Lucide-style sliders: three rails with a knob on each.
fn sliders_icon(painter: &egui::Painter, center: egui::Pos2, color: Color32, bg: Color32) {
    let stroke = Stroke::new(1.75, color);
    let (x, y) = (center.x, center.y);
    for (offset, knob) in [(-6.0, 3.5), (0.0, -3.5), (6.0, 1.5)] {
        painter.line_segment(
            [
                egui::pos2(x - 9.0, y + offset),
                egui::pos2(x + 9.0, y + offset),
            ],
            stroke,
        );
        let knob_center = egui::pos2(x + knob, y + offset);
        painter.circle_filled(knob_center, 2.6, bg);
        painter.circle_stroke(knob_center, 2.6, stroke);
    }
}

/// Everything the status card shows, derived only from the engine state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusParts {
    pub dot: Color32,
    pub title: String,
    pub subtitle: String,
    /// Full text for the hover tooltip; an error keeps its whole reason here.
    pub tooltip: String,
    /// The title is coloured red for an error, primary text otherwise.
    pub title_is_danger: bool,
}

/// Maps one engine state to the dot colour, title and detail line.
///
/// Pure on purpose: the card, the tooltip and the unit test all read this one
/// mapping, so no page can invent a second status source.
pub fn status_parts(
    status: &EngineStatus,
    progress: Option<&JobProgress>,
    theme: &Theme,
    threads: usize,
) -> StatusParts {
    let parts = |dot: Color32, title: &str, subtitle: String| StatusParts {
        tooltip: format!("{title}\n{subtitle}\n{MODEL_TOOLTIP}"),
        dot,
        title: title.to_string(),
        subtitle,
        title_is_danger: false,
    };
    let detail = |provider: &str, version: &str| {
        let provider = if provider.to_ascii_lowercase().contains("cpu") {
            "CPU"
        } else {
            provider
        };
        format!("{provider} · {threads} threads · v{version}")
    };
    match status {
        EngineStatus::Ready { provider, version } => {
            parts(theme.ok, "Kokoro Ready", detail(provider, version))
        }
        EngineStatus::Loading => parts(theme.warn, "Loading model…", detail("CPU", "…")),
        EngineStatus::Generating => {
            let title = match progress {
                Some(progress) if progress.total > 0 => {
                    format!("Generating · chunk {} of {}", progress.done, progress.total)
                }
                _ => "Generating · preparing".to_string(),
            };
            let stage = progress.map_or("Preparing", |progress| progress.stage.label());
            let mut parts = parts(theme.info, &title, format!("{stage} · {} threads", threads));
            parts.tooltip = format!("{title}\n{stage}\n{MODEL_TOOLTIP}");
            parts
        }
        EngineStatus::Idle => parts(theme.text_muted, "Model unloaded", detail("CPU", "…")),
        EngineStatus::NoModel => parts(theme.warn, "No model", detail("CPU", "…")),
        EngineStatus::Error(reason) => {
            let problem = Problem::engine(reason.clone());
            StatusParts {
                dot: theme.danger,
                title: problem.title.clone(),
                subtitle: problem.message.clone(),
                tooltip: format!("{}\n{}\n{}", problem.title, problem.message, problem.hint),
                title_is_danger: true,
            }
        }
    }
}

fn status_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Response {
    let parts = status_parts(
        &app.status,
        app.live.as_ref().map(|live| &live.progress),
        theme,
        app.cfg.performance.threads,
    );
    let title_color = if parts.title_is_danger {
        theme.danger
    } else {
        theme.text_primary
    };
    // Layout first, paint second: the dot is placed at the measured centre of
    // the two-line text block, never from a font-height calculation.
    let rect = widgets::card(ui, theme, |ui| {
        ui.horizontal(|ui| {
            ui.add_space(theme::SPACE_4);
            let text = ui
                .vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(
                            RichText::new(&parts.title)
                                .font(theme::font_medium(theme::TEXT_BODY))
                                .color(title_color),
                        )
                        .truncate(),
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&parts.subtitle)
                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                .color(theme.text_secondary),
                        )
                        .truncate(),
                    );
                })
                .response
                .rect;
            let dot = egui::pos2(text.left() - theme::SPACE_4 * 0.5, text.center().y);
            ui.painter().circle_filled(dot, 4.0, parts.dot);
            app.probe_note(|probe| {
                probe.status_dot = Some(dot);
                probe.status_text = Some(text);
            });
        });
    });
    ui.interact(rect, ui.scope_id().with("status-card"), Sense::hover())
        .on_hover_text(parts.tooltip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    fn theme() -> Theme {
        ThemeId::Dark.theme(None)
    }

    #[test]
    fn every_engine_state_maps_to_a_colour_title_and_subtitle() {
        let theme = theme();
        let cases: [(EngineStatus, Color32, &str); 5] = [
            (EngineStatus::Loading, theme.warn, "Loading model…"),
            (EngineStatus::Idle, theme.text_muted, "Model unloaded"),
            (EngineStatus::NoModel, theme.warn, "No model"),
            (
                EngineStatus::Generating,
                theme.info,
                "Generating · chunk 3 of 9",
            ),
            (
                EngineStatus::Ready {
                    provider: "cpu".into(),
                    version: "1.0.0".into(),
                },
                theme.ok,
                "Kokoro Ready",
            ),
        ];
        let mut progress = JobProgress::new(9);
        progress.done = 3;
        for (status, dot, title) in cases {
            let parts = status_parts(&status, Some(&progress), &theme, 8);
            assert_eq!(parts.dot, dot, "{status:?}");
            assert_eq!(parts.title, title, "{status:?}");
            if matches!(status, EngineStatus::Ready { .. }) {
                assert_eq!(parts.subtitle, "CPU · 8 threads · v1.0.0");
            }
            assert!(!parts.title_is_danger);
            assert!(parts.tooltip.contains(title), "{status:?}");
        }
    }

    #[test]
    fn an_error_shows_friendly_copy_and_never_the_raw_reason() {
        let theme = theme();
        let raw = format!(
            "{}
  at C:\\Secret\\graph.bin (os error 2)",
            "x".repeat(60)
        );
        let parts = status_parts(&EngineStatus::Error(raw.clone()), None, &theme, 8);
        assert_eq!(parts.dot, theme.danger);
        assert_eq!(parts.title, "The speech engine needs attention");
        assert!(parts.title_is_danger);
        assert!(!parts.subtitle.contains(&raw));
        assert!(!parts.tooltip.contains(&raw));
        assert!(parts.tooltip.contains("log"), "{}", parts.tooltip);
    }

    #[test]
    fn generating_without_progress_still_names_the_state() {
        let parts = status_parts(&EngineStatus::Generating, None, &theme(), 8);
        assert!(parts.title.starts_with("Generating"));
    }
}
