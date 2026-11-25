//! Headless measurement of the interface.
//!
//! Every number here comes from the real draw code: [`App::draw`] runs under
//! `egui::Context::run_ui` with a `RawInput`, exactly as the windowed build
//! does, minus the window. No GPU, no driver, no installer.
//!
//! The module is compiled for tests and for `--features bench`, never into a
//! shipped binary. `bench-ui` and the `#[ignore]`d test at the bottom share it,
//! so both report the same numbers from the same code.

use std::time::{Duration, Instant};

use eframe::egui::{
    self, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase,
    Vec2, ViewportId,
};

use crate::app::{App, Tab};
use crate::caption::manifest::{ChunkTiming, Entry, Manifest};
use crate::engine::progress::{JobProgress, LiveJob, Stage};
use crate::engine::worker::EngineStatus;
use crate::theme::ThemeId;

/// The window size the baseline table uses: the smallest the app supports.
pub const SIZE: (f32, f32) = (1280.0, 720.0);

/// Frames timed after the warm-up frames are discarded.
pub const FRAMES: usize = 60;

/// Frames thrown away before timing, so font layout and panel settling are not
/// part of the measurement.
pub const WARMUP: usize = 30;

/// Where a frame's cost was measured. `Cpu` is process processor time from the
/// operating system; `Wall` is the fallback when that counter is unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Cpu,
    Wall,
}

impl Unit {
    pub fn label(self) -> &'static str {
        match self {
            Unit::Cpu => "processor",
            Unit::Wall => "wall",
        }
    }
}

/// How many frames a scenario runs before timing and while timing.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub warmup: usize,
    pub frames: usize,
}

/// The measured cost of one scenario.
#[derive(Clone, Debug)]
pub struct FrameStats {
    pub name: &'static str,
    pub unit: Unit,
    pub frames: usize,
    pub median_ms: f64,
    pub p95_ms: f64,
    pub max_ms: f64,
    /// Frames that asked egui for another repaint while the app was idle.
    pub repaint_frames: usize,
    /// Shortest delay the app asked for, in ms, when it did ask.
    pub repaint_delay_ms: Option<f64>,
    /// Shapes the last timed frame produced: how much there was to draw.
    pub shapes: usize,
}

/// Processor cycles this thread has run for.
///
/// `GetProcessTimes` and `GetThreadTimes` only advance on the 15.6 ms scheduler
/// tick, which is far coarser than one frame and rounds almost every frame to
/// zero. Cycle counts are exact, and [`measure`] turns them into seconds by
/// dividing by the cycles-per-second the same thread actually achieved.
#[cfg(windows)]
fn thread_cycles() -> Option<u64> {
    use std::ffi::c_void;

    extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn QueryThreadCycleTime(thread: *mut c_void, cycles: *mut u64) -> i32;
    }

    let mut cycles = 0u64;
    let ok = unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut cycles) };
    if ok == 0 {
        None
    } else {
        Some(cycles)
    }
}

#[cfg(not(windows))]
fn thread_cycles() -> Option<u64> {
    None
}

/// A context with the shipped theme, the shipped fonts and one zoom factor.
pub fn context(zoom: f32) -> egui::Context {
    let ctx = egui::Context::default();
    crate::theme::apply_theme(&ctx, &ThemeId::Dark.theme(None));
    crate::app::install_fonts(&ctx);
    ctx.set_zoom_factor(zoom);
    ctx
}

/// One frame of the real draw code. Returns the repaint delay it asked for, the
/// number of shapes it produced, and what it cost.
struct FrameCost {
    repaint_delay: Duration,
    shapes: usize,
    cycles: Option<u64>,
    wall: f64,
}

fn frame(
    ctx: &egui::Context,
    app: &mut App,
    physical: Vec2,
    zoom: f32,
    time: f64,
    events: Vec<Event>,
) -> FrameCost {
    let cycles_before = thread_cycles();
    let wall = Instant::now();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, physical / zoom)),
        events,
        time: Some(time),
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| app.draw(ui));
    // No renderer here: drop the font atlas uploads instead of applying them.
    output.textures_delta.clear();
    let shapes = output.shapes.len();
    let repaint_delay = output
        .viewport_output
        .get(&ViewportId::ROOT)
        .map(|viewport| viewport.repaint_delay)
        .unwrap_or(Duration::MAX);
    let cycles = match (cycles_before, thread_cycles()) {
        (Some(before), Some(after)) => Some(after.saturating_sub(before)),
        _ => None,
    };
    FrameCost {
        repaint_delay,
        shapes,
        cycles,
        wall: wall.elapsed().as_secs_f64(),
    }
}

fn lerp(values: &[f64], quantile: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let last = sorted.len() - 1;
    let position = (last as f64 * quantile).round() as usize;
    sorted[position.min(last)]
}

/// Draws `warmup + frames` frames, timing the last `frames` of them.
///
/// `prepare` runs before every frame and returns the events that frame sees, so
/// a scenario can type, scroll, click or advance a progress bar while the real
/// layout code runs underneath.
pub fn measure(
    name: &'static str,
    ctx: &egui::Context,
    app: &mut App,
    physical: Vec2,
    zoom: f32,
    plan: Plan,
    mut prepare: impl FnMut(&mut App, usize) -> Vec<Event>,
) -> FrameStats {
    let Plan { warmup, frames } = plan;
    for index in 0..warmup {
        let events = prepare(app, index);
        frame(ctx, app, physical, zoom, index as f64 * 0.05, events);
    }
    let mut cycles = Vec::with_capacity(frames);
    let mut walls = Vec::with_capacity(frames);
    let mut shapes = 0;
    let mut repaint_frames = 0;
    let mut shortest: Option<f64> = None;
    for index in 0..frames {
        let events = prepare(app, warmup + index);
        let cost = frame(
            ctx,
            app,
            physical,
            zoom,
            (warmup + index) as f64 * 0.05,
            events,
        );
        shapes = cost.shapes;
        cycles.push(cost.cycles);
        walls.push(cost.wall);
        if cost.repaint_delay < Duration::MAX {
            repaint_frames += 1;
            let delay = cost.repaint_delay.as_secs_f64() * 1_000.0;
            shortest = Some(shortest.map_or(delay, |current: f64| current.min(delay)));
        }
    }
    // One calibration for the whole scenario: the cycles this thread really ran
    // per second of wall clock while it was drawing.
    let total_cycles: u64 = cycles.iter().flatten().sum();
    let total_wall: f64 = walls.iter().sum();
    let cpu = cycles.iter().all(Option::is_some) && total_cycles > 0 && total_wall > 0.0;
    let rate = if cpu {
        total_cycles as f64 / total_wall
    } else {
        0.0
    };
    let costs: Vec<f64> = cycles
        .iter()
        .zip(&walls)
        .map(|(sample, wall)| match sample {
            Some(count) if cpu => *count as f64 / rate * 1_000.0,
            _ => wall * 1_000.0,
        })
        .collect();
    FrameStats {
        name,
        unit: if cpu { Unit::Cpu } else { Unit::Wall },
        frames,
        median_ms: lerp(&costs, 0.5),
        p95_ms: lerp(&costs, 0.95),
        max_ms: costs.iter().copied().fold(0.0, f64::max),
        repaint_frames,
        repaint_delay_ms: shortest,
        shapes,
    }
}

fn text_of(length: usize) -> String {
    let mut text = String::with_capacity(length + 8);
    let mut line = 0;
    while text.len() < length {
        line += 1;
        text.push_str(&format!(
            "Line {line} of a very long story that keeps the editor busy while the writer types on.\n"
        ));
    }
    text.truncate(length);
    text
}

fn seeded_captions(cues: usize) -> App {
    let chunks: Vec<ChunkTiming> = (0..cues)
        .map(|index| ChunkTiming {
            text: format!("Cue {index} keeps a few words of the story on one line."),
            start_s: index as f64 * 0.9,
            end_s: index as f64 * 0.9 + 0.8,
            paragraph_end: index % 5 == 4,
        })
        .collect();
    let manifest = Manifest::new(
        std::path::PathBuf::from("C:/tmp/bench-story.mp3"),
        48_000,
        cues as f64 * 0.9,
        "bench",
        "af_heart",
        1.0,
        chunks,
    );
    let path = std::path::PathBuf::from("C:/tmp/bench-manifest.json");
    let mut app = App::headless();
    app.tab = Tab::Captions;
    app.caption_tab.entries = vec![Entry {
        manifest,
        path: path.clone(),
    }];
    app.caption_tab.selected = Some(path);
    app.captions_stale = false;
    app
}

fn wheel(center: Pos2, delta: f32) -> Vec<Event> {
    vec![
        Event::PointerMoved(center),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: Vec2::new(0.0, delta),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        },
    ]
}

fn click(center: Pos2) -> Vec<Event> {
    let mut events = vec![Event::PointerMoved(center)];
    for pressed in [true, false] {
        events.push(Event::PointerButton {
            pos: center,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    events
}

/// Runs every scenario at the baseline window size and returns one row per
/// scenario, in the order the report lists them.
pub fn run_all(frames: usize, warmup: usize) -> Vec<FrameStats> {
    let size = Vec2::new(SIZE.0, SIZE.1);
    let zoom = 1.0_f32;
    let plan = Plan { warmup, frames };
    let mut rows = Vec::new();

    // 1. Idle on Home: the page draws, nothing else happens.
    {
        let ctx = context(zoom);
        let mut app = App::headless();
        app.tab = Tab::Home;
        rows.push(measure(
            "idle on Home",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            |_, _| Vec::new(),
        ));
    }

    // 2. Typing into a 100,000-character story. One character per frame is the
    //    state change a keystroke makes; the editor re-lays out the whole text.
    {
        let ctx = context(zoom);
        let mut app = App::headless();
        app.tab = Tab::Home;
        app.text = text_of(100_000);
        rows.push(measure(
            "typing, 100,000 characters",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            |app, _| {
                app.text.push('x');
                Vec::new()
            },
        ));
    }

    // 3. Scrolling Settings with the wheel, pointer parked in the middle.
    {
        let ctx = context(zoom);
        let mut app = App::headless();
        app.tab = Tab::Settings;
        let center = Pos2::new(size.x * 0.6, size.y * 0.5);
        let mut direction = -60.0_f32;
        rows.push(measure(
            "scrolling Settings",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            move |_, _| {
                // Bounce off the ends so every frame really moves the page.
                direction = -direction.abs();
                wheel(center, direction)
            },
        ));
    }

    // 4. Captions with 2,000 cues in the timeline.
    {
        let ctx = context(zoom);
        let mut app = seeded_captions(2_000);
        rows.push(measure(
            "captions, 2,000 cues",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            |_, _| Vec::new(),
        ));
    }

    // 5. A dropdown open. The first form row on Settings is the Theme selector;
    //    a click opens its popup, which stays open for the timed frames.
    {
        let ctx = context(zoom);
        // The closure cannot borrow `ctx` mutably while `measure` holds it.
        let rows_ctx = ctx.clone();
        let mut app = App::headless();
        app.tab = Tab::Settings;
        let mut opened = false;
        let mut target = Pos2::ZERO;
        rows.push(measure(
            "dropdown open",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            move |_, index| {
                if !opened {
                    // Settle one frame first, then read the form rows and click.
                    if index == 1 {
                        let rows = crate::ui::widgets::form_rows(&rows_ctx);
                        if let Some(first) = rows.first() {
                            target = first.control.center();
                        }
                    }
                    if index >= 1 && target != Pos2::ZERO {
                        if index == 1 {
                            return click(target);
                        }
                        opened = true;
                    }
                    return Vec::new();
                }
                Vec::new()
            },
        ));
    }

    // 6. An export in progress, with progress events arriving.
    {
        let ctx = context(zoom);
        let mut app = App::headless();
        app.tab = Tab::Home;
        app.exporting = true;
        app.status = EngineStatus::Generating;
        let mut live = LiveJob::starting();
        live.progress = JobProgress::new(40);
        app.live = Some(live);
        rows.push(measure(
            "export in progress",
            &ctx,
            &mut app,
            size,
            zoom,
            plan,
            |app, index| {
                if let Some(live) = app.live.as_mut() {
                    let done = (index % 40) as u32 + 1;
                    live.progress
                        .apply(crate::engine::progress::ProgressUpdate {
                            stage: Stage::Synthesizing,
                            done,
                            total: 40,
                            chunk_seconds: Some(0.8),
                            chars_done: done as usize * 50,
                            chars_total: 2_000,
                            synthesis_seconds: done as f64 * 0.8,
                            audio_seconds: done as f64 * 1.7,
                        });
                }
                Vec::new()
            },
        ));
    }

    rows
}

/// The baseline table as Markdown, ready to paste into a document.
pub fn markdown(rows: &[FrameStats]) -> String {
    let unit = rows.first().map(|row| row.unit).unwrap_or(Unit::Cpu);
    let mut out = String::new();
    out.push_str(&format!(
        "| Scenario | Frames | Median {} ms | 95th percentile ms | Maximum ms | Repaint requests while idle |\n",
        unit.label()
    ));
    out.push_str("| --- | ---: | ---: | ---: | ---: | ---: |\n");
    for row in rows {
        out.push_str(&format!(
            "| {} | {} | {:.2} | {:.2} | {:.2} | {}/{} |\n",
            row.name,
            row.frames,
            row.median_ms,
            row.p95_ms,
            row.max_ms,
            row.repaint_frames,
            row.frames
        ));
    }
    out
}

/// The same table as plain text, for a terminal.
pub fn plain(rows: &[FrameStats]) -> String {
    let unit = rows.first().map(|row| row.unit).unwrap_or(Unit::Cpu);
    let mut out = String::new();
    out.push_str(&format!("frame cost per scenario, {} time\n", unit.label()));
    out.push_str(&format!(
        "{:<30} {:>7} {:>10} {:>10} {:>10} {:>14} {:>8}\n",
        "scenario", "frames", "median ms", "p95 ms", "max ms", "repaints idle", "shapes"
    ));
    for row in rows {
        out.push_str(&format!(
            "{:<30} {:>7} {:>10.2} {:>9.2} {:>10.2} {:>13} {:>8}\n",
            row.name,
            row.frames,
            row.median_ms,
            row.p95_ms,
            row.max_ms,
            format!("{}/{}", row.repaint_frames, row.frames),
            row.shapes
        ));
    }
    out.push_str("\nlast column: shapes drawn by the last frame\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wrapped so the release check is a runtime question, not a constant
    /// `clippy` can fold away.
    fn built_with_debug_assertions() -> bool {
        cfg!(debug_assertions)
    }

    /// The interface speed test. Release only, because a debug build of this
    /// crate runs the layout at `opt-level = 1` and would measure the compiler.
    ///
    /// ```text
    /// cargo test --release -- --ignored --nocapture ui_frames_within_budget
    /// ```
    #[test]
    #[ignore = "release only: run with cargo test --release -- --ignored"]
    fn ui_frames_within_budget() {
        assert!(
            !built_with_debug_assertions(),
            "this test measures release builds; run it with --release"
        );
        let rows = run_all(FRAMES, WARMUP);
        println!("{}", plain(&rows));
        for row in &rows {
            assert_eq!(row.frames, FRAMES);
            assert!(
                row.median_ms < 40.0,
                "{}: median frame {:.2} ms is over the 40 ms budget",
                row.name,
                row.median_ms
            );
            assert!(
                row.max_ms < 400.0,
                "{}: worst frame {:.2} ms is over the 400 ms budget",
                row.name,
                row.max_ms
            );
        }
        let idle = rows
            .iter()
            .find(|row| row.name == "idle on Home")
            .expect("the idle scenario ran");
        assert_eq!(
            idle.repaint_frames, 0,
            "an idle Home page asked for {} repaints in {} frames",
            idle.repaint_frames, idle.frames
        );

        // A dropdown has to actually be open for its row to mean anything.
        let ctx = context(1.0);
        let mut app = App::headless();
        app.tab = Tab::Settings;
        let size = Vec2::new(SIZE.0, SIZE.1);
        frame(&ctx, &mut app, size, 1.0, 0.0, Vec::new());
        let rows_before = crate::ui::widgets::form_rows(&ctx);
        let target = rows_before
            .first()
            .map(|row| row.control.center())
            .expect("the settings page drew a form row");
        let closed = frame(&ctx, &mut app, size, 1.0, 0.05, Vec::new()).shapes;
        frame(&ctx, &mut app, size, 1.0, 0.10, click(target));
        let opened = frame(&ctx, &mut app, size, 1.0, 0.15, Vec::new()).shapes;
        assert!(
            opened > closed,
            "clicking the Theme selector drew {opened} shapes, no more than the closed {closed}: the dropdown never opened"
        );
    }
}
