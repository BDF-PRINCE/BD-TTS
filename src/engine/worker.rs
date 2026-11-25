//! The engine thread: owns the ONNX session and answers the UI through
//! channels. Nothing here ever touches egui state directly.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::error::{AppError, Result};
use crate::models::ModelInfo;

use super::export::{self, ExportOutcome, ExportRequest};
use super::progress::JobProgress;
use super::punch::{self, PunchOutcome, PunchRequest};
use super::session::Kokoro;

/// What the status card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineStatus {
    /// No model found at all.
    NoModel,
    Loading,
    Ready {
        provider: String,
        version: String,
    },
    Generating,
    Idle,
    Error(String),
}

pub enum Command {
    Load(Box<ModelInfo>),
    SetVoice { voices: PathBuf, voice: String },
    Export(Box<ExportRequest>),
    Punch(Box<PunchRequest>),
    Preview(Box<ExportRequest>),
    Configure { threads: usize, idle_minutes: u32 },
}

#[derive(Debug)]
pub enum Event {
    Status(EngineStatus),
    Progress(Box<JobProgress>),
    Finished(Box<ExportOutcome>),
    Failed(String),
    PunchFinished(Box<PunchOutcome>),
    PunchFailed(String),
    PreviewReady(PathBuf),
    PreviewFailed(String),
    Cancelled,
}

pub struct WorkerHandle {
    commands: Sender<Command>,
    pub cancel: Arc<AtomicBool>,
}

impl WorkerHandle {
    /// A handle with no engine behind it.
    ///
    /// Used by the headless layout tests: commands are dropped and nothing
    /// spawns a thread or touches the ONNX runtime.
    #[cfg(any(test, feature = "bench"))]
    pub fn inert() -> Self {
        let (tx, _rx) = std::sync::mpsc::channel();
        Self {
            commands: tx,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn reset_cancel(&self) {
        self.cancel.store(false, Ordering::SeqCst);
    }
}

/// Starts the engine thread. `repaint` is called after every event so the UI
/// wakes up even when it is idle.
pub fn spawn(
    events: Sender<Event>,
    repaint: impl Fn() + Send + Sync + 'static,
) -> (WorkerHandle, std::thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::channel::<Command>();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_for_thread = Arc::clone(&cancel);
    let handle = std::thread::Builder::new()
        .name("bd-tts-engine".into())
        .spawn(move || {
            let mut worker = Worker {
                session: None,
                loaded_model: None,
                voice: None,
                events,
                repaint: Arc::new(repaint),
                idle_since: Some(Instant::now()),
                // The UI sends the configured value right after start-up. The
                // approved default is to keep the model resident.
                idle_minutes: 0,
                threads: 0,
                cancel: cancel_for_thread,
            };
            worker.run(rx);
        });
    match handle {
        Ok(join) => (
            WorkerHandle {
                commands: tx,
                cancel,
            },
            join,
        ),
        Err(e) => {
            // The channel sender is dropped, so the UI sees a closed worker
            // and reports it instead of hanging.
            tracing::error!("could not start the engine thread: {e}");
            (
                WorkerHandle {
                    commands: tx,
                    cancel,
                },
                std::thread::spawn(|| {}),
            )
        }
    }
}

struct Worker {
    session: Option<Kokoro>,
    loaded_model: Option<ModelInfo>,
    voice: Option<String>,
    events: Sender<Event>,
    repaint: Arc<dyn Fn() + Send + Sync>,
    idle_since: Option<Instant>,
    idle_minutes: u32,
    threads: usize,
    cancel: Arc<AtomicBool>,
}

impl Worker {
    fn emit(&self, event: Event) {
        if self.events.send(event).is_ok() {
            (self.repaint)();
        }
    }

    fn status(&self, status: EngineStatus) {
        self.emit(Event::Status(status));
    }

    fn run(&mut self, rx: Receiver<Command>) {
        loop {
            match rx.recv_timeout(Duration::from_millis(750)) {
                Ok(command) => self.handle(command),
                Err(RecvTimeoutError::Timeout) => self.check_idle(),
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.check_idle();
        }
        tracing::info!("engine thread stopped");
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Load(model) => self.load(*model),
            Command::SetVoice { voices, voice } => {
                if let Some(session) = self.session.as_mut() {
                    match session.set_voice(&voices, &voice) {
                        Ok(()) => {
                            self.voice = Some(voice);
                        }
                        Err(e) => self.status(EngineStatus::Error(e.to_string())),
                    }
                }
            }
            Command::Configure {
                threads,
                idle_minutes,
            } => {
                let threads = threads.max(1);
                self.idle_minutes = idle_minutes;
                if self.threads != threads {
                    self.threads = threads;
                    // Intra-op threads are fixed when the session is built, so
                    // reload immediately rather than leaving a stale session
                    // behind for the next export.
                    if let Some(model) = self.loaded_model.clone() {
                        self.session = None;
                        self.load(model);
                    }
                }
            }
            // Generation runs on this thread, so while it lasts the process
            // must not be throttled for being "inactive" and the machine must
            // not go to sleep. Both guards undo themselves when the arm ends,
            // which covers a finished, failed or cancelled job.
            Command::Export(request) => {
                let _speed = crate::power::SpeedGuard::new();
                let _awake = crate::power::AwakeGuard::new();
                self.export(*request)
            }
            Command::Punch(request) => {
                let _speed = crate::power::SpeedGuard::new();
                let _awake = crate::power::AwakeGuard::new();
                self.punch(*request)
            }
            Command::Preview(request) => {
                let _speed = crate::power::SpeedGuard::new();
                let _awake = crate::power::AwakeGuard::new();
                self.preview(*request)
            }
        }
    }

    fn load(&mut self, model: ModelInfo) {
        if self
            .loaded_model
            .as_ref()
            .is_some_and(|loaded| loaded.id == model.id)
            && self.session.is_some()
        {
            // Already loaded: just announce that it is ready again.
            self.status(EngineStatus::Ready {
                provider: export::provider().to_string(),
                version: session_model_version(&model),
            });
            return;
        }
        self.status(EngineStatus::Loading);
        self.session = None;
        self.loaded_model = None;
        match Kokoro::load(&model, self.threads.max(1)) {
            Ok(session) => {
                tracing::info!(
                    model = %model.onnx.display(),
                    threads = self.threads.max(1),
                    "model loaded"
                );
                self.session = Some(session);
                self.loaded_model = Some(model.clone());
                self.idle_since = Some(Instant::now());
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&model),
                });
            }
            Err(e) => {
                tracing::error!("model load failed: {e}");
                self.status(EngineStatus::Error(e.to_string()));
            }
        }
    }

    fn export(&mut self, request: ExportRequest) {
        self.cancel.store(false, Ordering::SeqCst);

        let needs_load = self
            .loaded_model
            .as_ref()
            .is_none_or(|loaded| loaded.id != request.model.id)
            || self.session.is_none();
        if needs_load {
            self.load(request.model.clone());
        }
        // Take the session out for the duration of the export so the progress
        // closure can borrow the worker's channels.
        let Some(mut session) = self.session.take() else {
            let message = "The model could not be loaded, so nothing was exported.".to_string();
            self.emit(Event::Failed(message));
            return;
        };

        let events = self.events.clone();
        let repaint = Arc::clone(&self.repaint);
        self.status(EngineStatus::Generating);
        let cpu = crate::sys::CpuUsage::start();
        let mut job = JobProgress::default();
        let result = export::run(&mut session, &request, &self.cancel, |update| {
            job.apply(update);
            if events.send(Event::Progress(Box::new(job.clone()))).is_ok() {
                repaint();
            }
        });

        match result {
            Ok(mut outcome) => {
                outcome.stats.cpu_percent = cpu.percent();
                self.idle_since = Some(Instant::now());
                self.emit(Event::Finished(Box::new(outcome)));
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(e) if e.is_cancelled() => {
                tracing::info!("export cancelled");
                self.idle_since = Some(Instant::now());
                self.emit(Event::Cancelled);
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(e) => {
                tracing::error!("export failed: {e}");
                let message = e.to_string();
                self.emit(Event::Failed(message.clone()));
                self.status(EngineStatus::Error(message));
            }
        }
        self.session = Some(session);
    }

    fn check_idle(&mut self) {
        if self.idle_minutes == 0 || self.session.is_none() {
            return;
        }
        let Some(since) = self.idle_since else { return };
        if since.elapsed() >= Duration::from_secs(u64::from(self.idle_minutes) * 60) {
            tracing::info!(
                "unloading the model after {} idle minutes",
                self.idle_minutes
            );
            self.session = None;
            self.loaded_model = None;
            self.status(EngineStatus::Idle);
        }
    }

    fn punch(&mut self, request: PunchRequest) {
        self.cancel.store(false, Ordering::SeqCst);
        if self
            .loaded_model
            .as_ref()
            .is_none_or(|loaded| loaded.id != request.model.id)
            || self.session.is_none()
        {
            self.load(request.model.clone());
        }
        let Some(mut session) = self.session.take() else {
            self.emit(Event::PunchFailed(
                "The model could not be loaded, so the segment was not regenerated.".to_string(),
            ));
            return;
        };
        self.status(EngineStatus::Generating);
        let result = punch::run(&mut session, &request, &self.cancel);
        match result {
            Ok(outcome) => {
                self.idle_since = Some(Instant::now());
                self.emit(Event::PunchFinished(Box::new(outcome)));
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(error) if error.is_cancelled() => {
                self.idle_since = Some(Instant::now());
                self.emit(Event::Cancelled);
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(error) => {
                let message = error.to_string();
                tracing::error!("punch failed: {message}");
                self.emit(Event::PunchFailed(message));
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
        }
        self.session = Some(session);
    }

    fn preview(&mut self, request: ExportRequest) {
        self.cancel.store(false, Ordering::SeqCst);
        if self
            .loaded_model
            .as_ref()
            .is_none_or(|loaded| loaded.id != request.model.id)
            || self.session.is_none()
        {
            self.load(request.model.clone());
        }
        let Some(mut session) = self.session.take() else {
            self.emit(Event::PreviewFailed(
                "The model could not be loaded, so no preview was made.".to_string(),
            ));
            return;
        };
        self.status(EngineStatus::Generating);
        let result = export::run(&mut session, &request, &self.cancel, |_| {});
        match result {
            Ok(outcome) => {
                self.idle_since = Some(Instant::now());
                self.emit(Event::PreviewReady(outcome.path));
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(error) if error.is_cancelled() => {
                self.emit(Event::Cancelled);
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
            Err(error) => {
                let message = error.to_string();
                self.emit(Event::PreviewFailed(message));
                self.status(EngineStatus::Ready {
                    provider: export::provider().to_string(),
                    version: session_model_version(&request.model),
                });
            }
        }
        self.session = Some(session);
    }
}

fn session_model_version(model: &ModelInfo) -> String {
    model.short_version()
}

/// Loads espeak-ng ahead of time so a missing install shows up in Settings.
pub fn preload_phonemizer() -> Result<()> {
    super::phoneme::ensure_loaded().map_err(|e| AppError::msg(e.to_string()))
}
