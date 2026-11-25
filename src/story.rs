//! Values the interface shows that are computed from the editor text.
//!
//! The header's word and character counts, the sanitizer card's planned chunk
//! count and the duration estimate all describe the same story, and they only
//! change when the text, the pronunciation dictionary or the speed does. On the
//! 100,000 character story the counters alone cost more than the rest of the
//! header put together, so they are computed once per change instead of once
//! per frame. Above [`WORKER_LIMIT`] bytes the work goes to a worker thread, so
//! a long story never stalls a frame.

use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::engine::chunker;
use crate::sanitize::Pronunciation;

/// Stories at least this long are measured on a worker thread.
///
/// The limit is compared against the byte length, which is never smaller than
/// the character count, so a story under the limit certainly has fewer than
/// 20,000 characters.
pub const WORKER_LIMIT: usize = 20_000;

/// How long the text must sit unchanged before the worker is sent after it.
const SETTLE: Duration = Duration::from_millis(200);

/// Reading speed behind the duration estimate, in words per minute.
const WORDS_PER_MINUTE: f64 = 150.0;

/// What the interface shows about the story.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StoryStats {
    pub words: usize,
    pub chars: usize,
    /// Chunks the export will actually render, after the sanitizer and packing.
    pub chunks: usize,
    /// Spoken length at the current speed.
    pub seconds: f64,
}

impl StoryStats {
    /// "about 4 min 20 s", for the page header.
    pub fn duration_label(&self) -> String {
        let total = self.seconds.round() as u64;
        match (total / 60, total % 60) {
            (0, 0) => "0 s".to_string(),
            (0, seconds) => format!("{seconds} s"),
            (minutes, 0) => format!("{minutes} min"),
            (minutes, seconds) => format!("{minutes} min {seconds} s"),
        }
    }
}

/// The dictionary and speed a measurement belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SourceKey {
    dictionary: u64,
    speed: u32,
}

/// Cached [`StoryStats`], refreshed only when their source changes.
#[derive(Debug, Default)]
pub struct StoryCache {
    /// The text the current numbers were computed from.
    measured: String,
    source: SourceKey,
    stats: StoryStats,
    /// When the text last changed, so a long story is only sent to the worker
    /// once the typist pauses.
    queued_at: Option<Instant>,
    /// Length and source seen on the previous frame, which is what resets the
    /// settle timer without copying the text.
    last_len: usize,
    last_source: SourceKey,
    /// The worker measuring a long text.
    pending: Option<Receiver<StoryStats>>,
    pending_text: Option<String>,
    pending_source: SourceKey,
}

impl StoryCache {
    /// The numbers to draw with. Never touches the text.
    pub fn stats(&self) -> StoryStats {
        self.stats
    }

    /// Recomputes the numbers when `text`, `dictionary` or `speed` changed.
    ///
    /// Cheap to call every frame: an unchanged story compares equal and
    /// returns immediately.
    pub fn sync(
        &mut self,
        text: &str,
        dictionary: &[Pronunciation],
        speed: f32,
        ctx: &egui::Context,
    ) {
        self.poll(ctx);
        let source = SourceKey {
            dictionary: dictionary_key(dictionary),
            speed: speed.to_bits(),
        };
        let now = Instant::now();
        // Growing or shrinking the text, or changing the dictionary or speed,
        // restarts the settle timer. Nothing is copied here: the text is only
        // handed to the worker once it has stopped changing, so typing into a
        // long story costs one comparison per frame rather than one copy.
        if text.len() != self.last_len || source != self.last_source {
            self.last_len = text.len();
            self.last_source = source;
            self.queued_at = Some(now);
        }
        if text == self.measured && source == self.source {
            return;
        }
        if self.pending.is_some() {
            // A worker is already measuring an older text; its result is
            // adopted first and this change is picked up on a later frame.
            return;
        }
        if text.len() < WORKER_LIMIT {
            self.stats = compute(text, dictionary, speed);
            self.measured.clear();
            self.measured.push_str(text);
            self.source = source;
            self.queued_at = None;
            return;
        }
        // A long story: wait for the typist to pause, then measure off the
        // interface thread. Measuring on every keystroke would spawn a thread
        // per frame and still show stale numbers.
        let settled = self
            .queued_at
            .is_none_or(|at| now.duration_since(at) >= SETTLE);
        if settled {
            self.start_worker(text, source, dictionary, speed, ctx);
        }
    }

    /// Adopts a finished measurement, and keeps asking for frames while one is
    /// still running.
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.pending.take() else {
            return;
        };
        match receiver.try_recv() {
            Ok(stats) => {
                self.stats = stats;
                if let Some(text) = self.pending_text.take() {
                    self.measured = text;
                }
                self.source = self.pending_source;
            }
            Err(TryRecvError::Empty) => {
                self.pending = Some(receiver);
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            Err(TryRecvError::Disconnected) => {
                self.pending_text = None;
            }
        }
    }

    fn start_worker(
        &mut self,
        text: &str,
        source: SourceKey,
        dictionary: &[Pronunciation],
        speed: f32,
        ctx: &egui::Context,
    ) {
        let (sender, receiver) = channel();
        let owned = text.to_string();
        let dictionary = dictionary.to_vec();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("bd-tts-story".into())
            .spawn(move || {
                let _ = sender.send(compute(&owned, &dictionary, speed));
                // The result is useless until a frame draws it.
                ctx.request_repaint();
            });
        if spawned.is_ok() {
            self.pending = Some(receiver);
            self.pending_text = Some(text.to_string());
            self.pending_source = source;
            self.queued_at = None;
        }
    }
}

fn compute(text: &str, dictionary: &[Pronunciation], speed: f32) -> StoryStats {
    let words = text.split_whitespace().count();
    let chunks = chunker::chunk_text_with_dictionary(text, dictionary).len();
    StoryStats {
        words,
        chars: text.chars().count(),
        chunks,
        seconds: words as f64 / (WORDS_PER_MINUTE * f64::from(speed).max(0.1)) * 60.0,
    }
}

/// A stable key for the dictionary.
///
/// A dictionary is a handful of rows, so its debug shape is both cheap and
/// sensitive to an in-place edit; hashing it avoids keeping a copy around.
fn dictionary_key(dictionary: &[Pronunciation]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in format!("{dictionary:?}").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_refresh_only_when_the_text_changes() {
        let ctx = egui::Context::default();
        let mut cache = StoryCache::default();
        cache.sync("one two three", &[], 1.0, &ctx);
        assert_eq!(cache.stats().words, 3);
        assert_eq!(cache.stats().chars, 13);
        assert!(cache.stats().chunks >= 1);
        // The same text again costs nothing and keeps the numbers.
        cache.sync("one two three", &[], 1.0, &ctx);
        assert_eq!(cache.stats().words, 3);
        cache.sync("one two three four", &[], 1.0, &ctx);
        assert_eq!(cache.stats().words, 4);
    }

    #[test]
    fn speed_changes_the_duration_estimate() {
        let ctx = egui::Context::default();
        let mut cache = StoryCache::default();
        let text = "word ".repeat(300);
        cache.sync(&text, &[], 1.0, &ctx);
        let normal = cache.stats().seconds;
        cache.sync(&text, &[], 2.0, &ctx);
        assert!(
            (cache.stats().seconds - normal / 2.0).abs() < 0.01,
            "twice the speed is half the time"
        );
    }

    #[test]
    fn a_long_story_is_measured_off_the_interface_thread() {
        let ctx = egui::Context::default();
        let mut cache = StoryCache::default();
        let text = "word ".repeat(5_000);
        assert!(text.len() >= WORKER_LIMIT);
        cache.sync(&text, &[], 1.0, &ctx);
        assert_eq!(
            cache.stats().words,
            0,
            "a long story is not measured inline, and not before it settles"
        );
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(20));
            cache.sync(&text, &[], 1.0, &ctx);
            if cache.stats().words > 0 {
                break;
            }
        }
        assert_eq!(cache.stats().words, 5_000);
    }

    #[test]
    fn the_duration_label_stays_readable() {
        assert_eq!(
            StoryStats {
                seconds: 0.0,
                ..StoryStats::default()
            }
            .duration_label(),
            "0 s"
        );
        assert_eq!(
            StoryStats {
                seconds: 45.0,
                ..StoryStats::default()
            }
            .duration_label(),
            "45 s"
        );
        assert_eq!(
            StoryStats {
                seconds: 120.0,
                ..StoryStats::default()
            }
            .duration_label(),
            "2 min"
        );
        assert_eq!(
            StoryStats {
                seconds: 260.0,
                ..StoryStats::default()
            }
            .duration_label(),
            "4 min 20 s"
        );
    }
}
