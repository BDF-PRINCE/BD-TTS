//! Checks that need a real Kokoro model on this machine.
//!
//! They are `#[ignore]`d because they need ~350 MB of models and take minutes.
//! Run them with:
//!
//! ```text
//! cargo test -- --ignored --nocapture
//! ```
//!
//! Set `BD_TTS_MODELS` to point at a different models folder. Nothing here
//! writes to the models folder: it is opened read-only.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::config::Format;
use crate::engine::export::{self, ExportRequest};
use crate::engine::{phoneme, session::Kokoro, vocab};
use crate::models::{self, ModelInfo};

/// Sentences checked against the Python reference at speed 1.0 with `af_heart`.
/// The duration is `None` where no reference figure is recorded; only the two
/// documented ones are asserted, so a mismatch means the graph really differs
/// rather than that the table was a guess.
const REFERENCE: &[(&str, Option<f64>)] = &[
    ("Hello world.", Some(1.65)),
    ("The quick brown fox jumps over the lazy dog.", Some(3.30)),
    ("Mr. Smith paid $3.50 on Jan. 5, 2024!", None),
    ("She said, \u{201c}Wait\u{2026} what?\u{201d}", None),
    ("Kokoro runs entirely offline on your machine.", None),
];

fn models_dir() -> PathBuf {
    if let Ok(value) = std::env::var("BD_TTS_MODELS") {
        let path = PathBuf::from(value);
        if path.is_dir() {
            return path;
        }
    }
    for candidate in [crate::paths::default_models_dir()]
        .into_iter()
        .chain(crate::paths::legacy_models_dir())
    {
        if !models::scan(&candidate).is_empty() {
            return candidate;
        }
    }
    panic!("no models found; set BD_TTS_MODELS to a folder holding a Kokoro .onnx and voices .bin");
}

fn all_models() -> Vec<ModelInfo> {
    let found = models::scan(&models_dir());
    assert!(!found.is_empty(), "the models folder holds no model");
    found
}

fn fp32_model() -> ModelInfo {
    let found = all_models();
    found
        .iter()
        .find(|m| m.id.contains("fp32") || m.onnx.to_string_lossy().contains("fp32"))
        .unwrap_or_else(|| found.first().unwrap())
        .clone()
}

fn work_dir(tag: &str) -> PathBuf {
    let safe: String = tag
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe: String = safe.trim_matches('-').chars().take(40).collect();
    let dir = std::env::temp_dir().join(format!("bdtts-real-{safe}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create work dir");
    dir
}

fn request(
    model: ModelInfo,
    text: &str,
    folder: &Path,
    format: Format,
    chunks: usize,
) -> ExportRequest {
    let _ = chunks;
    ExportRequest {
        text: text.to_string(),
        voices: model.voices.clone(),
        model,
        voice: "af_heart".to_string(),
        file_name: String::new(),
        speed: 1.0,
        format,
        bitrate: 192,
        folder: folder.to_path_buf(),
        sentence_pause_ms: 120,
        paragraph_pause_ms: 320,
        normalize: true,
        target_lufs: -16.0,
        sample_rate: 24_000,
        dictionary: Vec::new(),
        pitch: 0.0,
        dynamics: 1.0,
    }
}

/// True when the bytes start the way that container must. LAME writes raw MPEG
/// frames without an ID3 tag, so MP3 is recognised by the frame sync instead.
fn looks_like(format: Format, bytes: &[u8]) -> bool {
    match format.extension() {
        "wav" => bytes.starts_with(b"RIFF"),
        "flac" => bytes.starts_with(b"fLaC"),
        "ogg" => bytes.starts_with(b"OggS"),
        "mp3" => {
            bytes.starts_with(b"ID3")
                || (bytes.len() > 2 && bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0)
        }
        _ => false,
    }
}

#[test]
#[ignore = "needs a real Kokoro model"]
fn real_durations_match_the_python_reference() {
    let model = fp32_model();
    println!("model: {} ({})", model.display(), model.onnx.display());
    let mut session = Kokoro::load(&model, crate::sys::default_threads()).expect("load model");
    session
        .set_voice(&model.voices, "af_heart")
        .expect("load voice");
    phoneme::ensure_loaded().expect("espeak");

    for (sentence, expected) in REFERENCE {
        let phonemes =
            phoneme::with_espeak(|espeak| espeak.phonemize(sentence, "en-us")).expect("phonemize");
        let known = vocab::known_phonemes(&phonemes);
        let tokens = vocab::phonemes_to_tokens(&known);
        assert!(!tokens.is_empty(), "no tokens for {sentence:?}");
        let started = std::time::Instant::now();
        let samples = session.synthesize(&tokens, 1.0).expect("synthesize");
        let seconds = samples.len() as f64 / 24_000.0;
        let elapsed = started.elapsed().as_secs_f64();
        match expected {
            Some(reference) => println!(
                "  {seconds:6.2} s (reference {reference:.2} s) · {} tokens · {elapsed:.2} s to make · RTF {:.2}",
                tokens.len(),
                elapsed / seconds
            ),
            None => println!(
                "  {seconds:6.2} s (no reference) · {} tokens · {elapsed:.2} s to make · RTF {:.2}",
                tokens.len(),
                elapsed / seconds
            ),
        }
        if let Some(reference) = expected {
            assert!(
                (seconds - reference).abs() < 0.30,
                "{sentence:?}: {seconds:.2} s, expected about {reference:.2} s"
            );
        }
        assert!(
            (0.6..8.0).contains(&seconds),
            "{sentence:?}: {seconds:.2} s is not a plausible duration"
        );
        assert!(
            samples.iter().all(|s| s.is_finite()),
            "{sentence:?} produced non-finite samples"
        );
        let peak = samples.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
        assert!(peak > 0.01, "{sentence:?} produced near-silence");
        assert!(peak <= 1.5, "{sentence:?} peak {peak} looks broken");
    }
}

#[test]
#[ignore = "needs a real Kokoro model"]
fn real_export_writes_every_format() {
    let model = fp32_model();
    let dir = work_dir("formats");
    let text = "BD-TTS writes one file per export. This is the second sentence.\n\n\
                A new paragraph starts here, and the silence between them is longer.";
    for format in Format::ALL {
        let folder = dir.join(format.label());
        fs::create_dir_all(&folder).expect("create folder");
        let mut session = Kokoro::load(&model, crate::sys::default_threads()).expect("load model");
        let req = request(model.clone(), text, &folder, format, 0);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let outcome = export::run(&mut session, &req, &cancel, |_| {}).expect("export");
        let bytes = fs::read(&outcome.path).expect("read output");
        assert!(!bytes.is_empty(), "{} is empty", format.label());
        assert!(
            looks_like(format, &bytes),
            "{} starts with {:02X?}, which is not that container",
            format.label(),
            &bytes[..4.min(bytes.len())]
        );
        assert!(
            !outcome.path.to_string_lossy().ends_with(".partial"),
            "the partial file was left in place"
        );
        println!(
            "  {}: {} KB · {} chunks · {:.1} s audio · RTF {:.2} · {:.1} LUFS · {:.1} dBTP · gain {:+.1} dB",
            format.label(),
            bytes.len() / 1024,
            outcome.stats.chunks,
            outcome.stats.audio_seconds,
            outcome.stats.realtime_factor,
            outcome.stats.final_lufs,
            outcome.stats.final_peak_dbtp,
            outcome.stats.gain_db
        );
        assert!(
            outcome.stats.audio_seconds > 2.0,
            "the export is suspiciously short: {:.2} s",
            outcome.stats.audio_seconds
        );
        assert!(
            outcome.stats.final_peak_dbtp <= -1.4,
            "true peak {:.2} dBTP is over the ceiling",
            outcome.stats.final_peak_dbtp
        );
        assert!(
            (outcome.stats.final_lufs - (-16.0)).abs() < 1.0 || outcome.stats.peak_limited,
            "loudness {:.2} LUFS missed the target without being peak limited",
            outcome.stats.final_lufs
        );
        for entry in fs::read_dir(&folder).expect("list folder") {
            let entry = entry.expect("entry");
            assert!(
                !entry.path().to_string_lossy().ends_with(".partial"),
                "a .partial file survived"
            );
        }
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs a real Kokoro model"]
fn real_export_is_cancellable_and_leaves_nothing_behind() {
    let model = fp32_model();
    let dir = work_dir("cancel");
    let text = (1..=12)
        .map(|i| format!("This is sentence number {i} of a long passage."))
        .collect::<Vec<_>>()
        .join(" ");
    let mut session = Kokoro::load(&model, crate::sys::default_threads()).expect("load model");
    let req = request(model.clone(), &text, &dir, Format::Wav, 0);
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let mut calls = 0;
    let result = export::run(&mut session, &req, &cancel, |update| {
        calls += 1;
        if update.done >= 1 {
            cancel.store(true, Ordering::SeqCst);
        }
    });
    assert!(
        matches!(result, Err(ref e) if e.is_cancelled()),
        "expected a cancellation, got {result:?}"
    );
    assert!(calls > 0, "the progress callback never ran");
    let leftovers: Vec<PathBuf> = fs::read_dir(&dir)
        .expect("list")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".partial"))
        .collect();
    assert!(leftovers.is_empty(), "cancelling left {leftovers:?}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "needs a real Kokoro model"]
fn real_rtf_for_each_model() {
    let text = "Offline speech should be fast enough to feel instant. \
                This paragraph exists only to measure throughput.";
    for model in all_models() {
        let stem = model
            .onnx
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| model.id.clone());
        let dir = work_dir(&format!("rtf-{stem}"));
        let mut session = Kokoro::load(&model, crate::sys::default_threads()).expect("load model");
        let req = request(model.clone(), text, &dir, Format::Wav, 0);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let started = std::time::Instant::now();
        let outcome = export::run(&mut session, &req, &cancel, |_| {}).expect("export");
        let wall = started.elapsed().as_secs_f64();
        println!(
            "  {}: {:.1} s audio in {:.1} s wall (RTF {:.2}) · {:.1} LUFS · peak {:.1} dBTP",
            model.display(),
            outcome.stats.audio_seconds,
            wall,
            outcome.stats.realtime_factor,
            outcome.stats.final_lufs,
            outcome.stats.final_peak_dbtp
        );
        assert!(outcome.stats.audio_seconds > 1.0);
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
#[ignore = "needs a real Kokoro model"]
fn real_voice_switch_changes_the_timbre() {
    let model = fp32_model();
    let mut session = Kokoro::load(&model, crate::sys::default_threads()).expect("load model");
    phoneme::ensure_loaded().expect("espeak");
    let phonemes =
        phoneme::with_espeak(|e| e.phonemize("Hello world.", "en-us")).expect("phonemize");
    let tokens = vocab::phonemes_to_tokens(&vocab::known_phonemes(&phonemes));
    let mut outputs = Vec::new();
    for voice in ["af_heart", "am_michael", "bf_emma"] {
        session.set_voice(&model.voices, voice).expect("set voice");
        let samples = session.synthesize(&tokens, 1.0).expect("synthesize");
        println!(
            "  {voice}: {:.2} s, {} samples",
            samples.len() as f64 / 24_000.0,
            samples.len()
        );
        outputs.push(samples);
    }
    let first = &outputs[0];
    for other in &outputs[1..] {
        let common = first.len().min(other.len());
        let diff: f64 = (0..common)
            .map(|i| (first[i] - other[i]).abs() as f64)
            .sum::<f64>()
            / common as f64;
        assert!(diff > 1e-4, "two voices produced identical audio");
    }
}
