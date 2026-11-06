//! Live export progress, in the Home action bar and as a floating card.

use eframe::egui::{self, RichText};

use crate::app::{App, Tab};
use crate::engine::progress::format_seconds;
use crate::paths;
use crate::theme::{self, Theme};
use crate::ui::widgets;

/// The rich progress block: stage, chunk count, bar, elapsed, measured speed,
/// dynamically calculated remaining time and the finish clock.
pub fn inline(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    // The bar may move thirty times a second, but the strings beside it are
    // read from a clock that ticks four times a second: nobody reads "elapsed"
    // faster than that, and rebuilding them every frame is wasted work.
    let elapsed = app.readout_elapsed();
    let Some(live) = app.live.as_ref() else {
        return;
    };
    let progress = &live.progress;
    let stage = progress.stage.label();
    let percent_label = progress.percent_label();
    let fraction = progress.percent();
    let elapsed = format_seconds(elapsed.as_secs_f64());
    let remaining = progress.remaining_seconds();
    let eta = remaining.map(|seconds| paths::clock_after(seconds.round() as u64));
    let average = progress.average_chunk_seconds();
    let chars_per_second = progress.chars_per_second();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new(stage)
                .font(theme::font_medium(theme::TEXT_SECONDARY))
                .color(theme.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(&percent_label)
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme.text_secondary),
            );
        });
    });
    ui.add_space(theme::SPACE_1);
    ui.add(
        egui::ProgressBar::new(fraction)
            .desired_width(ui.available_width())
            .text(RichText::new(format!("{:.0}%", fraction * 100.0)).size(theme::TEXT_SECONDARY))
            .fill(theme.accent)
            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL)),
    );
    ui.add_space(theme::SPACE_2);

    let mut cancel = false;
    ui.horizontal_wrapped(|ui| {
        widgets::tiny(ui, theme, format!("Elapsed {elapsed}"));
        if let Some(remaining) = remaining {
            widgets::tiny(ui, theme, format!("· {} left", format_seconds(remaining)));
        }
        if let Some(eta) = eta {
            widgets::tiny(ui, theme, format!("· ETA {eta}"));
        }
        if let Some(average) = average {
            widgets::tiny(ui, theme, format!("· {average:.1} s/chunk"));
        }
        if let Some(rate) = chars_per_second {
            widgets::tiny(ui, theme, format!("· {rate:.0} chars/s"));
        }
        if widgets::ghost_button(ui, theme, "Cancel").clicked() {
            cancel = true;
        }
    });
    if cancel {
        app.worker.cancel();
    }
}

/// On every tab except Home, the running job follows the user in the
/// bottom-right corner. It is fed by the same `App::live` state, so switching
/// pages never resets the numbers.
pub fn floating(app: &mut App, ctx: &egui::Context) {
    if !app.exporting || app.tab == Tab::Home || app.live.is_none() {
        return;
    }
    let theme = app.theme;
    egui::Area::new(egui::Id::unique("bd-export-progress"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-24.0, -24.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::NONE
                .fill(theme.card_bg)
                .stroke(egui::Stroke::new(1.0, theme.border))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CARD))
                .inner_margin(egui::Margin::same(theme::CARD_PADDING))
                .show(ui, |ui| {
                    ui.set_width(320.0);
                    inline(app, ui, &theme);
                });
        });
}
