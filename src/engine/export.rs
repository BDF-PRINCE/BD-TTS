//! One export: text to a finished audio file plus caption timings.
//!
//! Chunks are synthesised one segment at a time. Every segment's frame range is
//! measured from the spool, so the caption timings describe the audio that was
//! actually written, pauses included. The finishing passes (loudness, resample,
//! encode) stream from one spool file instead of keeping audio in memory.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::caption::manifest::{self, ChunkTiming, Manifest};
use crate::config::Format;
use crate::error::{AppError, Result};
use crate::paths;

use super::audio::{self, Spool, NATIVE_RATE};
use super::cache::{self, SynthesisCache};
use super::chunker;
use super::encode;
use super::phoneme;
use super::progress::{ProgressUpdate, Stage};
use super::session::Kokoro;
use super::vocab;

#[derive(Clone, Debug)]
pub struct ExportRequest {
    pub text: String,
    pub voice: String,
    pub speed: f32,
    pub model: crate::models::ModelInfo,
    pub voices: PathBuf,
    pub file_name: String,
    pub folder: PathBuf,
    pub format: Format,
    pub bitrate: u32,
    pub sample_rate: u32,
    pub normalize: bool,
    pub target_lufs: f32,
    pub sentence_pause_ms: u32,
    pub paragraph_pause_ms: u32,
    /// Pronunciation overrides applied before chunking.
    pub dictionary: Vec<crate::sanitize::Pronunciation>,
    /// Semitones applied to the finished performance; zero is untouched.
    pub pitch: f32,
    /// 1.0 leaves the performance untouched, lower values compress.
    pub dynamics: f32,
}

#[derive(Clone, Debug, Default)]
pub struct ExportStats {
    pub chunks: usize,
    pub segments: usize,
    pub chars: usize,
    pub generation_seconds: f64,
    pub audio_seconds: f64,
    pub realtime_factor: f64,
    pub raw_lufs: f64,
    pub final_lufs: f64,
    pub raw_peak_dbtp: f64,
    pub final_peak_dbtp: f64,
    pub raw_rms_db: f64,
    pub final_rms_db: f64,
    pub gain_db: f64,
    pub peak_limited: bool,
    /// Wall time spent in each top-level chunk, in progress order.
    pub chunk_seconds: Vec<f64>,
    pub avg_chunk_seconds: f64,
    pub chars_per_second: f64,
    /// Whole job, from click to finished file.
    pub total_seconds: f64,
    /// Average CPU load while the export ran (Windows); `None` elsewhere.
    pub cpu_percent: Option<f64>,
    /// Human-readable hardware/format combination for comparing runs.
    pub configuration: String,
}

#[derive(Debug)]
pub struct ExportOutcome {
    pub path: PathBuf,
    pub stats: ExportStats,
    /// Sidecar text written next to the audio, when it was created.
    pub text_path: Option<PathBuf>,
}

/// Chooses the pause that follows a segment. A chunk always ends on a paragraph
/// boundary (or on an oversized sentence), so most pauses are paragraph pauses.
fn pause_after(segment: &chunker::Segment, request: &ExportRequest) -> u32 {
    if segment.long_pause {
        request.paragraph_pause_ms.saturating_mul(2)
    } else if segment.paragraph_end {
        request.paragraph_pause_ms
    } else {
        request.sentence_pause_ms
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(AppError::Cancelled)
    } else {
        Ok(())
    }
}

/// Synthesises and finishes one export. `report` receives one update per
/// finished chunk and whenever the job changes stage.
pub fn run(
    session: &mut Kokoro,
    request: &ExportRequest,
    cancel: &AtomicBool,
    mut report: impl FnMut(ProgressUpdate),
) -> Result<ExportOutcome> {
    let job_started = Instant::now();
    if request.text.trim().is_empty() {
        return Err(AppError::msg("There is no text to generate."));
    }
    fs::create_dir_all(&request.folder)
        .map_err(|e| AppError::io("create the output folder", &request.folder, e))?;
    let stem = if request.file_name.trim().is_empty() {
        paths::sanitize_stem(&request.text).unwrap_or_else(|| "speech".to_string())
    } else {
        paths::sanitize_stem(&request.file_name).unwrap_or_else(|| "speech".to_string())
    };
    let destination = paths::unique_output_path(&request.folder, &stem, request.format.extension());

    let chunks = chunker::chunk_text_with_dictionary(&request.text, &request.dictionary);
    if chunks.is_empty() {
        return Err(AppError::msg("There is no text to generate."));
    }
    let total = chunks.len() as u32;
    let chars_total = chunks.iter().map(|chunk| chunk.text.chars().count()).sum();
    report(ProgressUpdate::stage(
        Stage::Preparing,
        0,
        total,
        0,
        chars_total,
        0.0,
    ));

    check_cancel(cancel)?;
    phoneme::ensure_loaded()?;
    session.set_voice(&request.voices, &request.voice)?;
    let language = crate::models::espeak_language(&request.voice);

    let mut spool = Spool::create("export")?;
    let mut audio_cache = SynthesisCache::open();
    let cache_model = cache::model_key(
        &request.model.onnx,
        &request.voices,
        &request.model.version,
    );
    let synthesis_started = Instant::now();
    let mut chunk_seconds = Vec::with_capacity(chunks.len());
    let mut timings = Vec::with_capacity(chunks.len());
    let mut synthesised_chunks = 0usize;
    let mut chars_done = 0usize;

    for (index, chunk) in chunks.iter().enumerate() {
        check_cancel(cancel)?;
        let chunk_started = Instant::now();
        let mut chunk_spoke = false;

        for (segment_index, segment) in chunk.segments.iter().enumerate() {
            check_cancel(cancel)?;
            let phonemes = phoneme::with_espeak(|espeak| espeak.phonemize(&segment.text, language))?;
            let known = vocab::known_phonemes(&phonemes);
            let mut segment_spoke = false;
            if !known.trim().is_empty() {
                let pieces = chunker::split_phonemes(&known, vocab::MAX_TOKENS);
                let start_frames = spool.total_frames();
                for piece in pieces {
                    check_cancel(cancel)?;
                    let tokens = vocab::phonemes_to_tokens(&piece);
                    if tokens.is_empty() {
                        continue;
                    }
                    let mut samples = {
                        let key = cache::token_key(
                            &cache_model,
                            &request.voice,
                            request.speed,
                            &tokens,
                        );
                        match audio_cache.get(&key) {
                            Some(samples) => samples,
                            None => {
                                let samples = session.synthesize(&tokens, request.speed)?;
                                audio_cache.put(&key, &samples);
                                samples
                            }
                        }
                    };
                    spool.append_chunk(&mut samples)?;
                }
                let end_frames = spool.total_frames();
                if end_frames > start_frames {
                    timings.push(ChunkTiming {
                        text: segment.text.clone(),
                        start_s: start_frames as f64 / NATIVE_RATE as f64,
                        end_s: end_frames as f64 / NATIVE_RATE as f64,
                        paragraph_end: segment.paragraph_end,
                    });
                    segment_spoke = true;
                }
            }

            let last_segment =
                index + 1 == chunks.len() && segment_index + 1 == chunk.segments.len();
            if segment_spoke && !last_segment {
                spool.append_silence(pause_after(segment, request))?;
            }
            if segment_spoke {
                chunk_spoke = true;
            }
        }

        if chunk_spoke {
            synthesised_chunks += 1;
        }
        chars_done += chunk.text.chars().count();
        let seconds = chunk_started.elapsed().as_secs_f64();
        chunk_seconds.push(seconds);
        report(ProgressUpdate {
            stage: Stage::Synthesizing,
            done: index as u32 + 1,
            total,
            chunk_seconds: Some(seconds),
            chars_done,
            chars_total,
            synthesis_seconds: synthesis_started.elapsed().as_secs_f64(),
            audio_seconds: spool.total_frames() as f64 / NATIVE_RATE as f64,
        });
    }

    if synthesised_chunks == 0 {
        return Err(AppError::msg(
            "No speech could be produced from this text. Try a different voice or wording.",
        ));
    }
    let generation_seconds = synthesis_started.elapsed().as_secs_f64();
    let (raw_path, _raw_seconds) = spool.finish()?;

    let result = finish(
        FinishInput {
            raw_path: &raw_path,
            destination: &destination,
            request,
            cancel,
            generation_seconds,
            job_started,
            synthesised_chunks,
            chars: chars_done,
            chunk_seconds: &chunk_seconds,
            timings: &timings,
        },
        &mut report,
    );

    let _ = fs::remove_file(&raw_path);
    if let Ok((_, temps)) = &result {
        for temp in temps {
            let _ = fs::remove_file(temp);
        }
    }
    let (outcome, _) = result?;
    Ok(outcome)
}

struct FinishInput<'a> {
    raw_path: &'a Path,
    destination: &'a Path,
    request: &'a ExportRequest,
    cancel: &'a AtomicBool,
    generation_seconds: f64,
    job_started: Instant,
    synthesised_chunks: usize,
    chars: usize,
    chunk_seconds: &'a [f64],
    timings: &'a [ChunkTiming],
}

/// Loudness, resample, encode, write. Returns the outcome and every temporary
/// file it created so the caller can remove them.
fn finish(
    input: FinishInput<'_>,
    report: &mut impl FnMut(ProgressUpdate),
) -> Result<(ExportOutcome, Vec<PathBuf>)> {
    let total = input.chunk_seconds.len() as u32;
    let chars = input.chars;
    let mut temps = Vec::new();
    let stage = |stage: Stage| ProgressUpdate::stage(
        stage,
        total,
        total,
        chars,
        chars,
        input.generation_seconds,
    );

    check_cancel(input.cancel)?;
    report(stage(Stage::Normalising));
    let normalised_path = unique_temp_file("normalised")?;
    let shaped_path = unique_temp_file("shaped")?;
    let shaped = audio::shape_for_voice(
        input.raw_path,
        &shaped_path,
        input.request.pitch,
        input.request.dynamics,
    )?;
    if shaped != input.raw_path {
        temps.push(shaped.clone());
    }
    let target_lufs = if input.request.normalize {
        Some(f64::from(input.request.target_lufs))
    } else {
        None
    };
    let processed = audio::normalise(&shaped, &normalised_path, target_lufs, NATIVE_RATE)?;
    if processed.path != input.raw_path {
        temps.push(processed.path.clone());
    }

    check_cancel(input.cancel)?;
    report(stage(Stage::Resampling));
    let target_rate = input.request.sample_rate.max(8_000);
    let (final_path, resample_temp) = if target_rate == NATIVE_RATE {
        (processed.path.clone(), None)
    } else {
        let out = unique_temp_file("resampled")?;
        let path = audio::resample(&processed.path, &out, NATIVE_RATE, target_rate)?;
        (path, Some(out))
    };
    if let Some(temp) = &resample_temp {
        temps.push(temp.clone());
    }

    check_cancel(input.cancel)?;
    report(stage(Stage::Encoding));
    let samples = audio::read_all(&final_path)?;
    if samples.is_empty() {
        return Err(AppError::Audio("the generated audio is empty".into()));
    }
    let audio_seconds = audio::duration_seconds(samples.len(), target_rate);
    let destination = input.destination.to_path_buf();
    let partial = destination.with_extension(format!(
        "{}partial",
        destination
            .extension()
            .and_then(|value| value.to_str())
            .map_or_else(|| "tmp.".to_string(), |ext| format!("{ext}."))
    ));
    encode::encode(
        &partial,
        input.request.format,
        &samples,
        target_rate,
        input.request.bitrate,
    )?;
    paths::replace_file(&partial, &destination)
        .map_err(|e| AppError::io("move the audio into place", &destination, e))?;

    check_cancel(input.cancel)?;
    report(stage(Stage::Writing));

    let text_path = write_text_sidecar(&destination, &input.request.text);
    let mut manifest = Manifest::new(
        destination.clone(),
        target_rate,
        audio_seconds,
        &input.request.text,
        &input.request.voice,
        input.request.speed,
        input.timings.to_vec(),
    );
    manifest.text_path = text_path.clone();
    if let Err(error) = manifest::write(&manifest) {
        tracing::warn!(path = %destination.display(), error = %error, "caption manifest not written");
    }

    let avg_chunk_seconds = if input.chunk_seconds.is_empty() {
        0.0
    } else {
        input.chunk_seconds.iter().sum::<f64>() / input.chunk_seconds.len() as f64
    };
    let stats = ExportStats {
        chunks: input.synthesised_chunks,
        segments: input.timings.len(),
        chars,
        generation_seconds: input.generation_seconds,
        audio_seconds,
        realtime_factor: audio_seconds / input.generation_seconds.max(1e-9),
        raw_lufs: processed.raw.lufs,
        final_lufs: processed.final_stats.lufs,
        raw_peak_dbtp: processed.raw.true_peak_db(),
        final_peak_dbtp: processed.final_stats.true_peak_db(),
        raw_rms_db: processed.raw.rms_db(),
        final_rms_db: processed.final_stats.rms_db(),
        gain_db: processed.gain_db,
        peak_limited: processed.peak_limited,
        chunk_seconds: input.chunk_seconds.to_vec(),
        avg_chunk_seconds,
        chars_per_second: if input.generation_seconds > 0.0 {
            chars as f64 / input.generation_seconds
        } else {
            0.0
        },
        total_seconds: input.job_started.elapsed().as_secs_f64(),
        cpu_percent: None,
        configuration: format!(
            "{} · {:.1} kHz · {}",
            input
                .request
                .model
                .onnx
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "Kokoro".to_string()),
            target_rate as f64 / 1_000.0,
            input.request.format.label()
        ),
    };

    tracing::info!(
        path = %destination.display(),
        chunks = stats.chunks,
        segments = stats.segments,
        chars = stats.chars,
        seconds = stats.generation_seconds,
        audio = stats.audio_seconds,
        rtf = stats.realtime_factor,
        "export finished"
    );
    Ok((
        ExportOutcome {
            path: destination,
            stats,
            text_path,
        },
        temps,
    ))
}

/// Writes the exported text beside the audio without ever replacing a file the
/// user already has.
fn write_text_sidecar(audio: &Path, text: &str) -> Option<PathBuf> {
    let folder = audio.parent()?;
    let stem = audio.file_stem()?.to_string_lossy();
    let path = folder.join(format!("{stem}.txt"));
    if path.exists() {
        return None;
    }
    write_text_file(&path, text).ok().map(|()| path)
}

fn write_text_file(path: &Path, text: &str) -> Result<()> {
    let partial = path.with_extension("txt.partial");
    fs::write(&partial, text.as_bytes())
        .map_err(|e| AppError::io("write the text file", &partial, e))?;
    paths::replace_file(&partial, path).map_err(|e| AppError::io("move the text into place", path, e))
}

fn unique_temp_file(tag: &str) -> Result<PathBuf> {
    let dir = paths::spool_dir();
    fs::create_dir_all(&dir).map_err(|e| AppError::io("create spool folder", &dir, e))?;
    Ok(dir.join(format!(
        "bdtts-{tag}-{}-{}-{}.f32",
        std::process::id(),
        paths::serial(),
        paths::timestamp_compact()
    )))
}

pub fn provider() -> &'static str {
    super::session::provider_label()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caption::manifest;

    #[test]
    fn the_sidecar_never_overwrites_an_existing_text_file() {
        let dir = std::env::temp_dir().join(format!(
            "bdtts-sidecar-{}-{}",
            std::process::id(),
            paths::serial()
        ));
        fs::create_dir_all(&dir).expect("create");
        let audio = dir.join("clip.wav");
        fs::write(&audio, b"audio").expect("audio");
        let text = dir.join("clip.txt");
        fs::write(&text, "keep me").expect("text");

        assert!(write_text_sidecar(&audio, "new words").is_none());
        assert_eq!(fs::read_to_string(&text).expect("read"), "keep me");

        fs::remove_file(&text).expect("remove");
        let written = write_text_sidecar(&audio, "new words").expect("sidecar");
        assert_eq!(written, text);
        assert_eq!(fs::read_to_string(&written).expect("read"), "new words");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn manifests_can_be_listed_from_the_export() {
        let dir = std::env::temp_dir().join(format!(
            "bdtts-export-{}-{}",
            std::process::id(),
            paths::serial()
        ));
        fs::create_dir_all(&dir).expect("create");
        let audio = dir.join("clip.wav");
        fs::write(&audio, b"audio").expect("audio");
        let manifest = Manifest::new(
            audio,
            NATIVE_RATE,
            1.5,
            "Hello there.",
            "af_heart",
            1.0,
            vec![ChunkTiming {
                text: "Hello there.".into(),
                start_s: 0.0,
                end_s: 1.5,
                paragraph_end: true,
            }],
        );
        manifest::write(&manifest).expect("write manifest");
        let listed = manifest::list();
        assert!(listed
            .iter()
            .any(|entry| entry.manifest.audio.ends_with("clip.wav")));
        let _ = fs::remove_dir_all(dir);
    }
}
