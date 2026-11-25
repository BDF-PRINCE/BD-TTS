//! Captions: the newest export's text, timeline editing, playback and export.
//!
//! The source is the timing manifest an audio export already wrote, so no
//! model runs here. The newest export is selected automatically when the tab
//! opens and again after each generation; edits stay in memory until exported
//! and can always be rebuilt from the measured timings.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui::{self, RichText, Sense};

use crate::app::App;
use crate::caption::cues::CueSettings;
use crate::caption::formats::{self, AssStyle, CaptionFormat};
use crate::caption::manifest::{self, Entry};
use crate::caption::srt;
use crate::paths;
use crate::playback::Playback;
use crate::problem::Problem;
use crate::theme::{self, Theme};
use crate::ui::widgets;
use crate::waveform::{self, Waveform};

const COLUMN_WIDTH: f32 = 960.0;
const TIMELINE_HEIGHT: f32 = 320.0;

#[derive(Clone, Debug)]
pub struct EditedCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

pub struct CaptionsPage {
    pub entries: Vec<Entry>,
    pub selected: Option<PathBuf>,
    pub settings: CueSettings,
    pub folder: String,
    pub name: String,
    pub format: CaptionFormat,
    pub result: Option<Result<PathBuf, String>>,
    pub text_result: Option<Result<PathBuf, String>>,
    pub cues: Vec<EditedCue>,
    pub cues_source: Option<PathBuf>,
    pub dirty: bool,
    /// Set when the tab opens or a generation finishes: pick the newest export.
    pub auto_select: bool,
    /// Manifest files are listed on a short-lived worker, never in a frame.
    entries_rx: Option<Receiver<Vec<Entry>>>,
    entries_select_newest: bool,
    pub playback: Playback,
    pub seek_to: Option<u64>,
    /// Decoded peak data for the selected master.
    pub waveform: Option<Waveform>,
    pub waveform_rx: Option<Receiver<Result<Waveform, String>>>,
    pub waveform_path: Option<PathBuf>,
    pub waveform_error: Option<String>,
    pub zoom: f32,
    pub view_start_s: f64,
    pub selected_cue: Option<usize>,
    /// The manifest chunk chosen for targeted regeneration.
    pub punch_segment: Option<usize>,
    pub punch_text: String,
    pub ass_style: AssStyle,
}

impl Default for CaptionsPage {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            selected: None,
            settings: CueSettings::default(),
            folder: String::new(),
            name: String::new(),
            format: CaptionFormat::default(),
            result: None,
            text_result: None,
            cues: Vec::new(),
            cues_source: None,
            dirty: false,
            auto_select: true,
            entries_rx: None,
            entries_select_newest: false,
            playback: Playback::new(),
            seek_to: None,
            waveform: None,
            waveform_rx: None,
            waveform_path: None,
            waveform_error: None,
            zoom: 1.0,
            view_start_s: 0.0,
            selected_cue: None,
            punch_segment: None,
            punch_text: String::new(),
            ass_style: AssStyle::default(),
        }
    }
}

impl CaptionsPage {
    /// Starts a manifest refresh. `select_newest` is set when the tab opened or
    /// a generation just finished; otherwise the current selection is kept.
    /// The file listing and JSON parsing happen off the UI thread, so opening
    /// Captions after a long session cannot stall a frame.
    pub fn refresh(&mut self, select_newest: bool) {
        if self.entries_rx.is_some() {
            self.entries_select_newest |= select_newest;
            return;
        }
        self.entries_select_newest = select_newest;
        let (tx, rx) = mpsc::channel();
        self.entries_rx = Some(rx);
        let spawned = std::thread::Builder::new()
            .name("bd-tts-manifests".into())
            .spawn(move || {
                let _ = tx.send(manifest::list());
            });
        if spawned.is_err() {
            self.entries_rx = None;
            self.result = Some(Err("Could not read the caption exports.".into()));
        }
    }

    /// Polls the worker started by [`refresh`]. Called from the top of the
    /// Captions page, before any card is laid out.
    pub fn poll_entries(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.entries_rx.take() else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(50));
        match receiver.try_recv() {
            Ok(entries) => {
                self.entries = entries;
                self.apply_refreshed_entries();
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.entries_rx = Some(receiver);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.result = Some(Err("Could not read the caption exports.".into()));
            }
        }
    }

    pub fn loading(&self) -> bool {
        self.entries_rx.is_some()
    }

    fn apply_refreshed_entries(&mut self) {
        let select_newest = std::mem::take(&mut self.entries_select_newest);
        let keep = !select_newest
            && self
                .selected
                .as_ref()
                .is_some_and(|path| self.entries.iter().any(|entry| &entry.path == path));
        if keep {
            // A punch rewrites the selected manifest in place. Rebuild its cues
            // and peak data while keeping the same export selected.
            self.rebuild();
            self.reload_waveform();
            return;
        }
        match self.entries.first().map(|entry| entry.path.clone()) {
            Some(path) => self.select(path),
            None => {
                self.selected = None;
                self.cues.clear();
                self.cues_source = None;
                self.dirty = false;
                self.playback.stop();
            }
        }
    }

    /// Selects a manifest and rebuilds the editable timeline from its timings.
    pub fn select(&mut self, path: PathBuf) {
        self.selected = Some(path);
        self.result = None;
        self.text_result = None;
        self.playback.stop();
        self.waveform = None;
        self.waveform_rx = None;
        self.waveform_path = None;
        self.view_start_s = 0.0;
        self.selected_cue = None;
        self.punch_segment = None;
        self.punch_text.clear();
        self.reload_waveform();
        let defaults = self.current().map(|entry| {
            (
                entry
                    .manifest
                    .audio
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .display()
                    .to_string(),
                entry.manifest.audio_stem(),
            )
        });
        if let Some((folder, name)) = defaults {
            self.folder = folder;
            self.name = name;
        }
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        self.cues = self
            .current()
            .map(|entry| {
                entry
                    .manifest
                    .cues(&self.settings)
                    .into_iter()
                    .map(|cue| EditedCue {
                        start_ms: cue.start_ms,
                        end_ms: cue.end_ms,
                        text: cue.text,
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.cues_source = self.selected.clone();
        self.dirty = false;
        if self.punch_segment.is_none() {
            let first = self
                .current()
                .and_then(|entry| entry.manifest.chunks.first())
                .map(|chunk| chunk.text.clone());
            if let Some(text) = first {
                self.punch_segment = Some(0);
                self.punch_text = text;
            }
        }
    }

    /// Re-decodes the selected master in the background. Called after a punch
    /// because the audio file changed even though its path did not.
    pub fn reload_waveform(&mut self) {
        let Some(path) = self.current().map(|entry| entry.manifest.audio.clone()) else {
            return;
        };
        self.waveform = None;
        self.waveform_error = None;
        self.waveform_path = Some(path.clone());
        self.waveform_rx = Some(waveform::spawn(path, waveform::DEFAULT_BUCKETS));
        self.zoom = 1.0;
        self.view_start_s = 0.0;
    }

    /// Polls the decoder without ever blocking a frame.
    pub fn poll_waveform(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.waveform_rx else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        match receiver.try_recv() {
            Ok(Ok(waveform)) => {
                self.waveform = Some(waveform);
                self.waveform_rx = None;
            }
            Ok(Err(error)) => {
                self.waveform_error = Some(error);
                self.waveform_rx = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.waveform_error = Some("The waveform decoder stopped unexpectedly.".into());
                self.waveform_rx = None;
            }
        }
    }

    pub fn current(&self) -> Option<&Entry> {
        let selected = self.selected.as_ref()?;
        self.entries.iter().find(|entry| &entry.path == selected)
    }

    fn target(&self) -> Option<PathBuf> {
        let stem = paths::sanitize_stem(&self.name)
            .or_else(|| self.current().map(|entry| entry.manifest.audio_stem()))?;
        let folder = if self.folder.trim().is_empty() {
            self.current()
                .and_then(|entry| entry.manifest.audio.parent().map(Path::to_path_buf))
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            PathBuf::from(self.folder.trim())
        };
        Some(folder.join(format!("{stem}.{}", self.format.extension())))
    }

    fn export(&mut self) {
        if self.current().is_none() {
            return;
        }
        let Some(target) = self.target() else {
            self.result = Some(Err("Enter a file name for the captions.".to_string()));
            return;
        };
        let folder = target
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        if let Err(err) = std::fs::create_dir_all(&folder) {
            self.result = Some(Err(format!("Cannot create {}: {err}", folder.display())));
            return;
        }
        let cues: Vec<srt::Cue> = self
            .cues
            .iter()
            .filter(|cue| !cue.text.trim().is_empty() && cue.end_ms > cue.start_ms)
            .map(|cue| srt::Cue {
                start_ms: cue.start_ms,
                end_ms: cue.end_ms,
                text: cue.text.clone(),
            })
            .collect();
        if cues.is_empty() {
            self.result = Some(Err("This export has no speech to caption.".to_string()));
            return;
        }
        let stem = paths::sanitize_stem(&self.name)
            .or_else(|| self.current().map(|entry| entry.manifest.audio_stem()))
            .unwrap_or_else(|| "captions".to_string());
        let path = paths::unique_output_path(&folder, &stem, self.format.extension());
        match formats::write_styled(&path, self.format, &cues, &self.ass_style) {
            Ok(()) => self.result = Some(Ok(path)),
            Err(err) => self.result = Some(Err(format!("Could not write captions: {err}"))),
        }
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    theme::scroll_handles(ui, &theme);
    if app.captions_stale {
        let newest = app.caption_tab.auto_select;
        app.caption_tab.refresh(newest);
        app.caption_tab.auto_select = false;
        app.captions_stale = false;
    }
    app.caption_tab.poll_entries(ui.ctx());
    app.caption_tab.poll_waveform(ui.ctx());
    if app.caption_tab.playback.is_playing() {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }
    let head = widgets::page_header(ui, &theme, "Captions", |_| {});
    app.probe_note(|probe| probe.page_rule_y = Some(head.bottom() - 0.5));

    let output = egui::ScrollArea::vertical()
        .id_salt("captions_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::page_column(ui, COLUMN_WIDTH, |ui| {
                ui.add_space(theme::SPACE_4);
                let rect = source_card(app, ui, &theme);
                app.region("captions source", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = text_card(app, ui, &theme);
                app.region("captions text", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = cue_card(app, ui, &theme);
                app.region("captions cues", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = waveform_card(app, ui, &theme);
                app.region("captions waveform", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = timeline_card(app, ui, &theme);
                app.region("captions timeline", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = punch_card(app, ui, &theme);
                app.region("captions punch", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = style_card(app, ui, &theme);
                app.region("captions style", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = destination_card(app, ui, &theme);
                app.region("captions destination", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = export_row(app, ui, &theme);
                app.region("captions export", rect, true);
                // One page-padding gap at the end; the scroll area's own 8 pt
                // item spacing makes up the rest.
                ui.add_space(theme::SPACE_2);
            });
        });

    app.probe_note(|probe| {
        probe.content_height = Some(output.content_size.y - theme::PAGE_PADDING as f32);
        probe.viewport_height = Some(output.inner_rect.height());
        probe.scroll_offset = Some(output.state.clamped_offset().y);
        probe.settings_inner = Some(output.inner_rect);
    });
}

fn source_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    if app.caption_tab.loading() {
        return widgets::card_titled(
            ui,
            theme,
            "Source",
            Some("Every audio export records the text and the exact timing of its segments."),
            |ui| {
                widgets::secondary(ui, theme, "Reading caption exports…");
            },
        );
    }
    let has_entries = !app.caption_tab.entries.is_empty();
    let current = app.caption_tab.current().cloned();
    let home_text = app.text.clone();
    widgets::card_titled(
        ui,
        theme,
        "Source",
        Some("Every audio export records the text and the exact timing of its segments."),
        |ui| {
            if !has_entries {
                widgets::secondary(
                    ui,
                    theme,
                    "No audio exports yet. Export a story on Home and its timing will appear here.",
                );
                return;
            }
            let current_path = current.as_ref().map(|entry| entry.path.clone());
            let current_label = current
                .as_ref()
                .map(entry_label)
                .unwrap_or_else(|| "Select an export".to_string());
            let entries: Vec<(PathBuf, String)> = app
                .caption_tab
                .entries
                .iter()
                .map(|entry| (entry.path.clone(), entry_label(entry)))
                .collect();
            let mut picked: Option<PathBuf> = None;
            widgets::form_row(ui, theme, "Audio export", None, |ui| {
                egui::ComboBox::from_id_salt("caption_source")
                    .selected_text(current_label)
                    .width(ui.available_width().min(420.0))
                    .show_ui(ui, |ui| {
                        for (path, label) in &entries {
                            let selected = current_path.as_ref() == Some(path);
                            if ui.selectable_label(selected, label).clicked() {
                                picked = Some(path.clone());
                            }
                        }
                    });
            });
            if let Some(path) = picked {
                app.caption_tab.select(path);
            }

            if let Some(entry) = &current {
                let manifest = &entry.manifest;
                ui.add_space(theme::SPACE_2);
                widgets::tiny(
                    ui,
                    theme,
                    format!(
                        "{} · {:.1} s · {} Hz · {} segments · voice {} · {:.2}×",
                        stamp_label(&manifest.created),
                        manifest.duration_s,
                        manifest.sample_rate,
                        manifest.chunks.len(),
                        if manifest.voice.is_empty() {
                            "unknown"
                        } else {
                            manifest.voice.as_str()
                        },
                        manifest.speed
                    ),
                );
                if !manifest.text.trim().is_empty() && !manifest.matches_text(&home_text) {
                    ui.add_space(theme::SPACE_2);
                    ui.label(
                        RichText::new(
                            "The Home editor has changed since this export. Captions use the exported text shown below.",
                        )
                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                        .color(theme.warn),
                    );
                }
            }
        },
    )
}

fn text_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let current = app.caption_tab.current().cloned();
    let mut copy = false;
    let mut save = false;
    let rect = widgets::card_titled(
        ui,
        theme,
        "Exported text",
        Some("The authoritative text for this audio. Captions and the sidecar file both use it."),
        |ui| {
            let Some(entry) = &current else {
                widgets::secondary(ui, theme, "Select an export to read its text.");
                return;
            };
            let text = entry.manifest.raw_text();
            egui::ScrollArea::vertical()
                .id_salt("caption_raw_text")
                .max_height(120.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let color = if text.trim().is_empty() {
                        theme.text_muted
                    } else {
                        theme.text_primary
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(if text.trim().is_empty() {
                                "This export has no stored text."
                            } else {
                                text.as_str()
                            })
                            .font(theme::font_regular(theme::TEXT_SECONDARY))
                            .color(color),
                        )
                        .wrap(),
                    );
                });
            ui.add_space(theme::SPACE_2);
            ui.horizontal(|ui| {
                if widgets::ghost_button(ui, theme, "Copy").clicked() {
                    copy = true;
                }
                if widgets::ghost_button(ui, theme, "Save text…").clicked() {
                    save = true;
                }
                if let Some(path) = &entry.manifest.text_path {
                    widgets::tiny(ui, theme, format!("sidecar: {}", path.display()));
                }
            });
            if let Some(result) = &app.caption_tab.text_result {
                ui.add_space(theme::SPACE_2);
                match result {
                    Ok(path) => {
                        widgets::tiny(ui, theme, format!("Saved {}", path.display()));
                    }
                    Err(message) => {
                        widgets::problem(ui, theme, &Problem::captions(message.clone()));
                    }
                }
            }
        },
    );
    if copy {
        if let Some(entry) = &current {
            ui.ctx().copy_text(entry.manifest.raw_text());
        }
    }
    if save {
        save_text(app);
    }
    rect
}

fn save_text(app: &mut App) {
    let Some(entry) = app.caption_tab.current().cloned() else {
        return;
    };
    let default = entry
        .manifest
        .text_path
        .clone()
        .unwrap_or_else(|| entry.manifest.audio.with_extension("txt"));
    let mut dialog = rfd::FileDialog::new()
        .set_file_name(
            default
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| "captions.txt".to_string()),
        )
        .add_filter("Text", &["txt"]);
    if let Some(folder) = entry.manifest.audio.parent() {
        dialog = dialog.set_directory(folder);
    }
    let Some(path) = dialog.save_file() else {
        return;
    };
    let result = std::fs::write(&path, entry.manifest.raw_text().as_bytes())
        .map(|()| path)
        .map_err(|error| format!("Could not save the text: {error}"));
    app.caption_tab.text_result = Some(result);
}

fn cue_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let before = app.caption_tab.settings;
    widgets::card_titled(
        ui,
        theme,
        "Cues",
        Some("How the spoken text is broken into subtitle lines."),
        |ui| {
            let settings = &mut app.caption_tab.settings;
            let mut chars = settings.max_line_chars as f32;
            if widgets::form_row(
                ui,
                theme,
                "Characters per line",
                Some("Longer lines read faster; 42 is the broadcast default."),
                |ui| widgets::styled_slider(ui, theme, &mut chars, 20.0..=60.0, 1.0, 0, ""),
            ) {
                settings.max_line_chars = chars.round() as usize;
            }
            let mut lines = settings.max_lines as f32;
            if widgets::form_row(
                ui,
                theme,
                "Lines per cue",
                Some("Two is the usual maximum."),
                |ui| widgets::styled_slider(ui, theme, &mut lines, 1.0..=3.0, 1.0, 0, ""),
            ) {
                settings.max_lines = lines.round() as usize;
            }
            let mut seconds = settings.min_cue_ms as f32 / 1_000.0;
            if widgets::form_row(
                ui,
                theme,
                "Minimum cue duration",
                Some("Short cues are widened into the silence that follows them."),
                |ui| widgets::styled_slider(ui, theme, &mut seconds, 0.5..=3.0, 0.1, 1, " s"),
            ) {
                settings.min_cue_ms = (seconds * 1_000.0).round() as u64;
            }
            widgets::form_row(
                ui,
                theme,
                "Split at sentence boundaries",
                Some("Prefer ending a cue on . ! or ?"),
                |ui| {
                    ui.add(egui::Checkbox::without_text(
                        &mut settings.split_at_sentences,
                    ));
                },
            );
            let mut offset = settings.offset_ms as f32;
            if widgets::form_row(
                ui,
                theme,
                "Timing offset",
                Some("Shift every cue; compensates encoder delay."),
                |ui| widgets::styled_slider(ui, theme, &mut offset, -500.0..=500.0, 10.0, 0, " ms"),
            ) {
                settings.offset_ms = offset.round() as i64;
            }
            settings.clamp();
        },
    );
    let after = app.caption_tab.settings;
    if after != before && !app.caption_tab.dirty {
        app.caption_tab.rebuild();
    }
    if app.caption_tab.dirty {
        ui.add_space(theme::SPACE_2);
        ui.label(
            RichText::new(
                "Timeline edits are kept. Rebuild from timings to apply the settings above.",
            )
            .font(theme::font_regular(theme::TEXT_SECONDARY))
            .color(theme.warn),
        );
    }
    if app.caption_tab.dirty && widgets::link_button(ui, theme, "Rebuild from timings").clicked() {
        app.caption_tab.rebuild();
    }
    ui.min_rect()
}

fn timeline_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let current = app.caption_tab.current().cloned();
    let Some(entry) = current else {
        return widgets::card_titled(
            ui,
            theme,
            "Timeline",
            Some("Select an export to edit its captions."),
            |ui| {
                widgets::secondary(ui, theme, "No export selected.");
            },
        );
    };
    let audio = entry.manifest.audio.clone();
    let duration_s = entry.manifest.duration_s.max(0.01) as f32;
    let duration_ms = (entry.manifest.duration_s * 1_000.0).max(1.0) as u64;
    let page = &mut app.caption_tab;

    let rect = widgets::card_titled(
        ui,
        theme,
        "Timeline",
        Some("Click a line to seek. Edit its text or drag the start and end times; changes stay local until you export."),
        |ui| {
            let mut seek: Option<u64> = page.seek_to.take();
            let playing = page.playback.is_playing();
            let position = page.playback.position().as_secs_f32().min(duration_s);
            let mut position_s = position;
            // At 150 % the card is about 330 pt wide. Drop Restart there rather
            // than squeezing the seek bar and clock into a few pixels; clicking
            // a cue or dragging the bar still seeks to the start.
            let compact = ui.available_width() < 520.0;
            ui.horizontal(|ui| {
                let label = if playing { "Pause" } else { "Play" };
                if widgets::ghost_button(ui, theme, label).clicked() {
                    if playing {
                        page.playback.pause();
                    } else {
                        if page.playback.load(&audio) {
                            page.playback.seek(Duration::from_secs_f32(position_s));
                            page.playback.play();
                        }
                    }
                }
                if !compact && widgets::ghost_button(ui, theme, "Restart").clicked() {
                    if page.playback.load(&audio) {
                        let _ = page.playback.seek(Duration::from_secs(0));
                    }
                    seek = Some(0);
                }
                let slider = egui::Slider::new(&mut position_s, 0.0..=duration_s)
                    .show_value(false)
                    .trailing_fill(true);
                if ui.add(slider).changed() {
                    seek = Some((position_s * 1_000.0) as u64);
                }
                widgets::tiny(
                    ui,
                    theme,
                    format!(
                        "{} / {}",
                        srt::format_timestamp((position_s * 1_000.0) as u64),
                        srt::format_timestamp(duration_ms)
                    ),
                );
            });
            if let Some(error) = &page.playback.error {
                ui.add_space(theme::SPACE_1);
                widgets::problem(ui, theme, &Problem::playback(error.clone()));
            }
            if let Some(ms) = seek {
                if page.playback.load(&audio) {
                    let _ = page.playback.seek(Duration::from_millis(ms));
                }
            }

            ui.add_space(theme::SPACE_2);
            let top = ui.cursor().min;
            let pane = egui::Rect::from_min_size(
                top,
                egui::vec2(ui.available_width(), TIMELINE_HEIGHT),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(pane)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(ui.clip_rect().intersect(pane));
            let mut row_seek: Option<u64> = None;
            let mut play_from: Option<u64> = None;
            let position_ms = page.playback.position().as_millis() as u64;
            // A feature-length export leaves thousands of cues, and every row
            // is a full set of editable controls. Only the rows on screen are
            // built; the row height is fixed so the scrollbar stays honest.
            //
            // The timeline is inside the page column, not the whole window: at
            // 150 % it can be about 330 pt wide. Below 620 the fixed controls
            // and the text field cannot share a line, so the text gets its own
            // full-width row and the row is twice as tall.
            let compact = child.available_width() < 620.0;
            let row_height = if compact { 84.0 } else { 52.0 };
            let rows = page.cues.len();
            egui::ScrollArea::vertical()
                .id_salt("caption_timeline")
                .auto_shrink([false, false])
                .max_height(TIMELINE_HEIGHT)
                .show_rows(&mut child, row_height, rows, |ui, range| {
                    if rows == 0 {
                        widgets::secondary(
                            ui,
                            theme,
                            "No cues. Rebuild from timings or choose another export.",
                        );
                        return;
                    }
                    for (index, cue) in page
                        .cues
                        .iter_mut()
                        .enumerate()
                        .skip(range.start)
                        .take(range.len())
                    {
                        let active = position_ms >= cue.start_ms && position_ms < cue.end_ms;
                        let frame = egui::Frame::NONE
                            .fill(if active { theme.accent_bg } else { egui::Color32::TRANSPARENT })
                            .inner_margin(egui::Margin::symmetric(4, 3))
                            .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL));
                        frame.show(ui, |ui| {
                            let mut text_changed = false;
                            let mut time_clicked = false;
                            ui.horizontal_top(|ui| {
                                let play = widgets::icon_button(ui, theme, "▶");
                                if play.clicked() {
                                    play_from = Some(cue.start_ms);
                                    page.selected_cue = Some(index);
                                }
                                if !compact {
                                    ui.add_sized(
                                        [28.0, 24.0],
                                        egui::Label::new(
                                            RichText::new(format!("{}", index + 1))
                                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                                .color(theme.text_muted),
                                        )
                                        .selectable(false),
                                    );
                                    let time = ui.add(
                                        egui::Label::new(
                                            RichText::new(srt::format_timestamp(cue.start_ms))
                                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                                .color(theme.text_secondary),
                                        )
                                        .sense(Sense::click()),
                                    );
                                    if time.clicked() {
                                        time_clicked = true;
                                    }
                                }
                                let mut start = cue.start_ms as f64 / 1_000.0;
                                let mut end = cue.end_ms as f64 / 1_000.0;
                                let start_changed = ui
                                    .add_sized(
                                        [76.0, 30.0],
                                        egui::DragValue::new(&mut start)
                                            .speed(0.01)
                                            .range(0.0..=(duration_s as f64))
                                            .fixed_decimals(2),
                                    )
                                    .changed();
                                ui.label(
                                    RichText::new("→")
                                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                                        .color(theme.text_muted),
                                );
                                let end_changed = ui
                                    .add_sized(
                                        [76.0, 30.0],
                                        egui::DragValue::new(&mut end)
                                            .speed(0.01)
                                            .range(0.0..=(duration_s as f64))
                                            .fixed_decimals(2),
                                    )
                                    .changed();
                                if start_changed || end_changed {
                                    cue.start_ms = (start * 1_000.0).round() as u64;
                                    cue.end_ms = (end * 1_000.0).round() as u64;
                                    if cue.start_ms >= cue.end_ms {
                                        if start_changed {
                                            cue.start_ms = cue.end_ms.saturating_sub(50);
                                        } else {
                                            cue.end_ms = cue.start_ms.saturating_add(50);
                                        }
                                    }
                                    cue.start_ms = cue.start_ms.min(duration_ms.saturating_sub(1));
                                    cue.end_ms = cue.end_ms.max(cue.start_ms + 1).min(duration_ms);
                                    page.dirty = true;
                                }
                                if !compact {
                                    let response = cue_text_edit(ui, theme, index, &mut cue.text);
                                    time_clicked |= response.clicked();
                                    text_changed = response.changed();
                                }
                            });
                            if compact {
                                ui.horizontal_top(|ui| {
                                    let time = ui.add(
                                        egui::Label::new(
                                            RichText::new(srt::format_timestamp(cue.start_ms))
                                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                                .color(theme.text_muted),
                                        )
                                        .sense(Sense::click()),
                                    );
                                    if time.clicked() {
                                        time_clicked = true;
                                    }
                                    let response = cue_text_edit(ui, theme, index, &mut cue.text);
                                    time_clicked |= response.clicked();
                                    text_changed |= response.changed();
                                });
                            }
                            if time_clicked {
                                row_seek = Some(cue.start_ms);
                                page.selected_cue = Some(index);
                            }
                            if text_changed {
                                page.dirty = true;
                            }
                        });
                    }
                });
            let used = child.min_rect();
            ui.allocate_rect(
                egui::Rect::from_min_max(pane.min, egui::pos2(pane.max.x, used.max.y)),
                Sense::hover(),
            );
            if let Some(ms) = row_seek {
                seek = Some(ms);
            }
            if let Some(ms) = play_from {
                if page.playback.load(&audio) {
                    let _ = page.playback.seek(Duration::from_millis(ms));
                    page.playback.play();
                }
            }
            if let Some(ms) = seek {
                if page.playback.load(&audio) {
                    let _ = page.playback.seek(Duration::from_millis(ms));
                }
            }
            if page.dirty {
                ui.add_space(theme::SPACE_1);
                if widgets::link_button(ui, theme, "Rebuild from timings").clicked() {
                    page.rebuild();
                }
            }
        },
    );
    rect
}

/// One cue's text field, used inline on a wide timeline and as the full second
/// row on a narrow one.
fn cue_text_edit(
    ui: &mut egui::Ui,
    theme: &Theme,
    index: usize,
    text: &mut String,
) -> egui::Response {
    ui.add(
        egui::TextEdit::multiline(text)
            .id_salt(format!("caption_text_{index}"))
            .desired_rows(1)
            .desired_width(f32::INFINITY)
            .font(theme::font_regular(theme::TEXT_SECONDARY))
            .text_color(theme.text_primary)
            .frame(egui::Frame::NONE),
    )
}

fn waveform_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let Some(entry) = app.caption_tab.current().cloned() else {
        return widgets::card_titled(
            ui,
            theme,
            "Waveform",
            Some("Select an export to inspect its master audio."),
            |ui| {
                widgets::secondary(ui, theme, "No export selected.");
            },
        );
    };
    let audio = entry.manifest.audio.clone();
    let duration_s = entry.manifest.duration_s.max(0.01);
    let duration_ms = (duration_s * 1_000.0) as u64;
    let page = &mut app.caption_tab;
    let mut seek = page.seek_to.take();
    let rect = widgets::card_titled(
        ui,
        theme,
        "Waveform",
        Some("Peak data from the master. Click or drag to scrub; cue boundaries and the selected caption are marked."),
        |ui| {
            let playing = page.playback.is_playing();
            let position_s = page.playback.position().as_secs_f64().min(duration_s);
            let position_ms = (position_s * 1_000.0) as u64;
            let mut zoom = page.zoom;
            ui.horizontal_wrapped(|ui| {
                if widgets::ghost_button(ui, theme, if playing { "Pause" } else { "Play" }).clicked() {
                    if playing {
                        page.playback.pause();
                    } else if page.playback.load(&audio) {
                        let _ = page.playback.seek(Duration::from_secs_f64(position_s));
                        page.playback.play();
                    }
                }
                widgets::tiny(ui, theme, "Zoom");
                if ui
                    .add(egui::Slider::new(&mut zoom, 1.0..=16.0).show_value(true).suffix("×"))
                    .changed()
                {
                    page.zoom = zoom;
                    page.view_start_s = page.view_start_s.min(duration_s);
                }
                widgets::tiny(
                    ui,
                    theme,
                    format!("{} / {}", srt::format_timestamp(position_ms), srt::format_timestamp(duration_ms)),
                );
            });
            if page.zoom > 1.001 {
                let span = duration_s / f64::from(page.zoom.max(1.0));
                let mut start = page.view_start_s.min((duration_s - span).max(0.0));
                if ui
                    .add(
                        egui::Slider::new(&mut start, 0.0..=(duration_s - span).max(0.0))
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .changed()
                {
                    page.view_start_s = start;
                }
            }
            let span = duration_s / f64::from(page.zoom.max(1.0));
            let start = page.view_start_s.clamp(0.0, (duration_s - span).max(0.0));
            let end = (start + span).min(duration_s);
            let height = 124.0;
            let (bar_rect, response) = ui.allocate_exact_size(
                egui::vec2(ui.available_width().max(80.0), height),
                Sense::click_and_drag(),
            );
            let painter = ui.painter().with_clip_rect(bar_rect);
            painter.rect_filled(
                bar_rect,
                egui::CornerRadius::same(theme::RADIUS_CONTROL),
                theme.bg_secondary,
            );
            painter.hline(
                bar_rect.x_range(),
                bar_rect.center().y,
                egui::Stroke::new(1.0, theme.border),
            );
            if let Some(wave) = &page.waveform {
                let bins = wave.buckets.len().max(1);
                let bar_w = (bar_rect.width() / bins as f32 * (duration_s / span).max(1.0) as f32).max(1.0);
                for (index, peak) in wave.buckets.iter().enumerate() {
                    let at = (index as f64 + 0.5) / bins as f64 * wave.duration_s.max(duration_s);
                    if at < start || at > end {
                        continue;
                    }
                    let x = bar_rect.left() + ((at - start) / (end - start).max(0.001)) as f32 * bar_rect.width();
                    let amp = peak.amplitude().clamp(0.0, 1.0) * (bar_rect.height() * 0.44);
                    painter.rect_filled(
                        egui::Rect::from_center_size(egui::pos2(x, bar_rect.center().y), egui::vec2(bar_w, amp.max(1.0) * 2.0)),
                        1.0,
                        theme::mix(theme.accent, theme.text_muted, 0.35),
                    );
                }
            }
            let active = page
                .cues
                .iter()
                .position(|cue| position_ms >= cue.start_ms && position_ms < cue.end_ms);
            for (index, cue) in page.cues.iter().enumerate() {
                if (cue.start_ms as f64 / 1_000.0) < start || (cue.start_ms as f64 / 1_000.0) > end {
                    continue;
                }
                let x = bar_rect.left()
                    + (((cue.start_ms as f64 / 1_000.0) - start) / (end - start).max(0.001)) as f32
                        * bar_rect.width();
                let colour = if page.selected_cue == Some(index) {
                    theme.ok
                } else if active == Some(index) {
                    theme.accent
                } else {
                    theme.text_muted
                };
                painter.vline(x, bar_rect.y_range(), egui::Stroke::new(if active == Some(index) { 2.0 } else { 1.0 }, colour));
            }
            if position_s >= start && position_s <= end {
                let x = bar_rect.left()
                    + ((position_s - start) / (end - start).max(0.001)) as f32 * bar_rect.width();
                painter.vline(x, bar_rect.y_range(), egui::Stroke::new(2.0, theme.warn));
                painter.circle_filled(egui::pos2(x, bar_rect.top() + 5.0), 3.0, theme.warn);
            }
            if response.clicked() || response.dragged() {
                if let Some(pointer) = ui.ctx().pointer_interact_pos() {
                    let fraction = ((pointer.x - bar_rect.left()) / bar_rect.width().max(1.0)).clamp(0.0, 1.0);
                    let time = start + f64::from(fraction) * (end - start);
                    let ms = (time * 1_000.0).round() as u64;
                    seek = Some(ms);
                    page.selected_cue = page
                        .cues
                        .iter()
                        .position(|cue| ms >= cue.start_ms && ms < cue.end_ms)
                        .or(page.selected_cue);
                }
            }
            if page.waveform.is_none() && page.waveform_error.is_none() {
                widgets::tiny(ui, theme, "Decoding peaks…");
            }
            if let Some(error) = &page.waveform_error {
                ui.add_space(theme::SPACE_1);
                widgets::problem(ui, theme, &Problem::playback(error.clone()));
            }
        },
    );
    if let Some(ms) = seek {
        if page.playback.load(&audio) {
            let _ = page.playback.seek(Duration::from_millis(ms));
        }
        page.seek_to = Some(ms);
    }
    rect
}

fn punch_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let Some(entry) = app.caption_tab.current().cloned() else {
        return widgets::card_titled(
            ui,
            theme,
            "Punch and roll",
            Some("Regenerate just one measured segment."),
            |ui| {
                widgets::secondary(ui, theme, "No export selected.");
            },
        );
    };
    let chunks = entry.manifest.chunks.clone();
    let busy = app.engine_busy();
    let punching = app.punching;
    let page = &mut app.caption_tab;
    if page.punch_segment.is_none_or(|index| index >= chunks.len()) {
        page.punch_segment = (!chunks.is_empty()).then_some(0);
        page.punch_text = chunks
            .first()
            .map(|chunk| chunk.text.clone())
            .unwrap_or_default();
    }
    let mut start = false;
    let rect = widgets::card_titled(
        ui,
        theme,
        "Punch and roll",
        Some("Synthesise one edited segment and splice those samples into the WAV master. Later caption timings shift by the measured difference; nothing else is re-encoded."),
        |ui| {
            if entry.manifest.audio.extension().and_then(|ext| ext.to_str()) != Some("wav") {
                widgets::secondary(ui, theme, "This master is compressed. Export a WAV master to use punch-and-roll.");
                return;
            }
            if chunks.is_empty() {
                widgets::secondary(ui, theme, "This export has no measured segments.");
                return;
            }
            widgets::form_row(ui, theme, "Segment", None, |ui| {
                let selected = page.punch_segment.unwrap_or(0);
                let label = chunks
                    .get(selected)
                    .map(|chunk| format!("{} · {:.2}–{:.2} s", selected + 1, chunk.start_s, chunk.end_s))
                    .unwrap_or_else(|| "Choose a segment".to_string());
                egui::ComboBox::from_id_salt("punch_segment")
                    .selected_text(label)
                    .width(ui.available_width().min(420.0))
                    .show_ui(ui, |ui| {
                        for (index, chunk) in chunks.iter().enumerate() {
                            if ui
                                .selectable_label(selected == index, format!("{} · {:.2}–{:.2} s", index + 1, chunk.start_s, chunk.end_s))
                                .clicked()
                            {
                                page.punch_segment = Some(index);
                                page.punch_text = chunk.text.clone();
                            }
                        }
                    });
            });
            widgets::form_row(ui, theme, "Replacement text", None, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut page.punch_text)
                        .desired_rows(3)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            ui.add_space(theme::SPACE_2);
            if widgets::primary_button(
                ui,
                theme,
                if punching { "Regenerating…" } else { "Regenerate segment" },
                !busy && !page.punch_text.trim().is_empty(),
            )
            .clicked()
            {
                start = true;
            }
            if let Some(result) = &app.punch_result {
                ui.add_space(theme::SPACE_1);
                match result {
                    Ok(text) => {
                        widgets::tiny(ui, theme, text);
                    }
                    Err(error) => {
                        widgets::problem(ui, theme, &Problem::captions(error.clone()));
                    }
                }
            }
        },
    );
    if start {
        app.start_punch();
    }
    rect
}

fn style_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let page = &mut app.caption_tab;
    widgets::card_titled(
        ui,
        theme,
        "ASS subtitle style",
        Some("Applied to .ass exports only. SRT and VTT keep the same timing and text."),
        |ui| {
            widgets::form_row(ui, theme, "Font", None, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.ass_style.font_name)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            let mut size = page.ass_style.font_size as f32;
            if widgets::form_row(ui, theme, "Font size", None, |ui| {
                widgets::styled_slider(ui, theme, &mut size, 20.0..=96.0, 1.0, 0, "")
            }) {
                page.ass_style.font_size = size.round() as u32;
            }
            for (label, colour) in [
                ("Primary colour", &mut page.ass_style.primary),
                ("Outline colour", &mut page.ass_style.outline),
            ] {
                widgets::form_row(ui, theme, label, None, |ui| {
                    ui.color_edit_button_srgb(colour);
                });
            }
            widgets::form_row(ui, theme, "Bold", None, |ui| {
                ui.add(egui::Checkbox::without_text(&mut page.ass_style.bold));
            });
            widgets::form_row(ui, theme, "Italic", None, |ui| {
                ui.add(egui::Checkbox::without_text(&mut page.ass_style.italic));
            });
            widgets::form_row(ui, theme, "All caps", None, |ui| {
                ui.add(egui::Checkbox::without_text(&mut page.ass_style.all_caps));
            });
            let mut outline = page.ass_style.outline_width;
            if widgets::form_row(ui, theme, "Outline width", None, |ui| {
                widgets::styled_slider(ui, theme, &mut outline, 0.0..=8.0, 0.5, 1, "")
            }) {
                page.ass_style.outline_width = outline;
            }
            let mut shadow = page.ass_style.shadow;
            if widgets::form_row(ui, theme, "Shadow", None, |ui| {
                widgets::styled_slider(ui, theme, &mut shadow, 0.0..=6.0, 0.5, 1, "")
            }) {
                page.ass_style.shadow = shadow;
            }
            widgets::form_row(
                ui,
                theme,
                "Alignment",
                Some("Numpad layout; 2 is bottom centre."),
                |ui| {
                    egui::ComboBox::from_id_salt("ass_alignment")
                        .selected_text(format!("{}", page.ass_style.alignment))
                        .show_ui(ui, |ui| {
                            for alignment in 1..=9u8 {
                                ui.selectable_value(
                                    &mut page.ass_style.alignment,
                                    alignment,
                                    format!("{alignment}"),
                                );
                            }
                        });
                },
            );
            let mut margin = page.ass_style.margin_v as f32;
            if widgets::form_row(ui, theme, "Vertical margin", None, |ui| {
                widgets::styled_slider(ui, theme, &mut margin, 0.0..=400.0, 2.0, 0, "")
            }) {
                page.ass_style.margin_v = margin.round() as u16;
            }
            page.ass_style.clamp();
            if widgets::link_button(ui, theme, "Use dense YouTube style").clicked() {
                page.ass_style = AssStyle::youtube();
            }
        },
    )
}

fn destination_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    widgets::card_titled(
        ui,
        theme,
        "Destination",
        Some("Defaults to the folder and name of the exported audio."),
        |ui| {
            let page = &mut app.caption_tab;
            let mut choose = false;
            widgets::form_row(ui, theme, "Format", None, |ui| {
                let labels: Vec<&str> = CaptionFormat::ALL
                    .iter()
                    .map(|format| format.label())
                    .collect();
                if let Some(index) = widgets::segmented(ui, theme, &labels, page.format.index()) {
                    page.format = CaptionFormat::ALL[index];
                    page.result = None;
                }
            });
            widgets::form_row(ui, theme, "Folder", None, |ui| {
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    choose = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut page.folder)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            if choose {
                let mut dialog = rfd::FileDialog::new();
                let start = PathBuf::from(page.folder.trim());
                if start.is_dir() {
                    dialog = dialog.set_directory(start);
                }
                if let Some(folder) = dialog.pick_folder() {
                    page.folder = folder.display().to_string();
                }
            }
            widgets::form_row(ui, theme, "File name", None, |ui| {
                ui.label(
                    RichText::new(format!(".{}", page.format.extension()))
                        .font(theme::font_regular(theme::TEXT_SECONDARY))
                        .color(theme.text_secondary),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut page.name)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            if let Some(target) = page.target() {
                if target.exists() {
                    ui.add_space(theme::SPACE_2);
                    widgets::tiny(
                        ui,
                        theme,
                        format!(
                            "{} exists; the export gets the next free name.",
                            target.display()
                        ),
                    );
                }
            }
        },
    )
}

fn export_row(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let enabled = app.caption_tab.current().is_some();
    let button = widgets::primary_button(ui, theme, "Export captions", enabled);
    if button.clicked() {
        app.caption_tab.export();
    }
    match &app.caption_tab.result {
        Some(Ok(path)) => {
            ui.add_space(theme::SPACE_2);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Saved")
                        .font(theme::font_medium(theme::TEXT_SECONDARY))
                        .color(theme.ok),
                );
                widgets::path_fill(ui, theme, &path.display().to_string());
            });
            if widgets::link_button(ui, theme, "Show in folder").clicked() {
                let folder = path.parent().unwrap_or_else(|| Path::new("."));
                let _ = crate::sys::show_in_folder(folder);
            }
        }
        Some(Err(message)) => {
            ui.add_space(theme::SPACE_2);
            widgets::problem(ui, theme, &Problem::captions(message.clone()));
        }
        None => {}
    }
    button.rect
}

fn entry_label(entry: &Entry) -> String {
    format!(
        "{} · {} · {:.1} s",
        entry.manifest.audio_name(),
        stamp_label(&entry.manifest.created),
        entry.manifest.duration_s
    )
}

/// `20261104-123456` → `2026-11-04 12:34`, so the dropdown reads like a time.
fn stamp_label(stamp: &str) -> String {
    if stamp.len() == 15 && stamp.as_bytes()[8] == b'-' {
        format!(
            "{}-{}-{} {}:{}",
            &stamp[0..4],
            &stamp[4..6],
            &stamp[6..8],
            &stamp[9..11],
            &stamp[11..13]
        )
    } else {
        stamp.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamp_label_formats_a_compact_timestamp() {
        assert_eq!(stamp_label("20261104-123456"), "2026-11-04 12:34");
        assert_eq!(stamp_label("nonsense"), "nonsense");
    }

    #[test]
    fn a_manifest_list_is_applied_only_after_the_worker_replies() {
        let (tx, rx) = mpsc::channel();
        let mut page = CaptionsPage {
            entries_rx: Some(rx),
            entries_select_newest: true,
            ..CaptionsPage::default()
        };
        assert!(page.loading());

        tx.send(Vec::new()).expect("send listing");
        page.poll_entries(&egui::Context::default());

        assert!(!page.loading());
        assert!(page.entries.is_empty());
    }
}
