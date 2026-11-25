//! Production workspace: batch queue, sanitizer, scenes, voice presets and
//! YouTube publishing. Every measured value and every file path comes from the
//! modules that own them; this page only presents and sequences the work.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use eframe::egui::{self, RichText};

use crate::app::{App, Tab};
use crate::batch::{BatchQueue, BatchStatus};
use crate::engine::chunker;
use crate::paths;
use crate::playback::Playback;
use crate::preset::PresetStore;
use crate::problem::Problem;
use crate::sanitize::{self, Pronunciation};
use crate::scene::{self, Scene, SceneMode, SceneSettings};
use crate::theme::{self, Theme};
use crate::ui::widgets;
use crate::youtube::{self, ConnectionInfo, Privacy, PublishEvent, PublishRequest};

const COLUMN_WIDTH: f32 = 960.0;

pub struct ProductionPage {
    pub batch: BatchQueue,
    pub batch_message: Option<Result<String, String>>,
    pub recovery: Option<String>,

    pub sanitizer_output: String,
    pub sanitizer_stats: Option<String>,

    pub scenes: Vec<Scene>,
    pub scene_settings: SceneSettings,
    pub scene_result: Option<Result<PathBuf, String>>,
    pub scene_note: Option<String>,

    pub presets: Option<PresetStore>,
    pub preset_name: String,
    pub preset_message: Option<Result<String, String>>,
    pub preview_playback: Playback,

    pub youtube_client_id: String,
    pub youtube_client_secret: String,
    pub youtube_connected: bool,
    pub youtube_auth: Option<Receiver<Result<ConnectionInfo, String>>>,
    pub youtube_message: Option<Result<String, String>>,
    pub youtube_title: String,
    pub youtube_description: String,
    pub youtube_tags: String,
    pub youtube_category: String,
    pub youtube_privacy: usize,
    pub youtube_schedule: String,
    pub youtube_video: String,
    pub youtube_thumbnail: String,
    pub youtube_caption: String,
    pub youtube_language: String,
    pub youtube_made_for_kids: bool,
    pub youtube_approved: bool,
    pub youtube_events: Option<Receiver<PublishEvent>>,
    pub youtube_stage: String,
    pub youtube_result: Option<Result<String, String>>,
}

impl Default for ProductionPage {
    fn default() -> Self {
        Self {
            batch: BatchQueue::default(),
            batch_message: None,
            recovery: None,
            sanitizer_output: String::new(),
            sanitizer_stats: None,
            scenes: Vec::new(),
            scene_settings: SceneSettings::default(),
            scene_result: None,
            scene_note: None,
            presets: None,
            preset_name: String::new(),
            preset_message: None,
            preview_playback: Playback::new(),
            youtube_client_id: String::new(),
            youtube_client_secret: String::new(),
            youtube_connected: false,
            youtube_auth: None,
            youtube_message: None,
            youtube_title: String::new(),
            youtube_description: String::new(),
            youtube_tags: String::new(),
            youtube_category: "22".to_string(),
            youtube_privacy: 2,
            youtube_schedule: String::new(),
            youtube_video: String::new(),
            youtube_thumbnail: String::new(),
            youtube_caption: String::new(),
            youtube_language: "en".to_string(),
            youtube_made_for_kids: false,
            youtube_approved: false,
            youtube_events: None,
            youtube_stage: String::new(),
            youtube_result: None,
        }
    }
}

impl ProductionPage {
    /// Production setup for the real app. Kept out of [`Default`] so headless
    /// layout tests never read or write the user's preset file or token.
    pub fn load() -> Self {
        let mut page = Self {
            presets: Some(PresetStore::default()),
            ..Self::default()
        };
        page.youtube_connected = youtube::connected();
        page
    }

    pub fn refresh_youtube(&mut self) {
        if let Some(receiver) = &self.youtube_auth {
            match receiver.try_recv() {
                Ok(Ok(info)) => {
                    self.youtube_connected = true;
                    self.youtube_message = Some(Ok(format!(
                        "Connected; the token is valid until {}.",
                        info.expires_at
                    )));
                    self.youtube_auth = None;
                }
                Ok(Err(error)) => {
                    self.youtube_message = Some(Err(error));
                    self.youtube_auth = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.youtube_message = Some(Err(
                        "The YouTube sign-in worker stopped unexpectedly.".into(),
                    ));
                    self.youtube_auth = None;
                }
            }
        }
        if let Some(receiver) = &self.youtube_events {
            loop {
                match receiver.try_recv() {
                    Ok(PublishEvent::Stage(stage)) => self.youtube_stage = stage.to_string(),
                    Ok(PublishEvent::Done {
                        video_id,
                        url,
                        warnings,
                    }) => {
                        self.youtube_stage.clear();
                        let suffix = if warnings.is_empty() {
                            String::new()
                        } else {
                            format!(" Warnings: {}", warnings.join(" "))
                        };
                        self.youtube_result =
                            Some(Ok(format!("Published {video_id} · {url}{suffix}")));
                        self.youtube_approved = false;
                        self.youtube_events = None;
                        break;
                    }
                    Ok(PublishEvent::Failed(error)) => {
                        self.youtube_stage.clear();
                        self.youtube_result = Some(Err(error));
                        self.youtube_events = None;
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.youtube_stage.clear();
                        if self.youtube_result.is_none() {
                            self.youtube_result = Some(Err(
                                "The publishing worker stopped before reporting a result.".into(),
                            ));
                        }
                        self.youtube_events = None;
                        break;
                    }
                }
            }
        }
    }

    fn publishing(&self) -> bool {
        self.youtube_events.is_some()
    }

    fn connect(&mut self, app: &mut App) {
        app.cfg.network.youtube_client_id = self.youtube_client_id.clone();
        app.cfg.network.youtube_client_secret = self.youtube_client_secret.clone();
        app.cfg.clamp();
        app.mark_dirty();
        match youtube::begin_auth(
            app.cfg.network.youtube_client_id.clone(),
            app.cfg.network.youtube_client_secret.clone(),
        ) {
            Ok(receiver) => {
                self.youtube_auth = Some(receiver);
                self.youtube_message = Some(Ok(
                    "Finish signing in to Google in the browser window that just opened.".into(),
                ));
            }
            Err(error) => self.youtube_message = Some(Err(error)),
        }
    }

    fn publish_request(&self) -> PublishRequest {
        PublishRequest {
            video: PathBuf::from(self.youtube_video.trim()),
            title: self.youtube_title.clone(),
            description: self.youtube_description.clone(),
            tags: self
                .youtube_tags
                .split(',')
                .map(|tag| tag.trim().to_string())
                .filter(|tag| !tag.is_empty())
                .collect(),
            category_id: self.youtube_category.clone(),
            privacy: Privacy::ALL[self.youtube_privacy.min(2)],
            publish_at: Some(self.youtube_schedule.clone())
                .filter(|value| !value.trim().is_empty())
                .map(|value| value.trim().to_string()),
            thumbnail: Some(PathBuf::from(self.youtube_thumbnail.trim()))
                .filter(|path| !path.as_os_str().is_empty()),
            caption: Some(PathBuf::from(self.youtube_caption.trim()))
                .filter(|path| !path.as_os_str().is_empty()),
            caption_language: self.youtube_language.clone(),
            caption_name: "English".into(),
            made_for_kids: self.youtube_made_for_kids,
        }
    }

    fn start_publish(&mut self, app: &mut App) {
        if !self.youtube_approved {
            self.youtube_result = Some(Err(
                "Tick the human approval box after reviewing the summary.".into(),
            ));
            return;
        }
        if self.youtube_events.is_some() {
            return;
        }
        let mut request = self.publish_request();
        if request.caption.is_none() {
            match youtube::auto_caption() {
                Ok(Some(path)) => {
                    self.youtube_caption = path.display().to_string();
                    request.caption = Some(path);
                }
                Ok(None) => {
                    self.youtube_result = Some(Err(
                        "No measured export is available to generate captions from.".into(),
                    ));
                    return;
                }
                Err(error) => {
                    self.youtube_result = Some(Err(error));
                    return;
                }
            }
        }
        app.cfg.network.youtube_client_id = self.youtube_client_id.clone();
        app.cfg.network.youtube_client_secret = self.youtube_client_secret.clone();
        app.mark_dirty();
        let (sender, receiver) = mpsc::channel();
        youtube::spawn_publish(
            app.cfg.network.youtube_client_id.clone(),
            app.cfg.network.youtube_client_secret.clone(),
            request,
            self.youtube_approved,
            sender,
        );
        self.youtube_events = Some(receiver);
        self.youtube_stage = "Preparing the upload".into();
        self.youtube_result = None;
        self.youtube_approved = false;
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    let theme = app.theme;
    app.production.refresh_youtube();
    if app.production.youtube_auth.is_some() || app.production.youtube_events.is_some() {
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
    theme::scroll_handles(ui, &theme);
    let head = widgets::page_header(ui, &theme, "Production", |_| {});
    app.probe_note(|probe| probe.page_rule_y = Some(head.bottom() - 0.5));

    let output = egui::ScrollArea::vertical()
        .id_salt("production_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            widgets::page_column(ui, COLUMN_WIDTH, |ui| {
                ui.add_space(theme::SPACE_4);
                if let Some(note) = app.production.recovery.clone() {
                    let rect = recovery_card(app, ui, &theme, &note);
                    app.region("production recovery", rect, true);
                    ui.add_space(theme::SPACE_4);
                }
                let rect = batch_card(app, ui, &theme);
                app.region("production batch", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = sanitizer_card(app, ui, &theme);
                app.region("production sanitizer", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = scenes_card(app, ui, &theme);
                app.region("production scenes", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = presets_card(app, ui, &theme);
                app.region("production presets", rect, true);
                ui.add_space(theme::SPACE_4);
                let rect = youtube_card(app, ui, &theme);
                app.region("production youtube", rect, true);
                ui.add_space(theme::SPACE_2);
            });
        });
    app.probe_note(|probe| {
        probe.content_height = Some(output.content_size.y);
        probe.viewport_height = Some(output.inner_rect.height());
        probe.scroll_offset = Some(output.state.clamped_offset().y);
        probe.settings_inner = Some(output.inner_rect);
    });
}

fn recovery_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme, note: &str) -> egui::Rect {
    let mut dismiss = false;
    let rect = widgets::card_titled(
        ui,
        theme,
        "Session recovered",
        Some("This state was restored after the previous process stopped without closing."),
        |ui| {
            ui.label(
                RichText::new(note)
                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                    .color(theme::mix(theme.text_primary, theme.ok, 0.25)),
            );
            ui.add_space(theme::SPACE_2);
            if widgets::ghost_button(ui, theme, "Dismiss").clicked() {
                dismiss = true;
            }
        },
    );
    if dismiss {
        app.production.recovery = None;
    }
    rect
}

fn batch_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let mut add = false;
    let mut start = false;
    let mut pause = false;
    let mut clear = false;
    let mut choose = false;
    let mut action: Option<(usize, i8)> = None;
    let queue = &mut app.production.batch;
    let paused = queue.paused;
    let pending = queue.pending();
    let done = queue.done();
    let failed = queue.failed_count();
    let rect = widgets::card_titled(
        ui,
        theme,
        "Batch production",
        Some("Scripts render one at a time on the same engine. A failed script is retried three times, then isolated so the rest of the queue continues."),
        |ui| {
            widgets::form_row(ui, theme, "Output folder", None, |ui| {
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    choose = true;
                }
                let mut folder = queue.output_dir.display().to_string();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut folder)
                            .desired_width(ui.available_width())
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    )
                    .changed()
                {
                    queue.output_dir = PathBuf::from(folder);
                }
            });
            widgets::form_row(ui, theme, "Per-script folder", Some("Put each job in a named subfolder."), |ui| {
                ui.add(egui::Checkbox::without_text(&mut queue.per_job_folder));
            });
            ui.add_space(theme::SPACE_3);
            ui.horizontal_wrapped(|ui| {
                if widgets::ghost_button(ui, theme, "Add scripts…").clicked() {
                    add = true;
                }
                if paused {
                    if widgets::primary_button(ui, theme, "Start queue", pending > 0).clicked() {
                        start = true;
                    }
                } else if widgets::ghost_button(ui, theme, "Pause queue").clicked() {
                    pause = true;
                }
                if queue.active().is_none()
                    && widgets::ghost_button(ui, theme, "Clear finished").clicked()
                {
                    clear = true;
                }
                widgets::tiny(
                    ui,
                    theme,
                    format!("{pending} pending · {done} done · {failed} failed"),
                );
            });
            if queue.jobs.is_empty() {
                ui.add_space(theme::SPACE_2);
                widgets::secondary(ui, theme, "No scripts queued. Add one or more UTF-8 text files.");
                return;
            }
            let order_is_mutable = queue.active().is_none();
            ui.add_space(theme::SPACE_2);
            for (index, job) in queue.jobs.iter().enumerate() {
                ui.add_space(2.0);
                egui::Frame::NONE
                    .fill(theme.bg_secondary)
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            let colour = match job.status {
                                BatchStatus::Done => theme.ok,
                                BatchStatus::Failed => theme.danger,
                                BatchStatus::Running => theme.info,
                                BatchStatus::Queued => theme.text_secondary,
                            };
                            ui.label(
                                RichText::new(format!("{}. {}", index + 1, job.name()))
                                    .font(theme::font_medium(theme::TEXT_SECONDARY))
                                    .color(theme.text_primary),
                            );
                            ui.label(
                                RichText::new(job.status.label())
                                    .font(theme::font_regular(theme::TEXT_SECONDARY))
                                    .color(colour),
                            );
                            if job.attempts > 0 {
                                widgets::tiny(
                                    ui,
                                    theme,
                                    format!("attempt {} · {} retries left", job.attempts, 3usize.saturating_sub(job.retries_used() as usize)),
                                );
                            }
                            if job.recovered {
                                widgets::tiny(ui, theme, "recovered");
                            }
                            if order_is_mutable {
                                if widgets::icon_button(ui, theme, "↑").clicked() {
                                    action = Some((index, 2));
                                }
                                if widgets::icon_button(ui, theme, "↓").clicked() {
                                    action = Some((index, -2));
                                }
                                if widgets::icon_button(ui, theme, "⇧").clicked() {
                                    action = Some((index, 1));
                                }
                                if widgets::icon_button(ui, theme, "×").clicked() {
                                    action = Some((index, 0));
                                }
                            }
                        });
                        if let Some(error) = &job.error {
                            widgets::tiny(ui, theme, error);
                        }
                        if let Some(output) = &job.output {
                            widgets::tiny(ui, theme, format!("→ {}", output.display()));
                        }
                    });
                if action.as_ref().is_some_and(|(row, _)| *row == index) {
                    match action.take() {
                        Some((_, 0)) => {
                            queue.remove(index);
                        }
                        Some((_, 1)) => {
                            queue.promote(index);
                        }
                        Some((_, 2)) => {
                            queue.move_up(index);
                        }
                        Some((_, _)) => {
                            queue.move_down(index);
                        }
                        _ => {}
                    }
                    break;
                }
            }
            if let Some(message) = &app.production.batch_message {
                ui.add_space(theme::SPACE_2);
                match message {
                    Ok(text) => {
                        widgets::tiny(ui, theme, text);
                    }
                    Err(text) => {
                        widgets::problem(ui, theme, &Problem::export(text.clone()));
                    }
                }
            }
        },
    );
    if add {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Text", &["txt", "md"])
            .pick_files()
        {
            let mut added = 0;
            for file in files {
                match app.production.batch.add(file) {
                    Ok(_) => added += 1,
                    Err(error) => {
                        app.production.batch_message = Some(Err(error.to_string()));
                    }
                }
            }
            if added > 0 {
                if app.production.batch.output_dir.as_os_str().is_empty() {
                    app.production.batch.output_dir = app.cfg.folders.export_dir.clone();
                }
                app.production.batch_message = Some(Ok(format!("Added {added} script(s).")));
                app.save_queue_to_session();
            }
        }
    }
    if choose {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            app.production.batch.output_dir = folder;
            app.save_queue_to_session();
        }
    }
    if start {
        app.start_batch_queue();
    }
    if pause {
        app.pause_batch_queue();
    }
    if clear {
        app.production.batch.clear_finished();
        app.save_queue_to_session();
    }
    rect
}

fn sanitizer_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let mut preview = false;
    let mut apply = false;
    // Counts and the planned chunk packing come from the cached story numbers:
    // re-packing a long story on every frame was the most expensive thing on
    // this page.
    let stats = app.story.stats();
    let words = stats.words;
    let chunks = stats.chunks;
    widgets::card_titled(
        ui,
        theme,
        "Smart text sanitizer",
        Some("Strips Markdown, expands $50M into words, removes unsupported symbols and checks the 100–200 token chunk packing before inference."),
        |ui| {
            widgets::tiny(
                ui,
                theme,
                format!(
                    "{words} words · {} characters · {} planned chunks",
                    stats.chars,
                    chunks
                ),
            );
            ui.add_space(theme::SPACE_2);
            ui.horizontal_wrapped(|ui| {
                if widgets::ghost_button(ui, theme, "Preview sanitized text").clicked() {
                    preview = true;
                }
                if widgets::primary_button(ui, theme, "Use sanitized text", !app.text.trim().is_empty()).clicked() {
                    apply = true;
                }
            });
            if let Some(stats) = &app.production.sanitizer_stats {
                ui.add_space(theme::SPACE_1);
                widgets::tiny(ui, theme, stats);
            }
            if !app.production.sanitizer_output.is_empty() {
                ui.add_space(theme::SPACE_2);
                egui::ScrollArea::vertical()
                    .id_salt("sanitizer_preview")
                    .max_height(160.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(&app.production.sanitizer_output)
                                .font(theme::font_regular(theme::TEXT_SECONDARY))
                                .color(theme.text_primary),
                        );
                    });
            }
        },
    );
    if preview {
        let output = sanitize::sanitize(&app.text, &app.dictionary);
        let chunks = chunker::chunk_text_with_dictionary(&output, &[]);
        app.production.sanitizer_stats = Some(format!(
            "{} words · {} chunks · longest chunk {} characters",
            output.split_whitespace().count(),
            chunks.len(),
            chunks
                .iter()
                .map(|chunk| chunk.text.chars().count())
                .max()
                .unwrap_or(0)
        ));
        app.production.sanitizer_output = output;
    }
    if apply {
        // Always sanitise the text as it is now; a preview from before later
        // edits must never replace newer work with stale output.
        app.production.sanitizer_output = sanitize::sanitize(&app.text, &app.dictionary);
        app.text = app.production.sanitizer_output.clone();
        app.set_tab(Tab::Home);
        app.focus_editor = true;
    }
    ui.min_rect()
}

fn scenes_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let mut build = false;
    let mut export = false;
    let settings = &mut app.production.scene_settings;
    let rect = widgets::card_titled(
        ui,
        theme,
        "Script to scenes",
        Some("Split the editor into chronological scene cards and link each one to the measured audio of the selected export."),
        |ui| {
            widgets::form_row(ui, theme, "Split by", None, |ui| {
                let labels: Vec<&str> = SceneMode::ALL.iter().map(|mode| mode.label()).collect();
                if let Some(index) = widgets::segmented(ui, theme, &labels, scene_mode_index(settings.mode)) {
                    settings.mode = SceneMode::ALL[index];
                }
            });
            if settings.mode == SceneMode::Sentences {
                let mut sentences = settings.max_sentences as f32;
                if widgets::form_row(ui, theme, "Sentences per scene", None, |ui| {
                    widgets::styled_slider(ui, theme, &mut sentences, 1.0..=12.0, 1.0, 0, "")
                }) {
                    settings.max_sentences = sentences.round() as usize;
                }
            }
            if settings.mode == SceneMode::Delimiter {
                widgets::form_row(ui, theme, "Delimiter", None, |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut settings.delimiter)
                            .desired_width(ui.available_width())
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    );
                });
            }
            let mut chars = settings.max_chars as f32;
            if widgets::form_row(ui, theme, "Maximum characters", None, |ui| {
                widgets::styled_slider(ui, theme, &mut chars, 200.0..=5_000.0, 50.0, 0, "")
            }) {
                settings.max_chars = chars.round() as usize;
            }
            settings.clamp();
            ui.add_space(theme::SPACE_2);
            ui.horizontal_wrapped(|ui| {
                if widgets::ghost_button(ui, theme, "Build scenes").clicked() {
                    build = true;
                }
                if widgets::primary_button(ui, theme, "Export scene JSON", !app.production.scenes.is_empty()).clicked() {
                    export = true;
                }
            });
            for scene in &app.production.scenes {
                ui.add_space(theme::SPACE_2);
                egui::Frame::NONE
                    .fill(theme.bg_secondary)
                    .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                    .inner_margin(egui::Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("Scene {} · {}", scene.index + 1, scene.title))
                                    .font(theme::font_medium(theme::TEXT_SECONDARY))
                                    .color(theme.text_primary),
                            );
                            widgets::tiny(ui, theme, scene.timecode());
                            widgets::tiny(ui, theme, format!("{} words", scene.words));
                        });
                        widgets::tiny(
                            ui,
                            theme,
                            format!("{} chunk(s) linked", scene.chunks.len()),
                        );
                    });
            }
            if let Some(note) = &app.production.scene_note {
                ui.add_space(theme::SPACE_2);
                widgets::tiny(ui, theme, note);
            }
            if let Some(result) = &app.production.scene_result {
                ui.add_space(theme::SPACE_2);
                match result {
                    Ok(path) => {
                        widgets::tiny(ui, theme, format!("Saved {}", path.display()));
                    }
                    Err(error) => {
                        widgets::problem(ui, theme, &Problem::export(error.clone()));
                    }
                }
            }
        },
    );
    if build {
        if app.caption_tab.entries.is_empty() {
            app.caption_tab.refresh(true);
        }
        let manifest = app
            .caption_tab
            .current()
            .map(|entry| entry.manifest.clone());
        app.production.scenes =
            scene::split(&app.text, &app.production.scene_settings, manifest.as_ref());
        app.production.scene_note = Some(format!(
            "{} scene cards ready.",
            app.production.scenes.len()
        ));
    }
    if export {
        let folder = app.cfg.folders.export_dir.clone();
        let stem = format!("scenes-{}", paths::timestamp_compact());
        let path = paths::unique_output_path(&folder, &stem, "json");
        app.production.scene_result = Some(
            scene::save(&path, &app.production.scenes)
                .map(|()| path)
                .map_err(|error| error.to_string()),
        );
    }
    rect
}

fn presets_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let mut apply: Option<String> = None;
    let mut audition: Option<String> = None;
    let mut delete: Option<String> = None;
    let mut save = false;
    let mut preview = false;
    let mut remove_pronunciation: Option<usize> = None;
    let mut add_pronunciation = false;
    let mut changed_controls = false;
    let rect = widgets::card_titled(
        ui,
        theme,
        "Voice profiles",
        Some("Save the voice, pace, pitch, dynamic range and pronunciation dictionary as a local JSON profile."),
        |ui| {
            if let Some(error) = app.production.presets.as_ref().and_then(|store| store.error()) {
                widgets::problem(ui, theme, &Problem::settings(error.to_string()));
            }
            let names: Vec<String> = app
                .production
                .presets
                .as_ref()
                .map(|store| store.all().iter().map(|preset| preset.name.clone()).collect())
                .unwrap_or_default();
            if names.is_empty() {
                widgets::secondary(ui, theme, "No profiles saved yet. Adjust the controls and save the current setup.");
            }
            for name in &names {
                let summary = app
                    .production
                    .presets
                    .as_ref()
                    .and_then(|store| store.find(name))
                    .map(|preset| preset.summary())
                    .unwrap_or_default();
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(name)
                            .font(theme::font_medium(theme::TEXT_SECONDARY))
                            .color(theme.text_primary),
                    );
                    widgets::tiny(ui, theme, summary);
                    if widgets::ghost_button(ui, theme, "Apply").clicked() {
                        apply = Some(name.clone());
                    }
                    if widgets::ghost_button(ui, theme, "Audition").clicked() {
                        audition = Some(name.clone());
                    }
                    if widgets::link_button(ui, theme, "Delete").clicked() {
                        delete = Some(name.clone());
                    }
                });
            }
            ui.add_space(theme::SPACE_3);
            widgets::form_row(ui, theme, "Name", None, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.production.preset_name)
                        .hint_text("Documentary narrator")
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            let mut speed = app.cfg.last.speed;
            if widgets::form_row(ui, theme, "Speaking pace", None, |ui| {
                widgets::styled_slider(ui, theme, &mut speed, 0.5..=2.0, 0.01, 2, "×")
            }) {
                app.cfg.last.speed = speed;
                changed_controls = true;
            }
            let mut pitch = app.cfg.last.pitch;
            if widgets::form_row(ui, theme, "Pitch", None, |ui| {
                widgets::styled_slider(ui, theme, &mut pitch, -12.0..=12.0, 0.5, 1, " st")
            }) {
                app.cfg.last.pitch = pitch;
                changed_controls = true;
            }
            let mut dynamics = app.cfg.last.dynamics;
            if widgets::form_row(ui, theme, "Dynamic range", Some("1.0 keeps the performance; lower values compress."), |ui| {
                widgets::styled_slider(ui, theme, &mut dynamics, 0.0..=1.0, 0.05, 2, "")
            }) {
                app.cfg.last.dynamics = dynamics;
                changed_controls = true;
            }
            ui.add_space(theme::SPACE_3);
            widgets::secondary(ui, theme, "Pronunciation dictionary");
            for (index, entry) in app.dictionary.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut entry.from)
                            .hint_text("Kokoro")
                            .desired_width(140.0)
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    );
                    ui.label(RichText::new("→").color(theme.text_muted));
                    ui.add(
                        egui::TextEdit::singleline(&mut entry.to)
                            .hint_text("ko ko ro")
                            .desired_width(160.0)
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    );
                    if widgets::icon_button(ui, theme, "×").clicked() {
                        remove_pronunciation = Some(index);
                    }
                });
            }
            if widgets::link_button(ui, theme, "Add pronunciation").clicked() {
                add_pronunciation = true;
            }
            ui.add_space(theme::SPACE_2);
            ui.horizontal_wrapped(|ui| {
                if widgets::primary_button(ui, theme, "Save profile", !app.production.preset_name.trim().is_empty()).clicked() {
                    save = true;
                }
                if widgets::ghost_button(ui, theme, "Preview current voice").clicked() {
                    preview = true;
                }
            });
            if let Some(message) = &app.production.preset_message {
                ui.add_space(theme::SPACE_1);
                match message {
                    Ok(text) => {
                        widgets::tiny(ui, theme, text);
                    }
                    Err(text) => {
                        widgets::problem(ui, theme, &Problem::settings(text.clone()));
                    }
                }
            }
        },
    );
    if changed_controls {
        app.mark_dirty();
    }
    if add_pronunciation {
        app.dictionary.push(Pronunciation::default());
    }
    if let Some(index) = remove_pronunciation {
        if index < app.dictionary.len() {
            app.dictionary.remove(index);
        }
    }
    if let Some(name) = apply {
        app.production.preset_message =
            Some(app.apply_preset(&name).map(|()| format!("Applied {name}.")));
    }
    if let Some(name) = audition {
        if let Err(error) = app.apply_preset(&name) {
            app.production.preset_message = Some(Err(error));
        } else {
            app.start_preview(
                format!("This is the {name} voice profile. The quick brown fox jumps over the lazy dog."),
                name,
            );
        }
    }
    if let Some(name) = delete {
        app.production.preset_message = Some(
            app.delete_preset(&name)
                .map(|()| format!("Deleted {name}.")),
        );
    }
    if save {
        let name = app.production.preset_name.trim().to_string();
        match app.save_preset(name.clone()) {
            Ok(()) => {
                app.production.preset_message = Some(Ok(format!("Saved {name}.")));
                app.production.preset_name.clear();
            }
            Err(error) => app.production.preset_message = Some(Err(error)),
        }
    }
    if preview {
        app.start_preview(
            "This is the current voice profile. The quick brown fox jumps over the lazy dog."
                .into(),
            "Current voice".into(),
        );
    }
    if let Some(path) = &app.preview_result {
        ui.add_space(theme::SPACE_2);
        match path {
            Ok(path) => {
                ui.horizontal(|ui| {
                    widgets::tiny(ui, theme, format!("Audition: {}", path.display()));
                    if widgets::ghost_button(ui, theme, "Play audition").clicked()
                        && app.production.preview_playback.load(path)
                    {
                        app.production.preview_playback.play();
                    }
                });
            }
            Err(error) => {
                widgets::problem(ui, theme, &Problem::export(error.clone()));
            }
        }
    }
    rect
}

fn youtube_card(app: &mut App, ui: &mut egui::Ui, theme: &Theme) -> egui::Rect {
    let mut connect = false;
    let mut disconnect = false;
    let mut publish = false;
    let mut auto_captions = false;
    let mut choose_video = false;
    let mut choose_thumbnail = false;
    let mut choose_captions = false;
    let mut credentials_changed = false;
    let mut page = std::mem::take(&mut app.production);
    let publishing = page.publishing();
    let connected = page.youtube_connected;
    let summary = page.publish_request().approval_summary();
    let validation = youtube::metadata_json(&page.publish_request());
    let rect = widgets::card_titled(
        ui,
        theme,
        "YouTube publishing",
        Some("Official Data API v3 upload with captions, thumbnail and scheduling. Nothing is transferred until the approval box is ticked."),
        |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(if connected { "Connected" } else { "Not connected" })
                        .font(theme::font_medium(theme::TEXT_SECONDARY))
                        .color(if connected { theme.ok } else { theme.warn }),
                );
                if connected {
                    if widgets::ghost_button(ui, theme, "Disconnect").clicked() {
                        disconnect = true;
                    }
                } else if widgets::primary_button(ui, theme, "Connect YouTube", !page.youtube_client_id.trim().is_empty()).clicked() {
                    connect = true;
                }
            });
            widgets::form_row(ui, theme, "OAuth client ID", None, |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut page.youtube_client_id)
                            .desired_width(ui.available_width())
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    )
                    .changed()
                {
                    credentials_changed = true;
                }
            });
            widgets::form_row(ui, theme, "OAuth client secret", Some("Stored in your local config, never in the video metadata."), |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut page.youtube_client_secret)
                            .password(true)
                            .desired_width(ui.available_width())
                            .font(theme::font_regular(theme::TEXT_SECONDARY)),
                    )
                    .changed()
                {
                    credentials_changed = true;
                }
            });
            widgets::form_row(ui, theme, "Video file", None, |ui| {
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    choose_video = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_video)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Title", None, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_title)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Description", None, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut page.youtube_description)
                        .desired_rows(4)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Tags", Some("Comma-separated."), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_tags)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Category id", Some("22 is People & Blogs."), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_category)
                        .desired_width(80.0)
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Visibility", None, |ui| {
                let labels: Vec<&str> = Privacy::ALL.iter().map(|privacy| privacy.label()).collect();
                if let Some(index) = widgets::segmented(ui, theme, &labels, page.youtube_privacy) {
                    page.youtube_privacy = index;
                }
            });
            widgets::form_row(ui, theme, "Schedule", Some("RFC3339, for example 2026-11-05T18:30:00Z. Scheduling requires Private."), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_schedule)
                        .hint_text("publish immediately")
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Thumbnail", None, |ui| {
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    choose_thumbnail = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_thumbnail)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Captions", Some("Leave empty to generate an SRT from the latest measured export."), |ui| {
                if widgets::ghost_button(ui, theme, "Choose…").clicked() {
                    choose_captions = true;
                }
                if widgets::ghost_button(ui, theme, "Latest SRT").clicked() {
                    auto_captions = true;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_caption)
                        .desired_width(ui.available_width())
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Caption language", None, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut page.youtube_language)
                        .desired_width(80.0)
                        .font(theme::font_regular(theme::TEXT_SECONDARY)),
                );
            });
            widgets::form_row(ui, theme, "Made for kids", None, |ui| {
                ui.add(egui::Checkbox::without_text(&mut page.youtube_made_for_kids));
            });
            ui.add_space(theme::SPACE_3);
            egui::Frame::NONE
                .fill(theme.bg_secondary)
                .stroke(egui::Stroke::new(1.0, theme.border))
                .corner_radius(egui::CornerRadius::same(theme::RADIUS_CONTROL))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    widgets::tiny(ui, theme, "Approval summary");
                    ui.label(
                        RichText::new(&summary)
                            .font(theme::font_regular(theme::TEXT_SECONDARY))
                            .color(theme.text_primary),
                    );
                    if let Err(error) = &validation {
                        ui.add_space(theme::SPACE_1);
                        widgets::tiny(ui, theme, error);
                    }
                    ui.add_space(theme::SPACE_1);
                    ui.add(egui::Checkbox::new(
                        &mut page.youtube_approved,
                        "I reviewed the title, visibility, schedule and files. Upload this video.",
                    ));
                });
            ui.add_space(theme::SPACE_2);
            let ready = connected
                && !publishing
                && page.youtube_approved
                && validation.is_ok()
                && !page.youtube_video.trim().is_empty();
            if widgets::primary_button(ui, theme, if publishing { "Publishing…" } else { "Publish to YouTube" }, ready).clicked() {
                publish = true;
            }
            if !page.youtube_stage.is_empty() {
                widgets::tiny(ui, theme, &page.youtube_stage);
            }
            if let Some(message) = &page.youtube_message {
                ui.add_space(theme::SPACE_1);
                match message {
                    Ok(text) => {
                        widgets::tiny(ui, theme, text);
                    }
                    Err(text) => {
                        widgets::problem(ui, theme, &Problem::settings(text.clone()));
                    }
                }
            }
            if let Some(result) = &page.youtube_result {
                ui.add_space(theme::SPACE_1);
                match result {
                    Ok(text) => {
                        widgets::tiny(ui, theme, text);
                    }
                    Err(text) => {
                        widgets::problem(ui, theme, &Problem::settings(text.clone()));
                    }
                }
            }
        },
    );
    if credentials_changed {
        // `page` is temporarily taken out of `app`, so read the values from the
        // edited page rather than the placeholder left in `app.production`.
        app.cfg.network.youtube_client_id = page.youtube_client_id.clone();
        app.cfg.network.youtube_client_secret = page.youtube_client_secret.clone();
        app.mark_dirty();
    }
    if connect {
        page.connect(app);
    }
    if disconnect {
        match youtube::disconnect() {
            Ok(()) => {
                page.youtube_connected = false;
                page.youtube_message =
                    Some(Ok("Disconnected. The encrypted token was removed.".into()));
            }
            Err(error) => page.youtube_message = Some(Err(error)),
        }
    }
    if choose_video {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Video", &["mp4", "mov", "webm", "mkv", "avi"])
            .pick_file()
        {
            page.youtube_video = path.display().to_string();
        }
    }
    if choose_thumbnail {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Image", &["png", "jpg", "jpeg"])
            .pick_file()
        {
            page.youtube_thumbnail = path.display().to_string();
        }
    }
    if choose_captions {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Captions", &["srt", "vtt", "ass"])
            .pick_file()
        {
            page.youtube_caption = path.display().to_string();
        }
    }
    if auto_captions {
        match youtube::auto_caption() {
            Ok(Some(path)) => page.youtube_caption = path.display().to_string(),
            Ok(None) => {
                page.youtube_message =
                    Some(Err("No measured export is available for captions.".into()))
            }
            Err(error) => page.youtube_message = Some(Err(error)),
        }
    }
    if publish {
        page.start_publish(app);
    }
    app.production = page;
    rect
}

fn scene_mode_index(mode: SceneMode) -> usize {
    SceneMode::ALL
        .iter()
        .position(|candidate| *candidate == mode)
        .unwrap_or(0)
}
