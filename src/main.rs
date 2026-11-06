//! The shipped binary: everything it does lives in the `bd_tts` library.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(message) = bd_tts::start() {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
