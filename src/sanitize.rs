//! Text that is ready to be spoken.
//!
//! The editor is a writing surface, not a speech surface: it accepts Markdown,
//! curly quotes, emoji, `$50M` and pronunciation overrides. This module turns
//! that into clean English prose before the chunker measures it. The chunker
//! still owns the 100–200 token packing; sanitising first means its measurements
//! describe the words Kokoro will actually receive.

use std::sync::OnceLock;

use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};

/// One user-defined pronunciation. `from` is matched whole-word and
/// case-insensitively; `to` is what the voice is asked to say instead.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pronunciation {
    pub from: String,
    pub to: String,
}

/// Sanitises raw script text. Paragraph breaks survive, because they are also
/// the pause structure the exporter records.
pub fn sanitize(input: &str, dictionary: &[Pronunciation]) -> String {
    let mut text = input.replace("\r\n", "\n").replace('\r', "\n");

    text = strip_fences_and_markers(&text);
    text = replace_cached(&text, &IMAGE_SLOT, r"!\[([^\]]*)\]\([^)]*\)", |captures| {
        captures
            .get(1)
            .map_or(String::new(), |m| m.as_str().to_string())
    });
    text = replace_cached(&text, &LINK_SLOT, r"\[([^\]]+)\]\([^)]*\)", |captures| {
        captures
            .get(1)
            .map_or(String::new(), |m| m.as_str().to_string())
    });
    text = replace_cached(
        &text,
        &REFERENCE_SLOT,
        r"\[([^\]]+)\]\[[^\]]*\]",
        |captures| {
            captures
                .get(1)
                .map_or(String::new(), |m| m.as_str().to_string())
        },
    );
    text = replace_cached(&text, &URL_SLOT, r"(?i)https?://[^\s<>]+", |_| {
        String::new()
    });
    text = replace_cached(&text, &HTML_SLOT, r"<[^>]+>", |_| " ".to_string());
    text = decode_entities(&text);
    text = apply_dictionary(&text, dictionary);

    // Currency first: `$50M` must become words before the bare-number pass.
    text = replace_cached(&text, &CURRENCY_SLOT, CURRENCY, verbalize_currency);
    text = replace_cached(&text, &PERCENT_SLOT, PERCENT, verbalize_percent);
    text = replace_cached(&text, &ORDINAL_SLOT, ORDINAL, verbalize_ordinal);
    text = replace_cached(&text, &NUMBER_SLOT, NUMBER, verbalize_number);
    text = replace_symbols(&text);

    // Drop typographic characters a speech model has no use for, while keeping
    // letters in any alphabet so names are not mangled.
    text = clean_unicode(&text);
    text = cadence_punctuation(&text);
    text.trim().to_string()
}

const CURRENCY: &str =
    r"(?i)([$£€¥])\s*([0-9][0-9,]*(?:\.[0-9]+)?)\s*(million|billion|trillion|thousand|bn|b|m|k)?";
const PERCENT: &str =
    r"(?i)\b([0-9][0-9,]*(?:\.[0-9]+)?)\s*(million|billion|trillion|thousand|bn|b|m|k)?\s*%";
const ORDINAL: &str = r"(?i)\b([0-9][0-9,]*)(st|nd|rd|th)\b";
const NUMBER: &str =
    r"(?i)\b([0-9][0-9,]*(?:\.[0-9]+)?)(?:\s*(million|billion|trillion|thousand|bn|b|m|k))?\b";

fn cached(pattern: &str, slot: &'static OnceLock<Option<Regex>>) -> Option<&'static Regex> {
    slot.get_or_init(|| Regex::new(pattern).ok()).as_ref()
}

fn replace_cached(
    input: &str,
    slot: &'static OnceLock<Option<Regex>>,
    pattern: &str,
    mut replacement: impl FnMut(&Captures<'_>) -> String,
) -> String {
    let Some(regex) = cached(pattern, slot) else {
        return input.to_string();
    };
    regex
        .replace_all(input, |captures: &Captures<'_>| replacement(captures))
        .into_owned()
}

static CURRENCY_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static PERCENT_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static ORDINAL_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static NUMBER_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static IMAGE_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static LINK_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static REFERENCE_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static URL_SLOT: OnceLock<Option<Regex>> = OnceLock::new();
static HTML_SLOT: OnceLock<Option<Regex>> = OnceLock::new();

fn strip_fences_and_markers(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_fence = false;
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            // Fenced code is source, not narration. Skipping it also prevents
            // phonetic gibberish from variable names.
            continue;
        }
        if is_table_rule(trimmed) || is_horizontal_rule(trimmed) {
            out.push('\n');
            continue;
        }
        let mut content = trimmed;
        // Block quotes may nest.
        while let Some(rest) = content.strip_prefix('>') {
            content = rest.trim_start();
        }
        // ATX headings.
        content = content.trim_start_matches('#').trim_start();
        // Bullets and ordered list markers.
        for marker in ["- ", "* ", "+ "] {
            if let Some(rest) = content.strip_prefix(marker) {
                content = rest;
                break;
            }
        }
        if let Some((number, rest)) = ordered_marker(content) {
            if number {
                content = rest.trim_start();
            }
        }
        if content.is_empty() {
            out.push('\n');
        } else {
            out.push_str(content);
            out.push('\n');
        }
    }
    // Fence markers are structural; remove the emphasis/table characters that
    // remain once the content is preserved.
    out.replace(['*', '_', '~', '`', '|'], " ")
}

fn ordered_marker(content: &str) -> Option<(bool, &str)> {
    let digits = content
        .char_indices()
        .take_while(|(_, ch)| ch.is_ascii_digit())
        .count();
    if digits == 0 {
        return None;
    }
    let rest = &content[digits..];
    if let Some(rest) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
        Some((true, rest))
    } else {
        None
    }
}

fn is_horizontal_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|ch| !ch.is_whitespace()).collect();
    compact.len() >= 3
        && compact
            .chars()
            .all(|ch| matches!(ch, '-' | '*' | '_' | '='))
}

fn is_table_rule(line: &str) -> bool {
    line.contains('|')
        && line
            .chars()
            .all(|ch| matches!(ch, '|' | '-' | ':' | ' ' | '\t'))
}

fn decode_entities(input: &str) -> String {
    input
        .replace("&nbsp;", " ")
        .replace("&amp;", " and ")
        .replace("&lt;", " less than ")
        .replace("&gt;", " greater than ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&mdash;", " - ")
        .replace("&ndash;", " - ")
}

fn apply_dictionary(input: &str, dictionary: &[Pronunciation]) -> String {
    let mut text = input.to_string();
    for entry in dictionary {
        let from = entry.from.trim();
        let to = entry.to.trim();
        if from.is_empty() {
            continue;
        }
        let boundary = from.chars().all(|ch| ch.is_alphanumeric() || ch == ' ');
        let pattern = if boundary {
            format!(r"(?i)\b{}\b", regex::escape(from))
        } else {
            format!("(?i){}", regex::escape(from))
        };
        let Ok(regex) = Regex::new(&pattern) else {
            continue;
        };
        text = regex
            .replace_all(&text, |_: &Captures<'_>| to.to_string())
            .into_owned();
    }
    text
}

fn magnitude(word: &str) -> Option<u64> {
    match word.to_ascii_lowercase().as_str() {
        "k" | "thousand" => Some(1_000),
        "m" | "million" => Some(1_000_000),
        "b" | "bn" | "billion" => Some(1_000_000_000),
        "trillion" => Some(1_000_000_000_000),
        _ => None,
    }
}

fn parse_number(raw: &str) -> Option<(u64, String)> {
    let clean = raw.replace(',', "");
    match clean.split_once('.') {
        Some((whole, fraction)) => {
            let whole = whole.parse::<u64>().ok()?;
            Some((whole, fraction.to_string()))
        }
        None => Some((clean.parse::<u64>().ok()?, String::new())),
    }
}

fn verbalize_currency(captures: &Captures<'_>) -> String {
    let symbol = captures.get(1).map_or("", |m| m.as_str());
    let raw = captures.get(2).map_or("", |m| m.as_str());
    let unit = captures.get(3).map_or("", |m| m.as_str());
    let Some((whole, fraction)) = parse_number(raw) else {
        return captures
            .get(0)
            .map_or(String::new(), |m| m.as_str().to_string());
    };
    let amount = verbalize_parsed(whole, &fraction, unit);
    let currency = match symbol {
        "$" => "dollar",
        "£" => "pound",
        "€" => "euro",
        "¥" => "yen",
        _ => "",
    };
    if currency.is_empty() {
        return amount;
    }
    let plural = whole != 1 || !fraction.is_empty() || !unit.is_empty();
    format!(
        "{amount} {currency}{}",
        if plural && currency != "yen" { "s" } else { "" }
    )
}

fn verbalize_percent(captures: &Captures<'_>) -> String {
    let raw = captures.get(1).map_or("", |m| m.as_str());
    let unit = captures.get(2).map_or("", |m| m.as_str());
    match parse_number(raw) {
        Some((whole, fraction)) => {
            format!("{} percent", verbalize_parsed(whole, &fraction, unit))
        }
        None => captures
            .get(0)
            .map_or(String::new(), |m| m.as_str().to_string()),
    }
}

fn verbalize_ordinal(captures: &Captures<'_>) -> String {
    let raw = captures.get(1).map_or("", |m| m.as_str());
    let Ok(number) = raw.replace(',', "").parse::<u64>() else {
        return captures
            .get(0)
            .map_or(String::new(), |m| m.as_str().to_string());
    };
    ordinal_words(number).unwrap_or_else(|| format!("{number}"))
}

fn verbalize_number(captures: &Captures<'_>) -> String {
    let raw = captures.get(1).map_or("", |m| m.as_str());
    let unit = captures.get(2).map_or("", |m| m.as_str());
    if unit.is_empty()
        && !raw.contains(',')
        && !raw.contains('.')
        && raw.len() > 1
        && raw.starts_with('0')
    {
        return digits_words(raw);
    }
    match parse_number(raw) {
        Some((whole, fraction)) => verbalize_parsed(whole, &fraction, unit),
        None => captures
            .get(0)
            .map_or(String::new(), |m| m.as_str().to_string()),
    }
}

fn verbalize_parsed(whole: u64, fraction: &str, unit: &str) -> String {
    let multiplier = magnitude(unit).unwrap_or(1);
    let mut words = if whole.to_string().len() > 1
        && whole.to_string().starts_with('0')
        && unit.is_empty()
        && fraction.is_empty()
    {
        digits_words(&whole.to_string())
    } else {
        number_words(whole)
    };
    if !fraction.is_empty() {
        words.push_str(" point");
        for digit in fraction.chars() {
            words.push(' ');
            words.push_str(digit_word(digit));
        }
    }
    if !unit.is_empty() && multiplier > 1 {
        // `$50M` reads "fifty million", not "fifty million thousand".
        let magnitude_word = match magnitude(unit).unwrap_or(1) {
            1_000 => "thousand",
            1_000_000 => "million",
            1_000_000_000 => "billion",
            1_000_000_000_000 => "trillion",
            _ => "",
        };
        if !magnitude_word.is_empty() {
            words.push(' ');
            words.push_str(magnitude_word);
        }
    }
    words
}

fn digit_word(digit: char) -> &'static str {
    match digit {
        '0' => "zero",
        '1' => "one",
        '2' => "two",
        '3' => "three",
        '4' => "four",
        '5' => "five",
        '6' => "six",
        '7' => "seven",
        '8' => "eight",
        '9' => "nine",
        _ => "",
    }
}

fn digits_words(raw: &str) -> String {
    raw.chars()
        .map(digit_word)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Number to English words. Supports the full practical range for narration.
pub fn number_words(number: u64) -> String {
    if number == 0 {
        return "zero".to_string();
    }
    const SCALES: [(u64, &str); 5] = [
        (1_000_000_000_000, "trillion"),
        (1_000_000_000, "billion"),
        (1_000_000, "million"),
        (1_000, "thousand"),
        (1, ""),
    ];
    let mut left = number;
    let mut parts = Vec::new();
    for (scale, label) in SCALES {
        let count = left / scale;
        if count == 0 {
            continue;
        }
        left %= scale;
        let words = under_thousand(count as u32);
        if label.is_empty() {
            parts.push(words);
        } else {
            parts.push(format!("{words} {label}"));
        }
    }
    parts.join(" ")
}

fn under_thousand(number: u32) -> String {
    const ONES: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    if number < 20 {
        return ONES[number as usize].to_string();
    }
    if number < 100 {
        let ten = (number / 10) as usize;
        let one = (number % 10) as usize;
        return if one == 0 {
            TENS[ten].to_string()
        } else {
            format!("{} {}", TENS[ten], ONES[one])
        };
    }
    let hundreds = (number / 100) as usize;
    let remainder = number % 100;
    if remainder == 0 {
        format!("{} hundred", ONES[hundreds])
    } else {
        format!("{} hundred {}", ONES[hundreds], under_thousand(remainder))
    }
}

/// Ordinal words for a number. `None` beyond the practical ordinal range.
pub fn ordinal_words(number: u64) -> Option<String> {
    if number > 1_000_000 {
        return None;
    }
    let cardinal = number_words(number);
    if number < 20 {
        let word = match number {
            0 => "zeroth",
            1 => "first",
            2 => "second",
            3 => "third",
            4 => "fourth",
            5 => "fifth",
            6 => "sixth",
            7 => "seventh",
            8 => "eighth",
            9 => "ninth",
            10 => "tenth",
            11 => "eleventh",
            12 => "twelfth",
            13 => "thirteenth",
            14 => "fourteenth",
            15 => "fifteenth",
            16 => "sixteenth",
            17 => "seventeenth",
            18 => "eighteenth",
            19 => "nineteenth",
            _ => "zeroth",
        };
        return Some(word.to_string());
    }
    // Replace the final word of the cardinal with its ordinal form.
    if number.is_multiple_of(100) {
        return Some(format!("{cardinal}th"));
    }
    if number.is_multiple_of(10) {
        return Some(format!("{}ieth", cardinal.trim_end_matches('y')));
    }
    let mut words: Vec<&str> = cardinal.split_whitespace().collect();
    let last = words.pop()?;
    let replacement = match last.trim_end_matches(',') {
        "one" => "first",
        "two" => "second",
        "three" => "third",
        "four" => "fourth",
        "five" => "fifth",
        "six" => "sixth",
        "seven" => "seventh",
        "eight" => "eighth",
        "nine" => "ninth",
        "ten" => "tenth",
        "eleven" => "eleventh",
        "twelve" => "twelfth",
        _ if last.ends_with("y") => {
            let stem = last.trim_end_matches('y');
            words.push(stem);
            "ieth"
        }
        _ => "th",
    };
    words.push(replacement);
    Some(words.join(" "))
}

fn replace_symbols(input: &str) -> String {
    let mut text = input.to_string();
    // Order matters for `and/or`, which reads better than "and slash or".
    text = text.replace("and/or", "or");
    for (from, to) in [
        ("&", " and "),
        ("@", " at "),
        ("+", " plus "),
        ("=", " equals "),
        ("×", " times "),
        ("÷", " divided by "),
        ("°", " degrees "),
        ("→", " to "),
        ("©", " copyright "),
        ("®", " registered "),
        ("™", " trademark "),
        ("§", " section "),
        ("№", " number "),
    ] {
        text = text.replace(from, to);
    }
    // Hashtags and issue numbers: `#12` reads as "number twelve"; a bare
    // hashtag is simply markup.
    let hash = Regex::new(r"#\s*([0-9]+)");
    if let Ok(hash) = hash {
        text = hash.replace_all(&text, "number $1").into_owned();
    }
    text.replace('#', " ")
}

fn clean_unicode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_newlines = 0usize;
    for ch in input.chars() {
        if ch == '\n' {
            last_newlines += 1;
            if last_newlines <= 2 {
                out.push('\n');
            }
            continue;
        }
        if ch != '\n' {
            last_newlines = 0;
        }
        let mapped = match ch {
            '“' | '”' | '«' | '»' => '"',
            '‘' | '’' | '‚' => '\'',
            '—' | '–' | '−' => '-',
            '…' => '.',
            '•' | '·' | '●' => '.',
            '\u{00a0}' | '\u{2007}' | '\u{202f}' => ' ',
            c if c.is_control() => ' ',
            c if c.is_alphabetic() || c.is_ascii_digit() => c,
            c if matches!(
                c,
                '.' | ',' | '!' | '?' | ';' | ':' | '\'' | '"' | '(' | ')' | '-' | '[' | ']' | '/'
            ) =>
            {
                c
            }
            c if c.is_whitespace() => ' ',
            _ => ' ',
        };
        out.push(mapped);
    }
    out
}

fn cadence_punctuation(input: &str) -> String {
    // Runs of punctuation are read as stutters; one mark carries the cadence.
    let mut text = input.to_string();
    for (pattern, replacement) in [
        (r"\s+([,.;:!?])", "$1"),
        (r"([,;:])\s*", "$1 "),
        (r"([!?])\1+", "$1"),
        (r"\.{3,}", "."),
        (r"([,;:])([,;:])+", "$1"),
        (r"!([,;:])", "!"),
        (r"\?([,;:])", "?"),
    ] {
        if let Ok(regex) = Regex::new(pattern) {
            text = regex.replace_all(&text, replacement).into_owned();
        }
    }
    // Collapse spaces but keep the paragraph structure intact.
    let mut out = String::with_capacity(text.len());
    let mut previous_space = false;
    for ch in text.chars() {
        if ch == '\n' {
            if out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            previous_space = true;
        } else if ch.is_whitespace() {
            if !previous_space {
                out.push(' ');
                previous_space = true;
            }
        } else {
            out.push(ch);
            previous_space = false;
        }
    }
    // Trim whitespace at the start/end of every line.
    out.lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(input: &str) -> String {
        sanitize(input, &[])
    }

    #[test]
    fn money_and_magnitudes_are_fully_verbalised() {
        assert_eq!(said("$50M"), "fifty million dollars");
        assert_eq!(said("$1"), "one dollar");
        assert_eq!(said("$1.5B"), "one point five billion dollars");
        assert_eq!(said("£20"), "twenty pounds");
        assert_eq!(said("25%"), "twenty five percent");
    }

    #[test]
    fn markdown_markup_and_links_leave_only_the_words() {
        let input = "# A **bold** start\n\nRead [this story](https://example.com) with `care`.\n\n```\nlet x = 1;\n```\n\n- One\n- Two";
        let text = said(input);
        assert!(text.contains("A bold start"));
        assert!(text.contains("this story"));
        assert!(text.contains("care"));
        assert!(!text.contains("example.com"));
        assert!(!text.contains("**"));
        assert!(!text.contains("let x"));
        assert!(text.contains("One"));
        assert!(text.contains("Two"));
    }

    #[test]
    fn emoji_and_typographic_symbols_are_removed_or_mapped() {
        let text = said("Hello 👋 world — “quoted” and ™.");
        assert!(text.contains("Hello"));
        assert!(text.contains("\"quoted\""));
        assert!(!text.contains('👋'));
        assert!(!text.contains('™'));
        assert!(text.contains("trademark"));
    }

    #[test]
    fn numbers_are_words_and_ordinals_are_spoken() {
        assert_eq!(
            said("There are 1,250 people on the 3rd floor."),
            "There are one thousand two hundred fifty people on the third floor."
        );
        assert_eq!(said("The code is 007."), "The code is zero zero seven.");
    }

    #[test]
    fn pronunciation_dictionary_is_case_insensitive_and_whole_word() {
        let dictionary = vec![Pronunciation {
            from: "Kokoro".into(),
            to: "ko ko ro".into(),
        }];
        let text = sanitize("Kokoro and Kokoro-chan, not Tokoro.", &dictionary);
        assert!(text.starts_with("ko ko ro and"));
        assert!(text.contains("Tokoro"));
    }

    #[test]
    fn paragraphs_and_long_pause_markers_survive() {
        let text = said("One.\n\n[long pause]\n\nTwo.");
        assert!(text.contains("\n\n[long pause]\n\n"), "{text:?}");
        assert!(text.contains("One"));
        assert!(text.contains("Two"));
    }
}
