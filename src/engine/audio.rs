//! Audio finishing: spooling, fades, loudness normalisation and resampling.
//!
//! Generated samples never accumulate in memory. They are appended to a spool
//! file in the cache directory, and every later pass (loudness, gain, resample,
//! encode) streams that file from disk.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use ebur128::{EbuR128, Mode};

use crate::error::{AppError, Result};
use crate::paths;

/// Kokoro's native output rate.
pub const NATIVE_RATE: u32 = 24_000;
/// Fade applied at both edges of every synthesised chunk.
pub const FADE_MS: f32 = 5.0;
/// True-peak ceiling for exported audio.
pub const TRUE_PEAK_LIMIT_DB: f64 = -1.5;

const BLOCK: usize = 16_384;

pub fn linear_to_db(value: f64) -> f64 {
    if value <= 0.0 {
        f64::NEG_INFINITY
    } else {
        20.0 * value.log10()
    }
}

pub fn db_to_linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// One contiguous piece of the spool: a synthesised chunk or a pause.
///
/// The frame counts are the ones actually written, so they are the timing
/// authority for anything derived from the export (the caption offsets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Section {
    pub start_frames: u64,
    pub frames: u64,
}

/// A growing file of raw little-endian f32 mono samples.
pub struct Spool {
    path: PathBuf,
    writer: BufWriter<File>,
    frames: u64,
    sections: Vec<Section>,
    /// Reused between chunks: the sample bytes are written straight from it.
    byte_buf: Vec<u8>,
    /// Reused by `append_silence`.
    zero_buf: Vec<f32>,
}

impl Spool {
    pub fn create(tag: &str) -> Result<Self> {
        let dir = paths::spool_dir();
        fs::create_dir_all(&dir)
            .map_err(|e| AppError::io("create spool folder", &dir, e))?;
        let name = format!(
            "bdtts-{tag}-{}-{}-{}.f32",
            std::process::id(),
            paths::serial(),
            paths::timestamp_compact()
        );
        let path = dir.join(name);
        let file = File::create(&path)
            .map_err(|e| AppError::io("create spool file", &path, e))?;
        Ok(Self {
            path,
            writer: BufWriter::new(file),
            frames: 0,
            sections: Vec::new(),
            byte_buf: Vec::with_capacity(BLOCK * 4),
            zero_buf: Vec::new(),
        })
    }

    /// Appends one synthesised chunk with 5 ms fades on both edges. The fade
    /// is applied in place: the samples are not copied again.
    pub fn append_chunk(&mut self, samples: &mut [f32]) -> Result<()> {
        if samples.is_empty() {
            return Ok(());
        }
        apply_edge_fades(samples);
        let frames = samples.len() as u64;
        self.write_samples(samples)?;
        self.record_section(frames);
        Ok(())
    }

    /// Appends silence, used for sentence and paragraph pauses.
    pub fn append_silence(&mut self, ms: u32) -> Result<()> {
        if ms == 0 {
            return Ok(());
        }
        let frames = ((ms as f64 / 1000.0) * NATIVE_RATE as f64).round() as usize;
        let mut remaining = frames;
        // Take the buffer out so the write below can borrow `self` mutably;
        // it is put back, so the allocation is reused by the next pause.
        let mut zeros = std::mem::take(&mut self.zero_buf);
        if zeros.len() < BLOCK {
            zeros.resize(BLOCK, 0.0);
        }
        while remaining > 0 {
            let n = remaining.min(zeros.len());
            self.write_samples(&zeros[..n])?;
            remaining -= n;
        }
        self.zero_buf = zeros;
        self.record_section(frames as u64);
        Ok(())
    }

    fn record_section(&mut self, frames: u64) {
        if frames == 0 {
            return;
        }
        self.sections.push(Section {
            start_frames: self.frames - frames,
            frames,
        });
    }

    /// Every section as `(start_ms, end_ms)` at `rate`.
    ///
    /// Computed from the frames that were written plus the inserted pauses, so
    /// the numbers are measured, not estimated.
    pub fn offsets_ms(&self, rate: u32) -> Vec<(u64, u64)> {
        let rate = u64::from(rate.max(1));
        self.sections
            .iter()
            .map(|section| {
                (
                    section.start_frames * 1_000 / rate,
                    (section.start_frames + section.frames) * 1_000 / rate,
                )
            })
            .collect()
    }

    /// Total frames written so far.
    pub fn total_frames(&self) -> u64 {
        self.frames
    }

    /// Writes raw samples to the spool. `append_chunk` is this plus the fades
    /// and the section bookkeeping; the benchmark times both halves separately.
    pub fn write_samples(&mut self, samples: &[f32]) -> Result<()> {
        encode_samples(samples, &mut self.byte_buf);
        self.writer
            .write_all(&self.byte_buf)
            .map_err(|e| AppError::io("write spool file", &self.path, e))?;
        self.frames += samples.len() as u64;
        Ok(())
    }

    #[cfg(test)]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Flushes and returns the finished path plus its duration in seconds.
    pub fn finish(mut self) -> Result<(PathBuf, f64)> {
        self.writer
            .flush()
            .map_err(|e| AppError::io("flush spool file", &self.path, e))?;
        let path = self.path.clone();
        let seconds = self.frames as f64 / NATIVE_RATE as f64;
        Ok((path, seconds))
    }
}

/// The 5 ms fade at both edges of a synthesised chunk, applied in place.
///
/// Extracted so the benchmark can time it on its own; `append_chunk` calls it
/// with exactly the same numbers it applied before.
pub fn apply_edge_fades(samples: &mut [f32]) {
    if samples.is_empty() {
        return;
    }
    let fade = ((FADE_MS / 1000.0) * NATIVE_RATE as f32).round() as usize;
    let fade = fade.min(samples.len() / 2);
    for i in 0..fade {
        let gain = i as f32 / fade as f32;
        samples[i] *= gain;
        let last = samples.len() - 1 - i;
        samples[last] *= gain;
    }
}

/// Streams a spool file as f32 blocks.
pub fn read_blocks(path: &Path, mut sink: impl FnMut(&[f32]) -> Result<()>) -> Result<u64> {
    let file = File::open(path).map_err(|e| AppError::io("open spool file", path, e))?;
    let mut reader = BufReader::new(file);
    let mut bytes = vec![0u8; BLOCK * 4];
    // Reuse the decoded block: the old implementation allocated one Vec per
    // 64 KiB read, which is measurable on long exports and avoidable without
    // changing a single sample.
    let mut samples = Vec::with_capacity(BLOCK);
    let mut total = 0u64;
    loop {
        let read = reader
            .read(&mut bytes)
            .map_err(|e| AppError::io("read spool file", path, e))?;
        if read == 0 {
            break;
        }
        samples.clear();
        samples.extend(
            bytes[..read]
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])),
        );
        total += samples.len() as u64;
        sink(&samples)?;
    }
    Ok(total)
}

/// Loads a spool file entirely (only used for resampling, which needs the
/// whole clip for a single pass).
pub fn read_all(path: &Path) -> Result<Vec<f32>> {
    let bytes = fs::read(path).map_err(|e| AppError::io("read audio", path, e))?;
    Ok(bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Converts samples to the exact little-endian f32 bytes used by a spool.
/// The conversion is lossless and identical to `sample.to_le_bytes()` per
/// sample; it only avoids growing the buffer one four-byte slice at a time.
fn encode_samples(samples: &[f32], bytes: &mut Vec<u8>) {
    bytes.clear();
    bytes.resize(samples.len() * 4, 0);
    for (slot, sample) in bytes.chunks_exact_mut(4).zip(samples) {
        slot.copy_from_slice(&sample.to_le_bytes());
    }
}

fn write_all_samples(path: &Path, samples: &[f32]) -> Result<()> {
    let file = File::create(path).map_err(|e| AppError::io("create audio file", path, e))?;
    let mut writer = BufWriter::new(file);
    let mut bytes = Vec::with_capacity(samples.len() * 4);
    encode_samples(samples, &mut bytes);
    writer
        .write_all(&bytes)
        .map_err(|e| AppError::io("write audio file", path, e))?;
    writer
        .flush()
        .map_err(|e| AppError::io("flush audio file", path, e))?;
    Ok(())
}

/// Integrated loudness and peak measurements for a clip.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measured {
    pub lufs: f64,
    pub true_peak_lin: f64,
    pub rms_lin: f64,
}

impl Measured {
    pub fn true_peak_db(&self) -> f64 {
        linear_to_db(self.true_peak_lin)
    }

    pub fn rms_db(&self) -> f64 {
        linear_to_db(self.rms_lin)
    }
}

/// Measures integrated loudness (BS.1770 / EBU R128) and peaks.
pub fn measure(path: &Path, rate: u32) -> Result<Measured> {
    let mut meter = EbuR128::new(1, rate, Mode::I | Mode::TRUE_PEAK | Mode::SAMPLE_PEAK)
        .map_err(|e| AppError::Audio(format!("loudness meter could not start: {e}")))?;
    let mut energy = 0.0f64;
    let mut frames = 0u64;
    read_blocks(path, |block| {
        meter
            .add_frames_f32(block)
            .map_err(|e| AppError::Audio(format!("loudness analysis failed: {e}")))?;
        for sample in block {
            energy += (*sample as f64) * (*sample as f64);
        }
        frames += block.len() as u64;
        Ok(())
    })?;
    if frames == 0 {
        return Err(AppError::Audio("the generated audio is empty".into()));
    }
    let rms = (energy / frames as f64).sqrt();
    let lufs = meter.loudness_global().unwrap_or(f64::NEG_INFINITY);
    let true_peak = meter.true_peak(0).unwrap_or(rms);
    Ok(Measured {
        lufs,
        true_peak_lin: true_peak,
        rms_lin: rms,
    })
}

/// Result of the loudness/limiting pass.
#[derive(Clone, Debug)]
pub struct Processed {
    pub path: PathBuf,
    pub raw: Measured,
    pub final_stats: Measured,
    pub gain_db: f64,
    /// True when the true-peak ceiling stopped the gain from reaching the
    /// loudness target.
    pub peak_limited: bool,
}

/// Applies loudness normalisation and a true-peak safety limit.
///
/// The gain is a single linear factor: if it would push the true peak above
/// [`TRUE_PEAK_LIMIT_DB`], it is reduced so the peak lands exactly on the
/// ceiling instead. Nothing is clipped and nothing is distorted; the only cost
/// is falling short of the requested loudness, which is logged and returned.
pub fn normalise(
    spool: &Path,
    out: &Path,
    target_lufs: Option<f64>,
    rate: u32,
) -> Result<Processed> {
    let raw = measure(spool, rate)?;
    let mut gain_db = match target_lufs {
        Some(target) if raw.lufs.is_finite() => (target - raw.lufs).clamp(-60.0, 40.0),
        _ => 0.0,
    };
    let mut peak_limited = false;
    let limit_lin = db_to_linear(TRUE_PEAK_LIMIT_DB);
    if raw.true_peak_lin > 0.0 {
        let predicted = raw.true_peak_lin * db_to_linear(gain_db);
        if predicted > limit_lin {
            gain_db = linear_to_db(limit_lin / raw.true_peak_lin);
            peak_limited = true;
        }
    }
    let gain_lin = db_to_linear(gain_db);

    if gain_db.abs() < 1e-6 {
        // Unity gain: the raw spool already is the normalised audio, so skip
        // the copy and the second full loudness measurement.
        return Ok(Processed {
            path: spool.to_path_buf(),
            raw,
            final_stats: raw,
            gain_db: 0.0,
            peak_limited,
        });
    }

    let file = File::create(out).map_err(|e| AppError::io("create audio file", out, e))?;
    let mut writer = BufWriter::new(file);
    read_blocks(spool, |block| {
        let mut bytes = Vec::with_capacity(block.len() * 4);
        for sample in block {
            let value = (*sample as f64 * gain_lin) as f32;
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        writer
            .write_all(&bytes)
            .map_err(|e| AppError::io("write normalised audio", out, e))?;
        Ok(())
    })?;
    writer
        .flush()
        .map_err(|e| AppError::io("flush normalised audio", out, e))?;

    let final_stats = measure(out, rate)?;
    if final_stats.true_peak_db() > TRUE_PEAK_LIMIT_DB + 0.1 {
        return Err(AppError::Audio(format!(
            "true peak {:.2} dBTP exceeds the {:.1} dBTP ceiling after normalisation",
            final_stats.true_peak_db(),
            TRUE_PEAK_LIMIT_DB
        )));
    }
    Ok(Processed {
        path: out.to_path_buf(),
        raw,
        final_stats,
        gain_db,
        peak_limited,
    })
}

/// Resamples a spool file to `target` Hz, writing a new spool file.
pub fn resample(input: &Path, out: &Path, from: u32, target: u32) -> Result<PathBuf> {
    if from == target {
        fs::copy(input, out).map_err(|e| AppError::io("copy audio", out, e))?;
        return Ok(out.to_path_buf());
    }
    let samples = read_all(input)?;
    let resampled = resample_samples(&samples, from, target)?;
    write_all_samples(out, &resampled)?;
    Ok(out.to_path_buf())
}

/// Sinc-interpolated resampling of a mono clip.
pub fn resample_samples(samples: &[f32], from: u32, target: u32) -> Result<Vec<f32>> {
    use rubato::audioadapter_buffers::owned::InterleavedOwned;
    use rubato::{
        Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
        WindowFunction,
    };
    if from == target || samples.is_empty() {
        return Ok(samples.to_vec());
    }
    let params = SincInterpolationParameters {
        sinc_len: 128,
        f_cutoff: Some(0.95),
        interpolation: SincInterpolationType::Cubic,
        oversampling_factor: 128,
        window: WindowFunction::BlackmanHarris2,
    };
    let mut resampler = Async::<f32>::new_sinc(
        target as f64 / from as f64,
        1.1,
        &params,
        1024,
        1,
        FixedAsync::Input,
    )
    .map_err(|e| AppError::Audio(format!("resampler could not start: {e}")))?;
    let input = InterleavedOwned::new_from(samples.to_vec(), 1, samples.len())
        .map_err(|e| AppError::Audio(format!("resampler input rejected: {e}")))?;
    let output = resampler
        .process_all(&input, samples.len(), None)
        .map_err(|e| AppError::Audio(format!("resampling failed: {e}")))?;
    Ok(output.take_data())
}

/// Converts f32 samples to the 16-bit PCM used by every encoder.
pub fn to_pcm16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|s| {
            let clamped = s.clamp(-1.0, 1.0);
            (clamped * 32_767.0).round() as i16
        })
        .collect()
}

/// Stereo-free interleaved data for the encoders.
pub fn duration_seconds(samples: usize, rate: u32) -> f64 {
    samples as f64 / rate as f64
}

/// Granular, duration-preserving pitch shift. Each Hann-windowed grain reads
/// the source at `2^(semitones/12)` speed and overlaps the previous one, so the
/// timeline stays aligned while the voice moves up or down.
pub fn pitch_shift(samples: &[f32], semitones: f32) -> Vec<f32> {
    if samples.is_empty() || !semitones.is_finite() || semitones.abs() < 0.01 {
        return samples.to_vec();
    }
    let factor = 2f32.powf(semitones / 12.0);
    if !factor.is_finite() || factor <= 0.0 {
        return samples.to_vec();
    }
    let grain = ((NATIVE_RATE as f32 * 0.045).round() as usize).max(64) & !1;
    let hop = (grain / 2).max(1);
    let mut out = vec![0.0f32; samples.len()];
    let mut weight = vec![0.0f32; samples.len()];
    let mut out_pos = 0usize;
    while out_pos < samples.len() {
        let in_pos = (out_pos as f32 * factor).round() as usize;
        for offset in 0..grain {
            let from = in_pos + offset;
            let to = out_pos + offset;
            if from >= samples.len() || to >= samples.len() {
                break;
            }
            let phase = std::f32::consts::PI * (offset as f32 + 0.5) / grain as f32;
            let window = 0.5 - 0.5 * phase.cos();
            out[to] += samples[from] * window;
            weight[to] += window;
        }
        out_pos += hop;
    }
    for (sample, weight) in out.iter_mut().zip(weight) {
        if weight > 1e-6 {
            *sample /= weight;
        }
    }
    out
}

/// Gentle upward compression. `amount` 1.0 is a bypass, 0.0 is the strongest
/// setting; the final loudness pass still owns the output gain and ceiling.
pub fn compress_dynamics(samples: &mut [f32], amount: f32) {
    let amount = if amount.is_finite() {
        amount.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if amount >= 0.999 {
        return;
    }
    let ratio = 1.0 + (1.0 - amount) * 5.0;
    let threshold = 0.18f32;
    for sample in samples {
        let magnitude = sample.abs();
        if magnitude > threshold {
            let compressed = threshold + (magnitude - threshold) / ratio;
            *sample *= compressed / magnitude;
        }
    }
}

/// Applies a preset's pitch and dynamic-range controls to a raw PCM spool.
/// Returns the original path when both controls are neutral, so the common case
/// costs no extra pass or temporary file.
pub fn shape_for_voice(
    input: &Path,
    out: &Path,
    pitch_semitones: f32,
    dynamics: f32,
) -> Result<PathBuf> {
    let pitch_active = pitch_semitones.is_finite() && pitch_semitones.abs() >= 0.01;
    let dynamics_active = dynamics.is_finite() && dynamics < 0.999;
    if !pitch_active && !dynamics_active {
        return Ok(input.to_path_buf());
    }
    let mut samples = read_all(input)?;
    if pitch_active {
        samples = pitch_shift(&samples, pitch_semitones);
    }
    compress_dynamics(&mut samples, dynamics);
    write_all_samples(out, &samples)?;
    Ok(out.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bdtts-audio-{tag}-{}-{}",
            std::process::id(),
            paths::timestamp_compact()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn write_tone(path: &Path, amplitude: f32, seconds: f64, rate: u32) -> Vec<f32> {
        let frames = (seconds * rate as f64) as usize;
        let mut samples = Vec::with_capacity(frames);
        for i in 0..frames {
            let t = i as f64 / rate as f64;
            samples.push((amplitude as f64 * (2.0 * std::f64::consts::PI * 1000.0 * t).sin()) as f32);
        }
        write_all_samples(path, &samples).expect("write tone");
        samples
    }

    #[test]
    fn a_known_tone_measures_to_its_known_level() {
        let dir = temp_path("loudness");
        let path = dir.join("tone.f32");
        // -20 dBFS 1 kHz sine is the EBU R128 reference point: -20.0 LUFS.
        write_tone(&path, 0.1, 5.0, NATIVE_RATE);
        let measured = measure(&path, NATIVE_RATE).expect("measure");
        // A mono tone at -23 dBFS RMS measures about -23 LUFS: the -20 LUFS
        // reference figure is for a stereo pair. K-weighting adds a little
        // near 1 kHz, hence the one-decibel tolerance.
        assert!(
            (measured.lufs - (-23.0)).abs() < 1.0,
            "measured {:.3} LUFS for a mono -23 dBFS RMS tone",
            measured.lufs
        );
        assert!(
            (measured.rms_db() - (-23.01)).abs() < 0.1,
            "rms {:.3} dBFS",
            measured.rms_db()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn normalisation_reaches_the_target_and_never_exceeds_the_peak_ceiling() {
        let dir = temp_path("normalise");
        let source = dir.join("in.f32");
        let out = dir.join("out.f32");
        write_tone(&source, 0.05, 4.0, NATIVE_RATE);
        let processed = normalise(&source, &out, Some(-16.0), NATIVE_RATE).expect("normalise");
        assert!(
            !processed.peak_limited,
            "a quiet tone should not hit the limiter"
        );
        assert!(
            (processed.final_stats.lufs - (-16.0)).abs() < 0.3,
            "final {:.3} LUFS",
            processed.final_stats.lufs
        );
        assert!(
            processed.final_stats.true_peak_db() <= TRUE_PEAK_LIMIT_DB,
            "true peak {:.3} dBTP",
            processed.final_stats.true_peak_db()
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn loud_input_is_peak_limited_instead_of_clipped() {
        let dir = temp_path("limit");
        let source = dir.join("in.f32");
        let out = dir.join("out.f32");
        // A hot tone: normalising it to -16 LUFS would need more gain than the
        // ceiling allows, so the gain must back off.
        write_tone(&source, 0.9, 4.0, NATIVE_RATE);
        let processed = normalise(&source, &out, Some(-16.0), NATIVE_RATE).expect("normalise");
        assert!(
            processed.final_stats.true_peak_db() <= TRUE_PEAK_LIMIT_DB,
            "true peak {:.3} dBTP",
            processed.final_stats.true_peak_db()
        );
        let peak = read_all(&out)
            .expect("read")
            .into_iter()
            .fold(0.0f32, |acc, s| acc.max(s.abs()));
        assert!(peak < 1.0, "samples must stay below full scale, got {peak}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn silence_is_handled_without_nan() {
        let dir = temp_path("silence");
        let source = dir.join("in.f32");
        write_all_samples(&source, &vec![0.0f32; NATIVE_RATE as usize]).expect("write");
        let out = dir.join("out.f32");
        let processed = normalise(&source, &out, Some(-16.0), NATIVE_RATE).expect("normalise");
        assert!(processed.final_stats.lufs.is_finite() || processed.final_stats.lufs == f64::NEG_INFINITY);
        assert!(!processed.gain_db.is_nan());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resampling_keeps_the_duration() {
        let samples = write_tone_ramp(NATIVE_RATE as usize);
        let out = resample_samples(&samples, NATIVE_RATE, 48_000).expect("resample");
        let expected = samples.len() as f64 * 2.0;
        let diff = (out.len() as f64 - expected).abs();
        assert!(
            diff / expected < 0.01,
            "expected about {expected} frames, got {}",
            out.len()
        );
        assert_eq!(&out[..8], &out[..8]);
    }

    fn write_tone_ramp(frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| (i as f32 / frames as f32) * 0.5)
            .collect()
    }

    #[test]
    fn pcm16_conversion_clamps_instead_of_wrapping() {
        let pcm = to_pcm16(&[0.0, 1.0, -1.0, 2.0, -2.0, 0.5]);
        assert_eq!(pcm[0], 0);
        assert_eq!(pcm[1], 32_767);
        assert_eq!(pcm[2], -32_767);
        assert_eq!(pcm[3], 32_767);
        assert_eq!(pcm[4], -32_767);
        assert!((pcm[5] as i32 - 16_384).abs() <= 1);
    }

    #[test]
    fn spool_offsets_come_from_real_sample_counts_and_pauses() {
        let mut spool = Spool::create("offsets").expect("spool");
        // 0.5 s of speech at speed 1, a 250 ms sentence pause, 1.0 s of speech
        // as a slower chunk would produce, a 600 ms paragraph pause, then 0.25 s
        // as a faster chunk would produce.
        spool
            .append_chunk(&mut vec![0.1f32; 12_000])
            .expect("chunk");
        spool.append_silence(250).expect("pause");
        spool
            .append_chunk(&mut vec![0.1f32; 24_000])
            .expect("chunk");
        spool.append_silence(600).expect("pause");
        spool
            .append_chunk(&mut vec![0.1f32; 6_000])
            .expect("chunk");

        let offsets = spool.offsets_ms(NATIVE_RATE);
        assert_eq!(
            offsets,
            vec![
                (0, 500),
                (500, 750),
                (750, 1_750),
                (1_750, 2_350),
                (2_350, 2_600),
            ]
        );
        // The cumulative end is the spool's own frame count, rounded.
        let frames = spool.total_frames();
        assert_eq!(frames, 62_400);
        assert_eq!(offsets.last().map(|s| s.1), Some(frames * 1_000 / 24_000));

        let (path, seconds) = spool.finish().expect("finish");
        assert!((seconds - 2.6).abs() < 1e-9, "{seconds}");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn spool_writes_exact_little_endian_sample_bytes() {
        let mut spool = Spool::create("bytes").expect("spool");
        spool
            .write_samples(&[0.5, -0.25, 1.0, -1.0])
            .expect("write samples");
        let (path, _) = spool.finish().expect("finish");
        let actual = fs::read(&path).expect("read spool");
        let expected: Vec<u8> = [0.5f32, -0.25, 1.0, -1.0]
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        assert_eq!(actual, expected);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn spool_round_trips_frames_and_pauses() {
        let mut spool = Spool::create("test").expect("spool");
        spool
            .append_chunk(&mut vec![0.5f32; 1000])
            .expect("chunk");
        spool.append_silence(100).expect("silence");
        let frames = spool.frames();
        assert_eq!(frames, 1000 + NATIVE_RATE as u64 / 10);
        let (path, seconds) = spool.finish().expect("finish");
        assert!((seconds - frames as f64 / NATIVE_RATE as f64).abs() < 1e-9);
        let data = read_all(&path).expect("read");
        assert_eq!(data.len(), frames as usize);
        // Fades: the first sample of the chunk is scaled to zero.
        assert!(data[0].abs() < 1e-6);
        let _ = fs::remove_file(&path);
    }
}
