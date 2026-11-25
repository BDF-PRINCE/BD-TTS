//! The start-up note about Reddit's client ID.
//!
//! The import cannot fetch anything until the app has a client ID, so this says
//! it once, in full, before the user presses Fetch and meets an HTTP 403: what
//! is missing, why Reddit asks for it, and that it costs nothing and signs
//! nothing in. Two ways out, and a box that keeps it from ever coming back.

use eframe::egui::{self, CornerRadius, RichText, Stroke, Vec2};

use crate::app::{App, Tab};
use crate::net::reddit::APPS_URL;
use crate::theme::{self, Theme};
use crate::ui::widgets;

/// Widest the note gets, so the paragraphs stay readable on a wide window.
const WIDTH: f32 = 560.0;
/// Inset before the "do not show again" box, measured from the text column.
const BOX_INSET: f32 = 30.0;
/// Footer buttons match the app's control height: quiet, but not tiny.
const BUTTON_HEIGHT: f32 = theme::CONTROL_HEIGHT;

pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.reddit_intro_open {
        return;
    }
    let theme = app.theme;
    let mut open = true;
    let mut answer = FooterAnswer::default();

    let available = ctx.content_rect().shrink(24.0);
    let width = WIDTH.min(available.width().max(320.0));
    // At 150 % on the minimum window there are only 400 logical points of
    // height. Tighten the note's breathing room there so the footer still fits.
    let tight = available.height() < 500.0;
    let window = egui::Window::new("Reddit import")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_width(width)
        .max_width(width)
        .max_height(available.height())
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(
                RichText::new("The Import button needs a Reddit app ID")
                    .font(theme::font_medium(theme::TEXT_SECTION))
                    .color(theme.text_primary),
            );
            ui.add_space(if tight {
                theme::SPACE_2
            } else {
                theme::SPACE_3
            });
            paragraphs(ui, &theme);
            ui.add_space(if tight {
                theme::SPACE_1
            } else {
                theme::SPACE_2
            });
            ui.hyperlink_to("reddit.com/prefs/apps", APPS_URL);
            ui.add_space(if tight {
                theme::SPACE_2
            } else {
                theme::SPACE_4
            });
            widgets::hairline(ui, &theme);
            ui.add_space(if tight {
                theme::SPACE_2
            } else {
                theme::SPACE_3
            });
            answer = footer(ui, &theme, &mut app.reddit_intro_remember);
            ui.add_space(if tight {
                theme::SPACE_1
            } else {
                theme::SPACE_2
            });
        });
    if let Some(window) = window {
        app.probe_note(|probe| {
            probe
                .overlay_rects
                .push(("reddit intro", window.response.rect));
        });
    }

    // The box is the promise, so it is stored the moment it changes — ticking
    // and then closing with the window's X still keeps the note away for good.
    if app.reddit_intro_remember != app.cfg.network.reddit_intro_dismissed {
        app.cfg.network.reddit_intro_dismissed = app.reddit_intro_remember;
        app.mark_dirty();
    }

    if answer.add_api {
        app.reddit_intro_open = false;
        app.tab = Tab::Settings;
        app.settings_jump_network = true;
    } else if answer.stay_anonymous || !open {
        app.reddit_intro_open = false;
    }
}

/// Which button the footer was answered with, and where its parts landed.
struct FooterAnswer {
    add_api: bool,
    stay_anonymous: bool,
    box_rect: egui::Rect,
    add_api_rect: egui::Rect,
}

impl Default for FooterAnswer {
    fn default() -> Self {
        Self {
            add_api: false,
            stay_anonymous: false,
            box_rect: egui::Rect::NOTHING,
            add_api_rect: egui::Rect::NOTHING,
        }
    }
}

/// The bottom row: box on the left, the two buttons pinned right.
fn footer(ui: &mut egui::Ui, theme: &Theme, remember: &mut bool) -> FooterAnswer {
    let mut answer = FooterAnswer::default();
    ui.horizontal(|ui| {
        // The theme's control height is a floor; the note asks for a quieter
        // footer than the rest of the window.
        ui.spacing_mut().interact_size.y = BUTTON_HEIGHT;
        ui.add_space(BOX_INSET);
        answer.box_rect = ui
            .checkbox(
                remember,
                RichText::new("Do not show again")
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme.text_secondary),
            )
            .rect;
        // Content-sized buttons: the shared primary button fills its row, which
        // here would paint straight over the box.
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let add = compact_button(ui, theme, "Add Reddit API", true);
            answer.add_api_rect = add.rect;
            answer.add_api = add.clicked();
            ui.add_space(theme::SPACE_2);
            answer.stay_anonymous = compact_button(ui, theme, "Stay anonymous", false).clicked();
        });
    });
    answer
}

fn paragraphs(ui: &mut egui::Ui, theme: &Theme) {
    for text in [
        "The import reads a thread from Reddit, and Reddit now answers only for a registered app. \
         Without an app ID a fetch stops at HTTP 403, whatever the post is.",
        "The ID is free and anonymous: create an app at reddit.com/prefs/apps, choose \"installed \
         app\", then paste the ID shown under its name into the Network section of Settings. \
         Nothing signs in, and no password or secret is stored — the ID stays on this machine.",
        "Adding it is optional. Until then the Clipboard tab still imports a thread you copy \
         yourself, and the rest of the app never touches the network.",
    ] {
        ui.label(
            RichText::new(text)
                .font(theme::font_regular(theme::TEXT_BODY))
                .color(theme.text_secondary),
        );
        ui.add_space(theme::SPACE_2);
    }
}

/// A button that takes only the space its label needs, at footer height.
fn compact_button(ui: &mut egui::Ui, theme: &Theme, label: &str, primary: bool) -> egui::Response {
    let text = RichText::new(label)
        .font(theme::font_medium(theme::TEXT_SECONDARY + 0.5))
        .color(if primary {
            theme.accent_solid_text
        } else {
            theme.text_primary
        });
    let (fill, stroke) = if primary {
        (theme.accent_solid, theme.accent_solid)
    } else {
        (theme.card_bg, theme.border)
    };
    let button = egui::Button::new(text)
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(theme::RADIUS_CONTROL))
        .wrap_mode(egui::TextWrapMode::Extend)
        .min_size(Vec2::new(0.0, BUTTON_HEIGHT));
    ui.add(button)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;

    /// The shared primary button fills its row, which once painted straight
    /// over the "do not show again" box. The footer's own buttons must not.
    #[test]
    fn the_footer_buttons_leave_the_box_uncovered() {
        let ctx = egui::Context::default();
        let theme = ThemeId::Dark.theme(None);
        crate::theme::apply_theme(&ctx, &theme);
        crate::app::install_fonts(&ctx);

        let mut measured = None;
        let mut remember = false;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(WIDTH, 240.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            measured = Some(footer(ui, &theme, &mut remember));
        });
        output.textures_delta.clear();
        let answer = measured.expect("the footer drew");

        assert!(
            answer.box_rect.width() > 1.0,
            "the box was not drawn at all"
        );
        assert!(
            answer.box_rect.right() <= answer.add_api_rect.left() + 0.5,
            "`Add Reddit API` at {:?} covers the box at {:?}",
            answer.add_api_rect,
            answer.box_rect
        );
        assert!(
            (answer.add_api_rect.height() - BUTTON_HEIGHT).abs() < 0.5,
            "footer buttons are {:.1} pt tall, not {BUTTON_HEIGHT}",
            answer.add_api_rect.height()
        );
        assert!(
            answer.box_rect.left() >= BOX_INSET,
            "the box starts at {:.1} pt, inside the {BOX_INSET} pt inset",
            answer.box_rect.left()
        );
        println!(
            "footer: box {:.0}x{:.0} at x={:.0}..{:.0} · Add Reddit API {:.0}x{:.0} at x={:.0}",
            answer.box_rect.width(),
            answer.box_rect.height(),
            answer.box_rect.left(),
            answer.box_rect.right(),
            answer.add_api_rect.width(),
            answer.add_api_rect.height(),
            answer.add_api_rect.left()
        );
    }
}
