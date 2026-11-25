//! Persisted settings: load, clamp, save, recover from corruption.
//!
//! Every value is clamped both when it is read from disk and when it is
//! written back, so the rest of the app can assume the ranges below hold.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::paths;

/// Output container format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Wav,
    Mp3,
    Flac,
    Ogg,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Wav, Format::Mp3, Format::Flac, Format::Ogg];

    pub fn label(self) -> &'static str {
        match self {
            Format::Wav => "WAV",
            Format::Mp3 => "MP3",
            Format::Flac => "FLAC",
            Format::Ogg => "OGG",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Wav => "wav",
            Format::Mp3 => "mp3",
            Format::Flac => "flac",
            Format::Ogg => "ogg",
        }
    }
}

pub const SPEED_MIN: f32 = 0.5;
pub const SPEED_MAX: f32 = 2.0;
pub const LUFS_MIN: f32 = -30.0;
pub const LUFS_MAX: f32 = -8.0;
pub const SAMPLE_RATES: [u32; 3] = [24_000, 44_100, 48_000];
pub const BITRATES: [u32; 4] = [128, 192, 256, 320];

/// The UI scale slider covers 0.8 to 1.5: 1.0 sits near the start of the track,
/// which is where the default belongs.
pub const UI_SCALE_MIN: f32 = 0.8;
pub const UI_SCALE_MAX: f32 = 1.5;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Appearance {
    pub theme: crate::theme::ThemeId,
    /// `None` means "use the theme's own accent".
    pub accent: Option<[u8; 3]>,
    /// Multiplier handed to egui's zoom factor; the OS scale is never touched.
    pub ui_scale: f32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: crate::theme::ThemeId::default(),
            accent: None,
            ui_scale: 1.0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Folders {
    pub models_dir: PathBuf,
    pub export_dir: PathBuf,
}

impl Default for Folders {
    fn default() -> Self {
        Self {
            models_dir: paths::default_models_dir(),
            export_dir: paths::default_export_dir(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioSettings {
    pub sentence_pause_ms: u32,
    pub paragraph_pause_ms: u32,
    pub normalize: bool,
    pub target_lufs: f32,
    pub sample_rate: u32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            sentence_pause_ms: 250,
            paragraph_pause_ms: 600,
            normalize: true,
            target_lufs: -16.0,
            sample_rate: 24_000,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    pub threads: usize,
    pub idle_unload_minutes: u32,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            threads: crate::sys::default_threads(),
            // The model is a session resource: it stays resident unless the
            // user explicitly asks for it to be released after an idle period.
            idle_unload_minutes: 0,
        }
    }
}

/// The only network feature in the app.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Network {
    /// Master switch: when off, the Import entry points are not drawn at all.
    pub reddit_enabled: bool,
    /// Optional installed-app client ID for OAuth. Empty means public JSON only.
    pub reddit_client_id: String,
    pub hide_nsfw: bool,
    /// The first-run note about the client ID was dismissed for good.
    pub reddit_intro_dismissed: bool,
    /// YouTube Data API OAuth client. The token itself is stored separately,
    /// encrypted with the operating system's user protection.
    pub youtube_client_id: String,
    pub youtube_client_secret: String,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            reddit_enabled: true,
            reddit_client_id: String::new(),
            hide_nsfw: true,
            reddit_intro_dismissed: false,
            youtube_client_id: String::new(),
            youtube_client_secret: String::new(),
        }
    }
}

impl Network {
    /// Whether the start-up note about the client ID belongs on screen.
    ///
    /// Only while the import is on and still has no ID: once one is entered the
    /// note has nothing to ask for, and dismissing it silences it for good.
    pub fn wants_reddit_intro(&self) -> bool {
        self.reddit_enabled && self.reddit_client_id.is_empty() && !self.reddit_intro_dismissed
    }
}

/// Last used choices on the Home tab.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LastUsed {
    pub model: Option<String>,
    pub voice: Option<String>,
    /// Name typed on the Home tab; empty means "derive it from the text".
    pub file_name: String,
    pub speed: f32,
    pub format: Format,
    pub bitrate: u32,
    /// Pitch in semitones and dynamic range (1.0 = untouched).
    pub pitch: f32,
    pub dynamics: f32,
}

impl Default for LastUsed {
    fn default() -> Self {
        Self {
            model: None,
            voice: None,
            file_name: String::new(),
            speed: 1.0,
            format: Format::Wav,
            bitrate: 192,
            pitch: 0.0,
            dynamics: 1.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub appearance: Appearance,
    pub folders: Folders,
    pub audio: AudioSettings,
    pub performance: Performance,
    pub network: Network,
    pub last: LastUsed,
}

impl Config {
    /// Environment overrides for an install that should not store a Reddit
    /// client ID in its settings file. The value is public (an installed-app
    /// client), never a secret; no client secret exists in this flow.
    pub fn apply_env(&mut self) {
        if self.network.reddit_client_id.is_empty() {
            if let Ok(value) = std::env::var("BD_TTS_REDDIT_CLIENT_ID") {
                self.network.reddit_client_id = value.trim().chars().take(64).collect();
            }
        }
        if self.network.youtube_client_id.is_empty() {
            if let Ok(value) = std::env::var("BD_TTS_YOUTUBE_CLIENT_ID") {
                self.network.youtube_client_id = value.trim().chars().take(200).collect();
            }
        }
        if self.network.youtube_client_secret.is_empty() {
            if let Ok(value) = std::env::var("BD_TTS_YOUTUBE_CLIENT_SECRET") {
                self.network.youtube_client_secret = value.trim().chars().take(200).collect();
            }
        }
    }

    pub fn clamp(&mut self) {
        self.appearance.ui_scale = if self.appearance.ui_scale.is_finite() {
            self.appearance.ui_scale.clamp(UI_SCALE_MIN, UI_SCALE_MAX)
        } else {
            1.0
        };
        self.audio.sentence_pause_ms = self.audio.sentence_pause_ms.min(2_000);
        self.audio.paragraph_pause_ms = self.audio.paragraph_pause_ms.min(5_000);
        self.audio.target_lufs = if self.audio.target_lufs.is_finite() {
            self.audio.target_lufs.clamp(LUFS_MIN, LUFS_MAX)
        } else {
            -16.0
        };
        if !SAMPLE_RATES.contains(&self.audio.sample_rate) {
            self.audio.sample_rate = 24_000;
        }
        self.network.reddit_client_id = self.network.reddit_client_id.trim().to_string();
        if self.network.reddit_client_id.chars().count() > 64 {
            self.network.reddit_client_id =
                self.network.reddit_client_id.chars().take(64).collect();
        }
        self.network.youtube_client_id = self.network.youtube_client_id.trim().to_string();
        self.network.youtube_client_secret = self.network.youtube_client_secret.trim().to_string();
        self.performance.threads = self.performance.threads.clamp(1, 64);
        self.performance.idle_unload_minutes = self.performance.idle_unload_minutes.min(240);
        self.last.speed = if self.last.speed.is_finite() {
            self.last.speed.clamp(SPEED_MIN, SPEED_MAX)
        } else {
            1.0
        };
        self.last.pitch = if self.last.pitch.is_finite() {
            self.last
                .pitch
                .clamp(crate::preset::PITCH_MIN, crate::preset::PITCH_MAX)
        } else {
            0.0
        };
        self.last.dynamics = if self.last.dynamics.is_finite() {
            self.last
                .dynamics
                .clamp(crate::preset::DYNAMICS_MIN, crate::preset::DYNAMICS_MAX)
        } else {
            1.0
        };
        if !BITRATES.contains(&self.last.bitrate) {
            self.last.bitrate = 192;
        }
        if self.folders.models_dir.as_os_str().is_empty() {
            self.folders.models_dir = paths::default_models_dir();
        }
        if self.folders.export_dir.as_os_str().is_empty() || !self.folders.export_dir.is_absolute()
        {
            self.folders.export_dir = paths::default_export_dir();
        }
        if !self.folders.models_dir.is_absolute() {
            self.folders.models_dir = paths::default_models_dir();
        }
    }

    /// Reads the config, recovering from corruption by renaming the bad file.
    ///
    /// Never fails: a missing, unreadable or malformed file yields defaults.
    pub fn load_or_default(path: &Path) -> (Self, Option<String>) {
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut cfg = Config::default();
                cfg.first_run_migration();
                cfg.clamp();
                let _ = cfg.save(path);
                return (cfg, None);
            }
            Err(e) => {
                let mut cfg = Config::default();
                cfg.clamp();
                return (
                    cfg,
                    Some(format!(
                        "Could not read settings at {}: {e}. Using defaults.",
                        path.display()
                    )),
                );
            }
        };

        match std::str::from_utf8(&bytes)
            .map_err(|e| e.to_string())
            .and_then(|s| toml::from_str::<Config>(s).map_err(|e| e.to_string()))
        {
            Ok(mut cfg) => {
                cfg.clamp();
                (cfg, None)
            }
            Err(e) => {
                let stamp = crate::paths::timestamp_compact();
                let bad = path.with_file_name(format!("config.bad-{stamp}"));
                let rename_note = match fs::rename(path, &bad) {
                    Ok(()) => format!("Renamed to {}.", bad.display()),
                    Err(err) => format!("Could not rename it: {err}."),
                };
                let mut cfg = Config::default();
                cfg.clamp();
                let _ = cfg.save(path);
                (
                    cfg,
                    Some(format!(
                        "Settings file {} was unreadable ({e}). {rename_note} Defaults restored.",
                        path.display()
                    )),
                )
            }
        }
    }

    /// On a brand new config, adopt the previous app's model folder if the
    /// default one is empty and that folder actually contains models.
    fn first_run_migration(&mut self) {
        if crate::models::scan(&self.folders.models_dir).is_empty() {
            if let Some(legacy) = paths::legacy_models_dir() {
                if !crate::models::scan(&legacy).is_empty() {
                    self.folders.models_dir = legacy;
                }
            }
        }
    }

    pub fn save(&mut self, path: &Path) -> std::io::Result<()> {
        self.clamp();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, text)?;
        crate::paths::replace_file(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bdtts-test-{tag}-{}-{}",
            std::process::id(),
            crate::paths::timestamp_compact()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn clamps_every_out_of_range_value() {
        let mut cfg = Config::default();
        cfg.audio.sentence_pause_ms = 99_999;
        cfg.audio.paragraph_pause_ms = u32::MAX;
        cfg.audio.target_lufs = 12.0;
        cfg.audio.sample_rate = 8_000;
        cfg.performance.threads = 0;
        cfg.performance.idle_unload_minutes = 10_000;
        cfg.last.speed = 0.01;
        cfg.last.bitrate = 96;
        cfg.clamp();

        assert_eq!(cfg.audio.sentence_pause_ms, 2_000);
        assert_eq!(cfg.audio.paragraph_pause_ms, 5_000);
        assert_eq!(cfg.audio.target_lufs, LUFS_MAX);
        assert_eq!(cfg.audio.sample_rate, 24_000);
        assert_eq!(cfg.performance.threads, 1);
        assert_eq!(cfg.performance.idle_unload_minutes, 240);
        assert_eq!(cfg.last.speed, SPEED_MIN);
        assert_eq!(cfg.last.bitrate, 192);
    }

    #[test]
    fn non_finite_values_fall_back_to_defaults() {
        let mut cfg = Config::default();
        cfg.last.speed = f32::INFINITY;
        cfg.audio.target_lufs = f32::NEG_INFINITY;
        cfg.clamp();
        assert_eq!(cfg.last.speed, 1.0);
        assert_eq!(cfg.audio.target_lufs, -16.0);
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = tempdir("roundtrip");
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.last.voice = Some("af_heart".into());
        cfg.last.speed = 1.4;
        cfg.last.format = Format::Flac;
        cfg.appearance.theme = crate::theme::ThemeId::Nord;
        cfg.save(&path).expect("save");
        let (loaded, note) = Config::load_or_default(&path);
        assert!(note.is_none(), "unexpected note: {note:?}");
        assert_eq!(loaded.last.voice.as_deref(), Some("af_heart"));
        assert!((loaded.last.speed - 1.4).abs() < 1e-6);
        assert_eq!(loaded.last.format, Format::Flac);
        assert_eq!(loaded.appearance.theme, crate::theme::ThemeId::Nord);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn corrupt_config_is_renamed_and_defaults_are_used() {
        let dir = tempdir("corrupt");
        let path = dir.join("config.toml");
        fs::write(&path, "this is not toml {{{").expect("write");
        let (cfg, note) = Config::load_or_default(&path);
        assert!(note.is_some());
        assert_eq!(cfg.last.speed, 1.0);
        let renamed: Vec<_> = fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("config.bad-"))
            .collect();
        assert_eq!(renamed.len(), 1, "expected one config.bad-* file");
        assert!(path.exists(), "a fresh config should be written");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn reddit_defaults_are_enabled_with_nsfw_hidden() {
        let cfg = Config::default();
        assert!(cfg.network.reddit_enabled);
        assert!(cfg.network.hide_nsfw);
        assert!(cfg.network.reddit_client_id.is_empty());
    }

    #[test]
    fn a_settings_file_without_the_network_section_still_loads() {
        let dir = tempdir("old-config");
        let path = dir.join("config.toml");
        // Exactly what an older build wrote: no `[network]` table.
        fs::write(
            &path,
            "[last]\nvoice = \"am_adam\"\nspeed = 1.15\nformat = \"mp3\"\nbitrate = 320\n",
        )
        .expect("write");
        let (cfg, note) = Config::load_or_default(&path);
        assert!(note.is_none(), "unexpected note: {note:?}");
        assert_eq!(cfg.last.voice.as_deref(), Some("am_adam"));
        assert_eq!(cfg.last.format, Format::Mp3);
        assert_eq!(cfg.last.bitrate, 320);
        assert!((cfg.last.speed - 1.15).abs() < 1e-6);
        assert!(cfg.network.reddit_enabled, "new section must default on");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_client_id_note_only_shows_while_the_import_has_no_id() {
        let mut cfg = Config::default();
        assert!(
            cfg.network.wants_reddit_intro(),
            "a fresh install asks once"
        );
        cfg.network.reddit_intro_dismissed = true;
        assert!(
            !cfg.network.wants_reddit_intro(),
            "dismissed stays dismissed"
        );
        cfg.network.reddit_intro_dismissed = false;
        cfg.network.reddit_client_id = "abc123".into();
        assert!(!cfg.network.wants_reddit_intro(), "nothing left to ask");
        cfg.network.reddit_client_id.clear();
        cfg.network.reddit_enabled = false;
        assert!(!cfg.network.wants_reddit_intro(), "import is off");
    }

    #[test]
    fn the_dismissal_survives_a_restart() {
        let dir = tempdir("intro-persist");
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.network.reddit_intro_dismissed = true;
        cfg.save(&path).expect("save");
        let (loaded, note) = Config::load_or_default(&path);
        assert!(note.is_none(), "unexpected note: {note:?}");
        assert!(loaded.network.reddit_intro_dismissed);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_padded_client_id_is_trimmed_and_capped() {
        let mut cfg = Config::default();
        cfg.network.reddit_client_id = format!("  {}  ", "a".repeat(80));
        cfg.clamp();
        assert_eq!(cfg.network.reddit_client_id.chars().count(), 64);
        cfg.network.reddit_client_id = "  my-id ".to_string();
        cfg.clamp();
        assert_eq!(cfg.network.reddit_client_id, "my-id");
    }

    #[test]
    fn the_network_section_survives_a_restart() {
        let dir = tempdir("network-persist");
        let path = dir.join("config.toml");
        let mut cfg = Config::default();
        cfg.network.reddit_client_id = "abc123".into();
        cfg.network.hide_nsfw = false;
        cfg.save(&path).expect("save");
        let (loaded, note) = Config::load_or_default(&path);
        assert!(note.is_none(), "unexpected note: {note:?}");
        assert_eq!(loaded.network.reddit_client_id, "abc123");
        assert!(!loaded.network.hide_nsfw);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_config_yields_defaults_without_note() {
        let dir = tempdir("missing");
        let path = dir.join("nested").join("config.toml");
        let (cfg, note) = Config::load_or_default(&path);
        assert!(note.is_none());
        assert_eq!(cfg.audio.target_lufs, -16.0);
        assert!(path.exists(), "default config should be persisted");
        let _ = fs::remove_dir_all(dir);
    }
}
