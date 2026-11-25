//! Home: the story editor on the left, voice and output settings on the right.
//!
//! Two columns above 900 px of content width, stacked below it. In both cases
//! every region is one vertical `ScrollArea` with its own `id_salt`, and the
//! centred content column lives *inside* the scroll area so the wheel also
//! works over the margins.

use eframe::egui::{self, RichText};

use crate::app::{format_index, App, ExportResultLine, Tab};
use crate::config::{Format, BITRATES};
use crate::models::{prefix_label, voice_label};
use crate::problem::Problem;
use crate::theme::{self, Theme};
use crate::ui::widgets;

const RIGHT_COLUMN: f32 = 380.0;
const LEFT_MIN: f32 = 420.0;
const COLUMN_GAP: f32 = 24.0;
const STACK_BELOW: f32 = 900.0;
pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    theme::scroll_handles(ui, &theme);
    page_head(app, ui, &theme);
    let stacked = ui.available_width() < STACK_BELOW;
    app.probe_note(|probe| probe.stacked = stacked);
    if stacked {
        stacked_page(app, ui, &theme);
    } else {
        columns(app, ui, &theme);
    }
}

/// The one header row of the page: title, word count and the import buttons.
/// It shares the sidebar's header height, so the two dividers line up.
fn page_head(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    let stats = app.story.stats();
    let words = stats.words;
    let chars = stats.chars;
    let estimate = stats.duration_label();
    let head = widgets::page_header(ui, theme, "Story text", |ui| {
        // At 150 % scale the title leaves less room than the full counter and
        // two buttons need. Shorten the counter, then drop it, rather than
        // letting it push the buttons off the header.
        let remaining = ui.available_width();
        if remaining >= 230.0 {
            let text = if remaining < 330.0 {
                format!("{} w · {} c", thousands(words), thousands(chars))
            } else if remaining < 470.0 {
                format!(
                    "{} words · {} characters",
                    thousands(words),
                    thousands(chars)
                )
            } else {
                format!(
                    "{} words · {} characters · about {}",
                    thousands(words),
                    thousands(chars),
                    estimate
                )
            };
            let counter = widgets::secondary(ui, theme, text);
            app.probe_note(|probe| probe.counter = Some(counter.rect));
        }
        if app.cfg.network.reddit_enabled && widgets::ghost_button(ui, theme, "Import").clicked() {
            app.import.open();
        }
        if widgets::ghost_button(ui, theme, "Paste")
            .on_hover_text("Paste from the clipboard")
            .clicked()
        {
            app.paste_into_editor();
        }
    });
    app.probe_note(|probe| probe.page_rule_y = Some(head.bottom() - 0.5));
}

fn columns(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    // Home uses the whole page width: no centred, capped column here.
    let content = ui.available_rect_before_wrap();

    let right_width = RIGHT_COLUMN.min((content.width() - LEFT_MIN - COLUMN_GAP).max(280.0));
    let left_width = (content.width() - right_width - COLUMN_GAP).max(240.0);
    let left_rect =
        egui::Rect::from_min_size(content.min, egui::vec2(left_width, content.height()));
    let right_rect = egui::Rect::from_min_max(
        egui::pos2(content.right() - right_width, content.top()),
        content.max,
    );

    let mut editor_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(left_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    editor_ui.set_clip_rect(left_rect);
    editor_column(app, &mut editor_ui, theme);

    let mut side_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(right_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    side_ui.set_clip_rect(right_rect);
    settings_column(app, &mut side_ui, theme, right_rect);

    ui.allocate_rect(content, egui::Sense::hover());
    app.region("page column", content, false);
}

/// The editor region: optional source line, the box and its hint. The box is
/// the only scrolling thing in this column, and the hint plus one 24 px margin
/// are reserved *before* it is measured, so the box takes all the rest.
fn editor_column(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    source_line(app, ui, theme);

    // Reserved first: the footer is the 24 px hint row above a 24 px margin.
    let hint = ui.text_style_height(&egui::TextStyle::Body) + theme::SPACE_1;
    let bottom_margin = theme::SPACE_5;
    // The card's frame and padding belong to the box, not to the scrolling area.
    let chrome = theme::CARD_PADDING as f32 * 2.0 + 2.0;
    let font = theme::font_regular(theme::TEXT_EDITOR);
    let row = ui.fonts_mut(|fonts| fonts.row_height(&font)) + ui.spacing().extra_text_line_spacing;
    let body = (ui.available_height() - hint - bottom_margin - chrome).max(row * 4.0);
    let response = editor_card(app, ui, theme, body);
    app.probe_note(|probe| probe.editor_bottom = Some(response.rect.bottom()));
    app.region("editor card", response.rect, true);

    ui.add_space(theme::SPACE_1);
    ui.horizontal(|ui| widgets::secondary(ui, theme, "Ctrl+Enter exports"));
    ui.add_space(bottom_margin);
}

/// Where the editor text came from, with the attribution line for descriptions.
fn source_line(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    let Some(source) = app.source.clone() else {
        return;
    };
    ui.horizontal(|ui| {
        widgets::tiny(ui, theme, source.line());
        if widgets::link_button(ui, theme, "Copy attribution").clicked() {
            ui.ctx().copy_text(source.attribution());
        }
    });
    ui.add_space(theme::SPACE_2);
}

fn stacked_page(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    egui::ScrollArea::vertical()
        .id_salt("home_page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::page_column(ui, f32::INFINITY, |ui| {
                // Stacked, the editor scrolls on its own instead of turning the
                // page into one very tall card.
                let font = theme::font_regular(theme::TEXT_EDITOR);
                let row = ui.fonts_mut(|fonts| fonts.row_height(&font));
                let response = editor_card(app, ui, theme, row * 14.0);
                app.probe_note(|probe| probe.editor_bottom = Some(response.rect.bottom()));
                app.region("editor card", response.rect, true);
                ui.add_space(theme::SPACE_2);
                ui.horizontal(|ui| widgets::secondary(ui, theme, "Ctrl+Enter exports"));

                ui.add_space(theme::SPACE_5);
                let cards = voice_card(app, ui, theme);
                ui.add_space(theme::SPACE_3);
                let output = output_card(app, ui, theme);
                app.region("voice card", cards, true);
                app.region("output card", output, true);

                ui.add_space(theme::SPACE_4);
                let bar = action_bar(app, ui, theme);
                app.region("action bar", bar, true);
                app.probe_note(|probe| probe.pinned_bottom = None);
                ui.add_space(theme::SPACE_4);
            });
        });
}

/// A bordered editor card. Returns the frame response so the caller can record
/// where the editor ends.
fn editor_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme, height: f32) -> egui::Response {
    let font = theme::font_regular(theme::TEXT_EDITOR);
    let row = ui.fonts_mut(|fonts| fonts.row_height(&font)) + ui.spacing().extra_text_line_spacing;
    // As many rows as the given height holds, so a short story still gets a
    // full-height box; a long one grows past it and scrolls instead of being
    // clipped.
    let rows = ((height / row.max(1.0)).floor() as usize).max(4);
    let mut focused = false;
    let frame = egui::Frame::NONE
        .fill(theme.card_bg)
        .stroke(egui::Stroke::new(1.0, theme.border))
        .corner_radius(egui::CornerRadius::same(theme::RADIUS_CARD))
        .inner_margin(egui::Margin::same(theme::CARD_PADDING))
        .show(ui, |ui| {
            // The editor's own scroll area is the only bar in this column. A
            // solid bar takes layout space, so the text is never under it and
            // the bar never touches the card's frame.
            let output = egui::ScrollArea::vertical()
                .id_salt("home_text")
                .auto_shrink([false, false])
                .max_height(height)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let mut wrap_width = 0.0f32;
                    let mut layouter = |ui: &egui::Ui, buffer: &dyn egui::TextBuffer, wrap: f32| {
                        wrap_width = wrap;
                        let mut job = egui::text::LayoutJob::simple(
                            buffer.as_str().to_owned(),
                            theme::font_regular(theme::TEXT_EDITOR),
                            theme.text_primary,
                            wrap,
                        );
                        for section in &mut job.sections {
                            section.format.line_height =
                                Some(theme::TEXT_EDITOR * theme::EDITOR_LINE_HEIGHT);
                        }
                        ui.fonts_mut(|fonts| fonts.layout_job(job))
                    };
                    let edit = egui::TextEdit::multiline(&mut app.text)
                        .frame(egui::Frame::NONE)
                        .desired_rows(rows)
                        .desired_width(f32::INFINITY)
                        .font(theme::font_regular(theme::TEXT_EDITOR))
                        .text_color(theme.text_primary)
                        .hint_text("Paste or type your story here…")
                        .margin(egui::Margin::same(0))
                        .layouter(&mut layouter);
                    let response = ui.add(edit);
                    if std::mem::take(&mut app.focus_editor) {
                        // An import just landed: take focus and put the caret at the
                        // start of the story, where reading begins.
                        response.request_focus();
                        if let Some(mut state) =
                            egui::text_edit::TextEditState::load(ui.ctx(), response.id)
                        {
                            state
                                .cursor
                                .set_char_range(Some(egui::text::CCursorRange::one(
                                    egui::text::CCursor::new(0),
                                )));
                            state.store(ui.ctx(), response.id);
                        }
                    }
                    focused = response.has_focus();
                    (response.rect, wrap_width)
                });
            app.probe_note(|probe| {
                probe.editor_text = Some(output.inner.0);
                probe.editor_wrap = Some(output.inner.1);
                probe.editor_inner = Some(output.inner_rect);
            });
        });

    if focused {
        ui.painter().rect_stroke(
            frame.response.rect,
            egui::CornerRadius::same(theme::RADIUS_CARD),
            egui::Stroke::new(1.0, theme.accent),
            egui::StrokeKind::Outside,
        );
    }
    frame.response
}

/// Right column: the cards scroll, the export bar stays pinned underneath.
fn settings_column(app: &mut App, ui: &mut egui::Ui, theme: &Theme, rect: egui::Rect) {
    let bar_height = app
        .home_bar_height
        .max(theme::CONTROL_HEIGHT * 2.0)
        .min(rect.height() * 0.5);
    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.bottom() - bar_height),
        rect.max,
    );
    let cards_rect = egui::Rect::from_min_max(
        rect.min,
        egui::pos2(
            rect.right(),
            (bar_rect.top() - theme::SPACE_3).max(rect.top()),
        ),
    );

    let mut cards_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cards_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    cards_ui.set_clip_rect(cards_rect);
    let scroll = egui::ScrollArea::vertical()
        .id_salt("home_cards")
        .auto_shrink([false, false])
        .show(&mut cards_ui, |ui| {
            // The width left after the solid scroll bar, never the full column:
            // otherwise the cards run underneath the bar.
            ui.set_width(ui.available_width());
            let voice = voice_card(app, ui, theme);
            app.region("voice card", voice, true);
            ui.add_space(theme::SPACE_3);
            let output = output_card(app, ui, theme);
            app.region("output card", output, true);
            ui.add_space(theme::SPACE_3);
        });
    app.probe_note(|probe| probe.right_inner = Some(scroll.inner_rect));

    let mut bar_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bar_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    bar_ui.set_clip_rect(bar_rect);
    let bar = action_bar(app, &mut bar_ui, theme);
    app.region("action bar", bar, false);
    // The bar's bottom is the column's bottom: it is pinned there, whatever its
    // content measured.
    app.probe_note(|probe| probe.pinned_bottom = Some(bar_rect.bottom()));
    let measured = bar_ui.min_rect().height();
    if measured > 1.0 {
        app.home_bar_height = measured + theme::SPACE_1;
    }
}

fn voice_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    widgets::card_titled(
        ui,
        theme,
        "Voice",
        Some("What the story is read in."),
        |ui| {
            if app.models.is_empty() {
                widgets::secondary(ui, theme, "No model found in the models folder.");
                ui.add_space(theme::SPACE_2);
                if widgets::link_button(ui, theme, "Add one in Settings").clicked() {
                    app.tab = Tab::Settings;
                }
                ui.add_space(theme::SPACE_3);
            }

            // Model: label and its muted version/size on one line, then the
            // dropdown at the full card width.
            ui.horizontal(|ui| {
                widgets::muted(ui, theme, "Model");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(model) = app.selected_model() {
                        widgets::tiny(
                            ui,
                            theme,
                            format!(
                                "{} · {}",
                                version_label(&model.version),
                                crate::models::human_size(
                                    app.model_sizes.get(&model.id).copied().unwrap_or(0)
                                )
                            ),
                        );
                    }
                });
            });
            ui.add_space(theme::SPACE_1);
            let model_text = app
                .selected_model()
                .map(|m| m.display())
                .unwrap_or_else(|| "No model".to_string());
            let width = ui.available_width();
            egui::ComboBox::from_id_salt("model")
                .width(width)
                .selected_text(model_text)
                .show_ui(ui, |ui| {
                    let options: Vec<(usize, String)> = app
                        .models
                        .iter()
                        .enumerate()
                        .map(|(index, model)| (index, model.display()))
                        .collect();
                    for (index, label) in options {
                        let selected = app.model_index == Some(index);
                        if ui.selectable_label(selected, label).clicked() && !selected {
                            app.select_model(index);
                        }
                    }
                });

            ui.add_space(theme::SPACE_3);
            widgets::muted(ui, theme, "Voice");
            ui.add_space(theme::SPACE_1);
            let voice_text = app
                .voice
                .as_deref()
                .map(|voice| {
                    format!(
                        "{} · {}",
                        prefix_label(crate::models::voice_prefix(voice)),
                        voice_label(voice)
                    )
                })
                .unwrap_or_else(|| "No voice".to_string());
            let width = ui.available_width();
            egui::ComboBox::from_id_salt("voice")
                .width(width)
                .selected_text(voice_text)
                .show_ui(ui, |ui| {
                    let mut groups: Vec<(String, Vec<String>)> = app
                        .voices
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    groups.sort_by_key(|(prefix, _)| prefix_rank(prefix));
                    for (prefix, voices) in groups {
                        ui.label(
                            RichText::new(prefix_label(&prefix))
                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                .color(theme.text_secondary),
                        );
                        for voice in voices {
                            let selected = app.voice.as_deref() == Some(voice.as_str());
                            if ui.selectable_label(selected, voice_label(&voice)).clicked()
                                && !selected
                            {
                                app.select_voice(voice);
                            }
                        }
                        ui.add_space(2.0);
                    }
                });
            if let Some(error) = app.voices_error.clone() {
                ui.add_space(theme::SPACE_1);
                widgets::problem(ui, theme, &Problem::model(error));
            }

            ui.add_space(theme::SPACE_3);
            ui.horizontal(|ui| {
                widgets::muted(ui, theme, "Speed");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::link_button(ui, theme, "Reset").clicked() {
                        app.cfg.last.speed = 1.0;
                        app.mark_dirty();
                    }
                    ui.label(
                        RichText::new(format!("{:.2}×", app.cfg.last.speed))
                            .font(theme::font_medium(theme::TEXT_SECONDARY))
                            .color(theme.text_primary),
                    );
                });
            });
            ui.add_space(theme::SPACE_1);
            let mut speed = app.cfg.last.speed;
            if widgets::slider(
                ui,
                theme,
                &mut speed,
                crate::config::SPEED_MIN..=crate::config::SPEED_MAX,
                Some(0.01),
            )
            .changed()
            {
                app.cfg.last.speed = speed;
                app.mark_dirty();
            }
        },
    )
}

fn output_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    widgets::card_titled(
        ui,
        theme,
        "Output",
        Some("Format, quality and where the file goes."),
        |ui| {
            widgets::muted(ui, theme, "Format");
            ui.add_space(theme::SPACE_1);
            let labels: Vec<&str> = Format::ALL.iter().map(|format| format.label()).collect();
            let current = format_index(app.cfg.last.format);
            if let Some(index) = widgets::segmented(ui, theme, &labels, current) {
                app.cfg.last.format = Format::ALL[index];
                app.mark_dirty();
            }

            // Only meaningful for MP3, so it only exists for MP3.
            if app.cfg.last.format == Format::Mp3 {
                ui.add_space(theme::SPACE_3);
                ui.horizontal(|ui| {
                    widgets::muted(ui, theme, "Bitrate");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("bitrate")
                            .width(120.0)
                            .selected_text(format!("{} kbps", app.cfg.last.bitrate))
                            .show_ui(ui, |ui| {
                                for rate in BITRATES {
                                    let selected = app.cfg.last.bitrate == rate;
                                    if ui
                                        .selectable_label(selected, format!("{rate} kbps"))
                                        .clicked()
                                    {
                                        app.cfg.last.bitrate = rate;
                                        app.mark_dirty();
                                    }
                                }
                            });
                    });
                });
            }

            ui.add_space(theme::SPACE_3);
            widgets::muted(ui, theme, "Folder");
            ui.add_space(theme::SPACE_1);
            let folder = app.cfg.folders.export_dir.display().to_string();
            let buttons = 150.0;
            let label_width = (ui.available_width() - buttons).max(80.0);
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(label_width, theme::CONTROL_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        widgets::path_label(ui, theme, &folder, 34);
                    },
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_directory(&app.cfg.folders.export_dir)
                            .pick_folder()
                        {
                            app.cfg.folders.export_dir = dir;
                            app.mark_dirty();
                        }
                    }
                    if widgets::link_button(ui, theme, "Open").clicked() {
                        if let Err(e) = crate::sys::open_folder(&app.cfg.folders.export_dir) {
                            app.notice = Some(format!("Could not open the folder: {e}"));
                        }
                    }
                });
            });
            if !app.cfg.folders.export_dir.is_dir() {
                ui.add_space(theme::SPACE_1);
                widgets::problem(ui, theme, &Problem::missing_folder());
            }

            ui.add_space(theme::SPACE_3);
            widgets::muted(ui, theme, "File name");
            ui.add_space(theme::SPACE_1);
            let suffix = format!(".{}", app.cfg.last.format.extension());
            let suffix_width = 52.0;
            ui.horizontal(|ui| {
                let field = (ui.available_width() - suffix_width).max(80.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.cfg.last.file_name)
                        .hint_text("From the text")
                        .desired_width(field)
                        .text_color(theme.text_primary),
                );
                if response.changed() {
                    app.mark_dirty();
                }
                ui.label(
                    RichText::new(suffix)
                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                        .color(theme.text_muted),
                );
            });
        },
    )
}

/// The pinned action bar: primary button or live progress, then the outcome.
fn action_bar(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    widgets::hairline(ui, theme);
    ui.add_space(theme::SPACE_3);
    let start = ui.cursor().top();

    if app.exporting {
        crate::ui::progress::inline(app, ui, theme);
    } else {
        let blocker = app.export_blocker();
        let enabled = blocker.is_none();
        let response = widgets::primary_button(ui, theme, "Export audio", enabled);
        if let Some(reason) = blocker {
            let problem = Problem::export(reason);
            response
                .clone()
                .on_disabled_hover_text(format!("{} {}", problem.message, problem.hint));
        }
        if response.clicked() {
            app.start_export();
        }
    }

    results(app, ui, theme);
    let bottom = ui.cursor().top().max(start);
    egui::Rect::from_min_max(
        egui::pos2(ui.max_rect().left(), start),
        egui::pos2(ui.max_rect().right(), bottom),
    )
}

fn results(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    let mut open: Option<std::path::PathBuf> = None;

    match app.result.clone() {
        Some(ExportResultLine::Saved(path)) => {
            ui.add_space(theme::SPACE_2);
            let shown = path.display().to_string();
            ui.horizontal_wrapped(|ui| {
                widgets::secondary(
                    ui,
                    theme,
                    format!("Saved: {}", crate::paths::middle_ellipsis(&shown, 52)),
                )
                .on_hover_text(&shown);
                if widgets::link_button(ui, theme, "Show in folder").clicked() {
                    open = Some(path.clone());
                }
            });
        }
        Some(ExportResultLine::Error(message)) => {
            ui.add_space(theme::SPACE_2);
            widgets::problem(ui, theme, &Problem::export(message));
        }
        None => {}
    }

    if let Some(path) = open {
        if let Err(e) = crate::sys::show_in_folder(&path) {
            app.notice = Some(format!("Could not open the folder: {e}"));
        }
    }

    if let Some(stats) = app.stats.clone() {
        ui.add_space(theme::SPACE_1);
        widgets::tiny(
            ui,
            theme,
            format!(
                "{:.1} s audio · RTF {:.2} · {:.1} LUFS · {:.1} dBTP",
                stats.audio_seconds, stats.realtime_factor, stats.final_lufs, stats.final_peak_dbtp
            ),
        );
    }
}

/// Male voices sort above female ones in the picker.
fn prefix_rank(prefix: &str) -> u8 {
    match prefix {
        "am" | "bm" | "em" | "hm" | "im" | "jm" | "pm" | "zm" => 0,
        "af" | "bf" | "ef" | "ff" | "hf" | "if" | "jf" | "pf" | "zf" => 1,
        _ => 2,
    }
}

fn version_label(version: &str) -> String {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        String::new()
    } else if trimmed.starts_with('v') || trimmed.starts_with('V') {
        trimmed.to_string()
    } else {
        format!("v{trimmed}")
    }
}

fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}
