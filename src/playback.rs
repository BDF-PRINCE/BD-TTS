//! Small audio player for the Captions timeline.
//!
//! The device is opened lazily, only when playback is first requested. A
//! machine with no output device gets a readable inline error instead of a
//! panic, and dropping the [`Playback`] stops whatever is playing.

use std::fs::File;
use std::path::{Path, PathBuf};

use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};

#[derive(Default)]
pub struct Playback {
    device: Option<MixerDeviceSink>,
    player: Option<Player>,
    loaded: Option<PathBuf>,
    pub error: Option<String>,
}

impl Playback {
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads `path` if it is not already the loaded file. Playback starts
    /// paused; the caller decides where to seek and when to play.
    pub fn load(&mut self, path: &Path) -> bool {
        if self
            .player
            .as_ref()
            .is_some_and(|player| !player.empty())
            && self.loaded.as_deref() == Some(path)
        {
            return true;
        }
        self.stop();
        let device = match self.device.take() {
            Some(device) => device,
            None => match DeviceSinkBuilder::open_default_sink() {
                Ok(device) => device,
                Err(error) => {
                    self.error = Some(format!("The audio device could not be opened: {error}"));
                    return false;
                }
            },
        };
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) => {
                self.device = Some(device);
                self.error = Some(format!("Could not open {}: {error}", path.display()));
                return false;
            }
        };
        let decoder = match Decoder::try_from(file) {
            Ok(decoder) => decoder,
            Err(error) => {
                self.device = Some(device);
                self.error = Some(format!("Could not decode {}: {error}", path.display()));
                return false;
            }
        };
        let player = Player::connect_new(device.mixer());
        player.append(decoder);
        player.pause();
        self.player = Some(player);
        self.device = Some(device);
        self.loaded = Some(path.to_path_buf());
        self.error = None;
        true
    }

    pub fn play(&mut self) {
        if let Some(player) = &self.player {
            player.play();
        }
    }

    pub fn pause(&mut self) {
        if let Some(player) = &self.player {
            player.pause();
        }
    }

    pub fn stop(&mut self) {
        self.player = None;
        self.loaded = None;
    }

    pub fn is_playing(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| !player.is_paused() && !player.empty())
    }

    pub fn position(&self) -> std::time::Duration {
        self.player
            .as_ref()
            .map(|player| player.get_pos())
            .unwrap_or_default()
    }

    pub fn seek(&mut self, position: std::time::Duration) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        match player.try_seek(position) {
            Ok(()) => true,
            Err(error) => {
                self.error = Some(format!("Could not seek: {error}"));
                false
            }
        }
    }

    pub fn has_loaded_file(&self, path: &Path) -> bool {
        self.loaded.as_deref() == Some(path)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop();
    }
}
