//! SubRip output: formatting and safe writing.
//!
//! Cues are held in integer milliseconds throughout the pipeline, so no
//! floating-point rounding can accumulate into the printed timestamps.

use std::fs;
use std::path::Path;

use crate::error::{AppError, Result};
use crate::paths;

/// One subtitle cue, in milliseconds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

/// `HH:MM:SS,mmm` — note the comma, which SubRip requires.
pub fn format_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

/// Renders cues as a complete SRT document.
///
/// Cues with empty text or a non-positive interval are dropped rather than
/// written as malformed blocks, and numbering is assigned after that filtering
/// so it always starts at 1 and has no gaps.
pub fn render(cues: &[Cue]) -> String {
    let mut out = String::new();
    let mut number = 0usize;
    for cue in cues {
        let text = cue.text.trim();
        if text.is_empty() || cue.end_ms <= cue.start_ms {
            continue;
        }
        number += 1;
        out.push_str(&number.to_string());
        out.push('\n');
        out.push_str(&format_timestamp(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&format_timestamp(cue.end_ms));
        out.push('\n');
        out.push_str(text);
        out.push_str("\n\n");
    }
    out
}

/// Writes `cues` to `path` through a temporary file, so a failed write never
/// leaves a half-finished `.srt` behind.
pub fn write(path: &Path, cues: &[Cue]) -> Result<()> {
    let document = render(cues);
    if document.trim().is_empty() {
        return Err(AppError::msg(
            "No captions could be produced, so no subtitle file was written.",
        ));
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| AppError::io("create the subtitle folder", parent, e))?;
        }
    }
    let temp = Path::new(&format!("{}.partial", path.display())).to_path_buf();
    if let Err(e) = fs::write(&temp, document.as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("write the subtitle file", &temp, e));
    }
    if let Err(e) = paths::replace_file(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("move the subtitle into place", path, e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_use_a_comma_and_pad_every_field() {
        assert_eq!(format_timestamp(0), "00:00:00,000");
        assert_eq!(format_timestamp(500), "00:00:00,500");
        assert_eq!(format_timestamp(1_250), "00:00:01,250");
        assert_eq!(format_timestamp(83_456), "00:01:23,456");
        assert_eq!(format_timestamp(4_325_010), "01:12:05,010");
        // Beyond an hour the hour field keeps growing rather than wrapping.
        assert_eq!(format_timestamp(36_000_000), "10:00:00,000");
    }

    #[test]
    fn document_has_sequential_numbers_and_blank_lines() {
        let cues = vec![
            Cue {
                start_ms: 0,
                end_ms: 500,
                text: "Hello there.".into(),
            },
            Cue {
                start_ms: 500,
                end_ms: 1_100,
                text: "How are you?".into(),
            },
        ];
        let text = render(&cues);
        assert_eq!(
            text,
            "1\n00:00:00,000 --> 00:00:00,500\nHello there.\n\n\
             2\n00:00:00,500 --> 00:00:01,100\nHow are you?\n\n"
        );
    }

    #[test]
    fn unicode_text_survives_rendering() {
        let cues = vec![Cue {
            start_ms: 0,
            end_ms: 900,
            text: "MIL’s café — 28F".into(),
        }];
        let text = render(&cues);
        assert!(text.contains("MIL’s café — 28F"), "{text}");
    }

    #[test]
    fn empty_and_malformed_cues_are_dropped_and_numbering_stays_dense() {
        let cues = vec![
            Cue {
                start_ms: 0,
                end_ms: 100,
                text: "   ".into(),
            },
            Cue {
                start_ms: 200,
                end_ms: 200,
                text: "zero length".into(),
            },
            Cue {
                start_ms: 300,
                end_ms: 900,
                text: "kept".into(),
            },
        ];
        let text = render(&cues);
        assert!(text.starts_with("1\n00:00:00,300"), "{text}");
        assert!(!text.contains("kept\n\n2"), "{text}");
        assert_eq!(text.matches(" --> ").count(), 1, "{text}");
    }

    #[test]
    fn no_cues_renders_nothing() {
        assert_eq!(render(&[]), "");
    }

    #[test]
    fn writing_is_atomic_and_leaves_no_partial_file() {
        let dir = std::env::temp_dir().join(format!("bdtts-srt-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("story.srt");
        let cues = vec![Cue {
            start_ms: 0,
            end_ms: 400,
            text: "Hi.".into(),
        }];
        write(&path, &cues).expect("write srt");
        let body = fs::read_to_string(&path).expect("read srt");
        assert!(body.starts_with("1\n00:00:00,000 --> 00:00:00,400\nHi."));
        assert!(!dir.join("story.srt.partial").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn writing_no_cues_is_an_error_not_an_empty_file() {
        let dir = std::env::temp_dir().join(format!("bdtts-srt-empty-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("empty.srt");
        assert!(write(&path, &[]).is_err());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(dir);
    }
}
