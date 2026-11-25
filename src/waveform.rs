//! Peak data for the interactive audio timeline.
//!
//! Decoding happens on a short-lived worker thread; the UI only receives a
//! small, fixed-size peak array. A one-hour file and a ten-second file cost the
//! same number of painted bars.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use rodio::{Decoder, Source};

/// Default number of bars in the timeline. Enough detail at 4K zoom, small
/// enough to draw every frame without a GPU buffer.
pub const DEFAULT_BUCKETS: usize = 1_024;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Peak {
    pub min: f32,
    pub max: f32,
}

impl Peak {
    pub fn amplitude(self) -> f32 {
        self.max.abs().max(self.min.abs())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waveform {
    pub duration_s: f64,
    pub sample_rate: u32,
    pub buckets: Vec<Peak>,
}

impl Waveform {
    pub fn peak_at(&self, time_s: f64) -> f32 {
        if self.buckets.is_empty() || self.duration_s <= 0.0 {
            return 0.0;
        }
        let position = (time_s / self.duration_s).clamp(0.0, 0.999_999);
        let index = (position * self.buckets.len() as f64) as usize;
        self.buckets
            .get(index)
            .copied()
            .unwrap_or_default()
            .amplitude()
    }
}

/// Decodes any format rodio supports (WAV, MP3, FLAC, OGG) and bins it.
pub fn load(path: &Path, buckets: usize) -> Result<Waveform, String> {
    let file = File::open(path).map_err(|error| format!("Could not open the audio: {error}"))?;
    let decoder = Decoder::try_from(file)
        .map_err(|error| format!("Could not decode the waveform: {error}"))?;
    let sample_rate = decoder.sample_rate();
    let channels = decoder.channels().get() as usize;
    let samples: Vec<f32> = decoder.collect();
    Ok(compute(&samples, channels, sample_rate.get(), buckets))
}

/// Starts decoding and returns immediately. The receiver yields exactly one
/// result; dropping it leaves the thread to finish quietly.
pub fn spawn(path: PathBuf, buckets: usize) -> Receiver<Result<Waveform, String>> {
    let (sender, receiver) = mpsc::channel();
    std::thread::Builder::new()
        .name("bd-tts-waveform".into())
        .spawn(move || {
            let _ = sender.send(load(&path, buckets));
        })
        .ok();
    receiver
}

/// Bins interleaved samples into min/max peaks. Channels are mixed down first,
/// so a stereo file and a mono file of the same performance look alike.
pub fn compute(samples: &[f32], channels: usize, sample_rate: u32, buckets: usize) -> Waveform {
    let channels = channels.max(1);
    let buckets = buckets.clamp(32, 20_000);
    let frames = samples.len() / channels;
    if frames == 0 {
        return Waveform {
            duration_s: 0.0,
            sample_rate,
            buckets: Vec::new(),
        };
    }
    let mut peaks = Vec::with_capacity(buckets);
    for bucket in 0..buckets {
        let start = bucket * frames / buckets;
        let end = ((bucket + 1) * frames / buckets).max(start + 1).min(frames);
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        for frame in start..end {
            let base = frame * channels;
            let mut value = 0.0f32;
            for channel in 0..channels {
                value += samples[base + channel];
            }
            value /= channels as f32;
            min = min.min(value);
            max = max.max(value);
        }
        peaks.push(Peak { min, max });
    }
    Waveform {
        duration_s: frames as f64 / f64::from(sample_rate.max(1)),
        sample_rate,
        buckets: peaks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_is_binned_into_peaks_of_the_right_duration() {
        let rate = 24_000;
        let samples: Vec<f32> = (0..rate)
            .map(|index| {
                (2.0 * std::f32::consts::PI * 440.0 * index as f32 / rate as f32).sin() * 0.5
            })
            .collect();
        let waveform = compute(&samples, 1, rate, 100);
        assert!((waveform.duration_s - 1.0).abs() < 1e-6);
        assert_eq!(waveform.buckets.len(), 100);
        assert!(waveform.buckets.iter().all(|peak| peak.max <= 0.51));
        assert!(waveform.buckets.iter().any(|peak| peak.max > 0.4));
        assert!(waveform.buckets.iter().any(|peak| peak.min < -0.4));
    }

    #[test]
    fn stereo_is_mixed_down_and_empty_audio_is_safe() {
        let stereo = [0.5, 0.5, -0.5, -0.5, 0.25, 0.25, -0.25, -0.25];
        let waveform = compute(&stereo, 2, 24_000, 32);
        // Four interleaved stereo frames, not two: duration is measured in
        // frames after de-interleaving, which is what playback uses.
        assert!((waveform.duration_s - 4.0 / 24_000.0).abs() < 1e-12);
        assert!(waveform.buckets.iter().any(|peak| peak.max > 0.49));

        let empty = compute(&[], 2, 24_000, 32);
        assert_eq!(empty.duration_s, 0.0);
        assert!(empty.buckets.is_empty());
        assert_eq!(empty.peak_at(0.0), 0.0);
    }

    #[test]
    fn peak_lookup_clamps_at_the_end() {
        let waveform = Waveform {
            duration_s: 10.0,
            sample_rate: 24_000,
            buckets: vec![
                Peak {
                    min: -0.1,
                    max: 0.1,
                },
                Peak {
                    min: -0.8,
                    max: 0.8,
                },
            ],
        };
        assert!((waveform.peak_at(-2.0) - 0.1).abs() < 1e-6);
        assert!((waveform.peak_at(9.9) - 0.8).abs() < 1e-6);
    }
}
