//! Logging to a file, with a non-fatal fallback to stderr.

use std::fs;

use tracing_subscriber::fmt::writer::MakeWriterExt;
use tracing_subscriber::util::SubscriberInitExt;

/// Keeps the non-blocking writer alive for the process lifetime.
pub struct Guard(#[allow(dead_code)] Option<tracing_appender::non_blocking::WorkerGuard>);

/// Installs a file logger under the app data dir. Falls back to stderr when the
/// log file cannot be created; never fails and never panics.
pub fn install() -> Guard {
    let dir = crate::paths::log_dir();
    match fs::create_dir_all(&dir) {
        Ok(()) => {
            let appender = tracing_appender::rolling::daily(&dir, "bd-tts.log");
            let (writer, guard) = tracing_appender::non_blocking(appender);
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(writer.and(std::io::sink))
                .with_target(true)
                .finish();
            install_hooks(&dir);
            if subscriber.try_init().is_ok() {
                tracing::info!("BD-TTS {} starting", env!("CARGO_PKG_VERSION"));
                tracing::info!("log folder: {}", dir.display());
                Guard(Some(guard))
            } else {
                eprintln!("BD-TTS: a logger was already installed; no file log will be written");
                drop(guard);
                Guard(None)
            }
        }
        Err(e) => {
            install_hooks(&std::env::temp_dir());
            let subscriber = tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(std::io::stderr)
                .with_target(false)
                .finish();
            if subscriber.try_init().is_ok() {
                tracing::warn!(
                    "could not create the log folder {}: {e}; logging to stderr",
                    dir.display()
                );
            } else {
                eprintln!("BD-TTS: could not create {}: {e}", dir.display());
            }
            Guard(None)
        }
    }
}

/// Writes a crash note next to the logs before the process dies. The note is
/// best effort: if it cannot be written, the original panic output still runs.
fn install_hooks(log_dir: &std::path::Path) {
    let dir = log_dir.to_path_buf();
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = format!("BD-TTS {} panicked\n{info}", env!("CARGO_PKG_VERSION"));
        eprintln!("{message}");
        tracing::error!("{message}");
        if fs::create_dir_all(&dir).is_ok() {
            let name = format!("crash-{}.txt", crate::paths::timestamp_compact());
            let path = dir.join(name);
            let note = format!(
                "{message}\n\n{}",
                std::backtrace::Backtrace::force_capture()
            );
            if let Err(e) = fs::write(&path, note) {
                eprintln!("BD-TTS: could not write {}: {e}", path.display());
            } else {
                eprintln!("BD-TTS: crash note written to {}", path.display());
            }
        }
        default_hook(info);
    }));
}
