//! Subtitle container formats: SRT, WebVTT and ASS.
//!
//! All three are rendered from the same integer-millisecond cues, so switching
//! format never changes the timing.

use std::fs;
use std::path::Path;

use crate::error::{AppError, Result};
use crate::paths;

use super::srt::{format_timestamp, Cue};

/// Styling for the `.ass` deliverable. The defaults reproduce the classic
/// clean caption look; the Captions page exposes every field that matters to a
/// YouTube upload.
#[derive(Clone, Debug, PartialEq)]
pub struct AssStyle {
    pub font_name: String,
    pub font_size: u32,
    pub primary: [u8; 3],
    pub outline: [u8; 3],
    pub back: [u8; 3],
    pub back_alpha: u8,
    pub bold: bool,
    pub italic: bool,
    pub all_caps: bool,
    pub outline_width: f32,
    pub shadow: f32,
    /// ASS numpad alignment: 2 is bottom centre, 8 is top centre.
    pub alignment: u8,
    pub margin_v: u16,
}

impl Default for AssStyle {
    fn default() -> Self {
        Self {
            font_name: "Inter".to_string(),
            font_size: 52,
            primary: [255, 255, 255],
            outline: [0, 0, 0],
            back: [0, 0, 0],
            back_alpha: 0x80,
            bold: false,
            italic: false,
            all_caps: false,
            outline_width: 2.0,
            shadow: 0.0,
            alignment: 2,
            margin_v: 10,
        }
    }
}

impl AssStyle {
    /// A safe default for dense YouTube captions: larger type, a stronger
    /// outline and more distance from the player controls.
    pub fn youtube() -> Self {
        Self {
            font_size: 48,
            outline_width: 3.0,
            shadow: 1.0,
            margin_v: 36,
            ..Self::default()
        }
    }

    pub fn clamp(&mut self) {
        self.font_name = self.font_name.trim().replace(',', " ");
        if self.font_name.is_empty() {
            self.font_name = "Inter".to_string();
        }
        self.font_size = self.font_size.clamp(20, 96);
        self.outline_width = if self.outline_width.is_finite() {
            self.outline_width.clamp(0.0, 8.0)
        } else {
            2.0
        };
        self.shadow = if self.shadow.is_finite() {
            self.shadow.clamp(0.0, 6.0)
        } else {
            0.0
        };
        self.alignment = match self.alignment {
            1..=9 => self.alignment,
            _ => 2,
        };
        self.margin_v = self.margin_v.min(400);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaptionFormat {
    #[default]
    Srt,
    Vtt,
    Ass,
}

impl CaptionFormat {
    pub const ALL: [CaptionFormat; 3] =
        [CaptionFormat::Srt, CaptionFormat::Vtt, CaptionFormat::Ass];

    pub fn label(self) -> &'static str {
        match self {
            CaptionFormat::Srt => "SRT",
            CaptionFormat::Vtt => "VTT",
            CaptionFormat::Ass => "ASS",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            CaptionFormat::Srt => "srt",
            CaptionFormat::Vtt => "vtt",
            CaptionFormat::Ass => "ass",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|format| *format == self)
            .unwrap_or(0)
    }
}

/// Renders a complete document for the chosen format.
pub fn render(format: CaptionFormat, cues: &[Cue]) -> String {
    render_styled(format, cues, &AssStyle::default())
}

/// Renders with a chosen ASS style. SRT and VTT are unaffected by ASS-only
/// styling; their timing and text remain identical.
pub fn render_styled(format: CaptionFormat, cues: &[Cue], style: &AssStyle) -> String {
    match format {
        CaptionFormat::Srt => super::srt::render(cues),
        CaptionFormat::Vtt => render_vtt(cues),
        CaptionFormat::Ass => render_ass(cues, style),
    }
}

/// Writes `cues` atomically. An empty document is an error, not an empty file.
pub fn write(path: &Path, format: CaptionFormat, cues: &[Cue]) -> Result<()> {
    write_styled(path, format, cues, &AssStyle::default())
}

/// Writes with a chosen ASS style, atomically.
pub fn write_styled(
    path: &Path,
    format: CaptionFormat,
    cues: &[Cue],
    style: &AssStyle,
) -> Result<()> {
    let document = render_styled(format, cues, style);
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

fn vtt_timestamp(ms: u64) -> String {
    // WebVTT uses a dot before the milliseconds; the SRT field layout is
    // otherwise identical.
    format_timestamp(ms).replace(',', ".")
}

fn render_vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    let mut number = 0usize;
    for cue in cues {
        let text = cue.text.trim();
        if text.is_empty() || cue.end_ms <= cue.start_ms {
            continue;
        }
        number += 1;
        out.push_str(&number.to_string());
        out.push('\n');
        out.push_str(&vtt_timestamp(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&vtt_timestamp(cue.end_ms));
        out.push('\n');
        out.push_str(text);
        out.push_str("\n\n");
    }
    out
}

fn ass_timestamp(ms: u64) -> String {
    let hours = ms / 3_600_000;
    let minutes = (ms % 3_600_000) / 60_000;
    let seconds = (ms % 60_000) / 1_000;
    let centis = (ms % 1_000) / 10;
    format!("{hours}:{minutes:02}:{seconds:02}.{centis:02}")
}

fn ass_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('{', "\\{")
        .replace('}', "\\}")
        .replace('\n', "\\N")
}

fn ass_colour(colour: [u8; 3], alpha: u8) -> String {
    format!(
        "&H{alpha:02X}{:02X}{:02X}{:02X}",
        colour[2], colour[1], colour[0]
    )
}

fn render_ass(cues: &[Cue], style: &AssStyle) -> String {
    let mut style = style.clone();
    style.clamp();
    let mut out = String::new();
    out.push_str("[Script Info]\n");
    out.push_str("ScriptType: v4.00+\n");
    out.push_str("PlayResX: 1920\n");
    out.push_str("PlayResY: 1080\n");
    out.push_str("WrapStyle: 2\n\n");
    out.push_str("[V4+ Styles]\n");
    out.push_str("Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n");
    out.push_str(&format!(
        "Style: Default,{},{},{},{},{},{},{},{},0,0,100,100,0,0,1,{:.1},{:.1},{},{},{},{},1\n\n",
        style.font_name,
        style.font_size,
        ass_colour(style.primary, 0x00),
        "&H000000FF",
        ass_colour(style.outline, 0x00),
        ass_colour(style.back, style.back_alpha),
        if style.bold { -1 } else { 0 },
        if style.italic { -1 } else { 0 },
        style.outline_width,
        style.shadow,
        style.alignment,
        style.margin_v,
        style.margin_v,
        style.margin_v
    ));
    out.push_str("[Events]\n");
    out.push_str(
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for cue in cues {
        let text = cue.text.trim();
        if text.is_empty() || cue.end_ms <= cue.start_ms {
            continue;
        }
        let text = if style.all_caps {
            text.to_uppercase()
        } else {
            text.to_string()
        };
        out.push_str(&format!(
            "Dialogue: 0,{},{},Default,,0,0,0,,{}\n",
            ass_timestamp(cue.start_ms),
            ass_timestamp(cue.end_ms),
            ass_escape(&text)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cues() -> Vec<Cue> {
        vec![
            Cue {
                start_ms: 0,
                end_ms: 1_250,
                text: "Hello there.".into(),
            },
            Cue {
                start_ms: 1_500,
                end_ms: 3_010,
                text: "Two\nlines & {braces}.".into(),
            },
        ]
    }

    #[test]
    fn vtt_has_the_header_and_dot_timestamps() {
        let text = render(CaptionFormat::Vtt, &cues());
        assert!(text.starts_with("WEBVTT\n\n1\n00:00:00.000 --> 00:00:01.250\nHello there."));
        assert_eq!(text.matches(" --> ").count(), 2);
        assert!(text.contains("00:00:01.500 --> 00:00:03.010"));
    }

    #[test]
    fn ass_has_a_script_header_and_dialogue_lines() {
        let text = render(CaptionFormat::Ass, &cues());
        assert!(text.contains("[Script Info]"));
        assert!(text.contains("[V4+ Styles]"));
        assert!(text.contains("[Events]"));
        assert!(text.contains("Dialogue: 0,0:00:00.00,0:00:01.25,Default"));
        assert!(text.contains("Two\\Nlines & \\{braces\\}."));
        assert_eq!(text.matches("\nDialogue:").count(), 2);
    }

    #[test]
    fn srt_rendering_is_unchanged_by_the_format_picker() {
        assert_eq!(
            render(CaptionFormat::Srt, &cues()),
            super::super::srt::render(&cues())
        );
    }

    #[test]
    fn extensions_and_labels_match_the_format() {
        assert_eq!(CaptionFormat::Srt.extension(), "srt");
        assert_eq!(CaptionFormat::Vtt.label(), "VTT");
        assert_eq!(CaptionFormat::Ass.index(), 2);
    }
}
