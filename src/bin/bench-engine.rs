//! `bench-engine`: synthesis timing for every installed model.
//!
//! ```text
//! cargo run --release --features bench --bin bench-engine -- \
//!     --model "C:\Users\main\AppData\Roaming\com.peaktss.studio\models" \
//!     --text story.txt
//! ```
//!
//! It reports the cost of each chunk stage (text normalisation, phonemisation,
//! tokenisation, inference, fades, spool write) and of each export stage
//! (loudness, gain, resample, encode, file write), then the real-time factor
//! `t_generation / t_audio`, where lower is faster.
//!
//! `--golden <folder>` writes five fixed sentences per model as WAV files and
//! records their SHA-256 in `docs/golden.json`. The audio is produced by
//! `export::run`, the same code the app uses.

#![deny(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use bd_tts::config::Format;
use bd_tts::engine::export::{self, ExportRequest};
use bd_tts::engine::{audio, chunker, encode, phoneme, session::Kokoro, vocab};
use bd_tts::models::{self, ModelInfo};
use bd_tts::sys;

/// The five sentences the golden audio covers. The first two are the ones the
/// project has Python reference durations for.
const SENTENCES: [&str; 5] = [
    "Hello world.",
    "The quick brown fox jumps over the lazy dog.",
    "Mr. Smith paid $3.50 on Jan. 5, 2024!",
    "She said, \u{201c}Wait\u{2026} what?\u{201d}",
    "Kokoro runs entirely offline on your machine.",
];

struct Options {
    models: PathBuf,
    text: PathBuf,
    voice: String,
    speed: f32,
    threads: usize,
    golden: Option<PathBuf>,
}

fn main() {
    if let Err(message) = run() {
        eprintln!("bench-engine: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let options = Options::parse()?;
    let text = fs::read_to_string(&options.text)
        .map_err(|e| format!("could not read {}: {e}", options.text.display()))?;
    if text.trim().is_empty() {
        return Err(format!("{} holds no text", options.text.display()));
    }
    let found = models::scan(&options.models);
    if found.is_empty() {
        return Err(format!(
            "no model in {}; each model is a folder holding one .onnx and one voices .bin",
            options.models.display()
        ));
    }

    if let Some(folder) = &options.golden {
        return golden(&found, folder, &options);
    }

    let mut rows = Vec::new();
    for model in &found {
        println!("model: {} ({})", model.display(), model.onnx.display());
        println!(
            "threads: {} · voice: {} · speed: {:.2} · text: {}",
            options.threads,
            options.voice,
            options.speed,
            options.text.display()
        );
        let outcome = run_pipeline(model, &text, &options)?;
        print_pipeline(&outcome);
        rows.push(outcome);
        println!();
    }

    println!("## Real-time factor per model (t_generation / t_audio, lower is faster)\n");
    println!("| Model | Chunks | Audio s | Generation s | Real-time factor |");
    println!("| --- | ---: | ---: | ---: | ---: |");
    for row in &rows {
        println!(
            "| {} | {} | {:.2} | {:.2} | {:.3} |",
            row.model,
            row.chunks,
            row.audio_seconds,
            row.generation_seconds,
            row.realtime_factor()
        );
    }
    Ok(())
}

impl Options {
    fn parse() -> Result<Self, String> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut models = None;
        let mut text = None;
        let mut voice = "af_heart".to_string();
        let mut speed = 1.0_f32;
        let mut threads = sys::default_threads();
        let mut golden = None;

        let mut index = 0;
        while index < args.len() {
            let name = args[index].as_str();
            let value = |offset: usize| -> Result<String, String> {
                args.get(index + offset)
                    .cloned()
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match name {
                "--model" => {
                    models = Some(PathBuf::from(value(1)?));
                    index += 2;
                }
                "--text" => {
                    text = Some(PathBuf::from(value(1)?));
                    index += 2;
                }
                "--golden" => {
                    golden = Some(PathBuf::from(value(1)?));
                    index += 2;
                }
                "--voice" => {
                    voice = value(1)?;
                    index += 2;
                }
                "--speed" => {
                    let raw = value(1)?;
                    speed = raw
                        .parse::<f32>()
                        .map_err(|_| format!("--speed: {raw} is not a number"))?;
                    if !(0.5..=2.0).contains(&speed) {
                        return Err(format!("--speed: {speed} is outside 0.5 to 2.0"));
                    }
                    index += 2;
                }
                "--threads" => {
                    let raw = value(1)?;
                    threads = raw
                        .parse::<usize>()
                        .map_err(|_| format!("--threads: {raw} is not a number"))?;
                    index += 2;
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        let models = models.ok_or_else(|| "--model <folder> is required".to_string())?;
        let text = text.ok_or_else(|| "--text <file> is required".to_string())?;
        Ok(Self {
            models,
            text,
            voice,
            speed,
            threads: threads.max(1),
            golden,
        })
    }
}

/// Cost of the synthesis loop, one entry per step that ran.
#[derive(Default)]
struct Stages {
    normalize: Vec<f64>,
    phonemize: Vec<f64>,
    tokenize: Vec<f64>,
    inference: Vec<f64>,
    fades: Vec<f64>,
    spool: Vec<f64>,
}

impl Stages {
    fn total_ms(&self) -> f64 {
        [
            &self.normalize,
            &self.phonemize,
            &self.tokenize,
            &self.inference,
            &self.fades,
            &self.spool,
        ]
        .iter()
        .flat_map(|stage| stage.iter())
        .sum()
    }
}

struct Outcome {
    model: String,
    chunks: usize,
    audio_seconds: f64,
    generation_seconds: f64,
    chunking_seconds: f64,
    raw_lufs: f64,
    stages: Stages,
    export: Vec<(&'static str, f64)>,
}

impl Outcome {
    fn realtime_factor(&self) -> f64 {
        if self.audio_seconds <= 0.0 {
            return 0.0;
        }
        self.generation_seconds / self.audio_seconds
    }
}

fn millis(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1_000.0
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bdtts-bench-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    dir
}

fn pause_after(segment: &chunker::Segment) -> u32 {
    if segment.long_pause {
        1_200
    } else if segment.paragraph_end {
        600
    } else {
        250
    }
}

/// Synthesis only: the chunk pipeline writes a raw spool, then each export
/// stage is timed on that spool with the same functions `export::run` calls.
fn run_pipeline(model: &ModelInfo, text: &str, options: &Options) -> Result<Outcome, String> {
    let work = temp_dir("pipeline");
    let mut session = Kokoro::load(model, options.threads).map_err(|e| e.to_string())?;
    session
        .set_voice(&model.voices, &options.voice)
        .map_err(|e| e.to_string())?;
    phoneme::ensure_loaded().map_err(|e| e.to_string())?;
    let language = models::espeak_language(&options.voice);
    let mut spool = audio::Spool::create("bench").map_err(|e| e.to_string())?;

    let started = Instant::now();
    let chunks = chunker::chunk_text_with_dictionary(text, &[]);
    let chunking_seconds = started.elapsed().as_secs_f64();
    if chunks.is_empty() {
        return Err("the text produced no chunk".to_string());
    }

    let mut stages = Stages::default();
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        let started = Instant::now();
        let _normalised = chunker::normalize_text(&chunk.text);
        stages.normalize.push(millis(started));

        for (segment_index, segment) in chunk.segments.iter().enumerate() {
            let started = Instant::now();
            let phonemes = phoneme::with_espeak(|espeak| espeak.phonemize(&segment.text, language))
                .map_err(|e| e.to_string())?;
            stages.phonemize.push(millis(started));

            let started = Instant::now();
            let known = vocab::known_phonemes(&phonemes);
            let pieces = if known.trim().is_empty() {
                Vec::new()
            } else {
                chunker::split_phonemes(&known, vocab::MAX_TOKENS)
            };
            let token_sets: Vec<Vec<i64>> = pieces
                .iter()
                .map(|piece| vocab::phonemes_to_tokens(piece))
                .collect();
            stages.tokenize.push(millis(started));

            let mut spoke = false;
            for tokens in &token_sets {
                if tokens.is_empty() {
                    continue;
                }
                let started = Instant::now();
                let mut samples = session
                    .synthesize(tokens, options.speed)
                    .map_err(|e| e.to_string())?;
                stages.inference.push(millis(started));

                let started = Instant::now();
                audio::apply_edge_fades(&mut samples);
                stages.fades.push(millis(started));

                let started = Instant::now();
                spool.write_samples(&samples).map_err(|e| e.to_string())?;
                stages.spool.push(millis(started));
                spoke = true;
            }

            let last = chunk_index + 1 == chunks.len() && segment_index + 1 == chunk.segments.len();
            if spoke && !last {
                let started = Instant::now();
                spool
                    .append_silence(pause_after(segment))
                    .map_err(|e| e.to_string())?;
                stages.spool.push(millis(started));
            }
        }
    }

    let frames = spool.total_frames();
    let audio_seconds = frames as f64 / f64::from(audio::NATIVE_RATE);
    let generation_seconds = stages.total_ms() / 1_000.0;
    let (raw_path, _) = spool.finish().map_err(|e| e.to_string())?;

    let mut export = Vec::new();
    let loudness_target = Some(-16.0_f64);
    let started = Instant::now();
    let measured = audio::measure(&raw_path, audio::NATIVE_RATE).map_err(|e| e.to_string())?;
    export.push(("loudness", millis(started)));

    let normalised = work.join("normalised.f32");
    let started = Instant::now();
    let processed = audio::normalise(&raw_path, &normalised, loudness_target, audio::NATIVE_RATE)
        .map_err(|e| e.to_string())?;
    export.push(("gain (normalise)", millis(started)));

    let resampled = work.join("resampled.f32");
    let started = Instant::now();
    let final_path = audio::resample(&processed.path, &resampled, audio::NATIVE_RATE, 48_000)
        .map_err(|e| e.to_string())?;
    export.push(("resample 24 to 48 kHz", millis(started)));

    let started = Instant::now();
    let samples = audio::read_all(&final_path).map_err(|e| e.to_string())?;
    let partial = work.join("out.wav.partial");
    encode::encode(&partial, Format::Wav, &samples, 48_000, 192).map_err(|e| e.to_string())?;
    export.push(("encode", millis(started)));

    let destination = work.join("out.wav");
    let started = Instant::now();
    bd_tts::paths::replace_file(&partial, &destination).map_err(|e| e.to_string())?;
    export.push(("file write", millis(started)));

    let _ = fs::remove_file(&raw_path);
    let _ = fs::remove_dir_all(&work);

    Ok(Outcome {
        model: model.display(),
        chunks: chunks.len(),
        audio_seconds,
        generation_seconds,
        chunking_seconds,
        raw_lufs: measured.lufs,
        stages,
        export,
    })
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    sorted[sorted.len() / 2]
}

fn maximum(values: &[f64]) -> f64 {
    values.iter().copied().fold(0.0, f64::max)
}

fn print_pipeline(outcome: &Outcome) {
    println!(
        "  {} chunks · {:.2} s audio · {:.2} s generation · real-time factor {:.3}",
        outcome.chunks,
        outcome.audio_seconds,
        outcome.generation_seconds,
        outcome.realtime_factor()
    );
    println!(
        "  chunking the whole text once: {:.2} ms",
        outcome.chunking_seconds * 1_000.0
    );
    println!();
    println!("| Chunk stage | Steps | Median ms | Maximum ms |");
    println!("| --- | ---: | ---: | ---: |");
    for (name, values) in [
        ("normalize", &outcome.stages.normalize),
        ("phonemize", &outcome.stages.phonemize),
        ("tokenize", &outcome.stages.tokenize),
        ("inference", &outcome.stages.inference),
        ("fades", &outcome.stages.fades),
        ("spool write", &outcome.stages.spool),
    ] {
        println!(
            "| {} | {} | {:.3} | {:.3} |",
            name,
            values.len(),
            median(values),
            maximum(values)
        );
    }
    println!();
    println!("| Export stage | ms |");
    println!("| --- | ---: |");
    for (name, value) in &outcome.export {
        println!("| {} | {:.2} |", name, value);
    }
    println!();
    println!(
        "  generated audio measures {:.1} LUFS before normalisation",
        outcome.raw_lufs
    );
}

fn slug(model: &ModelInfo) -> String {
    let source = model
        .dir
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| model.id.clone());
    let mut out = String::new();
    for character in source.chars() {
        if character.is_ascii_alphanumeric() {
            out.push(character.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn request(
    model: &ModelInfo,
    text: &str,
    folder: &Path,
    name: &str,
    options: &Options,
) -> ExportRequest {
    ExportRequest {
        text: text.to_string(),
        voice: options.voice.clone(),
        speed: options.speed,
        model: model.clone(),
        voices: model.voices.clone(),
        file_name: name.to_string(),
        folder: folder.to_path_buf(),
        format: Format::Wav,
        bitrate: 192,
        sample_rate: 24_000,
        normalize: true,
        target_lufs: -16.0,
        sentence_pause_ms: 250,
        paragraph_pause_ms: 600,
        dictionary: Vec::new(),
        pitch: 0.0,
        dynamics: 1.0,
    }
}

/// Five fixed sentences per model, written as WAV, hashed, and recorded.
fn golden(found: &[ModelInfo], folder: &Path, options: &Options) -> Result<(), String> {
    fs::create_dir_all(folder)
        .map_err(|e| format!("could not create {}: {e}", folder.display()))?;
    let mut recordings = Vec::new();
    let cancel = std::sync::atomic::AtomicBool::new(false);

    for model in found {
        let model_folder = folder.join(slug(model));
        fs::create_dir_all(&model_folder)
            .map_err(|e| format!("could not create {}: {e}", model_folder.display()))?;
        // Start from an empty folder so a rerun writes the same five names.
        if let Ok(entries) = fs::read_dir(&model_folder) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("wav") {
                    let _ = fs::remove_file(path);
                }
            }
        }
        let mut session = Kokoro::load(model, options.threads).map_err(|e| e.to_string())?;
        for (index, sentence) in SENTENCES.iter().enumerate() {
            let name = format!("golden-{index}");
            let req = request(model, sentence, &model_folder, &name, options);
            let started = Instant::now();
            let outcome =
                export::run(&mut session, &req, &cancel, |_| {}).map_err(|e| e.to_string())?;
            let bytes = fs::read(&outcome.path)
                .map_err(|e| format!("could not read {}: {e}", outcome.path.display()))?;
            let samples = sample_count(&outcome.path)?;
            let sha256 = sha256_hex(&bytes);
            println!(
                "{} · sentence {} · {} samples · {:.2} s · {:.2} s to make · {}",
                model.display(),
                index,
                samples,
                outcome.stats.audio_seconds,
                started.elapsed().as_secs_f64(),
                sha256
            );
            recordings.push(serde_json::json!({
                "name": outcome
                    .path
                    .file_name()
                    .map(|file| file.to_string_lossy().to_string())
                    .unwrap_or_default(),
                "folder": model_folder
                    .file_name()
                    .map(|file| file.to_string_lossy().to_string())
                    .unwrap_or_default(),
                "model": model.display(),
                "sentence": sentence,
                "samples": samples,
                "sha256": sha256,
            }));
            let _ = fs::remove_file(outcome.path.with_extension("txt"));
        }
    }

    let document = serde_json::json!({
        "format": "wav",
        "sample_rate": 24_000,
        "voice": options.voice,
        "speed": options.speed,
        "loudness_target_lufs": -16.0,
        "folder": folder.to_string_lossy(),
        "note": "Written by bench-engine from the unchanged export path; the audio itself is not in git.",
        "files": recordings,
    });
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs")
        .join("golden.json");
    let text = serde_json::to_string_pretty(&document)
        .map_err(|e| format!("could not format golden.json: {e}"))?;
    fs::write(&path, format!("{text}\n"))
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    println!("\nwrote {}", path.display());
    Ok(())
}

fn sample_count(path: &Path) -> Result<u64, String> {
    let reader = hound::WavReader::open(path)
        .map_err(|e| format!("could not read {}: {e}", path.display()))?;
    Ok(u64::from(reader.len()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
