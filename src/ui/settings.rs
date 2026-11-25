//! Settings: one scrolling page of titled card groups.

use eframe::egui::{self, RichText};

use crate::app::App;
use crate::config::{SAMPLE_RATES, UI_SCALE_MAX, UI_SCALE_MIN};
use crate::engine::cache;
use crate::problem::Problem;
use crate::theme::{self, Theme, ThemeId};
use crate::ui::widgets;

/// Widest the settings column gets; it stays left-aligned under the title.
const COLUMN_WIDTH: f32 = 960.0;

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    theme::scroll_handles(ui, &theme);
    let head = widgets::page_header(ui, &theme, "Settings", |ui| {
        // Keep the title and controls apart when the window is narrow or the
        // UI is scaled up; the line is a reassurance, not essential.
        if ui.available_width() >= 280.0 {
            widgets::secondary(ui, &theme, "Everything here is stored on this machine.");
        }
    });
    app.probe_note(|probe| probe.page_rule_y = Some(head.bottom() - 0.5));
    // Where the Network section starts, so the note's "Add Reddit API" button
    // can scroll to it rather than dropping the user at the top of the page.
    let mut network_top = 0.0;
    let output = egui::ScrollArea::vertical()
        .id_salt("settings")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::page_column(ui, COLUMN_WIDTH, |ui| {
                ui.add_space(theme::SPACE_5);

                if let Some(notice) = app.notice.clone() {
                    widgets::problem(ui, &theme, &Problem::settings(notice));
                    ui.add_space(theme::SPACE_4);
                }

                appearance(app, ui, &theme);
                ui.add_space(theme::SPACE_5);
                folders(app, ui, &theme);
                ui.add_space(theme::SPACE_5);
                audio(app, ui, &theme);
                ui.add_space(theme::SPACE_5);
                performance(app, ui, &theme);
                ui.add_space(theme::SPACE_5);
                network_top = ui.cursor().min.y;
                network(app, ui, &theme);
                ui.add_space(theme::SPACE_5);
                about(app, ui, &theme);
                // The page ends here: content plus one fixed 20 pt padding (the
                // 8 px item spacing above this spacer included), and never a
                // filler tied to the viewport height.
                ui.add_space(theme::SPACE_3);
            });

            // Called on the scroll area's own Ui, after the section has been
            // laid out, so egui knows exactly where it is this frame.
            if std::mem::take(&mut app.settings_jump_network) {
                let left = ui.max_rect().left();
                let right = ui.max_rect().right();
                let target = egui::Rect::from_min_max(
                    egui::pos2(left, network_top),
                    egui::pos2(right, network_top + 1.0),
                );
                ui.scroll_to_rect(target, Some(egui::Align::Min));
                ui.ctx().request_repaint();
            }
        });

    // Measurements for the headless layout tests: the scrollable height is the
    // real content plus the 24 px bottom padding, nothing more.
    app.probe_note(|probe| {
        probe.content_height = Some(output.content_size.y - theme::SPACE_5);
        probe.viewport_height = Some(output.inner_rect.height());
        probe.scroll_offset = Some(output.state.clamped_offset().y);
        probe.settings_inner = Some(output.inner_rect);
    });
}

fn appearance(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "Appearance",
        "The interface palette, its accent colour and the scale of the whole UI.",
    );
    app.probe_note(|probe| probe.sections.push("Appearance"));
    widgets::card(ui, theme, |ui| {
        widgets::form_row(ui, theme, "Theme", None, |ui| {
            egui::ComboBox::from_id_salt("theme")
                .width(200.0)
                .selected_text(app.cfg.appearance.theme.label())
                .show_ui(ui, |ui| {
                    for id in ThemeId::ALL {
                        let selected = app.cfg.appearance.theme == id;
                        if ui.selectable_label(selected, id.label()).clicked() {
                            app.cfg.appearance.theme = id;
                            app.mark_dirty();
                        }
                    }
                });
        });
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Accent colour",
            Some("One accent, used by the navigation, sliders, selections and links."),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = theme::SPACE_1;
                    let default_accent = app.cfg.appearance.theme.theme(None).accent;
                    let is_default = app.cfg.appearance.accent.is_none();
                    if widgets::swatch(ui, theme, default_accent, is_default, "Theme default")
                        .clicked()
                        && !is_default
                    {
                        app.cfg.appearance.accent = None;
                        app.mark_dirty();
                    }
                    for (name, rgb) in crate::theme::ACCENTS {
                        let selected = app.cfg.appearance.accent == Some(rgb);
                        let color = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                        if widgets::swatch(ui, theme, color, selected, name).clicked() && !selected
                        {
                            app.cfg.appearance.accent = Some(rgb);
                            app.mark_dirty();
                        }
                    }
                });
            },
        );
        widgets::hairline(ui, theme);

        // 0.8 to 1.5: the value in the box, and 1.0 sits near the start of the
        // track because that is where it belongs on the scale.
        let mut scale = app.cfg.appearance.ui_scale * 100.0;
        let changed = widgets::form_row(
            ui,
            theme,
            "UI scale",
            Some("Scales every page: text, controls and spacing."),
            |ui| {
                widgets::styled_slider(
                    ui,
                    theme,
                    &mut scale,
                    UI_SCALE_MIN * 100.0..=UI_SCALE_MAX * 100.0,
                    5.0,
                    0,
                    "%",
                )
            },
        );
        if changed {
            app.cfg.appearance.ui_scale = (scale / 100.0).clamp(UI_SCALE_MIN, UI_SCALE_MAX);
            app.mark_dirty();
        }
    });
}

fn folders(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "Folders",
        "Where models are read from and where exports are written.",
    );
    app.probe_note(|probe| probe.sections.push("Folders"));
    widgets::card(ui, theme, |ui| {
        let models_dir = app.cfg.folders.models_dir.clone();
        let models_path = models_dir.display().to_string();
        let count = format!("{} model(s) found", app.models.len());
        // Every folder row uses the same grid: fixed label column, a flexible
        // middle for the path and the same two buttons on the right edge.
        widgets::form_row(ui, theme, "Models folder", Some(&count), |ui| {
            if widgets::link_button(ui, theme, "Open").clicked() {
                if let Err(e) = crate::sys::open_folder(&models_dir) {
                    app.notice = Some(format!("Could not open the folder: {e}"));
                }
            }
            if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                if let Some(chosen) = rfd::FileDialog::new()
                    .set_directory(&models_dir)
                    .pick_folder()
                {
                    app.cfg.folders.models_dir = chosen;
                    app.mark_dirty();
                    app.rescan_models();
                }
            }
            widgets::path_fill(ui, theme, &models_path);
        });
        widgets::hairline(ui, theme);

        let export_dir = app.cfg.folders.export_dir.clone();
        let export_path = export_dir.display().to_string();
        widgets::form_row(
            ui,
            theme,
            "Export folder",
            Some("A non-existent folder blocks the export button."),
            |ui| {
                if widgets::link_button(ui, theme, "Open").clicked() {
                    if let Err(e) = crate::sys::open_folder(&export_dir) {
                        app.notice = Some(format!("Could not open the folder: {e}"));
                    }
                }
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    if let Some(chosen) = rfd::FileDialog::new()
                        .set_directory(&export_dir)
                        .pick_folder()
                    {
                        app.cfg.folders.export_dir = chosen;
                        app.mark_dirty();
                    }
                }
                widgets::path_fill(ui, theme, &export_path);
            },
        );
        if !export_dir.is_dir() {
            widgets::problem(ui, theme, &Problem::missing_folder());
        }
    });
}

fn audio(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "Audio",
        "Pauses between sentences, loudness and the exported sample rate.",
    );
    app.probe_note(|probe| probe.sections.push("Audio"));
    widgets::card(ui, theme, |ui| {
        let mut sentence = app.cfg.audio.sentence_pause_ms as f32;
        if widgets::form_row(
            ui,
            theme,
            "Pause after a sentence",
            Some("Silence written between sentences."),
            |ui| widgets::styled_slider(ui, theme, &mut sentence, 0.0..=1_000.0, 10.0, 0, " ms"),
        ) {
            app.cfg.audio.sentence_pause_ms = sentence.round() as u32;
            app.mark_dirty();
        }
        widgets::hairline(ui, theme);

        let mut paragraph = app.cfg.audio.paragraph_pause_ms as f32;
        if widgets::form_row(
            ui,
            theme,
            "Pause after a paragraph",
            Some("Written where the story starts a new paragraph."),
            |ui| widgets::styled_slider(ui, theme, &mut paragraph, 0.0..=2_000.0, 10.0, 0, " ms"),
        ) {
            app.cfg.audio.paragraph_pause_ms = paragraph.round() as u32;
            app.mark_dirty();
        }
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Loudness normalisation",
            Some("Match every export to the same perceived level."),
            |ui| {
                if widgets::switch(ui, theme, &mut app.cfg.audio.normalize, "Enabled") {
                    app.mark_dirty();
                }
            },
        );
        widgets::hairline(ui, theme);

        let mut target = app.cfg.audio.target_lufs;
        if widgets::form_row(
            ui,
            theme,
            "Target loudness",
            Some("The level normalisation aims for."),
            |ui| {
                widgets::styled_slider(
                    ui,
                    theme,
                    &mut target,
                    crate::config::LUFS_MIN..=crate::config::LUFS_MAX,
                    0.1,
                    1,
                    " LUFS",
                )
            },
        ) {
            app.cfg.audio.target_lufs = target;
            app.mark_dirty();
        }
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Sample rate",
            Some("The model produces 24 kHz; higher rates are resampled."),
            |ui| {
                egui::ComboBox::from_id_salt("rate")
                    .width(150.0)
                    .selected_text(format!("{} Hz", app.cfg.audio.sample_rate))
                    .show_ui(ui, |ui| {
                        for rate in SAMPLE_RATES {
                            let selected = app.cfg.audio.sample_rate == rate;
                            if ui
                                .selectable_label(selected, format!("{rate} Hz"))
                                .clicked()
                            {
                                app.cfg.audio.sample_rate = rate;
                                app.mark_dirty();
                            }
                        }
                    });
            },
        );
    });
}

fn performance(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "Performance",
        "Threads used for inference and when the model is released.",
    );
    app.probe_note(|probe| probe.sections.push("Performance"));
    widgets::card(ui, theme, |ui| {
        widgets::form_row(ui, theme, "CPU threads", None, |ui| {
            let mut value = app.cfg.performance.threads;
            if ui
                .add(egui::DragValue::new(&mut value).range(1..=64).speed(0.2))
                .changed()
            {
                app.cfg.performance.threads = value;
                app.mark_dirty();
                app.worker.send(crate::engine::worker::Command::Configure {
                    threads: app.cfg.performance.threads,
                    idle_minutes: app.cfg.performance.idle_unload_minutes,
                });
            }
        });
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Unload after",
            Some("0 keeps the model in memory for the whole session."),
            |ui| {
                let mut value = app.cfg.performance.idle_unload_minutes;
                if ui
                    .add(
                        egui::DragValue::new(&mut value)
                            .range(0..=240)
                            .suffix(" min")
                            .speed(0.2),
                    )
                    .changed()
                {
                    app.cfg.performance.idle_unload_minutes = value;
                    app.mark_dirty();
                    app.worker.send(crate::engine::worker::Command::Configure {
                        threads: app.cfg.performance.threads,
                        idle_minutes: app.cfg.performance.idle_unload_minutes,
                    });
                }
            },
        );
        widgets::hairline(ui, theme);

        // Repeated pieces are cached on disk between exports. The limit keeps
        // it from becoming another folder that grows without bound.
        let stats = app.cache_stats;
        widgets::form_row(
            ui,
            theme,
            "Audio cache",
            Some("Reuses identical speech pieces between exports. Oldest pieces are removed above 256 MB."),
            |ui| {
                if widgets::ghost_button(ui, theme, "Clear").clicked() {
                    app.cache_stats = cache::clear();
                }
                widgets::tiny(
                    ui,
                    theme,
                    format!("{} · {} chunks", stats.size_label(), stats.entries),
                );
            },
        );
    });
}

fn network(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "Network",
        "The Reddit import is the only feature that uses the internet.",
    );
    app.probe_note(|probe| probe.sections.push("Network"));
    widgets::card(ui, theme, |ui| {
        widgets::form_row(
            ui,
            theme,
            "Enable Reddit import",
            Some("Adds the Import button to the story editor."),
            |ui| {
                if widgets::switch(ui, theme, &mut app.cfg.network.reddit_enabled, "Enabled") {
                    app.mark_dirty();
                }
            },
        );
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Reddit client ID",
            Some("The public ID of an installed app at reddit.com/prefs/apps. Reddit answers its JSON addresses for that ID; nothing signs in and no secret is used."),
            |ui| {
                let width = ui.available_width().clamp(120.0, 280.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut app.cfg.network.reddit_client_id)
                        .desired_width(width)
                        .hint_text("Paste the ID from reddit.com/prefs/apps")
                        .text_color(theme.text_primary),
                );
                if response.changed() {
                    app.mark_dirty();
                }
            },
        );
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Where the ID comes from",
            Some("Create an app there and pick \"installed app\"; the ID sits under its name."),
            |ui| {
                ui.hyperlink_to("reddit.com/prefs/apps", crate::net::reddit::APPS_URL);
            },
        );
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Hide NSFW posts",
            Some("Adult posts never appear in a listing."),
            |ui| {
                if widgets::switch(ui, theme, &mut app.cfg.network.hide_nsfw, "Hidden") {
                    app.mark_dirty();
                }
            },
        );
        widgets::hairline(ui, theme);

        widgets::form_row(
            ui,
            theme,
            "Requests",
            Some("At most one request a second, 15 s timeout, 5 MB per response."),
            |ui| {
                widgets::tiny(ui, theme, "reddit.com only · no cookies · no telemetry");
            },
        );
    });
}

fn about(app: &mut App, ui: &mut egui::Ui, theme: &Theme) {
    widgets::section(
        ui,
        theme,
        "About",
        "Version and where this app keeps its files.",
    );
    app.probe_note(|probe| probe.sections.push("About"));
    widgets::card(ui, theme, |ui| {
        widgets::secondary(
            ui,
            theme,
            "Speech is generated on this machine. The only network access is the optional Reddit import.",
        );
        widgets::hairline(ui, theme);

        // The one version string in the UI; it comes from Cargo.toml.
        widgets::form_row(ui, theme, "BD-TTS", None, |ui| {
            ui.label(
                RichText::new(app.version)
                    .font(theme::font_medium(theme::TEXT_SECONDARY))
                    .color(theme.text_primary),
            );
        });
        widgets::hairline(ui, theme);

        let log_dir = crate::paths::log_dir();
        let shown = log_dir.display().to_string();
        widgets::form_row(
            ui,
            theme,
            "Logs",
            Some("Nothing leaves this machine: no accounts, no telemetry."),
            |ui| {
                if widgets::link_button(ui, theme, "Open").clicked() {
                    if let Err(e) = crate::sys::open_folder(&log_dir) {
                        app.notice = Some(format!("Could not open the log folder: {e}"));
                    }
                }
                widgets::path_fill(ui, theme, &shown);
            },
        );
        widgets::hairline(ui, theme);

        let config_path = crate::paths::config_path();
        let shown = config_path.display().to_string();
        widgets::form_row(
            ui,
            theme,
            "Settings file",
            Some("Plain TOML; safe to edit while the app is closed."),
            |ui| {
                widgets::path_fill(ui, theme, &shown);
            },
        );
    });
}
