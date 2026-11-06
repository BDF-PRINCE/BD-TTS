//! Text normalisation and chunking.
//!
//! Text is normalised, split into sentences and then packed into chunks of
//! roughly [`TARGET_TOKENS_MIN`]..=[`TARGET_TOKENS_MAX`] estimated phoneme
//! tokens. Short paragraphs are deliberately merged: one model call with 150
//! tokens is much faster than five calls with 30 tokens each. Paragraph and
//! long-pause markers survive the merge as [`Segment`] boundaries so the audio
//! and the subtitle timings keep their pauses.

/// The token window the packer aims for.
pub const TARGET_TOKENS_MIN: usize = 100;
pub const TARGET_TOKENS_MAX: usize = 200;
/// Phoneme tokens are longer than characters; this is a cheap estimate used
/// only for packing, before the real phonemes exist.
pub const CHARS_PER_TOKEN: f32 = 1.2;

const ABBREVIATIONS: &[&str] = &[
    "Mr.", "Mrs.", "Ms.", "Dr.", "Prof.", "Sr.", "Jr.", "St.", "Mt.", "Ft.", "vs.", "etc.",
    "e.g.", "i.e.", "a.m.", "p.m.", "No.", "Inc.", "Ltd.", "Co.", "U.S.", "U.K.",
];

const LONG_PAUSE: &str = "[long pause]";

/// One sentence group inside a chunk. Every segment is synthesised as its own
/// model call so the pause after it can be inserted at the right place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    pub text: String,
    pub paragraph_end: bool,
    pub long_pause: bool,
}

/// A unit of progress: one model-call group of segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub text: String,
    pub segments: Vec<Segment>,
}

impl Chunk {
    pub fn paragraph_end(&self) -> bool {
        self.segments.last().is_some_and(|segment| segment.paragraph_end)
    }

    pub fn long_pause(&self) -> bool {
        self.segments.last().is_some_and(|segment| segment.long_pause)
    }
}

struct Paragraph {
    sentences: Vec<String>,
    long_pause: bool,
}

struct Span {
    text: String,
    paragraph_end: bool,
    long_pause: bool,
}

/// Estimates phoneme tokens before phonemisation. A phoneme token is roughly
/// 1.2 characters of English text, including punctuation turns.
pub fn estimate_tokens(text: &str) -> usize {
    (text.chars().count() as f32 / CHARS_PER_TOKEN).ceil() as usize
}

/// Normalises whitespace, quotes and dashes while keeping paragraph breaks
/// (including an explicit `[long pause]` marker) intact.
pub fn normalize_text(input: &str) -> String {
    let input = input.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(input.len() + 16);
    let mut blank_lines = 0;
    for line in input.lines() {
        let line = line.trim();
        if line.is_empty() {
            blank_lines += 1;
            continue;
        }
        if !out.is_empty() {
            if blank_lines >= 1 {
                out.push_str("\n\n");
            } else {
                out.push(' ');
            }
        }
        // Blank lines already represented the paragraph break; a line break is
        // just a space inside a paragraph.
        let mut previous_space = out.ends_with(' ');
        for ch in line.chars() {
            let ch = match ch {
                '\\' => '/',
                '“' | '”' => '"',
                '‘' | '’' => '\'',
                '—' | '–' => '-',
                '\u{00a0}' => ' ',
                _ => ch,
            };
            if ch.is_whitespace() {
                if !previous_space {
                    out.push(' ');
                    previous_space = true;
                }
            } else {
                out.push(ch);
                previous_space = false;
            }
        }
        blank_lines = 0;
    }
    out.trim().to_string()
}

/// Sanitised, normalised text to chunks. Empty input produces no chunks.
pub fn chunk_text(input: &str) -> Vec<Chunk> {
    chunk_text_with_dictionary(input, &[])
}

/// The same packer with user pronunciation overrides applied before the text
/// is measured.
pub fn chunk_text_with_dictionary(
    input: &str,
    dictionary: &[crate::sanitize::Pronunciation],
) -> Vec<Chunk> {
    let sanitised = crate::sanitize::sanitize(input, dictionary);
    chunk_sanitised(&sanitised)
}

fn chunk_sanitised(input: &str) -> Vec<Chunk> {
    let normalized = normalize_text(input);
    if normalized.is_empty() {
        return Vec::new();
    }
    // The marker may sit on its own line or inline between two sentences.
    // Give it paragraph boundaries either way so it always becomes a pause.
    let normalized = if normalized.contains(LONG_PAUSE) {
        normalized.replace(LONG_PAUSE, "\n\n[long pause]\n\n")
    } else {
        normalized
    };

    let mut paragraphs: Vec<Paragraph> = Vec::new();
    for raw in normalized.split("\n\n") {
        if raw.trim() == LONG_PAUSE {
            if let Some(last) = paragraphs.last_mut() {
                last.long_pause = true;
            }
            continue;
        }
        let paragraph = raw.replace('\n', " ");
        let paragraph = paragraph.trim();
        if paragraph.is_empty() {
            continue;
        }
        let sentences = split_sentences(paragraph);
        if sentences.is_empty() {
            continue;
        }
        paragraphs.push(Paragraph {
            sentences,
            long_pause: false,
        });
    }

    let mut spans = Vec::new();
    for paragraph in paragraphs {
        let count = paragraph.sentences.len();
        for (index, sentence) in paragraph.sentences.into_iter().enumerate() {
            spans.push(Span {
                text: sentence,
                paragraph_end: index + 1 == count,
                long_pause: paragraph.long_pause && index + 1 == count,
            });
        }
    }

    let mut chunks = Vec::new();
    let mut segments: Vec<Segment> = Vec::new();
    let mut chunk_text = String::new();
    let mut segment_text = String::new();
    let mut tokens = 0usize;

    for span in spans {
        let span_tokens = estimate_tokens(&span.text).max(1);
        if tokens > 0 {
            // Chunks under the minimum were inevitably followed by a sentence
            // that did not fit; give the packer extra room to avoid emitting a
            // tiny chunk instead of accepting a slightly longer one.
            let limit = if tokens < TARGET_TOKENS_MIN {
                TARGET_TOKENS_MAX + TARGET_TOKENS_MIN
            } else {
                TARGET_TOKENS_MAX
            };
            if tokens + span_tokens > limit {
                if !segment_text.is_empty() {
                    segments.push(Segment {
                        text: std::mem::take(&mut segment_text),
                        paragraph_end: false,
                        long_pause: false,
                    });
                }
                chunks.push(Chunk {
                    text: chunk_text.trim().to_string(),
                    segments: std::mem::take(&mut segments),
                });
                chunk_text.clear();
                segment_text.clear();
                tokens = 0;
            }
        }

        if !segment_text.is_empty() {
            segment_text.push(' ');
        }
        segment_text.push_str(&span.text);
        if !chunk_text.is_empty() {
            chunk_text.push(' ');
        }
        chunk_text.push_str(&span.text);
        tokens += span_tokens;

        if span.paragraph_end {
            segments.push(Segment {
                text: std::mem::take(&mut segment_text),
                paragraph_end: true,
                long_pause: span.long_pause,
            });
        }
    }

    if !segment_text.is_empty() {
        segments.push(Segment {
            text: segment_text,
            paragraph_end: false,
            long_pause: false,
        });
    }
    if !segments.is_empty() {
        chunks.push(Chunk {
            text: chunk_text.trim().to_string(),
            segments,
        });
    }
    chunks
}

/// Splits one paragraph on sentence-ending punctuation. Abbreviations and
/// decimal points are not sentence ends.
fn split_sentences(paragraph: &str) -> Vec<String> {
    let chars: Vec<char> = paragraph.chars().collect();
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if matches!(ch, '.' | '!' | '?' | '…') {
            let mut end = index + 1;
            while end < chars.len() && matches!(chars[end], '.' | '!' | '?' | '…' | '"' | '\'' | '”' | '’')
            {
                end += 1;
            }
            let next = end;
            let boundary = ch != '.'
                || (next < chars.len()
                    && chars[next].is_whitespace()
                    && !is_abbreviation(paragraph, index)
                    && !is_decimal(paragraph, index));
            if boundary || next >= chars.len() {
                let sentence: String = chars[start..end].iter().collect();
                let sentence = sentence.trim().to_string();
                if !sentence.is_empty() {
                    sentences.push(sentence);
                }
                start = next;
                index = next;
                continue;
            }
            index = end;
            continue;
        }
        index += 1;
    }
    let rest: String = chars[start..].iter().collect();
    let rest = rest.trim().to_string();
    if !rest.is_empty() {
        sentences.push(rest);
    }
    sentences
}

fn word_before(paragraph: &str, index: usize) -> String {
    let prefix: String = paragraph.chars().take(index + 1).collect();
    let start = prefix
        .char_indices()
        .rev()
        .find(|(_, ch)| *ch == ' ' || *ch == '\t' || *ch == '\n')
        .map_or(0, |(offset, ch)| offset + ch.len_utf8());
    prefix[start..].to_string()
}

fn is_abbreviation(paragraph: &str, index: usize) -> bool {
    const NON_TERMINAL: &[&str] = &[
        "Mr.", "Mrs.", "Ms.", "Dr.", "Prof.", "Sr.", "Jr.", "St.", "Mt.", "Ft.", "No.",
        "vs.",
    ];
    let word = word_before(paragraph, index);
    if !ABBREVIATIONS
        .iter()
        .any(|abbreviation| word.eq_ignore_ascii_case(abbreviation))
    {
        return false;
    }
    if NON_TERMINAL
        .iter()
        .any(|abbreviation| word.eq_ignore_ascii_case(abbreviation))
    {
        return true;
    }
    // Time and list abbreviations (`p.m.`, `etc.`) can end a sentence. They only
    // stay attached when the next word continues in lower case.
    let after = paragraph.get(index + 1..).unwrap_or("").trim_start();
    !after
        .chars()
        .next()
        .is_some_and(|ch| ch.is_uppercase())
}

fn is_decimal(paragraph: &str, index: usize) -> bool {
    let before = paragraph[..index].chars().next_back();
    let after = paragraph[index..].chars().nth(1);
    before.is_some_and(|ch| ch.is_ascii_digit()) && after.is_some_and(|ch| ch.is_ascii_digit())
}

fn token_len(phonemes: &str) -> usize {
    crate::engine::vocab::known_phonemes(phonemes).chars().count()
}

/// Splits phoneme text at punctuation, falling back to spaces and then to a
/// hard cut, then repacks whatever is small enough. This keeps the model call
/// count down even when the source uses very short sentences.
fn split_into(text: &str, limit: usize, out: &mut Vec<String>, depth: usize) {
    if text.is_empty() {
        return;
    }
    if token_len(text) <= limit {
        out.push(text.to_string());
        return;
    }

    if depth < 3 {
        let pieces = split_at(text, depth);
        if pieces.len() > 1 {
            let mut packed = String::new();
            for piece in pieces {
                let piece = piece.trim();
                if piece.is_empty() {
                    continue;
                }
                if token_len(piece) > limit {
                    if !packed.is_empty() {
                        out.push(std::mem::take(&mut packed));
                    }
                    split_into(piece, limit, out, depth + 1);
                    continue;
                }
                if packed.is_empty() {
                    packed = piece.to_string();
                } else {
                    let candidate = format!("{packed} {piece}");
                    if token_len(&candidate) <= limit {
                        packed = candidate;
                    } else {
                        out.push(std::mem::take(&mut packed));
                        packed = piece.to_string();
                    }
                }
            }
            if !packed.is_empty() {
                out.push(packed);
            }
            return;
        }
    }

    let chars: Vec<char> = text.chars().collect();
    let mut start = 0;
    while start < chars.len() {
        let mut end = (start + limit).min(chars.len());
        while end > start + 1 {
            if matches!(chars[end - 1], ' ' | ',' | '.' | '!' | '?') {
                break;
            }
            end -= 1;
        }
        if end <= start {
            end = (start + limit).min(chars.len());
        }
        let piece: String = chars[start..end].iter().collect();
        if !piece.trim().is_empty() {
            out.push(piece.trim().to_string());
        }
        start = end;
    }
}

fn split_at(text: &str, level: usize) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (index, &ch) in chars.iter().enumerate() {
        current.push(ch);
        let next_is_space = chars
            .get(index + 1)
            .is_some_and(|next| next.is_whitespace());
        let boundary = match level {
            0 => matches!(ch, ',' | '.' | '!' | '?' | ';' | ':') && next_is_space,
            1 => matches!(ch, ',' | '.' | '!' | '?' | ';' | ':' | ' '),
            _ => ch == ' ',
        };
        if boundary {
            let piece = current.trim().to_string();
            if !piece.is_empty() {
                out.push(piece);
            }
            current.clear();
        }
    }
    let piece = current.trim().to_string();
    if !piece.is_empty() {
        out.push(piece);
    }
    out
}

/// Keeps a single synthesis request below the model's voiced-token limit. The
/// returned pieces are packed back up to `limit` when the phonemes contain
/// many very short sentences.
pub fn split_phonemes(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(16);
    let mut out = Vec::new();
    split_into(text.trim(), limit, &mut out, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(chunks: &[Chunk]) -> Vec<&str> {
        chunks.iter().map(|chunk| chunk.text.as_str()).collect()
    }

    #[test]
    fn abbreviations_stay_inside_a_sentence() {
        let result = split_sentences("Dr. Smith arrived at 3 p.m. He was late.");
        assert_eq!(
            result,
            vec!["Dr. Smith arrived at 3 p.m.", "He was late."]
        );
    }

    #[test]
    fn decimals_are_not_sentence_boundaries() {
        let result = split_sentences("Pi is 3.14 and e is 2.71 exactly.");
        assert_eq!(result, vec!["Pi is 3.14 and e is 2.71 exactly."]);
    }

    #[test]
    fn normalisation_collapses_whitespace_but_keeps_paragraphs() {
        let text = normalize_text("Hello   world.\r\n\r\n\r\nSecond  line.\nThird.");
        assert_eq!(text, "Hello world.\n\nSecond line. Third.");
        assert_eq!(normalize_text("A\\B"), "A/B");
    }

    #[test]
    fn paragraph_pauses_become_segment_boundaries() {
        let chunks = chunk_text("One. Two.\n\nThree.");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "One. Two. Three.");
        let segments = &chunks[0].segments;
        assert_eq!(segments.len(), 2);
        assert_eq!(segments[0].text, "One. Two.");
        assert!(segments[0].paragraph_end);
        assert!(segments[1].paragraph_end);
        assert!(chunks[0].paragraph_end());
    }

    #[test]
    fn a_long_pause_marker_marks_the_previous_paragraph() {
        let chunks = chunk_text("First paragraph. [long pause] Second paragraph.");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].segments.len(), 2);
        assert!(chunks[0].segments[0].long_pause);
        assert!(chunks[0].segments[1].paragraph_end);
        assert!(!chunks[0].segments[1].long_pause);
    }

    #[test]
    fn long_text_is_packed_near_the_target_window() {
        let sentence = "This sentence has a decent number of words in it to fill space. ";
        let text = sentence.repeat(20);
        let chunks = chunk_text(&text);
        assert!(chunks.len() > 1, "expected several chunks");
        for chunk in &chunks {
            assert!(estimate_tokens(&chunk.text) <= TARGET_TOKENS_MAX);
        }
        for chunk in &chunks[..chunks.len() - 1] {
            assert!(
                estimate_tokens(&chunk.text) >= TARGET_TOKENS_MIN,
                "chunk too small: {} tokens",
                estimate_tokens(&chunk.text)
            );
        }
        assert!(chunks.last().is_some_and(Chunk::paragraph_end));
        assert_eq!(
            chunks.iter().map(|chunk| chunk.text.as_str()).collect::<Vec<_>>().join(" "),
            sentence.repeat(20).trim()
        );
    }

    #[test]
    fn short_paragraphs_merge_instead_of_making_micro_chunks() {
        let text = "A short line.\n\n".repeat(40);
        let chunks = chunk_text(&text);
        assert!(
            (2..=5).contains(&chunks.len()),
            "expected a handful of chunks, got {}",
            chunks.len()
        );
        assert!(chunks.iter().all(|chunk| chunk.segments.len() > 1));
        assert!(chunks.iter().all(|chunk| estimate_tokens(&chunk.text) <= 300));
    }

    #[test]
    fn empty_and_whitespace_input_makes_no_chunks() {
        assert!(chunk_text("").is_empty());
        assert!(chunk_text("   \n\n  ").is_empty());
    }

    #[test]
    fn phonemes_are_split_below_the_token_limit() {
        let text = "həlˈoʊ wˈɜːld, ðɪs ɪz ə tˈɛst. ".repeat(40);
        let pieces = split_phonemes(&text, 60);
        assert!(!pieces.is_empty());
        for piece in &pieces {
            assert!(
                token_len(piece) <= 60,
                "piece has {} tokens",
                token_len(piece)
            );
        }
        let voiced = |value: &str| {
            value
                .chars()
                .filter(|ch| !ch.is_whitespace() && *ch != 'ˈ' && *ch != 'ˌ')
                .count()
        };
        let original: usize = voiced(text.trim());
        let split: usize = pieces.iter().map(|piece| voiced(piece)).sum();
        assert_eq!(original, split);
    }

    #[test]
    fn short_phoneme_sentences_are_repacked() {
        let text = "həlˈoʊ wˈɜːld. ".repeat(40);
        let pieces = split_phonemes(text.trim(), 60);
        assert!(
            pieces.len() <= 12,
            "expected repacking, got {} pieces",
            pieces.len()
        );
        for piece in &pieces {
            assert!(token_len(piece) <= 60);
        }
    }

    #[test]
    fn a_short_text_stays_one_chunk() {
        let chunks = chunk_text("Hello there.");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "Hello there.");
        assert_eq!(chunks[0].segments.len(), 1);
        assert!(chunks[0].segments[0].paragraph_end);
    }
}
