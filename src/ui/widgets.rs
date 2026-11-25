//! Small building blocks that read every colour and font from the theme.
//!
//! Sizes, radii, padding and type sizes come from [`crate::theme`], so a widget
//! never carries a hardcoded pixel count of its own beyond a line thickness.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui,
    Vec2,
};

use crate::problem::Problem;
use crate::theme::{self, Theme};

/// Runs `add` in a column that starts at the page's left edge (the same x as
/// the page title) and is at most `max_width` wide.
///
/// Always called *inside* the page's scroll area, never around it: the scroll
/// area stays the outermost widget so the wheel also works beside the column.
pub fn page_column<R>(ui: &mut Ui, max_width: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let area = ui.available_rect_before_wrap();
    let width = area.width().min(max_width).max(120.0);
    let left = area.left();
    let rect = egui::Rect::from_min_size(
        egui::pos2(left, area.top()),
        Vec2::new(width, area.height()),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(*ui.layout()));
    // Clip to the column's width only. `rect` is measured from the content
    // cursor, which a scroll area shifts up by the scroll offset, so using its
    // bottom as a clip line culls everything below the fold once the page
    // scrolls: the widgets are still laid out (the content height and the
    // scroll bar stay correct) but nothing below that line is ever painted.
    // Vertical clipping belongs to the scroll area.
    let viewport = ui.clip_rect();
    let column = egui::Rect::from_min_max(
        egui::pos2(rect.left(), viewport.top()),
        egui::pos2(rect.right(), viewport.bottom()),
    );
    child.set_clip_rect(viewport.intersect(column));
    #[cfg(any(test, feature = "bench"))]
    record_column_clip(ui, child.clip_rect());
    let result = add(&mut child);
    // Consume the height the column actually used: without this the enclosing
    // scroll area sees an empty child and believes the page fits.
    let used = child.min_rect();
    ui.allocate_rect(
        egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, used.max.y)),
        Sense::hover(),
    );
    result
}

/// A 1 px hairline across the current width.
pub fn hairline(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1.0, theme.border),
    );
}

/// A card: the surface step above the page, hairline border, no shadow.
///
/// Returns the card's rect so callers can record it or anchor a tooltip.
pub fn card(ui: &mut Ui, theme: &Theme, add: impl FnOnce(&mut Ui)) -> egui::Rect {
    #[cfg(any(test, feature = "bench"))]
    let mut content = Rect::NOTHING;
    let outer = egui::Frame::NONE
        .fill(theme.card_bg)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_CARD))
        .inner_margin(egui::Margin::same(theme::CARD_PADDING))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
            #[cfg(any(test, feature = "bench"))]
            {
                content = ui.min_rect();
            }
        })
        .response
        .rect;
    #[cfg(any(test, feature = "bench"))]
    record_card(ui, outer, content);
    outer
}

/// A card with a section title and an optional one-line muted description.
pub fn card_titled(
    ui: &mut Ui,
    theme: &Theme,
    title: &str,
    description: Option<&str>,
    add: impl FnOnce(&mut Ui),
) -> egui::Rect {
    card(ui, theme, |ui| {
        ui.label(
            RichText::new(title)
                .font(theme::font_medium(theme::TEXT_SECTION))
                .color(theme.text_primary),
        );
        if let Some(text) = description {
            ui.add_space(theme::SPACE_1);
            ui.label(
                RichText::new(text)
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme.text_secondary),
            );
        }
        // Eight points between the title block and its controls is enough;
        // the old 12 made every card look padded for padding's sake.
        ui.add_space(theme::SPACE_2);
        add(ui)
    })
}

/// A settings section: 16 px semibold title, one muted line, then the card.
pub fn section(ui: &mut Ui, theme: &Theme, title: &str, description: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::font_medium(theme::TEXT_SECTION))
            .color(theme.text_primary),
    );
    ui.add_space(theme::SPACE_1);
    ui.label(
        RichText::new(description)
            .font(theme::font_regular(theme::TEXT_SECONDARY))
            .color(theme.text_secondary),
    );
    ui.add_space(theme::SPACE_2);
}

/// Fixed-height page header: title on the left, accessories on the right,
/// closed by a hairline on the header's bottom edge.
///
/// Every page draws one of these at the very top of its own area, and the
/// sidebar draws one at the same height, so all header dividers share one y.
pub fn page_header(ui: &mut Ui, theme: &Theme, title: &str, right: impl FnOnce(&mut Ui)) -> Rect {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, theme::HEADER_HEIGHT), Sense::hover());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child.spacing_mut().item_spacing.x = theme::SPACE_1;
    child.label(
        RichText::new(title)
            .font(theme::font_medium(theme::TEXT_PAGE_TITLE))
            .color(theme.text_primary),
    );
    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), right);
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        Stroke::new(1.0, theme.border),
    );
    rect
}

/// Secondary text, 12.5 px.
pub fn secondary(ui: &mut Ui, theme: &Theme, text: impl Into<String>) -> Response {
    ui.label(
        RichText::new(text.into())
            .font(theme::font_regular(theme::TEXT_SECONDARY))
            .color(theme.text_secondary),
    )
}

/// A control label: body size, muted but still AA.
pub fn muted(ui: &mut Ui, theme: &Theme, text: impl Into<String>) -> Response {
    ui.label(
        RichText::new(text.into())
            .font(theme::font_regular(theme::TEXT_BODY))
            .color(theme.text_muted),
    )
}

/// Quiet 12.5 px line for stats and paths.
pub fn tiny(ui: &mut Ui, theme: &Theme, text: impl Into<String>) -> Response {
    ui.label(
        RichText::new(text.into())
            .font(theme::font_regular(theme::TEXT_SECONDARY))
            .color(theme.text_muted),
    )
}

/// A friendly error: title, one sentence, and a next step.
///
/// The tint is a solid mix of the palette's danger colour and card surface, so
/// it follows every theme. Raw engine and OS text never reaches this widget;
/// [`Problem`] has already replaced it.
pub fn problem(ui: &mut Ui, theme: &Theme, problem: &Problem) -> Response {
    egui::Frame::NONE
        .fill(theme::mix(theme.card_bg, theme.danger, 0.1))
        .stroke(Stroke::new(
            1.0,
            theme::mix(theme.border, theme.danger, 0.55),
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .inner_margin(egui::Margin::symmetric(
            theme::SPACE_3 as i8,
            theme::SPACE_2 as i8,
        ))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(&problem.title)
                    .font(theme::font_medium(theme::TEXT_SECONDARY + 0.5))
                    .color(theme.danger),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(&problem.message)
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme.text_primary),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(&problem.hint)
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme.text_secondary),
            );
        })
        .response
}

/// The one filled button a view is allowed to have, greyed out when disabled.
pub fn primary_button(ui: &mut Ui, theme: &Theme, label: &str, enabled: bool) -> Response {
    let text = RichText::new(label)
        .font(theme::font_medium(theme::TEXT_BODY))
        .color(if enabled {
            theme.accent_solid_text
        } else {
            theme.text_muted
        });
    let button = egui::Button::new(text)
        .fill(if enabled {
            theme.accent_solid
        } else {
            theme.card_bg
        })
        .stroke(Stroke::new(
            1.0,
            if enabled {
                theme.accent_solid
            } else {
                theme.border
            },
        ))
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .min_size(Vec2::new(
            ui.available_width(),
            theme::CONTROL_HEIGHT + theme::SPACE_1,
        ));
    ui.add_enabled(enabled, button)
}

/// A 32 pt square icon button. Timeline glyphs were tiny labels before; this
/// gives them the same target size as every other control.
pub fn icon_button(ui: &mut Ui, theme: &Theme, glyph: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let fill = if response.is_pointer_button_down_on() {
        theme.accent_bg
    } else if response.hovered() {
        theme.surface_hover
    } else {
        Color32::TRANSPARENT
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::RADIUS_CONTROL), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        theme::font_medium(12.0),
        theme.text_primary,
    );
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(theme::RADIUS_CONTROL),
            Stroke::new(1.5, theme.accent),
            StrokeKind::Inside,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Secondary button: surface fill, hairline border.
pub fn ghost_button(ui: &mut Ui, theme: &Theme, label: &str) -> Response {
    let text = RichText::new(label)
        .font(theme::font_medium(theme::TEXT_SECONDARY + 0.5))
        .color(theme.text_primary);
    let button = egui::Button::new(text)
        .fill(theme.card_bg)
        .stroke(Stroke::new(1.0, theme.border))
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .min_size(Vec2::new(64.0, theme::CONTROL_HEIGHT));
    ui.add(button)
}

/// Borderless text button, used for links such as "Show in folder".
///
/// It is still a real button with a 32 pt hit area, not a 13 pt label: links
/// are actions and should be as easy to press as the controls beside them.
pub fn link_button(ui: &mut Ui, theme: &Theme, label: &str) -> Response {
    let text = RichText::new(label)
        .font(theme::font_medium(theme::TEXT_SECONDARY))
        .color(theme.accent);
    let response = ui.add(
        egui::Button::new(text)
            .frame(false)
            .min_size(Vec2::new(0.0, 32.0)),
    );
    if response.hovered() {
        let rect = response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.0,
            Stroke::new(1.0, theme.accent),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Segmented control filling the width: `WAV | MP3 | FLAC | OGG`.
///
/// Returns the newly clicked index, if any.
pub fn segmented(ui: &mut Ui, theme: &Theme, labels: &[&str], selected: usize) -> Option<usize> {
    let count = labels.len().max(1) as f32;
    let gap = theme::SPACE_1;
    let total = ui.available_width();
    let width = ((total - gap * (count - 1.0)) / count).max(40.0);
    let mut clicked = None;
    // At a 150 % scale on the minimum window, three or four labels are wider
    // than the control column. Let them wrap onto a second row instead of
    // painting past the card's right edge.
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (index, label) in labels.iter().enumerate() {
            let active = index == selected;
            let text = RichText::new(*label)
                .font(theme::font_medium(theme::TEXT_SECONDARY))
                .color(if active {
                    theme.accent_solid_text
                } else {
                    theme.text_secondary
                });
            let button = egui::Button::new(text)
                .fill(if active { theme.accent } else { theme.card_bg })
                .stroke(Stroke::new(
                    1.0,
                    if active { theme.accent } else { theme.border },
                ))
                .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
                .min_size(Vec2::new(width, theme::CONTROL_HEIGHT));
            if ui.add(button).clicked() && !active {
                clicked = Some(index);
            }
        }
    });
    clicked
}

/// A labelled on/off switch that fills the row.
///
/// Clicking anywhere on the row toggles it; Space flips it when focused.
pub fn switch(ui: &mut Ui, theme: &Theme, on: &mut bool, label: &str) -> bool {
    let width = ui.available_width().max(120.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, theme::CONTROL_HEIGHT), Sense::click());
    let mut changed = false;
    if response.clicked() {
        response.request_focus();
        *on = !*on;
        changed = true;
    }
    if response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Space)) {
        *on = !*on;
        changed = true;
    }

    let track = egui::Rect::from_center_size(
        egui::pos2(rect.right() - 19.0, rect.center().y),
        Vec2::new(38.0, 21.0),
    );
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::RADIUS_CONTROL),
            theme.surface_hover,
        );
    }
    painter.text(
        egui::pos2(track.left() - theme::SPACE_2, rect.center().y),
        Align2::RIGHT_CENTER,
        if *on { "On" } else { "Off" },
        theme::font_medium(theme::TEXT_SECONDARY),
        if *on {
            theme.accent
        } else {
            theme.text_secondary
        },
    );
    painter.text(
        egui::pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::font_regular(theme::TEXT_BODY),
        theme.text_primary,
    );

    let track_fill = if *on {
        theme.accent
    } else {
        theme::mix(theme.card_bg, theme.text_muted, 0.38)
    };
    painter.rect_filled(track, CornerRadius::same(11), track_fill);
    let knob_x = if *on {
        track.right() - 10.5
    } else {
        track.left() + 10.5
    };
    painter.circle_filled(
        egui::pos2(knob_x, track.center().y),
        7.5,
        if *on {
            theme.accent_solid_text
        } else {
            theme.text_muted
        },
    );
    if response.has_focus() {
        painter.rect_stroke(
            track.expand(3.0),
            CornerRadius::same(12),
            Stroke::new(1.5, theme.accent),
            StrokeKind::Outside,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    changed
}

/// A flat slider: 4 px track, accent fill, accent thumb.
///
/// egui's own slider paints its rail and its handle from one widget colour,
/// which cannot give a muted rail with an accent thumb, so the two are drawn
/// here. `knob_text` is painted inside the thumb.
pub fn slider_with(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: Option<f32>,
    knob_text: Option<&str>,
) -> Response {
    let width = ui.available_width().max(40.0);
    slider_body(ui, theme, value, range, step, knob_text, width)
}

/// `slider_with`, but the track is exactly `width` wide instead of filling the
/// room. The settings control column needs this: a track that fills a
/// right-aligned column has no defined width at all.
fn slider_body(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: Option<f32>,
    knob_text: Option<&str>,
    width: f32,
) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click_and_drag());
    let (lo, hi) = (*range.start(), *range.end());
    let span = (hi - lo).max(f32::EPSILON);

    if ui.is_enabled() && (response.dragged() || response.clicked()) {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            let t = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            let mut next = lo + t * span;
            if let Some(step) = step {
                next = (next / step).round() * step;
            }
            next = next.clamp(lo, hi);
            if (next - *value).abs() > f32::EPSILON {
                *value = next;
                response.mark_changed();
            }
        }
    }

    let t = ((*value - lo) / span).clamp(0.0, 1.0);
    let center_y = rect.center().y;
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left(), center_y - 2.0),
        egui::pos2(rect.right(), center_y + 2.0),
    );
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(2), theme.border);
    let filled = rect.width() * t;
    if filled > 1.0 {
        painter.rect_filled(
            egui::Rect::from_min_size(track.min, Vec2::new(filled, 4.0)),
            CornerRadius::same(2),
            theme.accent,
        );
    }
    let thumb = egui::pos2(rect.left() + rect.width() * t, center_y);
    match knob_text {
        Some(text) => {
            painter.circle_filled(thumb, 11.0, theme.accent);
            painter.text(
                thumb,
                Align2::CENTER_CENTER,
                text,
                theme::font_medium(10.5),
                theme.accent_solid_text,
            );
        }
        None => {
            if response.hovered() || response.dragged() {
                painter.circle_filled(thumb, 11.0, theme.accent.gamma_multiply(0.25));
            }
            painter.circle_filled(thumb, 8.0, theme.accent);
        }
    }
    if response.hovered() || response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    response
}

/// A flat slider without a label in the knob.
pub fn slider(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: Option<f32>,
) -> Response {
    slider_with(ui, theme, value, range, step, None)
}

/// Fixed width of a form row's label column. Every row on Settings and
/// Captions reserves it, so every control starts at the same x.
pub const LABEL_COLUMN: f32 = 260.0;

/// Width a styled slider's track asks for, when the row has the room.
pub const SLIDER_WIDTH: f32 = 220.0;

/// The one slider on Settings and Captions: numeric box with its unit on the
/// left, flat track and filled accent thumb on the right.
///
/// Returns true when either part changed the value.
pub fn styled_slider(
    ui: &mut Ui,
    theme: &Theme,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: f32,
    decimals: usize,
    suffix: &str,
) -> bool {
    let box_width = 78.0;
    let track = SLIDER_WIDTH.min((ui.available_width() - box_width - theme::SPACE_2).max(80.0));
    // Right-to-left: the track first (so it sits on the right), the box after
    // it (so it sits to the left of the track).
    let mut changed =
        slider_body(ui, theme, value, range.clone(), Some(step), None, track).changed();
    let response = ui.add_sized(
        Vec2::new(box_width, theme::CONTROL_HEIGHT),
        egui::DragValue::new(value)
            .range(range)
            .speed(step as f64)
            .fixed_decimals(decimals)
            .suffix(suffix),
    );
    if response.changed() {
        changed = true;
    }
    changed
}

/// One row of a form: label and hint in a fixed [`LABEL_COLUMN`] block on the
/// left, the control right-aligned in the width left over.
///
/// The row height is bounded by the measured label block (minimum
/// [`CONTROL_HEIGHT`]), never by the space the page has left: a nested
/// `with_layout(right_to_left(Align::Center))` given an unbounded box takes the
/// whole remaining height and centres the control in it, which is exactly what
/// stretched every row before. Nothing here is clipped or fixed-height.
pub fn form_row<R>(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    hint: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    ui.add_space(theme::SPACE_3);
    let available = ui.available_width();
    // At very small logical widths (a minimum window at 150 % scale) a fixed
    // label column and a 120 pt control cannot share a row. Stack them rather
    // than letting the control run past the card edge.
    if available < 360.0 {
        return form_row_stacked(ui, theme, label, hint, control);
    }
    let label_width = LABEL_COLUMN.min((available * 0.5).max(120.0));
    let control_width = (available - label_width - theme::SPACE_4).max(120.0);
    let corner = ui.cursor().min;

    // The label block first, in a box that is zero-tall until its content fills
    // it, so its measured height is the text's height and nothing else.
    let label_rect = Rect::from_min_size(corner, Vec2::new(label_width, 0.0));
    let mut labels = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(label_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    labels.set_width(label_width);
    labels.spacing_mut().item_spacing.y = 2.0;
    labels.label(
        RichText::new(label)
            .font(theme::font_regular(theme::TEXT_BODY))
            .color(theme.text_primary),
    );
    if let Some(hint) = hint {
        labels.label(
            RichText::new(hint)
                .font(theme::font_regular(theme::TEXT_SECONDARY))
                .color(theme.text_secondary),
        );
    }
    let label_h = labels.min_rect().height();
    let left_h = label_h.max(theme::CONTROL_HEIGHT);

    // The control gets its own bounded box beside the label block, vertically
    // centred in it, so its height can never follow the page height.
    let control_rect = Rect::from_min_size(
        egui::pos2(corner.x + available - control_width, corner.y),
        Vec2::new(control_width, left_h),
    );
    let mut control_area = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(control_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    control_area.spacing_mut().item_spacing.x = theme::SPACE_2;
    let inner = control_area.allocate_ui_with_layout(
        Vec2::new(control_width, left_h),
        egui::Layout::right_to_left(egui::Align::Center),
        control,
    );

    let row = Rect::from_min_size(corner, Vec2::new(available, left_h));
    ui.allocate_rect(row, Sense::hover());
    #[cfg(any(test, feature = "bench"))]
    record_row(ui, row, inner.response.rect, label_h);
    ui.add_space(theme::SPACE_3);
    inner.inner
}

/// The narrow-window form row: label and hint above a full-width control.
fn form_row_stacked<R>(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    hint: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let left = ui.cursor().min.x;
    let width = ui.available_width();
    let labels = ui
        .vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                RichText::new(label)
                    .font(theme::font_regular(theme::TEXT_BODY))
                    .color(theme.text_primary),
            );
            if let Some(hint) = hint {
                ui.label(
                    RichText::new(hint)
                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                        .color(theme.text_secondary),
                );
            }
        })
        .response
        .rect;
    ui.add_space(theme::SPACE_2);
    let response = ui.horizontal(|ui| {
        ui.set_width(width);
        control(ui)
    });
    let control_rect = response.response.rect;
    let row = Rect::from_min_max(
        egui::pos2(left, labels.top()),
        egui::pos2(left + width, control_rect.bottom()),
    );
    ui.allocate_rect(row, Sense::hover());
    #[cfg(any(test, feature = "bench"))]
    record_row(ui, row, control_rect, labels.height());
    ui.add_space(theme::SPACE_3);
    response.inner
}

/// One [`form_row`], as the headless layout tests see it.
#[cfg(any(test, feature = "bench"))]
#[derive(Clone, Copy, Debug)]
pub struct FormRow {
    pub row: Rect,
    pub control: Rect,
    /// Height the label block asked for, `CONTROL_HEIGHT` at the very least.
    pub label_height: f32,
}

/// Every [`form_row`] drawn in the last frame. Only tests read this.
#[cfg(any(test, feature = "bench"))]
pub fn form_rows(ctx: &egui::Context) -> Vec<FormRow> {
    ctx.data(|data| data.get_temp::<(f64, Vec<FormRow>)>(rows_id()))
        .map(|(_, rows)| rows)
        .unwrap_or_default()
}

/// Outer and content rect of every [`card`] drawn in the last frame.
#[cfg(any(test, feature = "bench"))]
pub fn cards(ctx: &egui::Context) -> Vec<(Rect, Rect)> {
    ctx.data(|data| data.get_temp::<(f64, Vec<(Rect, Rect)>)>(cards_id()))
        .map(|(_, cards)| cards)
        .unwrap_or_default()
}

#[cfg(any(test, feature = "bench"))]
fn rows_id() -> egui::Id {
    egui::Id::unique("bd-form-rows")
}

#[cfg(any(test, feature = "bench"))]
fn cards_id() -> egui::Id {
    egui::Id::unique("bd-cards")
}

/// The clip rect of the page column in the last frame. Only tests read this.
#[cfg(any(test, feature = "bench"))]
pub fn column_clips(ctx: &egui::Context) -> Vec<Rect> {
    ctx.data(|data| data.get_temp::<(f64, Vec<Rect>)>(clips_id()))
        .map(|(_, clips)| clips)
        .unwrap_or_default()
}

#[cfg(any(test, feature = "bench"))]
fn clips_id() -> egui::Id {
    egui::Id::unique("bd-column-clips")
}

#[cfg(any(test, feature = "bench"))]
fn record_column_clip(ui: &Ui, clip: Rect) {
    push(ui, clips_id(), clip);
}

#[cfg(any(test, feature = "bench"))]
fn record_row(ui: &Ui, row: Rect, control: Rect, label_height: f32) {
    push(
        ui,
        rows_id(),
        FormRow {
            row,
            control,
            label_height,
        },
    );
}

#[cfg(any(test, feature = "bench"))]
fn record_card(ui: &Ui, outer: Rect, content: Rect) {
    push(ui, cards_id(), (outer, content));
}

/// Collects one frame's measurements, discarding the previous frame's.
#[cfg(any(test, feature = "bench"))]
fn push<T: 'static + Clone + Send + Sync>(ui: &Ui, id: egui::Id, value: T) {
    let time = ui.input(|input| input.time);
    ui.ctx().data_mut(|data| {
        let mut entry: (f64, Vec<T>) = data.get_temp(id).unwrap_or((time, Vec::new()));
        if entry.0 != time {
            entry.0 = time;
            entry.1.clear();
        }
        entry.1.push(value);
        data.insert_temp(id, entry);
    });
}

/// A path that takes whatever width the row has left, shortened with a middle
/// ellipsis. Put it after the buttons inside a right-to-left row so it lands in
/// the flexible middle column with the buttons still on the right edge.
pub fn path_fill(ui: &mut Ui, theme: &Theme, path: &str) -> Response {
    let width = ui.available_width().max(24.0);
    let char_width = 7.0;
    let chars = ((width / char_width) as usize).clamp(8, 240);
    let shown = crate::paths::middle_ellipsis(path, chars);
    ui.add(
        egui::Label::new(
            RichText::new(shown)
                .font(theme::font_regular(theme::TEXT_SECONDARY))
                .color(theme.text_secondary),
        )
        .truncate(),
    )
    .on_hover_text(path)
}

/// Path shown with a middle ellipsis, plus a tooltip carrying the full path.
pub fn path_label(ui: &mut Ui, theme: &Theme, path: &str, max_chars: usize) -> Response {
    let shown = crate::paths::middle_ellipsis(path, max_chars);
    ui.add(
        egui::Label::new(
            RichText::new(shown)
                .font(theme::font_regular(theme::TEXT_SECONDARY))
                .color(theme.text_secondary),
        )
        .truncate(),
    )
    .on_hover_text(path)
}

/// Round colour swatch with a selection ring and a named tooltip.
pub fn swatch(ui: &mut Ui, theme: &Theme, color: Color32, selected: bool, name: &str) -> Response {
    // 30 pt hit area around an 8 pt dot: quiet, but big enough to press.
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    let painter = ui.painter();
    painter.circle_filled(rect.center(), 8.0, color);
    if selected {
        painter.circle_stroke(rect.center(), 11.5, Stroke::new(2.0, theme.text_primary));
    } else if response.hovered() {
        painter.circle_stroke(rect.center(), 11.5, Stroke::new(1.0, theme.text_muted));
    }
    let tooltip = if selected {
        format!("{name} · selected")
    } else {
        format!("Use {name}")
    };
    let response = response.on_hover_text(tooltip);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}
