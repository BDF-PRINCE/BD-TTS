//! Live job progress and ETA estimation.
//!
//! The export reports one [`ProgressUpdate`] per finished chunk and whenever it
//! enters a new stage. [`JobProgress`] keeps the measured chunk durations and
//! derives the remaining time from them, so the estimate follows the machine's
//! real speed instead of a fixed per-chunk guess.

use std::time::{Duration, Instant};

/// How many recent chunk durations feed the rolling average. Eight is long
/// enough to smooth a single slow chunk and short enough to react when the text
/// changes character (for example a run of short sentences).
pub const RECENT_CHUNKS: usize = 8;

/// The stage a running export is in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Preparing,
    Synthesizing,
    Normalising,
    Resampling,
    Encoding,
    Writing,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Preparing => "Preparing speech",
            Stage::Synthesizing => "Synthesising speech",
            Stage::Normalising => "Matching loudness",
            Stage::Resampling => "Resampling audio",
            Stage::Encoding => "Encoding audio",
            Stage::Writing => "Writing the file",
        }
    }

    /// True while chunks are being generated, the only stage with a chunk ETA.
    pub fn is_generating(self) -> bool {
        self == Stage::Synthesizing
    }
}

/// One measured step of a running export.
#[derive(Clone, Debug)]
pub struct ProgressUpdate {
    pub stage: Stage,
    pub done: u32,
    pub total: u32,
    /// Duration of the chunk that just finished, when this update closes one.
    pub chunk_seconds: Option<f64>,
    pub chars_done: usize,
    pub chars_total: usize,
    /// Time spent inside the synthesis loop so far. Excludes finishing stages,
    /// so characters per second is a model-throughput number, not wall time.
    pub synthesis_seconds: f64,
    /// Audio written so far during synthesis, in seconds.
    pub audio_seconds: f64,
}

impl ProgressUpdate {
    pub fn stage(
        stage: Stage,
        done: u32,
        total: u32,
        chars_done: usize,
        chars_total: usize,
        synthesis_seconds: f64,
    ) -> Self {
        Self {
            stage,
            done,
            total,
            chunk_seconds: None,
            chars_done,
            chars_total,
            synthesis_seconds,
            audio_seconds: 0.0,
        }
    }
}

/// Everything the progress panel needs to know about the running export.
#[derive(Clone, Debug, Default)]
pub struct JobProgress {
    pub stage: Stage,
    pub done: u32,
    pub total: u32,
    pub chars_done: usize,
    pub chars_total: usize,
    pub synthesis_seconds: f64,
    pub audio_seconds: f64,
    recent: Vec<f64>,
}

impl JobProgress {
    pub fn new(total: u32) -> Self {
        Self {
            stage: Stage::Preparing,
            done: 0,
            total,
            chars_done: 0,
            chars_total: 0,
            synthesis_seconds: 0.0,
            audio_seconds: 0.0,
            recent: Vec::new(),
        }
    }

    pub fn apply(&mut self, update: ProgressUpdate) {
        self.stage = update.stage;
        self.done = update.done;
        self.total = update.total;
        self.chars_done = update.chars_done;
        self.chars_total = update.chars_total;
        self.synthesis_seconds = update.synthesis_seconds;
        self.audio_seconds = update.audio_seconds;
        if let Some(seconds) = update.chunk_seconds {
            if seconds.is_finite() && seconds >= 0.0 {
                self.recent.push(seconds);
                if self.recent.len() > RECENT_CHUNKS {
                    self.recent.remove(0);
                }
            }
        }
    }

    pub fn percent(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.done as f32 / self.total as f32).clamp(0.0, 1.0)
        }
    }

    /// Mean of the most recent measured chunks. `None` until one is measured.
    pub fn average_chunk_seconds(&self) -> Option<f64> {
        if self.recent.is_empty() {
            None
        } else {
            Some(self.recent.iter().sum::<f64>() / self.recent.len() as f64)
        }
    }

    /// Remaining time from the measured chunk speed. It is deliberately
    /// recomputed from recent chunks on every update instead of being fixed at
    /// the start of the job.
    pub fn remaining_seconds(&self) -> Option<f64> {
        if !self.stage.is_generating() || self.done == 0 || self.done >= self.total {
            return None;
        }
        self.average_chunk_seconds()
            .map(|average| average * f64::from(self.total - self.done))
    }

    pub fn chars_per_second(&self) -> Option<f64> {
        if self.synthesis_seconds <= 0.0 || self.chars_done == 0 {
            None
        } else {
            Some(self.chars_done as f64 / self.synthesis_seconds)
        }
    }

    /// Generated audio seconds divided by synthesis seconds. This is the live
    /// counterpart of the finished export's realtime factor.
    pub fn realtime_factor(&self) -> Option<f64> {
        if self.synthesis_seconds <= 0.0 || self.audio_seconds <= 0.0 {
            None
        } else {
            Some(self.audio_seconds / self.synthesis_seconds)
        }
    }

    /// `11 / 17 chunks completed - 64%`, or the preparing line before the
    /// chunk count is known.
    pub fn percent_label(&self) -> String {
        if self.total == 0 || (self.done == 0 && self.stage == Stage::Preparing) {
            "Preparing the export…".to_string()
        } else {
            format!(
                "{} / {} chunks completed - {:.0}%",
                self.done,
                self.total,
                self.percent() * 100.0
            )
        }
    }
}

/// A running export plus the wall-clock instant it started.
#[derive(Clone, Debug)]
pub struct LiveJob {
    pub started: Instant,
    pub progress: JobProgress,
}

impl LiveJob {
    pub fn starting() -> Self {
        Self {
            started: Instant::now(),
            progress: JobProgress::default(),
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

/// `MM:SS`, or `H:MM:SS` once an hour is reached.
pub fn format_seconds(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 {
        seconds.round() as u64
    } else {
        0
    };
    let hours = total / 3_600;
    let minutes = (total % 3_600) / 60;
    let secs = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(
        done: u32,
        total: u32,
        chunk: Option<f64>,
        chars: usize,
        seconds: f64,
    ) -> ProgressUpdate {
        ProgressUpdate {
            stage: Stage::Synthesizing,
            done,
            total,
            chunk_seconds: chunk,
            chars_done: chars,
            chars_total: 1_000,
            synthesis_seconds: seconds,
            audio_seconds: 0.0,
        }
    }

    #[test]
    fn eta_comes_from_measured_chunks_and_follows_a_speed_change() {
        let mut job = JobProgress::new(10);
        job.apply(update(1, 10, Some(2.0), 100, 2.0));
        assert_eq!(job.remaining_seconds(), Some(18.0));

        // The second chunk took 6 s, so the rolling average is 4 s and the
        // estimate must grow rather than stay at the first chunk's speed.
        job.apply(update(2, 10, Some(6.0), 200, 8.0));
        assert_eq!(job.average_chunk_seconds(), Some(4.0));
        assert_eq!(job.remaining_seconds(), Some(32.0));
        assert_eq!(job.percent(), 0.2);
        assert_eq!(job.percent_label(), "2 / 10 chunks completed - 20%");
        assert_eq!(job.chars_per_second(), Some(25.0));
    }

    #[test]
    fn finishing_stages_have_no_chunk_eta_but_keep_the_measured_average() {
        let mut job = JobProgress::new(4);
        job.apply(update(4, 4, Some(3.0), 400, 12.0));
        assert_eq!(job.remaining_seconds(), None);

        job.apply(ProgressUpdate::stage(
            Stage::Normalising,
            4,
            4,
            400,
            400,
            12.0,
        ));
        assert_eq!(job.stage.label(), "Matching loudness");
        assert_eq!(job.remaining_seconds(), None);
        assert_eq!(job.average_chunk_seconds(), Some(3.0));
        assert_eq!(job.percent(), 1.0);
    }

    #[test]
    fn only_the_most_recent_chunks_feed_the_average() {
        let mut job = JobProgress::new(20);
        for index in 0..(RECENT_CHUNKS + 2) {
            let seconds = if index < 2 { 100.0 } else { 2.0 };
            job.apply(update(
                index as u32 + 1,
                20,
                Some(seconds),
                (index + 1) * 10,
                (index + 1) as f64 * seconds,
            ));
        }
        assert_eq!(job.average_chunk_seconds(), Some(2.0));
    }

    #[test]
    fn before_the_first_chunk_the_eta_is_unknown() {
        let job = JobProgress::new(5);
        assert_eq!(job.remaining_seconds(), None);
        assert_eq!(job.average_chunk_seconds(), None);
        assert_eq!(job.percent(), 0.0);
        assert_eq!(job.percent_label(), "Preparing the export…");
    }

    #[test]
    fn durations_are_printed_as_clock_or_minutes() {
        assert_eq!(format_seconds(0.0), "00:00");
        assert_eq!(format_seconds(59.4), "00:59");
        assert_eq!(format_seconds(61.2), "01:01");
        assert_eq!(format_seconds(3_661.0), "1:01:01");
        assert_eq!(format_seconds(f64::NAN), "00:00");
    }
}
