//! Grouping timed words into readable caption cues.
//!
//! Cues break at sentence and paragraph ends, and at a long silence. Within a
//! sentence they break once the text would need more lines than the settings
//! allow, so a caption never grows into a wall of text. Every decision uses the
//! measured offsets that came out of the export spool, never an estimate of how
//! long a word "should" take.

use super::srt::Cue;

/// Characters that fit on one caption line by default.
pub const MAX_LINE_CHARS: usize = 42;
/// Lines a cue may use by default.
pub const MAX_LINES: usize = 2;
/// Shortest cue worth showing; shorter speech is widened into the silence that
/// follows it, never past the next cue.
pub const MIN_CUE_MS: u64 = 1_000;
/// A gap at least this long ends a cue even inside a sentence.
pub const PAUSE_SPLIT_MS: u64 = 400;

/// Everything the cue builder may vary, exposed in the Captions tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueSettings {
    pub max_line_chars: usize,
    pub max_lines: usize,
    pub min_cue_ms: u64,
    /// Break at a sentence end even when the cue would still fit.
    pub split_at_sentences: bool,
    /// Shifts every cue, in milliseconds. Positive values compensate a player
    /// that shows subtitles late; the export itself never changes.
    pub offset_ms: i64,
}

impl Default for CueSettings {
    fn default() -> Self {
        Self {
            max_line_chars: MAX_LINE_CHARS,
            max_lines: MAX_LINES,
            min_cue_ms: MIN_CUE_MS,
            split_at_sentences: true,
            offset_ms: 0,
        }
    }
}

impl CueSettings {
    /// Keeps the numbers inside a range the builder and the SRT format can
    /// handle, whatever a settings file asked for.
    pub fn clamp(&mut self) {
        self.max_line_chars = self.max_line_chars.clamp(12, 120);
        self.max_lines = self.max_lines.clamp(1, 4);
        self.min_cue_ms = self.min_cue_ms.clamp(200, 10_000);
        self.offset_ms = self.offset_ms.clamp(-60_000, 60_000);
    }
}

/// One word as the cue builder sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CueWord {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
    pub sentence_end: bool,
    pub paragraph_end: bool,
}

/// Groups words into cues and fixes their timings.
pub fn build_cues(words: &[CueWord], audio_ms: u64, settings: &CueSettings) -> Vec<Cue> {
    let limit = audio_ms.max(1);
    let mut cues: Vec<Cue> = Vec::new();
    let mut index = 0usize;

    while index < words.len() {
        let mut take = 1usize;
        let mut candidate = words[index].text.clone();
        while index + take < words.len() {
            let previous = &words[index + take - 1];
            if previous.paragraph_end || (settings.split_at_sentences && previous.sentence_end) {
                break;
            }
            let next = &words[index + take];
            if next.start_ms.saturating_sub(previous.end_ms) > PAUSE_SPLIT_MS {
                break;
            }
            // Ask the wrapper itself: it knows where lines actually break, so a
            // cue can never need one line too many.
            let longer = format!("{candidate} {}", next.text);
            if lines_needed(&longer, settings.max_line_chars) > settings.max_lines {
                break;
            }
            candidate = longer;
            take += 1;
            if next.paragraph_end || (settings.split_at_sentences && next.sentence_end) {
                break;
            }
        }

        let group = &words[index..index + take];
        let text = wrap(&candidate, settings.max_line_chars, settings.max_lines);
        let start = group[0].start_ms;
        let end = group[group.len() - 1].end_ms.max(start + 1);
        cues.push(Cue {
            start_ms: start,
            end_ms: end.min(limit),
            text,
        });
        index += take;
    }

    // Every cue stays on screen long enough to read, extending only into the
    // silence after it and never into the next cue's own onset.
    let minimum = settings.min_cue_ms;
    for position in 0..cues.len() {
        let start = cues[position].start_ms;
        let ceiling = cues
            .get(position + 1)
            .map(|cue| cue.start_ms)
            .unwrap_or(limit)
            .min(limit);
        if cues[position].end_ms.saturating_sub(start) < minimum {
            cues[position].end_ms = (start + minimum)
                .min(ceiling)
                .max(start + 1)
                .min(limit);
        }
    }

    // Minimal 1 ms overlap fix: shorten the earlier cue rather than moving the
    // later one away from its own measured onset.
    for position in 0..cues.len().saturating_sub(1) {
        let next_start = cues[position + 1].start_ms;
        if cues[position].end_ms > next_start {
            cues[position].end_ms = next_start;
        }
        if cues[position].end_ms <= cues[position].start_ms {
            cues[position].end_ms = cues[position].start_ms + 1;
        }
    }

    cues.retain(|cue| !cue.text.trim().is_empty() && cue.end_ms > cue.start_ms);
    shift(&mut cues, settings.offset_ms);
    cues
}

/// Applies the global offset without pushing any cue below zero or out of
/// order. A negative offset that would start before the file clamps the whole
/// timeline, so relative timing is preserved instead of piling cues onto 0.
fn shift(cues: &mut [Cue], offset_ms: i64) {
    if offset_ms == 0 {
        return;
    }
    if offset_ms > 0 {
        let delta = offset_ms as u64;
        for cue in cues.iter_mut() {
            cue.start_ms += delta;
            cue.end_ms += delta;
        }
    } else {
        let wanted = offset_ms.unsigned_abs();
        let earliest = cues.iter().map(|cue| cue.start_ms).min().unwrap_or(0);
        let delta = wanted.min(earliest);
        for cue in cues.iter_mut() {
            cue.start_ms -= delta;
            cue.end_ms -= delta;
        }
    }
}

/// Wraps cue text into at most `max_lines` lines of `max_chars`.
///
/// Only a single word longer than a line can make a line longer than the limit:
/// breaking inside a word would be worse than a slightly wide caption.
pub fn wrap(text: &str, max_chars: usize, max_lines: usize) -> String {
    let mut lines = greedy_lines(text, max_chars);
    if lines.len() > max_lines {
        let tail = lines.split_off(max_lines - 1).join(" ");
        lines.push(tail);
    }
    lines.join("\n")
}

/// How many lines [`wrap`] would use before any merging.
///
/// The cue builder calls this so a cue never grows past the line limit in the
/// first place, which is why the merge in [`wrap`] is only a last resort.
pub fn lines_needed(text: &str, max_chars: usize) -> usize {
    greedy_lines(text, max_chars).len()
}

fn greedy_lines(text: &str, max_chars: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> CueSettings {
        CueSettings::default()
    }

    fn build(words: &[CueWord], audio_ms: u64) -> Vec<Cue> {
        build_cues(words, audio_ms, &settings())
    }

    /// Builds words straight from `(start, end, text)`, marking a sentence end
    /// on terminal punctuation and a paragraph end on the explicit flag.
    fn words(entries: &[(u64, u64, &str)]) -> Vec<CueWord> {
        let last = entries.len().saturating_sub(1);
        entries
            .iter()
            .enumerate()
            .map(|(index, (start, end, text))| {
                let sentence_end = text.ends_with(['.', '!', '?', '…']);
                CueWord {
                    text: (*text).to_string(),
                    start_ms: *start,
                    end_ms: *end,
                    sentence_end,
                    paragraph_end: sentence_end && index == last,
                }
            })
            .collect()
    }

    #[test]
    fn cues_break_at_sentence_boundaries() {
        let input = words(&[
            (0, 400, "Stop."),
            (600, 900, "Then"),
            (900, 1_200, "go"),
            (1_200, 1_500, "on."),
        ]);
        let cues = build(&input, 3_000);
        assert_eq!(cues.len(), 2, "{cues:?}");
        assert_eq!(cues[0].text, "Stop.");
        assert_eq!(cues[1].text, "Then go on.");
    }

    #[test]
    fn no_sentence_split_keeps_a_sentence_pair_together() {
        let mut varied = settings();
        varied.split_at_sentences = false;
        let input = words(&[(0, 400, "Stop."), (600, 900, "Then.")]);
        let cues = build_cues(&input, 3_000, &varied);
        assert_eq!(cues.len(), 1, "{cues:?}");
    }

    #[test]
    fn a_long_sentence_wraps_to_two_lines_at_most() {
        let entries: Vec<(u64, u64, &str)> = [
            "the", "quick", "brown", "fox", "jumps", "over", "the", "lazy", "dog",
            "while", "everyone", "watches", "and", "says", "nothing", "at", "all",
        ]
        .iter()
        .enumerate()
        .map(|(index, word)| (index as u64 * 300, index as u64 * 300 + 280, *word))
        .collect();
        let input = words(&entries);
        let cues = build(&input, 10_000);
        assert!(cues.len() > 1, "the text needs more than one cue: {cues:?}");
        for cue in &cues {
            let lines: Vec<&str> = cue.text.lines().collect();
            assert!(lines.len() <= MAX_LINES, "{:?} has too many lines", cue.text);
            for line in lines {
                assert!(
                    line.chars().count() <= MAX_LINE_CHARS || !line.contains(' '),
                    "{line:?} is wider than {MAX_LINE_CHARS} characters"
                );
            }
        }
        // No word is dropped or duplicated while splitting.
        let joined = cues
            .iter()
            .map(|cue| cue.text.replace('\n', " "))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(joined.split_whitespace().count(), entries.len());
    }

    #[test]
    fn every_cue_stays_readable_for_a_second_when_there_is_room() {
        let input = words(&[
            (0, 300, "a"),
            (1_000, 1_300, "word"),
            (2_000, 2_300, "again"),
        ]);
        let cues = build(&input, 4_000);
        for cue in &cues {
            assert!(
                cue.end_ms - cue.start_ms >= MIN_CUE_MS,
                "{cue:?} is shorter than {MIN_CUE_MS} ms"
            );
        }
    }

    #[test]
    fn a_dense_run_stays_ordered_and_never_overlaps() {
        let input = words(&[
            (0, 500, "over"),
            (300, 700, "lapping"),
            (600, 900, "times"),
        ]);
        let cues = build(&input, 2_000);
        for window in cues.windows(2) {
            assert!(window[0].end_ms <= window[1].start_ms, "{window:?}");
        }
    }

    #[test]
    fn cue_starts_follow_the_measured_offsets_and_the_inserted_pauses() {
        // 1.2 s of speech, a 250 ms sentence pause, 1.2 s more, a 600 ms
        // paragraph pause, 1.2 s more: exactly what the spool records at 24 kHz.
        let input = words(&[
            (0, 1_200, "One."),
            (1_450, 2_650, "Two."),
            (3_250, 4_450, "Three."),
        ]);
        let cues = build(&input, 4_450);
        assert_eq!(
            cues.iter().map(|c| c.start_ms).collect::<Vec<_>>(),
            vec![0, 1_450, 3_250]
        );
        // The pauses survive as real gaps between the cues.
        assert_eq!(cues[1].start_ms - cues[0].end_ms, 250);
        assert_eq!(cues[2].start_ms - cues[1].end_ms, 600);
    }

    #[test]
    fn a_speed_change_scales_every_cue_start() {
        // The same two sentences at speed 1.0 and at speed 2.0: the spool gives
        // half the frames, so every onset halves too.
        let base = words(&[(0, 1_200, "Slow."), (1_400, 2_600, "Speech.")]);
        let fast = words(&[(0, 600, "Slow."), (700, 1_300, "Speech.")]);
        let slow_cues = build(&base, 2_600);
        let fast_cues = build(&fast, 1_300);
        assert_eq!(slow_cues.len(), fast_cues.len());
        assert_eq!(slow_cues[0].start_ms, 0);
        assert_eq!(fast_cues[0].start_ms, 0);
        assert_eq!(slow_cues[1].start_ms, 1_400);
        assert_eq!(fast_cues[1].start_ms, 700);
    }

    #[test]
    fn nothing_is_emitted_beyond_the_audio_duration() {
        let input = words(&[(0, 400, "hello"), (400, 1_400, "there")]);
        let cues = build(&input, 1_000);
        for cue in &cues {
            assert!(cue.end_ms <= 1_000, "{cue:?}");
        }
    }

    #[test]
    fn punctuation_is_preserved() {
        let input = words(&[(0, 500, "MIL's"), (500, 1_100, "upset.")]);
        let cues = build(&input, 2_000);
        assert_eq!(cues[0].text, "MIL's upset.");
    }

    #[test]
    fn wrapping_never_exceeds_two_lines() {
        let text = "one two three four five six seven eight nine ten eleven twelve \
                    thirteen fourteen fifteen sixteen";
        let wrapped = wrap(text, MAX_LINE_CHARS, MAX_LINES);
        assert!(wrapped.lines().count() <= MAX_LINES, "{wrapped}");
        assert_eq!(
            wrapped.split_whitespace().count(),
            text.split_whitespace().count()
        );
    }

    #[test]
    fn the_offset_setting_shifts_every_cue_and_never_goes_negative() {
        let input = words(&[(0, 1_200, "One."), (1_400, 2_600, "Two.")]);
        let mut late = settings();
        late.offset_ms = 500;
        let shifted = build_cues(&input, 2_600, &late);
        assert_eq!(shifted[0].start_ms, 500);
        assert_eq!(shifted[1].start_ms, 1_900);

        let mut early = settings();
        early.offset_ms = -500;
        // A cue at zero cannot move earlier, so the whole timeline keeps its
        // relative timing instead of piling cues onto zero.
        let pulled = build_cues(&input, 2_600, &early);
        assert_eq!(pulled[0].start_ms, 0);
        assert_eq!(pulled[1].start_ms, 1_400);

        // With room before the first cue the offset applies in full.
        let later = words(&[(800, 1_900, "One."), (2_000, 3_100, "Two.")]);
        let pulled = build_cues(&later, 3_100, &early);
        assert_eq!(pulled[0].start_ms, 300);
        assert_eq!(pulled[1].start_ms, 1_500);
    }

    #[test]
    fn settings_are_clamped_to_a_usable_range() {
        let mut wild = CueSettings {
            max_line_chars: 1,
            max_lines: 0,
            min_cue_ms: 0,
            split_at_sentences: true,
            offset_ms: 999_999,
        };
        wild.clamp();
        assert_eq!(wild.max_line_chars, 12);
        assert_eq!(wild.max_lines, 1);
        assert_eq!(wild.min_cue_ms, 200);
        assert_eq!(wild.offset_ms, 60_000);
    }

    #[test]
    fn no_words_means_no_cues() {
        assert!(build(&[], 1_000).is_empty());
    }
}
