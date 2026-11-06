//! BD-TTS: a minimal, fully offline Kokoro text-to-speech desktop app.

#![deny(clippy::unwrap_used, clippy::expect_used)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// Tests may unwrap: a failed assertion is the point.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod app;
mod batch;
mod bridge;
mod caption;
mod config;
mod engine;
mod error;
mod json;
mod logging;
mod models;
mod net;
mod paths;
mod playback;
mod preset;
mod problem;
mod sanitize;
mod scene;
mod session;
mod sys;
mod telemetry;
mod theme;
mod ui;
mod waveform;
mod youtube;

fn main() {
    let _guard = logging::install();
    if std::env::args().any(|arg| arg == "--engine-bridge") {
        if let Err(error) = bridge::run() {
            eprintln!("BD-TTS engine bridge stopped: {error}");
            std::process::exit(1);
        }
        return;
    }
    if let Err(error) = app::run() {
        eprintln!("BD-TTS could not start: {error}");
        std::process::exit(1);
    }
}
