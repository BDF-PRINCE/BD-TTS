//! Turns a Reddit post body into plain text worth speaking.
//!
//! Every step is a toggle in the import panel; the defaults do all of them.
//! Nothing here allocates per character beyond the strings it returns, and no
//! step can panic on any input.

/// Which cleaning steps to run. All on by default.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CleanOptions {
    pub entities: bool,
    pub zero_width: bool,
    /// Markdown links keep their readable text.
    pub links: bool,
    /// Bare URLs, including tracking links, are removed entirely.
    pub urls: bool,
    pub emphasis: bool,
    pub markers: bool,
    pub punctuation: bool,
    pub blank_lines: bool,
    /// Reddit's own navigation, voting and promotion lines.
    pub noise: bool,
    /// Pictographic emoji and their modifiers.
    pub emoji: bool,
}

impl Default for CleanOptions {
    fn default() -> Self {
        Self {
            entities: true,
            zero_width: true,
            links: true,
            urls: true,
            emphasis: true,
            markers: true,
            punctuation: true,
            blank_lines: true,
            noise: true,
            emoji: true,
        }
    }
}

/// Cleans `body`, optionally with the title as the first line.
pub fn clean(body: &str, title: &str, include_title: bool, options: &CleanOptions) -> String {
    let mut text = body.replace("\r\n", "\n").replace('\r', "\n");
    if options.entities {
        text = decode_entities(&text);
    }
    if options.zero_width {
        text.retain(|c| !is_zero_width(c));
    }
    if options.noise {
        text = strip_reddit_noise(&text);
    }
    if options.links {
        text = links_to_text(&text);
    }
    if options.urls {
        text = strip_urls(&text);
    }
    if options.emphasis {
        text = strip_emphasis(&text);
    }
    if options.markers {
        text = strip_markers(&text);
    }
    if options.punctuation {
        text = straight_punctuation(&text);
    }
    if options.emoji {
        text = strip_emoji(&text);
    }
    if options.blank_lines {
        text = collapse_blank_lines(&text);
    }
    let body = tidy(&text);
    if !include_title {
        return body;
    }
    let title = tidy(&title.replace(['\r', '\n'], " "));
    if title.is_empty() {
        body
    } else if body.is_empty() {
        title
    } else {
        format!("{title}\n\n{body}")
    }
}

fn is_zero_width(c: char) -> bool {
    matches!(
        c,
        '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{200e}' | '\u{200f}' | '\u{2060}' | '\u{feff}'
    )
}

/// Drops the lines Reddit's own chrome adds around a post or comment thread:
/// "[link]", "submitted by …", "load more comments", voting labels and the
/// one-word navigation rows. Only whole lines that are clearly interface text
/// are removed, so prose that happens to contain the word "share" survives.
pub fn strip_reddit_noise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push('\n');
            continue;
        }
        if is_reddit_noise(trimmed) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn is_reddit_noise(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let exact = matches!(
        lower.as_str(),
        "[link]"
            | "[comments]"
            | "[deleted]"
            | "[removed]"
            | "score hidden"
            | "continue this thread"
            | "load more comments"
            | "more replies"
            | "single comment thread"
            | "sort by:"
            | "promoted"
            | "sponsored"
            | "join"
            | "joined"
            | "share"
            | "save"
            | "report"
            | "reply"
            | "award"
            | "upvote"
            | "downvote"
    );
    if exact {
        return true;
    }
    if lower.starts_with("submitted by ")
        || lower.starts_with("view discussions in ")
        || lower.starts_with("i am a bot")
        || lower.starts_with("beep, boop")
        || lower.contains("this action was performed automatically")
        || lower.contains("please contact the moderators")
        || lower.contains("reddit inc. all rights reserved")
    {
        return true;
    }
    if (lower.starts_with("r/") && lower.ends_with(" icon"))
        || (lower.starts_with("u/") && lower.ends_with(" avatar"))
        || (lower.starts_with("level ") && lower.ends_with(" comment"))
    {
        return true;
    }
    navigation_only(&lower)
}

/// A row made only of Reddit's own labels, such as `Best · Top · New`.
fn navigation_only(lower: &str) -> bool {
    const WORDS: [&str; 19] = [
        "best",
        "top",
        "new",
        "old",
        "controversial",
        "q&a",
        "live",
        "share",
        "save",
        "report",
        "reply",
        "award",
        "upvote",
        "downvote",
        "join",
        "joined",
        "comments",
        "related",
        "more",
    ];
    let parts: Vec<&str> = lower
        .split(['\u{b7}', '|', '\u{2022}'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    parts.len() >= 2 && parts.iter().all(|part| WORDS.contains(part))
}

/// Removes `http://`, `https://`, `www.` and `<https://…>` tokens entirely.
/// Markdown links are already reduced to their text by [`links_to_text`], so
/// this only catches the URLs that would otherwise be read aloud.
pub fn strip_urls(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '<' && starts_url(&chars, index + 1) {
            let mut end = index + 1;
            while end < chars.len() && chars[end] != '>' {
                end += 1;
            }
            index = (end + 1).min(chars.len());
            continue;
        }
        if starts_url(&chars, index) {
            while index < chars.len()
                && !chars[index].is_whitespace()
                && !matches!(chars[index], ')' | ']' | '}' | '>' | '"' | '\'')
            {
                index += 1;
            }
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    tidy_inline_spaces(&out)
}

fn starts_url(chars: &[char], at: usize) -> bool {
    let rest: String = chars[at.min(chars.len())..].iter().take(8).collect();
    let lower = rest.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("www.")
}

/// Removes emoji pictographs, variation selectors, skin-tone modifiers and the
/// zero-width joiner that glues them together. Ordinary punctuation, quotes and
/// mathematical symbols are left alone.
pub fn strip_emoji(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_emoji(c) {
            continue;
        }
        out.push(c);
    }
    tidy_inline_spaces(&out)
}

fn is_emoji(c: char) -> bool {
    matches!(
        c as u32,
        0x1F000..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x2B00..=0x2BFF
            | 0xFE00..=0xFE0F
            | 0x200D
            | 0x2122
            | 0x2139
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
    )
}

/// Removes `u/name` and `/u/name` mentions, used when the reader asked for the
/// usernames to disappear from the narration as well as the labels.
pub fn strip_usernames(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let slash_u = chars[index] == '/'
            && chars.get(index + 1) == Some(&'u')
            && chars.get(index + 2) == Some(&'/')
            && is_boundary(chars.get(index.wrapping_sub(1)).copied());
        let bare_u = chars[index] == 'u'
            && chars.get(index + 1) == Some(&'/')
            && is_boundary(chars.get(index.wrapping_sub(1)).copied());
        if slash_u || bare_u {
            let name_start = if slash_u { index + 3 } else { index + 2 };
            let mut end = name_start;
            while end < chars.len()
                && (chars[end].is_ascii_alphanumeric() || chars[end] == '_' || chars[end] == '-')
            {
                end += 1;
            }
            if end > name_start {
                index = end;
                continue;
            }
        }
        out.push(chars[index]);
        index += 1;
    }
    tidy_inline_spaces(&out)
}

fn is_boundary(c: Option<char>) -> bool {
    c.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '"' | '\'' | ',' | ';' | ':'))
}

/// Collapses runs of spaces and the space left in front of punctuation, while
/// keeping every line break (paragraph structure is the TTS engine's cue).
fn tidy_inline_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c == ' ' || c == '\t' {
            space = true;
            continue;
        }
        if c == '\n' {
            while out.ends_with(' ') {
                out.pop();
            }
            out.push('\n');
            space = false;
            continue;
        }
        if space
            && !out.is_empty()
            && !out.ends_with('\n')
            && !matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']')
        {
            out.push(' ');
        }
        space = false;
        out.push(c);
    }
    out
}

/// Replaces the handful of HTML entities that actually appear in post bodies.
pub fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index..];
        // Bounded by characters, not bytes: a slice inside a multi-byte
        // character would panic.
        let limit = after
            .char_indices()
            .nth(12)
            .map(|(at, _)| at)
            .unwrap_or(after.len());
        let entity = after[..limit].find(';').map(|end| (&after[1..end], end));
        match entity.and_then(|(name, end)| entity_char(name).map(|c| (c, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity_char(name: &str) -> Option<char> {
    let named = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            return char::from_u32(code).filter(|c| !c.is_control());
        }
    };
    Some(named)
}

/// `[text](url)` becomes `text`, and `![alt](url)` becomes `alt`.
pub fn links_to_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let start = if chars[index] == '!' && chars.get(index + 1) == Some(&'[') {
            index + 1
        } else if chars[index] == '[' {
            index
        } else {
            out.push(chars[index]);
            index += 1;
            continue;
        };
        let Some(close) = (start + 1..chars.len()).find(|&i| chars[i] == ']') else {
            out.push(chars[index]);
            index += 1;
            continue;
        };
        if chars.get(close + 1) != Some(&'(') {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        let Some(end) = (close + 2..chars.len()).find(|&i| chars[i] == ')') else {
            out.push(chars[index]);
            index += 1;
            continue;
        };
        out.extend(&chars[start + 1..close]);
        index = end + 1;
    }
    out
}

/// Drops `*`, `~` and backticks everywhere, and `_` only where it is used as
/// emphasis, so `snake_case_names` survive intact.
pub fn strip_emphasis(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (index, &c) in chars.iter().enumerate() {
        match c {
            '*' | '~' | '`' => {}
            '_' => {
                let before = index.checked_sub(1).and_then(|i| chars.get(i)).copied();
                let after = chars.get(index + 1).copied();
                let opens = before.is_none_or(|b| b.is_whitespace() || b.is_ascii_punctuation())
                    && after.is_some_and(|a| !a.is_whitespace());
                let closes = after.is_none_or(|a| a.is_whitespace() || a.is_ascii_punctuation())
                    && before.is_some_and(|b| !b.is_whitespace());
                if !(opens || closes) {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// Removes quote markers, heading hashes, list bullets and horizontal rules.
pub fn strip_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let trimmed = line.trim_start();
        let bare: String = trimmed
            .chars()
            .filter(|c| !matches!(c, '-' | '*' | '_' | ' ' | '='))
            .collect();
        if trimmed.len() >= 3 && bare.is_empty() {
            // A horizontal rule, not content.
            out.push('\n');
            continue;
        }
        let mut rest = trimmed;
        loop {
            let marker = rest.strip_prefix('>').map(str::trim_start);
            let marker = marker
                .or_else(|| rest.strip_prefix("- "))
                .or_else(|| rest.strip_prefix("* "))
                .or_else(|| rest.strip_prefix("+ "))
                .or_else(|| rest.strip_prefix("\u{2022} "))
                .or_else(|| heading(rest))
                .or_else(|| ordered(rest));
            match marker {
                Some(next) if next.len() < rest.len() => rest = next,
                _ => break,
            }
        }
        let indent = &line[..line.len() - trimmed.len()];
        out.push_str(indent);
        out.push_str(rest.trim_end());
        out.push('\n');
    }
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

fn heading(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line[hashes..].strip_prefix(' ')?;
    Some(rest.trim_start())
}

fn ordered(line: &str) -> Option<&str> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest
        .strip_prefix(". ")
        .or_else(|| rest.strip_prefix(") "))?;
    Some(rest)
}

/// Curly quotes and dashes become the plain characters a TTS voice reads best.
pub fn straight_punctuation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{2032}' => out.push('\''),
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{2033}' => out.push('"'),
            '\u{2014}' => out.push_str(" - "),
            '\u{2013}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            _ => out.push(c),
        }
    }
    out
}

/// At most one blank line in a row, with no blank lines at either end.
pub fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            continue;
        }
        if !out.is_empty() {
            let gap = if blank > 0 { "\n\n" } else { "\n" };
            out.push_str(gap);
        }
        out.push_str(line);
        blank = 0;
    }
    out
}

/// Trims each line and the whole string.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect::<Vec<_>>();
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> CleanOptions {
        CleanOptions::default()
    }

    #[test]
    fn entities_are_decoded_once() {
        assert_eq!(
            decode_entities("a &amp; b &lt;c&gt; &#65;&#x42;"),
            "a & b <c> AB"
        );
        // An unknown entity is left alone rather than swallowed.
        assert_eq!(decode_entities("&bogus; and &"), "&bogus; and &");
    }

    #[test]
    fn markdown_links_keep_their_text() {
        assert_eq!(
            links_to_text("see [the post](https://x.test/a) and ![a cat](c.png)"),
            "see the post and a cat"
        );
        assert_eq!(
            links_to_text("an [unclosed bracket"),
            "an [unclosed bracket"
        );
    }

    #[test]
    fn emphasis_goes_but_snake_case_stays() {
        assert_eq!(
            strip_emphasis("**bold** and *it* and _also_ and ~~no~~ and `code`"),
            "bold and it and also and no and code"
        );
        assert_eq!(
            strip_emphasis("call snake_case_name here"),
            "call snake_case_name here"
        );
    }

    #[test]
    fn markers_are_stripped_from_every_line() {
        let input = "# Title\n> quoted\n- one\n* two\n1. three\n---\nplain";
        assert_eq!(
            strip_markers(input),
            "Title\nquoted\none\ntwo\nthree\n\nplain"
        );
    }

    #[test]
    fn punctuation_is_straightened() {
        assert_eq!(
            straight_punctuation("\u{201c}Hi\u{201d} \u{2014} ok\u{2026}"),
            "\"Hi\"  -  ok..."
        );
    }

    #[test]
    fn the_whole_pipeline_produces_speakable_text() {
        let body = "\u{200b}# Heading\n\n\n\nA &amp; B with **bold** words\n\n\n> a quote  \n";
        let text = clean(body, "Post title", true, &all());
        assert_eq!(
            text,
            "Post title\n\nHeading\n\nA & B with bold words\n\na quote"
        );
    }

    #[test]
    fn every_toggle_can_be_turned_off() {
        let off = CleanOptions {
            entities: false,
            zero_width: false,
            links: false,
            urls: false,
            emphasis: false,
            markers: false,
            punctuation: false,
            blank_lines: false,
            noise: false,
            emoji: false,
        };
        let body = "&amp; **x**\n\n\n";
        assert_eq!(clean(body, "t", false, &off), "&amp; **x**");
    }

    #[test]
    fn reddit_interface_lines_are_dropped_but_prose_is_not() {
        let body = "[link]\nsubmitted by /u/reader\nBest \u{b7} Top \u{b7} New\n\
                    A real sentence about sharing a book.\nload more comments\n\
                    r/books icon\nThe end.";
        assert_eq!(
            strip_reddit_noise(body),
            "A real sentence about sharing a book.\nThe end.\n"
        );
    }

    #[test]
    fn bare_and_angle_urls_disappear() {
        assert_eq!(
            strip_urls("Read <https://reddit.com/r/books> and https://x.test/a?utm=1 now."),
            "Read and now."
        );
        assert_eq!(
            strip_urls("see www.example.com, then text"),
            "see then text"
        );
    }

    #[test]
    fn emoji_and_their_modifiers_go_without_eating_text() {
        assert_eq!(
            strip_emoji("Great \u{1f600} book \u{1f44d}\u{1f3fd}!"),
            "Great book!"
        );
        // Emoji removal does not straighten typographic punctuation; that is a
        // separate stage with its own toggle.
        assert_eq!(
            strip_emoji("A \u{201c}quoted\u{201d} line"),
            "A \u{201c}quoted\u{201d} line"
        );
    }

    #[test]
    fn username_mentions_are_removed_when_asked() {
        assert_eq!(
            strip_usernames("Ask u/reader or /u/writer, not u_named."),
            "Ask or, not u_named."
        );
    }
}
