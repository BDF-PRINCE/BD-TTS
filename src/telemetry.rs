//! Live benchmark samples for the dashboard.
//!
//! A sample is taken once a second while an export runs. Measurements come from
//! the exporter's progress counters and the operating system; nothing is
//! extrapolated for display.

use serde::{Deserialize, Serialize};

use crate::engine::progress::JobProgress;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BenchmarkSample {
    /// Seconds since the export started.
    pub at_s: f64,
    pub chars_per_second: Option<f64>,
    pub avg_chunk_seconds: Option<f64>,
    pub realtime_factor: Option<f64>,
    pub cpu_percent: Option<f64>,
    pub memory_mb: Option<f64>,
    pub done: u32,
    pub total: u32,
}

impl BenchmarkSample {
    pub fn from_progress(
        progress: &JobProgress,
        at_s: f64,
        cpu_percent: Option<f64>,
        memory_mb: Option<f64>,
    ) -> Self {
        Self {
            at_s,
            chars_per_second: progress.chars_per_second(),
            avg_chunk_seconds: progress.average_chunk_seconds(),
            realtime_factor: progress.realtime_factor(),
            cpu_percent,
            memory_mb,
            done: progress.done,
            total: progress.total,
        }
    }

    pub fn label(&self) -> String {
        format!("{:.0}s · {}/{} chunks", self.at_s, self.done, self.total)
    }
}

/// Keeps plotting history bounded even for a very long book export.
pub fn push_sample(samples: &mut Vec<BenchmarkSample>, sample: BenchmarkSample) {
    samples.push(sample);
    if samples.len() > 1_800 {
        samples.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::progress::{ProgressUpdate, Stage};

    #[test]
    fn a_sample_uses_the_measured_progress_values() {
        let mut progress = JobProgress::default();
        progress.apply(ProgressUpdate {
            stage: Stage::Synthesizing,
            done: 3,
            total: 10,
            chunk_seconds: Some(2.0),
            chars_done: 300,
            chars_total: 1_000,
            synthesis_seconds: 6.0,
            audio_seconds: 12.0,
        });
        let sample = BenchmarkSample::from_progress(&progress, 1.5, Some(42.0), Some(512.0));
        assert_eq!(sample.done, 3);
        assert_eq!(sample.chars_per_second, Some(50.0));
        assert_eq!(sample.realtime_factor, Some(2.0));
        assert_eq!(sample.cpu_percent, Some(42.0));
        assert_eq!(sample.memory_mb, Some(512.0));
    }

    #[test]
    fn history_stays_bounded() {
        let mut samples = Vec::new();
        for index in 0..2_000 {
            push_sample(
                &mut samples,
                BenchmarkSample {
                    at_s: index as f64,
                    ..BenchmarkSample::default()
                },
            );
        }
        assert_eq!(samples.len(), 1_800);
        assert_eq!(samples.last().map(|sample| sample.at_s), Some(1_999.0));
    }
}
