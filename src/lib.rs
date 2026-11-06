//! BD-TTS: a minimal, fully offline Kokoro text-to-speech desktop app.
//!
//! The crate is a library so the same code can be driven by the shipped
//! `bd-tts` binary, by the headless tests, and by the two measurement programs
//! (`bench-ui`, `bench-engine`) that are built only with `--features bench`.

#![deny(clippy::unwrap_used, clippy::expect_used)]
// Tests may unwrap: a failed assertion is the point.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod app;
pub mod batch;
pub mod bridge;
pub mod caption;
pub mod config;
pub mod engine;
pub mod error;
pub mod json;
pub mod logging;
pub mod models;
pub mod net;
pub mod paths;
pub mod playback;
pub mod power;
pub mod preset;
pub mod problem;
pub mod sanitize;
pub mod scene;
pub mod session;
pub mod story;
pub mod sys;
pub mod telemetry;
pub mod theme;
pub mod ui;
pub mod waveform;
pub mod youtube;

/// Measurement code. Compiled for tests and for `--features bench`; never part
/// of a shipped build.
#[cfg(any(test, feature = "bench"))]
pub mod bench;

/// Runs the process: the engine bridge when asked for it, the window otherwise.
///
/// The shipped `main` is a two-line call into this, so the binary itself
/// carries no logic that a measurement program could not reach.
pub fn start() -> std::result::Result<(), String> {
    let _guard = logging::install();
    if std::env::args().any(|arg| arg == "--engine-bridge") {
        return bridge::run().map_err(|error| format!("BD-TTS engine bridge stopped: {error}"));
    }
    app::run().map_err(|error| format!("BD-TTS could not start: {error}"))
}
