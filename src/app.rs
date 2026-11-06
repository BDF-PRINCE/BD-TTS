//! Application state and the frame loop.
//!
//! Every pixel the UI draws happens inside [`App::draw`]. The `eframe` hook is a
//! one-line call into it, which is what lets the headless layout tests run the
//! exact same code under `egui::Context::run_ui` with no window and no GPU.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::batch::BatchQueue;
use crate::config::{Config, Format};
use crate::engine::cache::{self, CacheStats};
use crate::engine::export::{ExportRequest, ExportStats};
use crate::engine::progress::{JobProgress, LiveJob};
use crate::engine::punch::PunchRequest;
use crate::engine::worker::{self, Command, EngineStatus, Event, WorkerHandle};
use crate::models::{self, ModelInfo};
use crate::paths;
use crate::preset::VoicePreset;
use crate::sanitize::Pronunciation;
use crate::session::{InterruptedJob, SessionStore};
use crate::story::StoryCache;
use crate::sys::CpuMeter;
use crate::telemetry::{self, BenchmarkSample};
use crate::theme::{self, Theme, ThemeId};
use crate::ui::captions::CaptionsPage;
use crate::ui::import::{ImportPanel, Source};
use crate::ui::production::ProductionPage;

/// Widest the sidebar gets in points; the central panel takes everything else.
const SIDEBAR_WIDTH: f32 = 220.0;
/// Narrowest it gets before the page would be squeezed at a high UI scale.
const MIN_SIDEBAR_WIDTH: f32 = 176.0;
/// Longest an edited story can stay unwritten before it reaches the draft file.
const DRAFT_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Home,
    Captions,
    Production,
    Benchmark,
    Settings,
}

/// Outcome shown under the export button.
#[derive(Clone, Debug)]
pub enum ExportResultLine {
    Saved(PathBuf),
    Error(String),
}

/// One measured rectangle, tagged with whether it lives inside a scroll area.
///
/// Its fields are the contract the headless layout tests assert on; the app
/// itself only fills them in.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub name: &'static str,
    pub rect: egui::Rect,
    pub in_scroll: bool,
}

/// Rects captured during one frame.
///
/// Only the headless layout tests set this; in the app it stays `None` and costs
/// a single branch per recorded region.
#[derive(Clone, Debug)]
pub struct LayoutProbe {
    pub screen: egui::Rect,
    pub sidebar: egui::Rect,
    pub central: egui::Rect,
    pub available_after_sidebar: egui::Rect,
    pub editor_bottom: Option<f32>,
    pub pinned_bottom: Option<f32>,
    pub content_height: Option<f32>,
    pub viewport_height: Option<f32>,
    pub scroll_offset: Option<f32>,
    pub settings_inner: Option<egui::Rect>,
    pub right_inner: Option<egui::Rect>,
    pub sidebar_rule_y: Option<f32>,
    pub page_rule_y: Option<f32>,
    pub status_card: Option<egui::Rect>,
    pub status_dot: Option<egui::Pos2>,
    pub status_text: Option<egui::Rect>,
    pub counter: Option<egui::Rect>,
    pub editor_text: Option<egui::Rect>,
    pub editor_wrap: Option<f32>,
    pub editor_inner: Option<egui::Rect>,
    pub sections: Vec<&'static str>,
    pub stacked: bool,
    pub regions: Vec<Region>,
    /// Rects for floating windows, recorded only while the layout tests watch.
    pub overlay_rects: Vec<(&'static str, egui::Rect)>,
}

impl Default for LayoutProbe {
    fn default() -> Self {
        Self {
            screen: egui::Rect::NOTHING,
            sidebar: egui::Rect::NOTHING,
            central: egui::Rect::NOTHING,
            available_after_sidebar: egui::Rect::NOTHING,
            editor_bottom: None,
            pinned_bottom: None,
            content_height: None,
            viewport_height: None,
            scroll_offset: None,
            settings_inner: None,
            right_inner: None,
            sidebar_rule_y: None,
            page_rule_y: None,
            status_card: None,
            status_dot: None,
            status_text: None,
            counter: None,
            editor_text: None,
            editor_wrap: None,
            editor_inner: None,
            sections: Vec::new(),
            stacked: false,
            regions: Vec::new(),
            overlay_rects: Vec::new(),
        }
    }
}

pub struct App {
    pub cfg: Config,
    pub theme: Theme,
    pub tab: Tab,

    pub models: Vec<ModelInfo>,
    pub model_index: Option<usize>,
    pub voices: BTreeMap<String, Vec<String>>,
    pub voices_error: Option<String>,
    pub voice: Option<String>,

    pub text: String,
    pub status: EngineStatus,
    pub exporting: bool,
    pub result: Option<ExportResultLine>,
    pub stats: Option<ExportStats>,
    /// Size of the on-disk synthesis cache, refreshed after each export.
    pub cache_stats: CacheStats,
    /// The running export, from the click until its outcome arrives.
    pub live: Option<LiveJob>,
    /// Finished runs, newest first, for the Benchmark page.
    pub benchmarks: Vec<ExportStats>,
    /// Captions tab state: recent exports, cue settings and destination.
    pub caption_tab: CaptionsPage,
    /// Set when a new manifest may exist, so the tab reloads before it draws.
    pub captions_stale: bool,
    /// The Reddit import panel, including any fetch in flight.
    pub import: ImportPanel,
    /// Production workflow: batch queue, scenes, presets and publishing.
    pub production: ProductionPage,
    /// Pronunciation overrides used by every export and punch.
    pub dictionary: Vec<Pronunciation>,
    /// Queue index of the batch job the engine is currently rendering.
    pub active_batch: Option<usize>,
    /// A voice/preset audition is running on the engine.
    pub previewing: bool,
    pub preview_result: Option<Result<PathBuf, String>>,
    pub preview_label: String,
    /// A targeted segment regeneration is running.
    pub punching: bool,
    pub punch_result: Option<Result<String, String>>,
    /// Live dashboard samples for the current run.
    pub telemetry: Vec<BenchmarkSample>,
    pub cpu_meter: CpuMeter,
    last_sample: Option<Instant>,
    /// Crash recovery, closed only on a clean exit.
    pub session: Option<SessionStore>,
    session_text: String,
    session_since: Option<Instant>,
    /// Where the editor text came from, shown under the editor header.
    pub source: Option<Source>,
    /// Ask the editor to take focus with the cursor at the start next frame.
    pub focus_editor: bool,
    /// Height the Home action bar measured last frame, so it can be reserved at
    /// the bottom of the column before the body is laid out.
    pub home_bar_height: f32,

    /// Non-fatal messages (config recovery, folder problems).
    pub notice: Option<String>,

    /// The start-up note about Reddit's client ID, until it is dismissed.
    pub reddit_intro_open: bool,
    /// The note's "Do not show again" box, which must outlive one frame.
    pub reddit_intro_remember: bool,
    /// Ask Settings to scroll to its Network section on the next frame.
    pub settings_jump_network: bool,

    pub worker: WorkerHandle,
    events: Receiver<Event>,

    applied_theme: ThemeId,
    applied_accent: Option<[u8; 3]>,
    dirty_since: Option<Instant>,
    /// Text as it was last written to `draft.txt`, and when it last changed.
    draft_text: String,
    draft_since: Option<Instant>,
    paste_pending: bool,
    /// Whether the native title bar currently uses dark mode.
    title_bar_dark: Option<bool>,
    /// Ctrl+Shift+D layout diagnostics, off by default.
    debug_overlay: bool,
    /// The zoom factor currently applied to egui.
    applied_ui_scale: f32,
    pub version: &'static str,
    /// Rects captured during a frame; only the headless tests set it.
    pub probe: Option<LayoutProbe>,
    /// Word and character counts, planned chunks and the duration estimate.
    pub story: StoryCache,
    /// Size of each model's files, so the Voice card never touches the disk.
    pub model_sizes: BTreeMap<String, u64>,
    /// Model, voice and phonemizer discovery, running off the interface thread.
    scan: Option<Receiver<ScanOutcome>>,
    /// Coarse clock behind the text readouts.
    readout: Option<(Instant, Duration)>,
    /// When the last progress update was drawn, for the ten-per-second limit.
    progress_shown: Option<Instant>,
    /// Whether the window had focus on the previous frame.
    was_focused: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let (mut cfg, note) = Config::load_or_default(&paths::config_path());
        cfg.apply_env();
        cfg.clamp();
        let theme = cfg.appearance.theme.theme(
            cfg.appearance
                .accent
                .map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)),
        );
        theme::apply_theme(&cc.egui_ctx, &theme);
        install_fonts(&cc.egui_ctx);

        paths::clean_spool_dir();
        // The previous session's draft is kept, but not put back into the
        // editor: start-up always begins with a clean page.
        paths::archive_draft();

        let (session, snapshot) = SessionStore::open();
        let mut production = ProductionPage::load();
        production.youtube_client_id = cfg.network.youtube_client_id.clone();
        production.youtube_client_secret = cfg.network.youtube_client_secret.clone();
        if production.batch.output_dir.as_os_str().is_empty() {
            production.batch.output_dir = cfg.folders.export_dir.clone();
        }
        let mut recovered_text = String::new();
        if snapshot.recovered {
            if !snapshot.text.trim().is_empty() {
                recovered_text = snapshot.text.clone();
            }
            if let Some(json) = snapshot.queue_json.as_deref() {
                if let Some(queue) = BatchQueue::from_json(json) {
                    production.batch = queue;
                }
            }
            production.recovery = Some(match &snapshot.interrupted {
                Some(job) if job.total > 0 => format!(
                    "Recovered after an interrupted exit. {} of {} chunks were verified; those are reused from the synthesis cache. Pending work is marked in the queue.",
                    job.done, job.total
                ),
                Some(_) => "Recovered after an interrupted exit. The last job had not produced a verified chunk yet; it is ready to retry.".to_string(),
                None => "Recovered the editor and production queue after an interrupted exit.".to_string(),
            });
        }

        // Discovery, the voice list and the phonemizer all touch the disk and
        // can take a second on a cold or network folder, so they run on a
        // worker thread: the window is shown before any of it finishes and the
        // lists fill in as the answer arrives.
        let (scan, immediate_scan) = start_scan(&cfg.folders.models_dir, cc.egui_ctx.clone());
        let models: Vec<ModelInfo> = Vec::new();
        let model_index = None;
        let voices = BTreeMap::new();
        let voices_error: Option<String> = None;
        let voice: Option<String> = None;

        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = channel::<Event>();
        let (worker, _join) = worker::spawn(tx, move || ctx.request_repaint());
        worker.send(Command::Configure {
            threads: cfg.performance.threads,
            idle_minutes: cfg.performance.idle_unload_minutes,
        });

        // Nothing is known about the models yet; the scan replaces this as soon
        // as it has an answer.
        let status = EngineStatus::Loading;
        let notice = note;

        // Zoom is applied exactly once, here, and later only when the setting
        // changes. It multiplies the native scale, so a 125 % or 150 % Windows
        // setting survives untouched; `pixels_per_point` is never set by hand.
        let ui_scale = cfg.appearance.ui_scale;
        cc.egui_ctx.set_zoom_factor(ui_scale);

        // Decided before `cfg` moves into the struct below.
        let reddit_intro_open = cfg.network.wants_reddit_intro();
        let reddit_intro_remember = cfg.network.reddit_intro_dismissed;

        let mut app = App {
            cfg,
            theme,
            tab: Tab::Home,
            models,
            model_index,
            voices,
            voices_error,
            voice,
            text: recovered_text.clone(),
            status,
            exporting: false,
            result: None,
            stats: None,
            cache_stats: cache::stats(),
            live: None,
            benchmarks: Vec::new(),
            caption_tab: CaptionsPage::default(),
            captions_stale: true,
            import: ImportPanel::default(),
            production,
            dictionary: Vec::new(),
            active_batch: None,
            previewing: false,
            preview_result: None,
            preview_label: String::new(),
            punching: false,
            punch_result: None,
            telemetry: Vec::new(),
            cpu_meter: CpuMeter::new(),
            last_sample: None,
            session: Some(session),
            session_text: recovered_text,
            session_since: None,
            source: None,
            focus_editor: false,
            home_bar_height: 150.0,
            notice,
            reddit_intro_open,
            reddit_intro_remember,
            settings_jump_network: false,
            worker,
            events: rx,
            title_bar_dark: None,
            debug_overlay: false,
            applied_ui_scale: ui_scale,
            applied_theme: ThemeId::default(),
            applied_accent: None,
            dirty_since: None,
            draft_text: String::new(),
            draft_since: None,
            paste_pending: false,
            version: env!("CARGO_PKG_VERSION"),
            probe: None,
            story: StoryCache::default(),
            model_sizes: BTreeMap::new(),
            scan,
            readout: None,
            progress_shown: None,
            was_focused: false,
        };
        app.applied_theme = app.cfg.appearance.theme;
        app.applied_accent = app.cfg.appearance.accent;
        if let Some(outcome) = immediate_scan {
            app.apply_scan_outcome(outcome);
        }
        app
    }

    /// An app with no engine, no window and no filesystem side effects.
    ///
    /// The layout tests drive [`App::draw`] against this so they measure the
    /// real UI code without a worker thread or a GPU.
    #[cfg(any(test, feature = "bench"))]
    pub fn headless() -> Self {
        let mut cfg = Config::default();
        // An existing folder keeps the output card's error line out of the way;
        // the export stays disabled because no model is selected.
        cfg.folders.export_dir = std::env::temp_dir();
        cfg.clamp();
        let theme = cfg.appearance.theme.theme(None);
        let (_tx, rx) = channel::<Event>();
        Self {
            theme,
            tab: Tab::Home,
            models: Vec::new(),
            model_index: None,
            voices: BTreeMap::new(),
            voices_error: None,
            voice: None,
            text: "The quick brown fox jumps over the lazy dog, twice, and keeps \
                   running until the page ends."
                .to_string(),
            status: EngineStatus::NoModel,
            exporting: false,
            result: None,
            stats: None,
            cache_stats: CacheStats::default(),
            live: None,
            benchmarks: Vec::new(),
            caption_tab: CaptionsPage::default(),
            captions_stale: false,
            import: ImportPanel::default(),
            production: ProductionPage::default(),
            dictionary: Vec::new(),
            active_batch: None,
            previewing: false,
            preview_result: None,
            preview_label: String::new(),
            punching: false,
            punch_result: None,
            telemetry: Vec::new(),
            cpu_meter: CpuMeter::default(),
            last_sample: None,
            session: None,
            session_text: "The quick brown fox jumps over the lazy dog, twice, and keeps \
                          running until the page ends."
                .to_string(),
            session_since: None,
            source: None,
            focus_editor: false,
            home_bar_height: 150.0,
            notice: None,
            reddit_intro_open: false,
            reddit_intro_remember: false,
            settings_jump_network: false,
            worker: WorkerHandle::inert(),
            events: rx,
            title_bar_dark: None,
            debug_overlay: false,
            applied_ui_scale: cfg.appearance.ui_scale,
            applied_theme: cfg.appearance.theme,
            applied_accent: None,
            dirty_since: None,
            draft_text: "The quick brown fox jumps over the lazy dog, twice, and keeps \
                          running until the page ends."
                .to_string(),
            draft_since: None,
            paste_pending: false,
            version: env!("CARGO_PKG_VERSION"),
            probe: None,
            story: StoryCache::default(),
            model_sizes: BTreeMap::new(),
            scan: None,
            readout: None,
            progress_shown: None,
            was_focused: false,
            cfg,
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty_since = Some(Instant::now());
    }

    /// Records a measured rect while the layout tests are watching.
    pub fn region(&mut self, name: &'static str, rect: egui::Rect, in_scroll: bool) {
        self.probe_note(|probe| probe.regions.push(Region {
            name,
            rect,
            in_scroll,
        }));
    }

    /// Runs `update` on the probe, if one is attached.
    pub fn probe_note(&mut self, update: impl FnOnce(&mut LayoutProbe)) {
        if let Some(probe) = self.probe.as_mut() {
            update(probe);
        }
    }

    pub fn selected_model(&self) -> Option<&ModelInfo> {
        self.model_index.and_then(|i| self.models.get(i))
    }

    /// Sends the model currently selected in the dropdown to the engine.
    pub fn last_model_request(&mut self) {
        if let Some(model) = self.selected_model().cloned() {
            self.cfg.last.model = Some(model.id.clone());
            self.mark_dirty();
            self.status = EngineStatus::Loading;
            self.worker.send(Command::Load(Box::new(model)));
        } else {
            self.status = EngineStatus::NoModel;
        }
    }

    /// Re-scans the models folder, keeping the selection when it still exists.
    ///
    /// Only ever called from an explicit action (Settings, or a folder that was
    /// just changed); the draw function itself never scans.
    pub fn rescan_models(&mut self) {
        let previous = self.selected_model().map(|m| m.id.clone());
        self.models = models::scan(&self.cfg.folders.models_dir);
        self.refresh_model_sizes();
        if self.models.is_empty() {
            self.model_index = None;
            self.voices.clear();
            self.voice = None;
            self.status = EngineStatus::NoModel;
            return;
        }
        self.model_index = pick_model(&self.models, previous.as_deref());
        self.reload_voices();
        self.last_model_request();
    }

    pub fn reload_voices(&mut self) {
        let Some(model) = self.selected_model().cloned() else {
            self.voices.clear();
            self.voice = None;
            return;
        };
        match models::list_voices(&model.voices) {
            Ok(list) => {
                self.voices = list;
                self.voices_error = None;
                let available: Vec<String> = self.voices.values().flatten().cloned().collect();
                self.voice = pick_voice(
                    &available,
                    self.voice.as_deref().or(self.cfg.last.voice.as_deref()),
                );
                self.push_voice();
            }
            Err(e) => {
                self.voices.clear();
                self.voice = None;
                self.voices_error = Some(e.to_string());
            }
        }
    }

    fn push_voice(&mut self) {
        let (Some(model), Some(voice)) = (self.selected_model().cloned(), self.voice.clone()) else {
            return;
        };
        self.cfg.last.voice = Some(voice.clone());
        self.mark_dirty();
        self.worker.send(Command::SetVoice {
            voices: model.voices.clone(),
            voice,
        });
    }

    pub fn select_model(&mut self, index: usize) {
        if self.model_index == Some(index) {
            return;
        }
        self.model_index = Some(index);
        self.cfg.last.model = self.models.get(index).map(|m| m.id.clone());
        self.mark_dirty();
        self.reload_voices();
        self.last_model_request();
    }

    pub fn select_voice(&mut self, voice: String) {
        if self.voice.as_deref() == Some(voice.as_str()) {
            return;
        }
        self.voice = Some(voice);
        self.push_voice();
    }

    /// Why the Export button is disabled, if it is.
    /// True while the one engine thread is busy with any kind of work.
    pub fn engine_busy(&self) -> bool {
        self.exporting || self.previewing || self.punching
    }

    pub fn export_blocker(&self) -> Option<String> {
        if self.text.trim().is_empty() {
            return Some("Type or paste some text first.".into());
        }
        if self.engine_busy() {
            return Some("The engine is already busy.".into());
        }
        if !self.cfg.folders.export_dir.is_dir() {
            return Some(format!(
                "The export folder does not exist: {}",
                self.cfg.folders.export_dir.display()
            ));
        }
        if self.selected_model().is_none() {
            return Some("No model is selected.".into());
        }
        match &self.status {
            EngineStatus::Ready { .. } => None,
            EngineStatus::Loading => Some("The model is still loading.".into()),
            EngineStatus::Idle => Some("The model is unloaded; it loads again on export.".into()),
            EngineStatus::Generating => Some("An export is already running.".into()),
            EngineStatus::NoModel => Some("No model was found.".into()),
            EngineStatus::Error(reason) => Some(format!("The engine reported an error: {reason}")),
        }
    }

    /// Builds an export request from the current voice, preset controls and
    /// output settings. `None` means no model or voice is available.
    pub fn export_request(
        &self,
        text: String,
        folder: PathBuf,
        file_name: String,
        format: Format,
    ) -> Option<ExportRequest> {
        let model = self.selected_model()?.clone();
        let voice = self.voice.clone()?;
        Some(ExportRequest {
            text,
            voices: model.voices.clone(),
            model,
            voice,
            file_name,
            speed: self.cfg.last.speed,
            format,
            bitrate: self.cfg.last.bitrate,
            folder,
            sentence_pause_ms: self.cfg.audio.sentence_pause_ms,
            paragraph_pause_ms: self.cfg.audio.paragraph_pause_ms,
            normalize: self.cfg.audio.normalize,
            target_lufs: self.cfg.audio.target_lufs,
            sample_rate: self.cfg.audio.sample_rate,
            dictionary: self.dictionary.clone(),
            pitch: self.cfg.last.pitch,
            dynamics: self.cfg.last.dynamics,
        })
    }

    pub fn start_export(&mut self) {
        if self.export_blocker().is_some() && self.status != EngineStatus::Idle {
            return;
        }
        let Some(request) = self.export_request(
            self.text.clone(),
            self.cfg.folders.export_dir.clone(),
            self.cfg.last.file_name.clone(),
            self.cfg.last.format,
        ) else {
            self.result = Some(ExportResultLine::Error(
                "Choose a model and voice before exporting.".into(),
            ));
            return;
        };
        self.result = None;
        self.stats = None;
        self.exporting = true;
        self.live = Some(LiveJob::starting());
        self.telemetry.clear();
        self.cpu_meter = CpuMeter::new();
        self.last_sample = None;
        self.worker.reset_cancel();
        if let Some(session) = &self.session {
            session.save_partial(InterruptedJob {
                stage: "Preparing the export".into(),
                done: 0,
                total: 0,
                chars_done: 0,
                chars_total: self.text.chars().count(),
                note: "editor export".into(),
            });
        }
        self.worker.send(Command::Export(Box::new(request)));
    }

    /// Starts or resumes the sequential production queue.
    pub fn start_batch_queue(&mut self) {
        let batch = &mut self.production.batch;
        if batch.output_dir.as_os_str().is_empty() {
            batch.output_dir = self.cfg.folders.export_dir.clone();
        }
        batch.paused = false;
        self.production.batch_message = None;
        self.save_queue_to_session();
        self.pump_batch();
    }

    pub fn pause_batch_queue(&mut self) {
        self.production.batch.paused = true;
        if self.active_batch.is_some() {
            self.production.batch.cancel_running();
            self.worker.cancel();
            self.active_batch = None;
            self.exporting = false;
            self.live = None;
        }
        self.save_queue_to_session();
    }

    pub fn save_queue_to_session(&self) {
        if let Some(session) = &self.session {
            session.save_queue(&self.production.batch.to_json());
        }
    }

    /// Starts the next queued script when the engine is free. Failed scripts
    /// are recorded and the queue continues; only a missing model/voice pauses
    /// the whole run, because every remaining job would fail the same way.
    pub fn pump_batch(&mut self) {
        if self.production.batch.paused || self.engine_busy() || self.active_batch.is_some() {
            return;
        }
        loop {
            if self.production.batch.paused {
                break;
            }
            let Some(next) = self.production.batch.start_next() else {
                break;
            };
            let start = match next {
                Ok(start) => start,
                Err(error) => {
                    self.production.batch_message = Some(Err(error.to_string()));
                    self.save_queue_to_session();
                    continue;
                }
            };
            if let Err(error) = self.production.batch.prepare_folder(&start.folder) {
                self.production.batch.failed(start.index, error.to_string());
                self.save_queue_to_session();
                continue;
            }
            let Some(request) = self.export_request(
                start.text.clone(),
                start.folder.clone(),
                start.name.clone(),
                self.cfg.last.format,
            ) else {
                self.production.batch.cancel_running();
                self.production.batch.paused = true;
                self.production.batch_message = Some(Err(
                    "The queue needs a loaded model and a voice before it can start.".into(),
                ));
                self.save_queue_to_session();
                break;
            };
            self.active_batch = Some(start.index);
            self.exporting = true;
            self.result = None;
            self.live = Some(LiveJob::starting());
            self.telemetry.clear();
            self.cpu_meter = CpuMeter::new();
            self.last_sample = None;
            self.worker.reset_cancel();
            if let Some(session) = &self.session {
                session.save_partial(InterruptedJob {
                    stage: "Preparing the export".into(),
                    done: 0,
                    total: 0,
                    chars_done: 0,
                    chars_total: start.text.chars().count(),
                    note: format!("queue: {}", start.name),
                });
            }
            self.worker.send(Command::Export(Box::new(request)));
            self.save_queue_to_session();
            break;
        }
    }

    /// Auditions a preset or the current voice without touching the export.
    pub fn start_preview(&mut self, text: String, label: String) {
        if self.engine_busy() {
            self.preview_result = Some(Err(
                "Wait for the current generation to finish before auditioning.".into(),
            ));
            return;
        }
        let mut request = match self.export_request(
            text,
            paths::preview_dir(),
            "preview".to_string(),
            Format::Wav,
        ) {
            Some(request) => request,
            None => {
                self.preview_result = Some(Err(
                    "Load a model and choose a voice before auditioning.".into(),
                ));
                return;
            }
        };
        // An audition should be quick and is not a production render.
        request.sample_rate = 24_000;
        request.normalize = false;
        self.previewing = true;
        self.preview_result = None;
        self.preview_label = label;
        self.worker.reset_cancel();
        self.worker.send(Command::Preview(Box::new(request)));
    }

    pub fn start_punch(&mut self) {
        if self.engine_busy() {
            return;
        }
        let Some(entry) = self.caption_tab.current().cloned() else {
            self.punch_result = Some(Err("Select an audio export first.".into()));
            return;
        };
        let Some(segment_index) = self.caption_tab.punch_segment else {
            self.punch_result = Some(Err("Choose the segment to regenerate.".into()));
            return;
        };
        let Some(model) = self.selected_model().cloned() else {
            self.punch_result = Some(Err("Load a model before regenerating a segment.".into()));
            return;
        };
        let Some(voice) = self.voice.clone() else {
            self.punch_result = Some(Err("Choose a voice first.".into()));
            return;
        };
        let request = PunchRequest {
            manifest_path: entry.path.clone(),
            segment_index,
            text: self.caption_tab.punch_text.clone(),
            voices: model.voices.clone(),
            model,
            voice,
            speed: self.cfg.last.speed,
            dictionary: self.dictionary.clone(),
            pitch: self.cfg.last.pitch,
            dynamics: self.cfg.last.dynamics,
            sentence_pause_ms: self.cfg.audio.sentence_pause_ms,
            paragraph_pause_ms: self.cfg.audio.paragraph_pause_ms,
        };
        self.punching = true;
        self.punch_result = None;
        self.worker.reset_cancel();
        self.worker.send(Command::Punch(Box::new(request)));
    }

    pub fn apply_preset(&mut self, name: &str) -> Result<(), String> {
        let preset = self
            .production
            .presets
            .as_ref()
            .and_then(|store| store.find(name).cloned())
            .ok_or_else(|| format!("The preset {name} is no longer available."))?;
        let available: Vec<String> = self.voices.values().flatten().cloned().collect();
        if !preset.voice.is_empty() && !available.contains(&preset.voice) {
            return Err(format!(
                "This model does not include the voice {}.",
                preset.voice
            ));
        }
        if !preset.voice.is_empty() {
            self.select_voice(preset.voice.clone());
        }
        self.cfg.last.speed = preset.speed;
        self.cfg.last.pitch = preset.pitch;
        self.cfg.last.dynamics = preset.dynamics;
        self.dictionary = preset.dictionary.clone();
        self.mark_dirty();
        Ok(())
    }

    pub fn capture_preset(&self, name: String) -> VoicePreset {
        VoicePreset {
            name,
            voice: self.voice.clone().unwrap_or_default(),
            speed: self.cfg.last.speed,
            pitch: self.cfg.last.pitch,
            dynamics: self.cfg.last.dynamics,
            dictionary: self.dictionary.clone(),
            model: self.selected_model().map(|model| model.id.clone()),
        }
    }

    pub fn save_preset(&mut self, name: String) -> Result<(), String> {
        let preset = self.capture_preset(name);
        let store = self
            .production
            .presets
            .as_mut()
            .ok_or_else(|| "Voice presets are unavailable.".to_string())?;
        store.upsert(preset).map(|_| ()).map_err(|error| error.to_string())
    }

    pub fn delete_preset(&mut self, name: &str) -> Result<(), String> {
        let store = self
            .production
            .presets
            .as_mut()
            .ok_or_else(|| "Voice presets are unavailable.".to_string())?;
        store.remove(name).map(|_| ()).map_err(|error| error.to_string())
    }

    fn capture_sample(&mut self) {
        let Some(live) = &self.live else { return };
        if self.last_sample.is_some_and(|last| last.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let cpu = self.cpu_meter.sample();
        let memory = crate::sys::memory_mb();
        let sample = BenchmarkSample::from_progress(
            &live.progress,
            live.elapsed().as_secs_f64(),
            cpu,
            memory,
        );
        telemetry::push_sample(&mut self.telemetry, sample);
        self.last_sample = Some(Instant::now());
    }

    fn drain_events(&mut self) {
        // Progress arrives per chunk and per stage change. Keeping only the
        // newest per frame, and applying at most one per tenth of a second,
        // means the interface never repaints faster than a person reads.
        let mut events = Vec::new();
        let mut progress: Option<Box<JobProgress>> = None;
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Progress(job) => progress = Some(job),
                other => events.push(other),
            }
        }
        for event in events {
            self.handle_event(event);
        }
        if let Some(job) = progress {
            let now = Instant::now();
            let due = self
                .progress_shown
                .is_none_or(|shown| now.duration_since(shown) >= Duration::from_millis(100));
            let complete = job.total > 0 && job.done >= job.total;
            if due || complete {
                self.progress_shown = Some(now);
                self.apply_progress(*job);
            }
        }
        // A manually started export may have completed while the production
        // queue was waiting for the engine. Let queued scripts continue now.
        if !self.production.batch.paused && !self.engine_busy() {
            self.pump_batch();
        }
    }

    fn handle_event(&mut self, event: Event) {
        match event {
                Event::Status(status) => {
                    if self.engine_busy() && !matches!(status, EngineStatus::Generating) {
                        return;
                    }
                    self.status = status;
                }
                // Progress never reaches here: `drain_events` keeps only the
                // newest update and applies it through `apply_progress`.
                Event::Progress(_) => {}
                Event::Finished(outcome) => {
                    self.exporting = false;
                    self.live = None;
                    self.stats = Some(outcome.stats.clone());
                    self.cache_stats = cache::stats();
                    self.benchmarks.insert(0, outcome.stats.clone());
                    self.benchmarks.truncate(10);
                    let batch_index = self.active_batch.take();
                    if let Some(index) = batch_index {
                        self.production.batch.succeeded(index, outcome.path.clone());
                        self.production.batch_message = Some(Ok(format!(
                            "Finished {}",
                            outcome.path.display()
                        )));
                        self.save_queue_to_session();
                    } else {
                        self.result = Some(ExportResultLine::Saved(outcome.path.clone()));
                    }
                    if let Some(session) = &self.session {
                        session.clear_partial();
                    }
                    // The export just wrote a timing manifest for the Captions tab.
                    self.captions_stale = true;
                    self.caption_tab.auto_select = true;
                    self.pump_batch();
                }
                Event::Failed(message) => {
                    self.exporting = false;
                    self.live = None;
                    let batch_index = self.active_batch.take();
                    if let Some(index) = batch_index {
                        self.production.batch.failed(index, message.clone());
                        self.production.batch_message = Some(Err(message));
                        self.save_queue_to_session();
                        self.pump_batch();
                    } else {
                        self.result = Some(ExportResultLine::Error(message));
                    }
                    if let Some(session) = &self.session {
                        session.clear_partial();
                    }
                }
                Event::Cancelled => {
                    self.exporting = false;
                    self.live = None;
                    if self.active_batch.take().is_some() {
                        self.production.batch.cancel_running();
                        self.production.batch.paused = true;
                        self.save_queue_to_session();
                    }
                    if let Some(session) = &self.session {
                        session.clear_partial();
                    }
                    self.previewing = false;
                    self.punching = false;
                    self.result = None;
                }
                Event::PunchFinished(outcome) => {
                    self.punching = false;
                    self.punch_result = Some(Ok(format!(
                        "Segment {} regenerated: {:.2} s → {:.2} s · master now {:.2} s",
                        outcome.segment_index + 1,
                        outcome.old_seconds,
                        outcome.new_seconds,
                        outcome.duration_s
                    )));
                    self.captions_stale = true;
                    self.caption_tab.auto_select = false;
                    self.caption_tab.reload_waveform();
                    if let Some(session) = &self.session {
                        session.clear_partial();
                    }
                }
                Event::PunchFailed(message) => {
                    self.punching = false;
                    self.punch_result = Some(Err(message));
                    if let Some(session) = &self.session {
                        session.clear_partial();
                    }
                }
                Event::PreviewReady(path) => {
                    self.previewing = false;
                    self.preview_result = Some(Ok(path));
                }
                Event::PreviewFailed(message) => {
                    self.previewing = false;
                    self.preview_result = Some(Err(message));
                }
        }
    }

    /// Applies one progress update: the live job, the crash-recovery note and
    /// the once-a-second dashboard sample.
    fn apply_progress(&mut self, job: JobProgress) {
        if let Some(live) = self.live.as_mut() {
            live.progress = job;
        } else {
            let mut live = LiveJob::starting();
            live.progress = job;
            self.live = Some(live);
        }
        if let Some(live) = &self.live {
            if let Some(session) = &self.session {
                session.save_partial(InterruptedJob {
                    stage: live.progress.stage.label().to_string(),
                    done: live.progress.done,
                    total: live.progress.total,
                    chars_done: live.progress.chars_done,
                    chars_total: live.progress.chars_total,
                    note: if self.active_batch.is_some() {
                        "production queue".to_string()
                    } else {
                        "editor export".to_string()
                    },
                });
            }
        }
        self.capture_sample();
    }

    fn sync_appearance(&mut self, ctx: &egui::Context) {
        // Zoom, never `pixels_per_point`, and only when the setting changed.
        // Multiplying the native scale factor is what keeps the layout right at
        // 100 %, 125 % and 150 %.
        let scale = self.cfg.appearance.ui_scale;
        if (self.applied_ui_scale - scale).abs() > f32::EPSILON {
            self.applied_ui_scale = scale;
            ctx.set_zoom_factor(scale);
            self.mark_dirty();
        }

        let accent = self.cfg.appearance.accent;
        if self.applied_theme != self.cfg.appearance.theme || self.applied_accent != accent {
            self.applied_theme = self.cfg.appearance.theme;
            self.applied_accent = accent;
            self.theme = self
                .cfg
                .appearance
                .theme
                .theme(accent.map(|[r, g, b]| egui::Color32::from_rgb(r, g, b)));
            theme::apply_theme(ctx, &self.theme);
            self.mark_dirty();
        }
    }

    /// Keeps the native title bar in step with the palette. The window only
    /// exists from the first frame on, so this cannot run in `new`.
    fn sync_title_bar(&mut self) {
        let wants_dark = self.theme.is_dark;
        if self.title_bar_dark != Some(wants_dark) && crate::sys::set_dark_title_bar(wants_dark) {
            self.title_bar_dark = Some(wants_dark);
        }
    }

    /// Shortcuts that work on every tab.
    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        // Escape closes the two floating workflows before it does anything else.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.import.open {
                self.import.open = false;
            }
            if self.reddit_intro_open {
                self.reddit_intro_open = false;
            }
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)) && !self.exporting {
            self.start_export();
        }
        if ctx.input(|i| i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::D)) {
            self.debug_overlay = !self.debug_overlay;
        }
        // Page shortcuts make every destination reachable without a pointer,
        // even when a custom-painted sidebar row has not taken focus yet.
        if ctx.input(|i| i.modifiers.ctrl && !i.modifiers.shift && !i.modifiers.alt) {
            for (key, tab) in [
                (egui::Key::Num1, Tab::Home),
                (egui::Key::Num2, Tab::Captions),
                (egui::Key::Num3, Tab::Production),
                (egui::Key::Num4, Tab::Benchmark),
                (egui::Key::Num5, Tab::Settings),
            ] {
                if ctx.input(|i| i.key_pressed(key)) {
                    self.set_tab(tab);
                }
            }
        }
    }

    /// Draws one frame.
    ///
    /// eframe 0.37 replaced `App::update` with `App::ui`, which hands over the
    /// root `Ui`; both paths run this function, and the headless tests run it
    /// through `egui::Context::run_ui`. The panels are declared in the only
    /// order egui allows: side panel first, central panel last, so the central
    /// rect is exactly what is left and nothing is laid out against a stale
    /// window size.
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.apply_scan(&ctx);
        // Counts, chunk packing and the duration estimate are recomputed only
        // when their source changed, and never on this thread for a long story.
        self.story
            .sync(&self.text, &self.dictionary, self.cfg.last.speed, &ctx);
        self.drain_events();
        self.sync_appearance(&ctx);
        self.sync_title_bar();
        self.handle_shortcuts(&ctx);

        let theme = self.theme;
        let screen = ui.max_rect();
        // The sidebar gives a little width back when the logical window is
        // narrow (for example a 150 % UI scale on a 900 px window), so the
        // page keeps room for its title, controls and two-column forms.
        let sidebar_width = (screen.width() * 0.30).clamp(MIN_SIDEBAR_WIDTH, SIDEBAR_WIDTH);

        let sidebar = egui::Panel::left("bd-sidebar")
            .exact_size(sidebar_width)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(theme.bg_sidebar)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ui, |ui| crate::ui::sidebar::show(self, ui));
        let available_after_sidebar = ui.available_rect_before_wrap();

        let central = egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme.bg_primary)
                    // No vertical margin: the page header is flush with the top
                    // so its divider lines up with the sidebar's.
                    .inner_margin(egui::Margin {
                        left: theme::PAGE_PADDING,
                        right: theme::PAGE_PADDING,
                        top: 0,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| match self.tab {
                Tab::Home => crate::ui::home::show(self, ui),
                Tab::Captions => crate::ui::captions::show(self, ui),
                Tab::Production => crate::ui::production::show(self, ui),
                Tab::Benchmark => crate::ui::benchmark::show(self, ui),
                Tab::Settings => crate::ui::settings::show(self, ui),
            });

        // The import panel floats above the page and owns any fetch in flight.
        if self.import.open {
            let mut panel = std::mem::take(&mut self.import);
            panel.show(self, &ctx);
            self.import = panel;
        }

        // A running export follows the user to every other tab as a floating
        // card; on Home the progress is already in the pinned action bar.
        crate::ui::progress::floating(self, &ctx);

        // The one-time note sits above everything else on a fresh install.
        crate::ui::onboarding::show(self, &ctx);

        if let Some(probe) = self.probe.as_mut() {
            probe.screen = screen;
            probe.sidebar = sidebar.response.rect;
            probe.available_after_sidebar = available_after_sidebar;
            probe.central = central.response.rect;
        }

        if self.debug_overlay {
            self.debug_panel(&ctx);
        }

        // A running export may move the bar, so it may ask for thirty frames a
        // second; the loading note is text only and refreshes four times.
        if self.exporting {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if matches!(self.status, EngineStatus::Loading) {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        // Coming back to the window is the moment a model folder may have
        // changed underneath us, so that is when the sizes are re-read.
        let focused = ctx.input(|input| input.focused);
        if focused && !self.was_focused {
            self.refresh_model_sizes();
        }
        self.was_focused = focused;
        if std::mem::take(&mut self.paste_pending) {
            // The editor asked for focus while it was drawn above, so the paste
            // event lands in the right widget next frame.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            ctx.request_repaint();
        }
        self.persist_if_due();
        self.autosave_draft();
        self.autosave_session();
    }

    /// Layout diagnostics, hidden until Ctrl+Shift+D is pressed.
    fn debug_panel(&self, ctx: &egui::Context) {
        let viewport = ctx.input(|i| i.viewport().clone());
        let inner_points = viewport.inner_rect.map(|r| r.size()).unwrap_or_default();
        let native = viewport
            .native_pixels_per_point
            .map(|value| format!("{value:.3}"))
            .unwrap_or_else(|| "unknown".to_string());
        let screen = ctx.content_rect();
        let ppp = ctx.pixels_per_point();
        let physical = inner_points * ppp;

        egui::Area::new(egui::Id::unique("bd-debug-overlay"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::NONE
                    .fill(self.theme.bg_secondary)
                    .stroke(egui::Stroke::new(1.0, self.theme.border))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(10))
                    .show(ui, |ui| {
                        for line in [
                            format!(
                                "screen_rect  {:.0} x {:.0}",
                                screen.width(),
                                screen.height()
                            ),
                            format!("pixels_per_point  {ppp:.3}"),
                            format!("native_pixels_per_point  {native}"),
                            format!("zoom_factor  {:.3}", ctx.zoom_factor()),
                            format!(
                                "window inner  {:.0} x {:.0} pt",
                                inner_points.x, inner_points.y
                            ),
                            format!("window inner  {:.0} x {:.0} px", physical.x, physical.y),
                        ] {
                            ui.label(
                                egui::RichText::new(line)
                                    .font(theme::font_regular(12.0))
                                    .color(self.theme.text_primary),
                            );
                        }
                    });
            });
    }

    /// Replaces or appends the editor text with an imported story and puts the
    /// cursor at its start. The import is one edit, so Ctrl+Z takes it back.
    pub fn import_text(&mut self, text: &str, append: bool, source: Source) {
        if append && !self.text.trim().is_empty() {
            if !self.text.ends_with('\n') {
                self.text.push('\n');
            }
            self.text.push('\n');
            self.text.push_str(text);
        } else {
            self.text.clear();
            self.text.push_str(text);
        }
        self.source = Some(source);
        self.set_tab(Tab::Home);
        self.focus_editor = true;
        self.import.open = false;
        self.draft_since = Some(Instant::now());
    }

    /// Switches to Home and asks the focused editor for a native paste.
    pub fn paste_into_editor(&mut self) {
        self.set_tab(Tab::Home);
        self.focus_editor = true;
        self.paste_pending = true;
    }

    /// Switches pages. Entering Captions selects the newest export.
    pub fn set_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if tab == Tab::Captions {
            self.captions_stale = true;
            self.caption_tab.auto_select = true;
        }
        if tab == Tab::Production {
            self.production.refresh_youtube();
        }
    }

    /// Writes the story to `draft.txt` at most every [`DRAFT_INTERVAL`], so a
    /// crash costs at most those seconds. An emptied editor drops the source
    /// line with it.
    fn autosave_draft(&mut self) {
        if self.text.trim().is_empty() {
            self.source = None;
        }
        if self.text == self.draft_text {
            self.draft_since = None;
            return;
        }
        let since = *self.draft_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= DRAFT_INTERVAL {
            self.write_draft();
        }
    }

    fn write_draft(&mut self) {
        let path = paths::draft_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let temp = path.with_extension("txt.tmp");
        let written = std::fs::write(&temp, self.text.as_bytes())
            .and_then(|()| paths::replace_file(&temp, &path));
        if let Err(e) = written {
            tracing::warn!("could not save the draft to {}: {e}", path.display());
            let _ = std::fs::remove_file(&temp);
        }
        self.draft_text = self.text.clone();
        self.draft_since = None;
    }

    /// Streams the editor into the crash-recovery database independently of
    /// the config file and the draft archive. It is capped at one write every
    /// two seconds so typing never turns into a synchronous disk write.
    fn autosave_session(&mut self) {
        if self.text == self.session_text {
            self.session_since = None;
            return;
        }
        let since = *self.session_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= Duration::from_secs(2) {
            if let Some(session) = &self.session {
                session.save_text(&self.text);
            }
            self.session_text = self.text.clone();
            self.session_since = None;
        }
    }

    fn persist_if_due(&mut self) {
        let Some(since) = self.dirty_since else { return };
        if since.elapsed() < Duration::from_millis(600) {
            return;
        }
        self.dirty_since = None;
        self.cfg.clamp();
        let path = paths::config_path();
        if let Err(e) = self.cfg.save(&path) {
            self.notice = Some(format!(
                "Settings could not be saved to {}: {e}",
                path.display()
            ));
        }
    }

    pub fn save_now(&mut self) {
        let path = paths::config_path();
        if let Err(e) = self.cfg.save(&path) {
            tracing::warn!("could not save settings to {}: {e}", path.display());
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save_now();
        if self.text != self.draft_text {
            self.write_draft();
        }
        self.save_queue_to_session();
        if let Some(session) = &self.session {
            session.save_text(&self.text);
        }
        // Only a clean exit stamps the session closed. A crash leaves it open,
        // which is the recovery signal on the next start.
        if let Some(mut session) = self.session.take() {
            session.close();
        }
    }

    /// Never flash white between frames: the framebuffer starts as the page
    /// background, not the driver's default.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let c = self.theme.bg_primary;
        [
            c.r() as f32 / 255.0,
            c.g() as f32 / 255.0,
            c.b() as f32 / 255.0,
            1.0,
        ]
    }
}

impl App {
    /// Reads the sizes of the model files once, so the Voice card can show them
    /// without a `metadata` call on every frame.
    fn refresh_model_sizes(&mut self) {
        for model in &self.models {
            self.model_sizes
                .insert(model.id.clone(), models::model_size(model));
        }
    }

    /// Takes the finished scan, if there is one.
    fn apply_scan(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.scan.take() else {
            return;
        };
        match receiver.try_recv() {
            Ok(outcome) => self.apply_scan_outcome(outcome),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                self.scan = Some(receiver);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.status = EngineStatus::NoModel;
            }
        }
    }

    /// Fills in the model list, the voice list and the phonemizer notice once
    /// the background scan has answered.
    fn apply_scan_outcome(&mut self, outcome: ScanOutcome) {
        self.models = outcome.models;
        self.model_sizes = outcome.sizes;
        tracing::info!(models = self.models.len(), "models scanned");
        match outcome.phonemizer {
            Ok(()) => tracing::info!("espeak-ng ready"),
            Err(error) => {
                tracing::warn!("espeak-ng unavailable: {error}");
                self.notice = Some(error);
            }
        }
        if self.models.is_empty() {
            self.model_index = None;
            self.voices.clear();
            self.voices_error = None;
            self.voice = None;
            self.status = EngineStatus::NoModel;
            return;
        }
        let preferred = self.cfg.last.model.clone();
        self.model_index = pick_model(&self.models, preferred.as_deref());
        let id = self
            .selected_model()
            .map(|model| model.id.clone())
            .unwrap_or_default();
        match outcome.voices.get(&id) {
            Some(Ok(list)) => {
                self.voices = list.clone();
                self.voices_error = None;
            }
            Some(Err(error)) => {
                self.voices.clear();
                self.voices_error = Some(error.clone());
            }
            None => {}
        }
        let available: Vec<String> = self.voices.values().flatten().cloned().collect();
        self.voice = pick_voice(&available, self.cfg.last.voice.as_deref());
        // The engine loads the graph on its own thread; the window has been
        // interactive since before any of this started.
        self.last_model_request();
    }

    /// Elapsed time as the text readouts show it, refreshed four times a
    /// second so a thirty-per-second bar does not re-format strings nobody can
    /// read that fast.
    pub fn readout_elapsed(&mut self) -> Duration {
        let now = Instant::now();
        if let Some((at, value)) = self.readout {
            if now.duration_since(at) < Duration::from_millis(250) {
                return value;
            }
        }
        let value = self
            .live
            .as_ref()
            .map(|live| live.elapsed())
            .unwrap_or_default();
        self.readout = Some((now, value));
        value
    }
}

/// Everything the start-up scan produces, sent back to the interface in one
/// message.
struct ScanOutcome {
    models: Vec<ModelInfo>,
    sizes: BTreeMap<String, u64>,
    voices: BTreeMap<String, Result<BTreeMap<String, Vec<String>>, String>>,
    phonemizer: Result<(), String>,
}

fn scan_everything(dir: &std::path::Path) -> ScanOutcome {
    let models = models::scan(dir);
    let mut sizes = BTreeMap::new();
    let mut voices = BTreeMap::new();
    for model in &models {
        sizes.insert(model.id.clone(), models::model_size(model));
        voices.insert(
            model.id.clone(),
            models::list_voices(&model.voices).map_err(|error| error.to_string()),
        );
    }
    let phonemizer = worker::preload_phonemizer().map_err(|error| error.to_string());
    ScanOutcome {
        models,
        sizes,
        voices,
        phonemizer,
    }
}

/// Starts the scan on its own thread. The second value is `Some` only when the
/// thread could not be started, in which case the work was done inline instead
/// of leaving the window without any models at all.
fn start_scan(
    dir: &std::path::Path,
    ctx: egui::Context,
) -> (Option<Receiver<ScanOutcome>>, Option<ScanOutcome>) {
    let (sender, receiver) = channel::<ScanOutcome>();
    let folder = dir.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("bd-tts-scan".into())
        .spawn(move || {
            let outcome = scan_everything(&folder);
            let _ = sender.send(outcome);
            // The lists are useless until a frame draws them.
            ctx.request_repaint();
        });
    match spawned {
        Ok(_) => (Some(receiver), None),
        Err(error) => {
            tracing::error!("could not start the model scan: {error}");
            (None, Some(scan_everything(dir)))
        }
    }
}

fn pick_model(models: &[ModelInfo], preferred: Option<&str>) -> Option<usize> {
    if models.is_empty() {
        return None;
    }
    if let Some(id) = preferred {
        if let Some(index) = models.iter().position(|m| m.id == id) {
            return Some(index);
        }
    }
    Some(0)
}

fn pick_voice(available: &[String], preferred: Option<&str>) -> Option<String> {
    if let Some(name) = preferred {
        if available.iter().any(|v| v == name) {
            return Some(name.to_string());
        }
    }
    for favourite in ["am_adam", "af_alloy"] {
        if available.iter().any(|v| v == favourite) {
            return Some(favourite.to_string());
        }
    }
    available.first().cloned()
}

/// Bundled Inter and Playfair Display (both SIL OFL 1.1), with egui's default
/// fonts kept as fallback for anything these Latin subsets do not carry.
pub fn install_fonts(ctx: &egui::Context) {
    use std::sync::Arc;

    let regular: &'static [u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
    let medium: &'static [u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
    let bold: &'static [u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");
    let serif: &'static [u8] = include_bytes!("../assets/fonts/PlayfairDisplay-Bold.ttf");

    let mut fonts = egui::FontDefinitions::default();
    for (name, bytes) in [
        ("bd-inter-regular", regular),
        ("bd-inter-medium", medium),
        ("bd-inter-bold", bold),
        ("bd-playfair-bold", serif),
    ] {
        fonts.font_data.insert(
            name.to_string(),
            Arc::new(egui::FontData::from_static(bytes)),
        );
    }

    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "bd-inter-regular".to_string());
    for (family, first) in [
        (theme::FONT_MEDIUM, "bd-inter-medium"),
        (theme::FONT_BOLD, "bd-inter-bold"),
        (theme::FONT_SERIF, "bd-playfair-bold"),
    ] {
        fonts.families.insert(
            egui::FontFamily::Name(family.into()),
            vec![first.to_string(), "bd-inter-regular".to_string()],
        );
    }
    ctx.set_fonts(fonts);
}

/// The application icon, decoded from the PNG bundled with the binary.
fn window_icon() -> egui::IconData {
    const PNG: &[u8] = include_bytes!("../assets/icon.png");
    decode_icon(PNG).unwrap_or_default()
}

/// Decodes a PNG into the RGBA pixels `egui` wants for a window icon.
fn decode_icon(bytes: &[u8]) -> Option<egui::IconData> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if reader.output_color_type() != (png::ColorType::Rgba, png::BitDepth::Eight) {
        return None;
    }
    let mut rgba = vec![0u8; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut rgba).ok()?;
    if frame.buffer_size() != rgba.len() {
        return None;
    }
    Some(egui::IconData {
        rgba,
        width,
        height,
    })
}

/// Entry point used by `main`.
pub fn run() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(window_icon())
            // Only a starting size for a fresh window: the layout itself never
            // assumes a size, so resizing and maximizing just work. The minimum
            // is 900x600 physical so that a 150 % UI scale still has 600x400
            // points to lay out — the size the layout tests cover.
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("BD-TTS"),
        ..Default::default()
    };
    eframe::run_native(
        "BD-TTS",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

/// Convenience for the home view: the formats offered in the segmented control.
pub fn format_index(format: Format) -> usize {
    Format::ALL
        .iter()
        .position(|f| *f == format)
        .unwrap_or(0)
}

#[cfg(test)]
mod version_tests {
    #[test]
    fn the_packager_config_matches_cargo() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Packager.toml"
        ))
        .expect("Packager.toml is readable");
        let expected = format!("version = \"{}\"", env!("CARGO_PKG_VERSION"));
        assert!(
            text.lines().any(|line| line.trim() == expected),
            "Packager.toml must contain `{expected}`"
        );
    }

    #[test]
    fn the_version_has_three_numeric_parts() {
        // build.rs turns this into the four-part FileVersion 0.4.0.0.
        let version = env!("CARGO_PKG_VERSION");
        let parts: Vec<&str> = version.split('.').collect();
        assert_eq!(parts.len(), 3, "{version} must be MAJOR.MINOR.PATCH");
        for part in parts {
            assert!(part.parse::<u32>().is_ok(), "{version}: `{part}` is not a number");
        }
    }

    #[test]
    fn the_packager_points_at_the_real_espeak_tree() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/Packager.toml"
        ))
        .expect("Packager.toml is readable");
        assert!(
            text.contains("vendor/espeak/espeak-ng-data"),
            "Packager.toml must use the checked-in espeak resource path"
        );
        assert!(
            !text.contains("vendor/espeak-ng-data"),
            "Packager.toml still points at a path that does not exist"
        );
    }
}

#[cfg(test)]
mod icon_tests {
    use super::decode_icon;

    #[test]
    fn bundled_icon_decodes_to_rgba() {
        const PNG: &[u8] = include_bytes!("../assets/icon.png");
        let icon = decode_icon(PNG).expect("the bundled icon decodes");
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);

        // The artwork is a mark on a transparent field: a decode that dropped the
        // alpha channel or produced an empty buffer would fall well below this.
        let opaque = icon.rgba.chunks_exact(4).filter(|pixel| pixel[3] > 0).count();
        assert!(
            opaque > 256 * 256 / 10,
            "only {opaque} of {} pixels are visible",
            256 * 256
        );
    }
}
