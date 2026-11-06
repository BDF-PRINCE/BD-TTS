//! Punch-and-roll: replace one measured segment without re-synthesising the
//! whole script.
//!
//! The master must be a mono 16-bit WAV, which is exactly what the exporter
//! writes for that format. Sample ranges are taken from the manifest and the
//! new performance is spliced between the untouched neighbours; every later
//! timing shifts by the measured frame delta. Compressed masters cannot be
//! sample-spliced without a full decode/re-encode, so they are refused with a
//! clear format requirement instead of silently degrading the file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

use crate::caption::manifest::{self, ChunkTiming};
use crate::error::{AppError, Result};
use crate::paths;
use crate::sanitize::Pronunciation;

use super::audio::{self, Spool, NATIVE_RATE};
use super::cache::{self, SynthesisCache};
use super::chunker;
use super::phoneme;
use super::progress::format_seconds;
use super::session::Kokoro;
use super::vocab;

#[derive(Clone, Debug)]
pub struct PunchRequest {
    pub manifest_path: PathBuf,
    pub segment_index: usize,
    pub text: String,
    pub model: crate::models::ModelInfo,
    pub voices: PathBuf,
    pub voice: String,
    pub speed: f32,
    pub dictionary: Vec<Pronunciation>,
    pub pitch: f32,
    pub dynamics: f32,
    pub sentence_pause_ms: u32,
    pub paragraph_pause_ms: u32,
}

#[derive(Clone, Debug)]
pub struct PunchOutcome {
    pub audio: PathBuf,
    pub manifest: PathBuf,
    pub segment_index: usize,
    pub old_seconds: f64,
    pub new_seconds: f64,
    pub duration_s: f64,
}

fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        Err(AppError::Cancelled)
    } else {
        Ok(())
    }
}

fn pause_after(segment: &chunker::Segment, request: &PunchRequest) -> u32 {
    if segment.long_pause {
        request.paragraph_pause_ms.saturating_mul(2)
    } else if segment.paragraph_end {
        request.paragraph_pause_ms
    } else {
        request.sentence_pause_ms
    }
}

fn make_seconds(seconds: f64) -> String {
    format!("{:.2}", seconds)
}

pub fn run(
    session: &mut Kokoro,
    request: &PunchRequest,
    cancel: &AtomicBool,
) -> Result<PunchOutcome> {
    if request.text.trim().is_empty() {
        return Err(AppError::msg("The replacement segment has no text."));
    }
    let mut manifest = manifest::load(&request.manifest_path)?;
    if request.segment_index >= manifest.chunks.len() {
        return Err(AppError::msg("That segment is no longer in this export."));
    }
    if manifest.audio.extension().and_then(|ext| ext.to_str()) != Some("wav") {
        return Err(AppError::msg(
            "Punch-and-roll needs a WAV master. WAV lets one sample range be replaced exactly; compressed masters would need a full re-encode.",
        ));
    }
    if !manifest.audio.is_file() {
        return Err(AppError::msg(format!(
            "The master audio is missing: {}",
            manifest.audio.display()
        )));
    }
    let started = Instant::now();
    phoneme::ensure_loaded()?;
    session.set_voice(&request.voices, &request.voice)?;
    let language = crate::models::espeak_language(&request.voice);
    let chunks = chunker::chunk_text_with_dictionary(&request.text, &request.dictionary);
    if chunks.is_empty() {
        return Err(AppError::msg(
            "The replacement text produced no speakable words.",
        ));
    }
    let spoken_text = chunks
        .iter()
        .map(|chunk| chunk.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");

    let mut spool = Spool::create("punch")?;
    let mut cache = SynthesisCache::open();
    let cache_model = cache::model_key(
        &request.model.onnx,
        &request.voices,
        &request.model.version,
    );
    let mut spoke_any = false;
    for (chunk_index, chunk) in chunks.iter().enumerate() {
        for (segment_index, segment) in chunk.segments.iter().enumerate() {
            check_cancel(cancel)?;
            let phonemes = phoneme::with_espeak(|espeak| espeak.phonemize(&segment.text, language))?;
            let known = vocab::known_phonemes(&phonemes);
            if !known.trim().is_empty() {
                for piece in chunker::split_phonemes(&known, vocab::MAX_TOKENS) {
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
                        match cache.get(&key) {
                            Some(samples) => samples,
                            None => {
                                let samples = session.synthesize(&tokens, request.speed)?;
                                cache.put(&key, &samples);
                                samples
                            }
                        }
                    };
                    spool.append_chunk(&mut samples)?;
                    spoke_any = true;
                }
            }
            let last = chunk_index + 1 == chunks.len() && segment_index + 1 == chunk.segments.len();
            if !last {
                spool.append_silence(pause_after(segment, request))?;
            }
        }
    }
    if !spoke_any {
        return Err(AppError::msg(
            "No speech could be produced from the replacement text.",
        ));
    }
    let (raw_path, _) = spool.finish()?;
    let mut new_samples = audio::read_all(&raw_path)?;
    let _ = fs::remove_file(&raw_path);
    audio::compress_dynamics(&mut new_samples, request.dynamics);
    if request.pitch.abs() >= 0.01 {
        new_samples = audio::pitch_shift(&new_samples, request.pitch);
    }
    check_cancel(cancel)?;

    let target_rate = manifest.sample_rate.max(8_000);
    if target_rate != NATIVE_RATE {
        new_samples = audio::resample_samples(&new_samples, NATIVE_RATE, target_rate)?;
    }

    let (pcm, spec) = read_wav(&manifest.audio)?;
    let old_start = frame_at(manifest.chunks[request.segment_index].start_s, spec.sample_rate);
    let old_end = frame_at(manifest.chunks[request.segment_index].end_s, spec.sample_rate)
        .max(old_start + 1)
        .min(pcm.len());
    if old_start >= pcm.len() || old_end <= old_start {
        return Err(AppError::msg(
            "The segment timing no longer points inside the master audio.",
        ));
    }

    // Match the replacement's level to the speech it replaces. The whole file's
    // loudness is already baked in, so this keeps the punch invisible.
    let old_rms = rms(&pcm[old_start..old_end]);
    let new_rms = rms_f32(&new_samples);
    if old_rms > 0.0001 && new_rms > 0.0001 {
        let gain = (old_rms / new_rms).clamp(0.25, 4.0) as f32;
        for sample in &mut new_samples {
            *sample = (*sample * gain).clamp(-0.98, 0.98);
        }
    }
    let new_pcm = audio::to_pcm16(&new_samples);
    let new_frames = new_pcm.len();
    let old_frames = old_end - old_start;
    let delta = (new_frames as f64 - old_frames as f64) / f64::from(spec.sample_rate);
    let mut combined = Vec::with_capacity(pcm.len() + new_frames.saturating_sub(old_frames));
    combined.extend_from_slice(&pcm[..old_start]);
    combined.extend_from_slice(&new_pcm);
    combined.extend_from_slice(&pcm[old_end..]);

    let backup = PathBuf::from(format!("{}.prepunch.bak", manifest.audio.display()));
    if !backup.exists() {
        fs::copy(&manifest.audio, &backup)
            .map_err(|e| AppError::io("back up the master before punching", &backup, e))?;
    }
    write_wav_atomic(&manifest.audio, &combined, spec)?;
    drop(pcm);

    let old_seconds = old_frames as f64 / f64::from(spec.sample_rate);
    let new_seconds = new_frames as f64 / f64::from(spec.sample_rate);
    let start_s = manifest.chunks[request.segment_index].start_s;
    // The manifest was just read from disk, so this is the only owner and the
    // in-place edit costs nothing.
    let chunks = std::sync::Arc::make_mut(&mut manifest.chunks);
    chunks[request.segment_index].end_s = start_s + new_seconds;
    chunks[request.segment_index].text = spoken_text.clone();
    for chunk in chunks.iter_mut().skip(request.segment_index + 1) {
        chunk.start_s += delta;
        chunk.end_s += delta;
    }
    manifest.duration_s = combined.len() as f64 / f64::from(spec.sample_rate);
    manifest.voice = request.voice.clone();
    manifest.speed = request.speed;
    manifest.text = reconstruct_text(&manifest.chunks);
    manifest.text_hash = manifest::text_hash(&manifest.text);
    manifest::update(&request.manifest_path, &manifest)?;
    if let Some(text_path) = &manifest.text_path {
        let _ = fs::write(text_path, manifest.text.as_bytes());
    }
    tracing::info!(
        manifest = %request.manifest_path.display(),
        segment = request.segment_index,
        old = %make_seconds(old_seconds),
        new = %make_seconds(new_seconds),
        elapsed = %format_seconds(started.elapsed().as_secs_f64()),
        "segment regenerated and spliced"
    );
    Ok(PunchOutcome {
        audio: manifest.audio.clone(),
        manifest: request.manifest_path.clone(),
        segment_index: request.segment_index,
        old_seconds,
        new_seconds,
        duration_s: manifest.duration_s,
    })
}

fn frame_at(seconds: f64, rate: u32) -> usize {
    (seconds.max(0.0) * f64::from(rate)).round() as usize
}

fn rms(samples: &[i16]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|sample| {
            let value = f64::from(*sample) / 32_768.0;
            value * value
        })
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn rms_f32(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f64 = samples
        .iter()
        .map(|sample| f64::from(*sample) * f64::from(*sample))
        .sum();
    (sum / samples.len() as f64).sqrt()
}

fn read_wav(path: &Path) -> Result<(Vec<i16>, WavSpec)> {
    let mut reader = WavReader::open(path)
        .map_err(|e| AppError::Audio(format!("Could not read {}: {e}", path.display())))?;
    let spec = reader.spec();
    if spec.channels != 1 || spec.bits_per_sample != 16 || spec.sample_format != SampleFormat::Int {
        return Err(AppError::msg(
            "Punch-and-roll supports the app's mono 16-bit WAV masters only.",
        ));
    }
    let samples = reader
        .samples::<i16>()
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|e| AppError::Audio(format!("Could not decode {}: {e}", path.display())))?;
    if samples.is_empty() {
        return Err(AppError::msg("The master audio is empty."));
    }
    Ok((samples, spec))
}

fn write_wav_atomic(path: &Path, samples: &[i16], spec: WavSpec) -> Result<()> {
    let temp = PathBuf::from(format!("{}.punch.partial", path.display()));
    let result = (|| -> Result<()> {
        let file = fs::File::create(&temp)
            .map_err(|e| AppError::io("create the punched WAV", &temp, e))?;
        let mut writer = WavWriter::new(std::io::BufWriter::new(file), spec)
            .map_err(|e| AppError::Audio(format!("Could not start the punched WAV: {e}")))?;
        for sample in samples {
            writer
                .write_sample(*sample)
                .map_err(|e| AppError::Audio(format!("Could not write the punched WAV: {e}")))?;
        }
        writer
            .finalize()
            .map_err(|e| AppError::Audio(format!("Could not finish the punched WAV: {e}")))?;
        paths::replace_file(&temp, path)
            .map_err(|e| AppError::io("replace the master with the punched WAV", path, e))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn reconstruct_text(chunks: &[ChunkTiming]) -> String {
    let mut out = String::new();
    for chunk in chunks {
        out.push_str(&chunk.text);
        if chunk.paragraph_end {
            out.push_str("\n\n");
        } else {
            out.push(' ');
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_reconstruction_keeps_paragraph_boundaries() {
        let text = reconstruct_text(&[
            ChunkTiming {
                text: "One.".into(),
                start_s: 0.0,
                end_s: 1.0,
                paragraph_end: false,
            },
            ChunkTiming {
                text: "Two.".into(),
                start_s: 1.0,
                end_s: 2.0,
                paragraph_end: true,
            },
        ]);
        assert_eq!(text, "One. Two.");
    }

    #[test]
    fn samples_are_measured_without_panicking_on_silence() {
        assert_eq!(rms(&[]), 0.0);
        assert_eq!(rms_f32(&[]), 0.0);
        assert!(rms_f32(&[0.5, -0.5]) > 0.49);
    }
}
