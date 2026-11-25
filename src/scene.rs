//! Long-form scripts to scene cards.
//!
//! Scene cards are deliberately plain data: text plus the measured audio
//! window and the manifest chunks that carry it. A video pipeline can consume
//! the JSON without knowing anything about this app.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::caption::manifest::Manifest;
use crate::error::{AppError, Result};
use crate::paths;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SceneMode {
    #[default]
    Paragraphs,
    Sentences,
    Delimiter,
}

impl SceneMode {
    pub const ALL: [SceneMode; 3] = [
        SceneMode::Paragraphs,
        SceneMode::Sentences,
        SceneMode::Delimiter,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SceneMode::Paragraphs => "Paragraphs",
            SceneMode::Sentences => "Every N sentences",
            SceneMode::Delimiter => "Custom delimiter",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SceneSettings {
    pub mode: SceneMode,
    pub max_sentences: usize,
    pub max_chars: usize,
    pub delimiter: String,
}

impl Default for SceneSettings {
    fn default() -> Self {
        Self {
            mode: SceneMode::Paragraphs,
            max_sentences: 4,
            max_chars: 1_500,
            delimiter: "===".to_string(),
        }
    }
}

impl SceneSettings {
    pub fn clamp(&mut self) {
        self.max_sentences = self.max_sentences.clamp(1, 20);
        self.max_chars = self.max_chars.clamp(200, 20_000);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub index: usize,
    pub title: String,
    pub text: String,
    pub start_ms: Option<u64>,
    pub end_ms: Option<u64>,
    /// Zero-based chunk indices in the manifest, in playback order.
    pub chunks: Vec<usize>,
    #[serde(default)]
    pub words: usize,
}

impl Scene {
    pub fn duration_ms(&self) -> Option<u64> {
        Some(self.end_ms?.saturating_sub(self.start_ms?))
    }

    pub fn timecode(&self) -> String {
        let (Some(start), Some(end)) = (self.start_ms, self.end_ms) else {
            return "not timed".to_string();
        };
        format!("{} – {}", clock(start), clock(end))
    }
}

fn clock(ms: u64) -> String {
    let seconds = ms / 1_000;
    let minutes = seconds / 60;
    let hours = minutes / 60;
    if hours > 0 {
        format!("{hours}:{:02}:{:02}", minutes % 60, seconds % 60)
    } else {
        format!("{:02}:{:02}", minutes, seconds % 60)
    }
}

/// Splits `text` into scene cards and links them to a manifest when one is
/// supplied. The manifest is optional; splitting still works before an export.
pub fn split(text: &str, settings: &SceneSettings, manifest: Option<&Manifest>) -> Vec<Scene> {
    let mut settings = settings.clone();
    settings.clamp();
    let blocks = blocks(text, &settings);
    let mut scenes: Vec<Scene> = blocks
        .into_iter()
        .enumerate()
        .filter_map(|(index, text)| {
            let text = text.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(Scene {
                index,
                title: title_for(&text, index),
                words: text.split_whitespace().count(),
                text,
                start_ms: None,
                end_ms: None,
                chunks: Vec::new(),
            })
        })
        .collect();
    if let Some(manifest) = manifest {
        link_chunks(&mut scenes, manifest);
    }
    for (index, scene) in scenes.iter_mut().enumerate() {
        scene.index = index;
    }
    scenes
}

fn blocks(text: &str, settings: &SceneSettings) -> Vec<String> {
    let raw: Vec<String> = match settings.mode {
        SceneMode::Paragraphs => text
            .replace("\r\n", "\n")
            .split("\n\n")
            .map(str::trim)
            .filter(|block| !block.is_empty())
            .map(str::to_string)
            .collect(),
        SceneMode::Sentences => {
            let sentences = sentences(text);
            sentences
                .chunks(settings.max_sentences)
                .map(|chunk| chunk.join(" "))
                .collect()
        }
        SceneMode::Delimiter => {
            let delimiter = settings.delimiter.trim();
            if delimiter.is_empty() {
                text.split("\n\n")
                    .map(str::trim)
                    .filter(|block| !block.is_empty())
                    .map(str::to_string)
                    .collect()
            } else {
                text.split(delimiter)
                    .map(str::trim)
                    .filter(|block| !block.is_empty())
                    .map(str::to_string)
                    .collect()
            }
        }
    };
    let mut out = Vec::new();
    for block in raw {
        if block.chars().count() <= settings.max_chars {
            out.push(block);
            continue;
        }
        // Oversized paragraphs are split at sentence boundaries, never inside
        // a sentence, until each card fits.
        let mut current = String::new();
        for sentence in sentences(&block) {
            if !current.is_empty()
                && current.chars().count() + 1 + sentence.chars().count() > settings.max_chars
            {
                out.push(std::mem::take(&mut current));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(&sentence);
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}

/// Sentence splitting that keeps terminal punctuation with its sentence.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (index, ch) in chars.iter().enumerate() {
        current.push(*ch);
        let terminal = matches!(ch, '.' | '!' | '?' | '…');
        let next_is_space = chars.get(index + 1).is_none_or(|next| next.is_whitespace());
        if terminal && next_is_space {
            // Do not split after a common abbreviation or a decimal point.
            let trimmed = current.trim();
            let last_word = trimmed
                .split_whitespace()
                .last()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let abbreviation = matches!(
                last_word.as_str(),
                "mr."
                    | "mrs."
                    | "ms."
                    | "dr."
                    | "prof."
                    | "sr."
                    | "jr."
                    | "st."
                    | "etc."
                    | "e.g."
                    | "i.e."
                    | "vs."
                    | "no."
            );
            if !abbreviation {
                out.push(trimmed.to_string());
                current.clear();
            }
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

fn title_for(text: &str, index: usize) -> String {
    let first = sentences(text)
        .into_iter()
        .next()
        .unwrap_or_else(|| text.to_string());
    let first = first.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title: String = first.chars().take(52).collect();
    if first.chars().count() > 52 {
        title = title.trim_end().to_string();
        title.push('…');
    }
    if title.is_empty() {
        format!("Scene {}", index + 1)
    } else {
        title
    }
}

/// Assigns chunks to scenes by walking word counts once. Sanitising can expand
/// numbers or pronunciations, so exact character offsets are not reliable; the
/// ordered word budget is the stable link between the two representations.
fn link_chunks(scenes: &mut [Scene], manifest: &Manifest) {
    if scenes.is_empty() || manifest.chunks.is_empty() {
        return;
    }
    let mut chunk_index = 0usize;
    let mut chunk_word = 0usize;
    let mut scene_word = 0usize;
    let scene_count = scenes.len();
    for (scene_index, scene) in scenes.iter_mut().enumerate() {
        let scene_end = scene_word + scene.words.max(1);
        while chunk_index < manifest.chunks.len() {
            if chunk_word >= scene_end && scene_index + 1 < scene_count {
                break;
            }
            let chunk = &manifest.chunks[chunk_index];
            scene.chunks.push(chunk_index);
            if scene.start_ms.is_none() {
                scene.start_ms = Some((chunk.start_s * 1_000.0).round() as u64);
            }
            scene.end_ms = Some((chunk.end_s * 1_000.0).round() as u64);
            chunk_word += chunk.text.split_whitespace().count().max(1);
            chunk_index += 1;
        }
        scene_word = scene_end;
        if chunk_index >= manifest.chunks.len() {
            break;
        }
    }
    // Any remaining chunks (because sanitised word counts drifted) belong to
    // the last scene, keeping the timeline complete.
    if chunk_index < manifest.chunks.len() {
        if let Some(last) = scenes.last_mut() {
            while chunk_index < manifest.chunks.len() {
                let chunk = &manifest.chunks[chunk_index];
                if last.start_ms.is_none() {
                    last.start_ms = Some((chunk.start_s * 1_000.0).round() as u64);
                }
                last.end_ms = Some((chunk.end_s * 1_000.0).round() as u64);
                last.chunks.push(chunk_index);
                chunk_index += 1;
            }
        }
    }
}

pub fn to_json(scenes: &[Scene]) -> Result<String> {
    serde_json::to_string_pretty(scenes)
        .map_err(|e| AppError::msg(format!("The scenes could not be serialised: {e}")))
}

pub fn save(path: &Path, scenes: &[Scene]) -> Result<()> {
    let document = to_json(scenes)?;
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| AppError::io("create the scene folder", parent, e))?;
        }
    }
    let temp = PathBuf::from(format!("{}.partial", path.display()));
    if let Err(error) = fs::write(&temp, document.as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("write the scene JSON", &temp, error));
    }
    if let Err(error) = paths::replace_file(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("move the scene JSON into place", path, error));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::caption::manifest::ChunkTiming;

    fn manifest() -> Manifest {
        Manifest::new(
            PathBuf::from("clip.wav"),
            24_000,
            6.0,
            "One. Two. Three. Four.",
            "af_heart",
            1.0,
            vec![
                ChunkTiming {
                    text: "One. Two.".into(),
                    start_s: 0.0,
                    end_s: 2.0,
                    paragraph_end: true,
                },
                ChunkTiming {
                    text: "Three. Four.".into(),
                    start_s: 2.5,
                    end_s: 5.0,
                    paragraph_end: true,
                },
            ],
        )
    }

    #[test]
    fn paragraphs_become_scene_cards_with_measured_windows() {
        let text = "One. Two.\n\nThree. Four.";
        let scenes = split(text, &SceneSettings::default(), Some(&manifest()));
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].start_ms, Some(0));
        assert_eq!(scenes[0].end_ms, Some(2_000));
        assert_eq!(scenes[1].start_ms, Some(2_500));
        assert_eq!(scenes[1].chunks, vec![1]);
    }

    #[test]
    fn sentence_mode_groups_by_count_and_delimiter_mode_splits_exactly() {
        let mut settings = SceneSettings {
            mode: SceneMode::Sentences,
            max_sentences: 2,
            max_chars: 1_500,
            delimiter: String::new(),
        };
        let scenes = split("One. Two. Three. Four.", &settings, None);
        assert_eq!(scenes.len(), 2);
        settings.mode = SceneMode::Delimiter;
        settings.delimiter = "||".into();
        let scenes = split("First scene || Second scene", &settings, None);
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[1].text, "Second scene");
    }

    #[test]
    fn oversized_scenes_split_at_sentence_boundaries() {
        let settings = SceneSettings {
            max_chars: 200,
            ..SceneSettings::default()
        };
        let long = "This sentence is deliberately long enough to need its own card. ".repeat(8);
        let scenes = split(&long, &settings, None);
        assert!(scenes.len() >= 2, "{scenes:?}");
        for scene in &scenes {
            assert!(scene.text.chars().count() <= 200, "{:?}", scene.text);
            assert!(scene.text.ends_with('.'));
        }
    }

    #[test]
    fn scene_json_is_stable_and_readable() {
        let scenes = split("One.\n\nTwo.", &SceneSettings::default(), None);
        let json = to_json(&scenes).expect("json");
        assert!(json.contains("\"index\": 0"));
        assert!(json.contains("\"chunks\""));
        assert!(serde_json::from_str::<Vec<Scene>>(&json).is_ok());
    }
}
