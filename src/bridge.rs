//! Headless JSON bridge for the PySide6 frontend.
//!
//! The GUI frontend never links Rust and never blocks its own event loop on
//! synthesis. It starts this binary with `--engine-bridge`, writes one JSON
//! command per stdin line, and reads one JSON event per stdout line. Kokoro,
//! espeak-ng, audio finishing and manifest writing stay exactly where the
//! desktop app already put them.
//!
//! Protocol, one object per line:
//!
//! stdin:
//!   {"cmd":"generate","job_id":"...","request":{...}}
//!   {"cmd":"cancel"}
//!   {"cmd":"rescan"}
//!   {"cmd":"shutdown"}
//!
//! stdout:
//!   {"event":"hello",...}
//!   {"event":"models","models":[...]}
//!   {"event":"job_started",...}
//!   {"event":"progress",...}
//!   {"event":"finished",...}
//!   {"event":"cancelled","job_id":"..."}
//!   {"event":"failed","job_id":"...","message":"..."}
//!   {"event":"bye"}

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Value};

use crate::caption::manifest;
use crate::config::{Config, Format};
use crate::engine::export::{self, ExportRequest};
use crate::engine::progress::{JobProgress, ProgressUpdate};
use crate::engine::session::Kokoro;
use crate::models::{self, ModelInfo};
use crate::paths;
use crate::sys::{memory_mb, CpuMeter};

fn emit(output: &Sender<String>, value: Value) {
    let line = serde_json::to_string(&value).unwrap_or_else(|_| {
        "{\"event\":\"failed\",\"message\":\"the bridge could not serialise an event\"}".to_string()
    });
    let _ = output.send(line);
}

fn emit_error(output: &Sender<String>, job_id: &str, message: impl Into<String>) {
    emit(
        output,
        json!({"event":"failed","job_id":job_id,"message":message.into()}),
    );
}

fn format_from_str(value: &str) -> Option<Format> {
    match value.trim().to_ascii_lowercase().as_str() {
        "wav" => Some(Format::Wav),
        "mp3" => Some(Format::Mp3),
        "flac" => Some(Format::Flac),
        "ogg" => Some(Format::Ogg),
        _ => None,
    }
}

fn escape_model(model: &ModelInfo) -> Value {
    let (voices, voices_error) = match models::list_voices(&model.voices) {
        Ok(grouped) => {
            let all: Vec<String> = grouped.values().flatten().cloned().collect();
            (all, Value::Null)
        }
        Err(error) => (Vec::new(), Value::String(error.to_string())),
    };
    let labels: Vec<Value> = voices
        .iter()
        .map(|voice| {
            json!({
                "id": voice,
                "label": models::voice_label(voice),
                "group": models::prefix_label(models::voice_prefix(voice)),
            })
        })
        .collect();
    json!({
        "id": model.id,
        "title": model.title,
        "display": model.display(),
        "precision": model.precision.label(),
        "version": model.version,
        "onnx": model.onnx.display().to_string(),
        "voices_file": model.voices.display().to_string(),
        "voices": labels,
        "voices_error": voices_error,
    })
}

fn model_list(dir: &std::path::Path) -> Vec<Value> {
    models::scan(dir).iter().map(escape_model).collect()
}

fn hello(config: &Config, models_dir: &std::path::Path) -> Value {
    let list = model_list(models_dir);
    let latest = manifest::list().into_iter().next().map(|entry| {
        json!({
            "path": entry.path.display().to_string(),
            "audio": entry.manifest.audio.display().to_string(),
            "created": entry.manifest.created,
            "duration_s": entry.manifest.duration_s,
            "text": entry.manifest.raw_text(),
        })
    });
    json!({
        "event": "hello",
        "version": env!("CARGO_PKG_VERSION"),
        "data_dir": paths::data_dir().display().to_string(),
        "cache_dir": paths::cache_dir().display().to_string(),
        "manifest_dir": manifest::dir().display().to_string(),
        "models_dir": models_dir.display().to_string(),
        "export_dir": config.folders.export_dir.display().to_string(),
        "latest_manifest": latest,
        "models": list,
        "defaults": {
            "voice": config.last.voice,
            "speed": config.last.speed,
            "format": config.last.format.label().to_ascii_lowercase(),
            "bitrate": config.last.bitrate,
            "sample_rate": config.audio.sample_rate,
            "normalize": config.audio.normalize,
            "target_lufs": config.audio.target_lufs,
            "sentence_pause_ms": config.audio.sentence_pause_ms,
            "paragraph_pause_ms": config.audio.paragraph_pause_ms,
            "pitch": config.last.pitch,
            "dynamics": config.last.dynamics,
            "threads": config.performance.threads,
            "file_name": config.last.file_name,
        }
    })
}

struct JobSpec {
    job_id: String,
    text: String,
    model: ModelInfo,
    voice: String,
    folder: PathBuf,
    file_name: String,
    format: Format,
    bitrate: u32,
    sample_rate: u32,
    normalize: bool,
    target_lufs: f32,
    sentence_pause_ms: u32,
    paragraph_pause_ms: u32,
    speed: f32,
    pitch: f32,
    dynamics: f32,
}

fn number(value: Option<&Value>, fallback: f64) -> f64 {
    value
        .and_then(Value::as_f64)
        .filter(|number| number.is_finite())
        .unwrap_or(fallback)
}

fn integer(value: Option<&Value>, fallback: u64) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(fallback)
}

fn parse_job(
    value: &Value,
    config: &Config,
    models_dir: &std::path::Path,
) -> Result<JobSpec, String> {
    let job_id = value
        .get("job_id")
        .and_then(Value::as_str)
        .unwrap_or("job")
        .to_string();
    let request = value
        .get("request")
        .and_then(Value::as_object)
        .ok_or_else(|| "The generate command has no request object.".to_string())?;
    let text = request
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if text.is_empty() {
        return Err("There is no text to generate.".to_string());
    }
    let available = models::scan(models_dir);
    if available.is_empty() {
        return Err(
            "No Kokoro model was found. Put an .onnx and voices .bin in the models folder."
                .to_string(),
        );
    }
    let wanted = request
        .get("model_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let model = available
        .iter()
        .find(|model| model.id == wanted)
        .or_else(|| available.first())
        .cloned()
        .ok_or_else(|| "No Kokoro model was found.".to_string())?;
    let voice = request
        .get("voice")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|voice| !voice.trim().is_empty())
        .or_else(|| config.last.voice.clone())
        .unwrap_or_default();
    if voice.is_empty() {
        return Err("Choose a voice before generating.".to_string());
    }
    let folder = request
        .get("folder")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| config.folders.export_dir.clone());
    let format = format_from_str(
        request
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("wav"),
    )
    .ok_or_else(|| "That output format is not supported.".to_string())?;
    let sample_rate = integer(
        request.get("sample_rate"),
        u64::from(config.audio.sample_rate),
    ) as u32;
    let sample_rate = if [24_000, 44_100, 48_000].contains(&sample_rate) {
        sample_rate
    } else {
        24_000
    };
    let bitrate = integer(request.get("bitrate"), u64::from(config.last.bitrate)) as u32;
    let bitrate = if [128, 192, 256, 320].contains(&bitrate) {
        bitrate
    } else {
        192
    };
    Ok(JobSpec {
        job_id,
        text,
        model,
        voice,
        folder,
        file_name: request
            .get("file_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        format,
        bitrate,
        sample_rate,
        normalize: request
            .get("normalize")
            .and_then(Value::as_bool)
            .unwrap_or(config.audio.normalize),
        target_lufs: number(
            request.get("target_lufs"),
            f64::from(config.audio.target_lufs),
        ) as f32,
        sentence_pause_ms: integer(
            request.get("sentence_pause_ms"),
            u64::from(config.audio.sentence_pause_ms),
        ) as u32,
        paragraph_pause_ms: integer(
            request.get("paragraph_pause_ms"),
            u64::from(config.audio.paragraph_pause_ms),
        ) as u32,
        speed: number(request.get("speed"), f64::from(config.last.speed)) as f32,
        pitch: number(request.get("pitch"), f64::from(config.last.pitch)) as f32,
        dynamics: number(request.get("dynamics"), f64::from(config.last.dynamics)) as f32,
    })
}

fn stats_json(stats: &export::ExportStats) -> Value {
    json!({
        "chunks": stats.chunks,
        "segments": stats.segments,
        "chars": stats.chars,
        "generation_seconds": stats.generation_seconds,
        "audio_seconds": stats.audio_seconds,
        "realtime_factor": stats.realtime_factor,
        "raw_lufs": stats.raw_lufs,
        "final_lufs": stats.final_lufs,
        "raw_peak_dbtp": stats.raw_peak_dbtp,
        "final_peak_dbtp": stats.final_peak_dbtp,
        "raw_rms_db": stats.raw_rms_db,
        "final_rms_db": stats.final_rms_db,
        "gain_db": stats.gain_db,
        "peak_limited": stats.peak_limited,
        "chunk_seconds": stats.chunk_seconds,
        "avg_chunk_seconds": stats.avg_chunk_seconds,
        "chars_per_second": stats.chars_per_second,
        "total_seconds": stats.total_seconds,
        "cpu_percent": stats.cpu_percent,
        "configuration": stats.configuration,
    })
}

fn run_job(
    spec: JobSpec,
    config: &Config,
    session: &mut Option<Kokoro>,
    loaded_model: &mut Option<String>,
    output: &Sender<String>,
    cancel: &AtomicBool,
) {
    let job_id = spec.job_id.clone();
    if session
        .as_ref()
        .is_none_or(|_| loaded_model.as_deref() != Some(spec.model.id.as_str()))
    {
        emit(
            output,
            json!({"event":"loading","job_id":job_id,"model":spec.model.display()}),
        );
        *session = None;
        *loaded_model = None;
        match Kokoro::load(&spec.model, config.performance.threads) {
            Ok(loaded) => {
                *session = Some(loaded);
                *loaded_model = Some(spec.model.id.clone());
            }
            Err(error) => {
                emit_error(output, &job_id, error.to_string());
                return;
            }
        }
    }
    let Some(active) = session.as_mut() else {
        emit_error(output, &job_id, "The model is not loaded.");
        return;
    };
    let request = ExportRequest {
        text: spec.text,
        voice: spec.voice.clone(),
        speed: spec.speed,
        model: spec.model.clone(),
        voices: spec.model.voices.clone(),
        file_name: spec.file_name,
        folder: spec.folder.clone(),
        format: spec.format,
        bitrate: spec.bitrate,
        sample_rate: spec.sample_rate,
        normalize: spec.normalize,
        target_lufs: spec.target_lufs,
        sentence_pause_ms: spec.sentence_pause_ms,
        paragraph_pause_ms: spec.paragraph_pause_ms,
        dictionary: Vec::new(),
        pitch: spec.pitch,
        dynamics: spec.dynamics,
    };
    emit(
        output,
        json!({
            "event":"job_started",
            "job_id":job_id,
            "model":spec.model.display(),
            "voice":spec.voice,
            "folder":spec.folder.display().to_string(),
            "format":spec.format.label(),
        }),
    );
    let started = Instant::now();
    let mut progress = JobProgress::default();
    let mut cpu = CpuMeter::new();
    let result = export::run(active, &request, cancel, |update: ProgressUpdate| {
        progress.apply(update);
        emit(
            output,
            json!({
                "event":"progress",
                "job_id":job_id,
                "stage":progress.stage.label(),
                "done":progress.done,
                "total":progress.total,
                "percent":progress.percent(),
                "chars_done":progress.chars_done,
                "chars_total":progress.chars_total,
                "elapsed_s":started.elapsed().as_secs_f64(),
                "remaining_s":progress.remaining_seconds(),
                "avg_chunk_s":progress.average_chunk_seconds(),
                "chars_per_second":progress.chars_per_second(),
                "realtime_factor":progress.realtime_factor(),
                "cpu_percent":cpu.sample(),
                "memory_mb":memory_mb(),
            }),
        );
    });
    match result {
        Ok(outcome) => {
            let manifest_path = manifest::list()
                .into_iter()
                .find(|entry| entry.manifest.audio == outcome.path)
                .map(|entry| entry.path.display().to_string());
            emit(
                output,
                json!({
                    "event":"finished",
                    "job_id":job_id,
                    "path":outcome.path.display().to_string(),
                    "text_path":outcome.text_path.map(|path| path.display().to_string()),
                    "manifest_path":manifest_path,
                    "stats":stats_json(&outcome.stats),
                }),
            );
        }
        Err(error) if error.is_cancelled() => {
            emit(
                output,
                json!({"event":"cancelled","job_id":job_id,"message":"Generation cancelled."}),
            );
        }
        Err(error) => {
            emit_error(output, &job_id, error.to_string());
        }
    }
}

fn worker_loop(
    receiver: std::sync::mpsc::Receiver<Value>,
    output: Sender<String>,
    cancel: Arc<AtomicBool>,
) {
    let (mut config, _) = Config::load_or_default(&paths::config_path());
    config.apply_env();
    let models_dir = std::env::var_os("BD_TTS_MODELS")
        .map(PathBuf::from)
        .unwrap_or_else(|| config.folders.models_dir.clone());
    emit(&output, hello(&config, &models_dir));
    let mut session: Option<Kokoro> = None;
    let mut loaded_model: Option<String> = None;
    while let Ok(command) = receiver.recv() {
        let name = command
            .get("cmd")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match name {
            "cancel" => {
                cancel.store(true, Ordering::SeqCst);
            }
            "rescan" => {
                emit(
                    &output,
                    json!({"event":"models","models":model_list(&models_dir)}),
                );
            }
            "generate" => {
                cancel.store(false, Ordering::SeqCst);
                match parse_job(&command, &config, &models_dir) {
                    Ok(spec) => run_job(
                        spec,
                        &config,
                        &mut session,
                        &mut loaded_model,
                        &output,
                        &cancel,
                    ),
                    Err(message) => {
                        let job_id = command
                            .get("job_id")
                            .and_then(Value::as_str)
                            .unwrap_or("job");
                        emit_error(&output, job_id, message);
                    }
                }
            }
            "shutdown" => break,
            _ => emit_error(&output, "bridge", "Unknown bridge command."),
        }
    }
    emit(&output, json!({"event":"bye"}));
}

/// Runs the bridge until stdin closes or a `shutdown` command arrives.
pub fn run() -> io::Result<()> {
    let (line_tx, line_rx) = channel::<String>();
    let writer = std::thread::Builder::new()
        .name("bd-tts-bridge-out".into())
        .spawn(move || {
            let stdout = io::stdout();
            let mut handle = stdout.lock();
            for line in line_rx {
                if writeln!(handle, "{line}").is_err() {
                    break;
                }
                if handle.flush().is_err() {
                    break;
                }
            }
        })?;

    let (command_tx, command_rx) = channel::<Value>();
    let cancel = Arc::new(AtomicBool::new(false));
    let reader_cancel = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("bd-tts-bridge-in".into())
        .spawn(move || {
            let stdin = io::stdin();
            for line in stdin.lock().lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if value.get("cmd").and_then(Value::as_str) == Some("cancel") {
                    reader_cancel.store(true, Ordering::SeqCst);
                    continue;
                }
                let shutdown = value.get("cmd").and_then(Value::as_str) == Some("shutdown");
                if command_tx.send(value).is_err() || shutdown {
                    return;
                }
            }
            let _ = command_tx.send(json!({"cmd":"shutdown"}));
        })?;

    worker_loop(command_rx, line_tx, cancel);
    let _ = writer.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_public_format_has_a_bridge_name() {
        for format in Format::ALL {
            assert_eq!(
                format_from_str(&format.label().to_ascii_lowercase()),
                Some(format)
            );
        }
        assert_eq!(format_from_str("exe"), None);
    }
}
