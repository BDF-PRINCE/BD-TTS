//! Local JSON voice profiles.
//!
//! A preset is a complete narration setup: voice, pace, pitch, dynamic range
//! and pronunciation dictionary. It is stored in the user's data folder, never
//! in the repository, and can be switched without restarting the engine.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppError, Result};
use crate::paths;
use crate::sanitize::Pronunciation;

pub const PITCH_MIN: f32 = -12.0;
pub const PITCH_MAX: f32 = 12.0;
pub const DYNAMICS_MIN: f32 = 0.0;
pub const DYNAMICS_MAX: f32 = 1.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoicePreset {
    pub name: String,
    pub voice: String,
    pub speed: f32,
    /// Semitones. Zero is the untouched Kokoro performance.
    pub pitch: f32,
    /// 1.0 keeps the performance untouched; lower values gently compress the
    /// dynamic range for consistent narration.
    pub dynamics: f32,
    pub dictionary: Vec<Pronunciation>,
    /// The model this was auditioned with, when known.
    pub model: Option<String>,
}

impl Default for VoicePreset {
    fn default() -> Self {
        Self {
            name: String::new(),
            voice: String::new(),
            speed: 1.0,
            pitch: 0.0,
            dynamics: 1.0,
            dictionary: Vec::new(),
            model: None,
        }
    }
}

impl VoicePreset {
    pub fn clamp(&mut self) {
        self.name = self.name.trim().to_string();
        self.voice = self.voice.trim().to_string();
        self.speed = if self.speed.is_finite() {
            self.speed
                .clamp(crate::config::SPEED_MIN, crate::config::SPEED_MAX)
        } else {
            1.0
        };
        self.pitch = if self.pitch.is_finite() {
            self.pitch.clamp(PITCH_MIN, PITCH_MAX)
        } else {
            0.0
        };
        self.dynamics = if self.dynamics.is_finite() {
            self.dynamics.clamp(DYNAMICS_MIN, DYNAMICS_MAX)
        } else {
            1.0
        };
        self.dictionary
            .retain(|entry| !entry.from.trim().is_empty());
        for entry in &mut self.dictionary {
            entry.from = entry.from.trim().to_string();
            entry.to = entry.to.trim().to_string();
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{} · {:.2}× · {:+.1} st · {:.0}% dynamics",
            if self.voice.is_empty() {
                "no voice"
            } else {
                &self.voice
            },
            self.speed,
            self.pitch,
            self.dynamics * 100.0
        )
    }
}

#[derive(Clone, Debug)]
pub struct PresetStore {
    path: PathBuf,
    presets: Vec<VoicePreset>,
    error: Option<String>,
}

impl Default for PresetStore {
    fn default() -> Self {
        Self::load_from(paths::presets_path())
    }
}

impl PresetStore {
    pub fn load_from(path: PathBuf) -> Self {
        let mut store = Self {
            path,
            presets: Vec::new(),
            error: None,
        };
        match fs::read_to_string(&store.path) {
            Ok(text) => match serde_json::from_str::<Vec<VoicePreset>>(&text) {
                Ok(mut presets) => {
                    for preset in &mut presets {
                        preset.clamp();
                    }
                    store.presets = presets;
                }
                Err(error) => {
                    store.error = Some(format!(
                        "Voice presets at {} could not be read: {error}",
                        store.path.display()
                    ));
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                store.error = Some(format!(
                    "Voice presets at {} could not be opened: {error}",
                    store.path.display()
                ));
            }
        }
        store
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn all(&self) -> &[VoicePreset] {
        &self.presets
    }

    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }

    pub fn find(&self, name: &str) -> Option<&VoicePreset> {
        self.presets
            .iter()
            .find(|preset| preset.name.eq_ignore_ascii_case(name.trim()))
    }

    /// Adds a preset, replacing an existing one with the same name. Returns the
    /// index of the saved preset.
    pub fn upsert(&mut self, mut preset: VoicePreset) -> Result<usize> {
        preset.clamp();
        if preset.name.is_empty() {
            return Err(AppError::msg("Give the voice preset a name first."));
        }
        if preset.voice.is_empty() {
            return Err(AppError::msg("Choose a voice before saving the preset."));
        }
        let index = self
            .presets
            .iter()
            .position(|existing| existing.name.eq_ignore_ascii_case(&preset.name));
        match index {
            Some(index) => self.presets[index] = preset,
            None => {
                self.presets.push(preset);
                let index = self.presets.len() - 1;
                self.save()?;
                return Ok(index);
            }
        }
        self.save()?;
        Ok(index.unwrap_or(0))
    }

    pub fn remove(&mut self, name: &str) -> Result<bool> {
        let before = self.presets.len();
        self.presets
            .retain(|preset| !preset.name.eq_ignore_ascii_case(name.trim()));
        if self.presets.len() == before {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    pub fn save(&mut self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| AppError::io("create the preset folder", parent, e))?;
        }
        let text = serde_json::to_string_pretty(&self.presets)
            .map_err(|e| AppError::msg(format!("Voice presets could not be serialised: {e}")))?;
        let temp = PathBuf::from(format!("{}.partial", self.path.display()));
        if let Err(error) = fs::write(&temp, text.as_bytes()) {
            let _ = fs::remove_file(&temp);
            return Err(AppError::io("write the voice presets", &temp, error));
        }
        if let Err(error) = paths::replace_file(&temp, &self.path) {
            let _ = fs::remove_file(&temp);
            return Err(AppError::io(
                "move the voice presets into place",
                &self.path,
                error,
            ));
        }
        self.error = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> PresetStore {
        let path = std::env::temp_dir().join(format!(
            "bdtts-presets-{tag}-{}-{}.json",
            std::process::id(),
            paths::serial()
        ));
        let _ = fs::remove_file(&path);
        PresetStore::load_from(path)
    }

    fn preset(name: &str) -> VoicePreset {
        VoicePreset {
            name: name.into(),
            voice: "af_heart".into(),
            speed: 1.1,
            pitch: 1.5,
            dynamics: 0.7,
            dictionary: vec![Pronunciation {
                from: "AI".into(),
                to: "A I".into(),
            }],
            model: Some("kokoro".into()),
        }
    }

    #[test]
    fn presets_round_trip_through_local_json() {
        let mut store = temp_store("round-trip");
        store.upsert(preset("Documentary")).expect("save");
        let path = store.path().to_path_buf();
        let mut loaded = PresetStore::load_from(path.clone());
        assert_eq!(loaded.all().len(), 1);
        assert_eq!(loaded.all()[0].name, "Documentary");
        assert_eq!(loaded.all()[0].pitch, 1.5);
        assert_eq!(loaded.all()[0].dictionary[0].to, "A I");
        loaded.remove("documentary").expect("remove");
        assert!(loaded.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn same_name_replaces_instead_of_duplicating() {
        let mut store = temp_store("replace");
        store.upsert(preset("Channel A")).expect("first");
        let mut changed = preset("Channel A");
        changed.speed = 0.9;
        store.upsert(changed).expect("second");
        assert_eq!(store.all().len(), 1);
        assert_eq!(store.all()[0].speed, 0.9);
        let _ = fs::remove_file(store.path());
    }

    #[test]
    fn values_are_clamped_and_empty_names_rejected() {
        let mut store = temp_store("clamp");
        let mut wild = preset("Wild");
        wild.speed = 99.0;
        wild.pitch = -99.0;
        wild.dynamics = 4.0;
        store.upsert(wild).expect("save");
        let saved = &store.all()[0];
        assert_eq!(saved.speed, crate::config::SPEED_MAX);
        assert_eq!(saved.pitch, PITCH_MIN);
        assert_eq!(saved.dynamics, DYNAMICS_MAX);
        let mut blank = preset("");
        blank.name.clear();
        assert!(store.upsert(blank).is_err());
        let _ = fs::remove_file(store.path());
    }
}
