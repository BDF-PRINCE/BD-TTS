//! `bench-ui`: the interface speed test without a window.
//!
//! Runs the real draw code under `egui::Context::run_ui` for every scenario in
//! the baseline table and prints the median, the 95th percentile and the
//! maximum cost per frame, plus how many repaints the app asked for while idle.
//!
//! ```text
//! cargo run --release --features bench --bin bench-ui
//! cargo run --release --features bench --bin bench-ui -- --frames 200 --markdown
//! ```

#![deny(clippy::unwrap_used, clippy::expect_used)]

use bd_tts::bench;

fn main() {
    if let Err(message) = run() {
        eprintln!("bench-ui: {message}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut frames = bench::FRAMES;
    let mut warmup = bench::WARMUP;
    let mut markdown = false;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--frames" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--frames needs a frame count".to_string())?;
                frames = value
                    .parse::<usize>()
                    .map_err(|_| format!("--frames: {value} is not a number"))?;
                index += 2;
            }
            "--warmup" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--warmup needs a frame count".to_string())?;
                warmup = value
                    .parse::<usize>()
                    .map_err(|_| format!("--warmup: {value} is not a number"))?;
                index += 2;
            }
            "--markdown" => {
                markdown = true;
                index += 1;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if frames == 0 {
        return Err("--frames must be at least 1".to_string());
    }

    let rows = bench::run_all(frames, warmup);
    if markdown {
        print!("{}", bench::markdown(&rows));
    } else {
        print!("{}", bench::plain(&rows));
    }
    Ok(())
}
