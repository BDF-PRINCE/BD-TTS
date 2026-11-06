# Performance

**Judge speed only with `--release` or `--profile fast`, never with a plain debug
build.** Debug builds keep this crate at `opt-level = 1`, add debug assertions,
and would measure the compiler rather than the program. The dependencies are
optimised in every profile, so a debug number looks plausible and is not.

## How to measure

```text
cargo run --release --features bench --bin bench-ui
cargo run --release --features bench --bin bench-ui -- --frames 200 --markdown
cargo test --release -- --ignored ui_frames_within_budget --nocapture

cargo run --release --features bench --bin bench-engine -- \
    --model "C:\Users\main\AppData\Roaming\com.peaktss.studio\models" \
    --text target\bench\text.txt
```

`bench-ui` and `bench-engine` are built only with `--features bench`, so a plain
`cargo build --release` still produces one executable and nothing else.

## Method

Everything below was measured on this computer against the existing Kokoro v1.0
models in `C:\Users\main\AppData\Roaming\com.peaktss.studio\models\` (opened
read-only; nothing there was modified or copied into git).

The interface is measured headlessly: `App::draw` runs under
`egui::Context::run_ui` with a `RawInput`, which is the same code path the
windowed build takes. There is no GPU present, so a frame's cost is layout and
painting work, not presenting. The clock is this thread's own processor time,
read from `QueryThreadCycleTime` and divided by the cycles per second the thread
actually achieved during the same scenario: `GetProcessTimes` only advances on
the 15.6 ms scheduler tick and rounds almost every frame to zero.

Each scenario discards 30 warm-up frames, then times 60 frames at 1280 × 720
with a zoom factor of 1.0. Repeat the run and trust the steady figure: a run
started immediately after a long compile reads 1.6 to 2.4 times slower on every
row, because the clock is still recovering from the build. The table below is the
per-scenario median of three consecutive runs on an otherwise idle machine.

The same table is printed by `ui_frames_within_budget`, a release-only test
marked `#[ignore]`, which also fails if a scenario exceeds its budget.

## Interface, baseline

Processor time per frame, 60 frames after 30 warm-up frames:

| Scenario | Frames | Median | 95th percentile | Maximum | Repaints requested while idle |
| --- | ---: | ---: | ---: | ---: | ---: |
| idle on Home | 60 | 0.44 ms | 0.50 ms | 0.59 ms | 0 of 60 |
| typing, 100,000 characters | 60 | 1.54 ms | 1.64 ms | 1.74 ms | 0 of 60 |
| scrolling Settings | 60 | 0.68 ms | 0.72 ms | 0.77 ms | 60 of 60 |
| captions, 2,000 cues | 60 | 2.02 ms | 2.27 ms | 2.46 ms | 0 of 60 |
| dropdown open | 60 | 0.71 ms | 0.78 ms | 0.86 ms | 0 of 60 |
| export in progress | 60 | 0.57 ms | 0.67 ms | 0.73 ms | 60 of 60 |

What the rows mean:

- **idle on Home** draws nothing new and asks for no repaint. An idle page must
  cost zero repaints, and it does.
- **typing, 100,000 characters** appends one character per frame, which is the
  state change a keystroke makes; the editor re-lays out the whole story.
- **scrolling Settings** feeds a wheel event every frame, so a repaint request
  per frame is correct there: it is responding to input.
- **captions, 2,000 cues** draws the cue list of a two-thousand-segment export.
- **dropdown open** clicks the Theme selector once and leaves its popup open
  (the popup raises the drawn shape count from 130 to 151).
- **export in progress** advances a `JobProgress` every frame, as progress
  events do, and the app asks for a repaint every 100 ms by design.

The tallest steady frame is 2.46 ms, in the caption list: every scenario fits
inside a 16.67 ms frame at 60 frames per second with a wide margin, and the idle
case asks for no repaint at all.

## Engine, baseline

Voice `af_heart`, speed 1.0, 3 engine threads (the app's default), one 15-second
passage of three paragraphs. Real-time factor is **`t_generation / t_audio`**,
where lower is faster; the app's own `ExportStats.realtime_factor` field is the
inverse (`audio / generation`) and is used for the live telemetry only.

| Model | Chunks | Audio s | Generation s | Real-time factor |
| --- | ---: | ---: | ---: | ---: |
| Kokoro 82M · Full Precision | 1 | 15.15 | 12.13 | 0.800 |
| Kokoro 82M · Quantized (int8) | 1 | 15.07 | 98.29 | 6.520 |

Full precision runs faster than real time (0.800). The int8 graph is 8.2 times
slower, which is why the app supports it but does not recommend it.

### Cost of each chunk stage

Median and maximum over the chunk's segments and pieces, in milliseconds:

| Chunk stage | Full Precision median | Full Precision max | int8 median | int8 max |
| --- | ---: | ---: | ---: | ---: |
| normalize (text) | 0.004 | 0.004 | 0.008 | 0.008 |
| phonemize | 0.926 | 1.565 | 0.465 | 0.630 |
| tokenize | 0.029 | 0.053 | 0.019 | 0.033 |
| inference | 4676.472 | 5718.720 | 36141.507 | 48031.156 |
| fades | 0.001 | 0.001 | 0.000 | 0.000 |
| spool write | 0.158 | 1.543 | 0.107 | 0.452 |

Inference is 99.97 % of the generation loop on both models. Normalisation,
phonemisation, tokenisation, fades and spool writes together are under 2 ms per
segment: there is nothing to win there, and any optimisation has to aim at the
graph. Chunking the whole document once costs 8.19 ms (full precision) or
1.33 ms (int8) and is not repeated per chunk.

### Cost of each export stage

One export at 48 kHz, 16-bit WAV, loudness target −16 LUFS, in milliseconds:

| Export stage | Full Precision | int8 |
| --- | ---: | ---: |
| loudness (measure) | 19.81 | 17.42 |
| gain (normalise, includes its own measurement pass) | 33.09 | 34.26 |
| resample 24 kHz to 48 kHz | 113.18 | 118.04 |
| encode | 40.24 | 28.26 |
| file write (move into place) | 0.29 | 0.22 |

The finishing stages total about 0.2 s, so for full precision they are 1.7 % of a
12.1 s generation; for int8 they are 0.2 % of 98 s.

Raw loudness before normalisation measured −25.4 LUFS (full precision) and
−25.8 LUFS (int8).

## Golden audio

Ten WAV files, five fixed sentences for each model, generated by the unchanged
`export::run` path: 24 kHz, mono, 16-bit PCM, −16 LUFS target, voice `af_heart`,
speed 1.0.

| | |
| --- | --- |
| Folder | `C:\Users\main\AppData\Roaming\com.peaktss.studio\golden\` |
| Manifest | `docs/golden.json` (name, sample count and SHA-256 per file) |
| Files | `kokoro-82m-v1-0-fp32\golden-0.wav` … `golden-4.wav`, and the same five under `kokoro-82m-v1-0-int8\` |

The audio itself is deliberately outside git. Regenerate it, or check it, with:

```text
cargo run --release --features bench --bin bench-engine -- \
    --model "C:\Users\main\AppData\Roaming\com.peaktss.studio\models" \
    --text target\bench\text.txt \
    --golden "C:\Users\main\AppData\Roaming\com.peaktss.studio\golden"
```

The generator empties the two model folders of WAV files first, so a rerun always
writes the same ten names.

## What these numbers do not cover

- **No window, no GPU, no vsync.** The headless harness measures layout and
  tessellation. It cannot measure texture upload, driver time or the cost of
  presenting a frame.
- **Processor time, not latency.** A frame's own cost is reported; time spent
  descheduled is not attributed to it.
- **One machine.** These are this computer's numbers at 3 threads. A different
  core count changes the inference figures.
- **One passage.** The engine tables come from a single 15-second text; per-chunk
  costs vary with sentence length.
- **The synthesis cache is bypassed** by the engine benchmark, so the numbers are
  always real inference. The golden files are written through `export::run`,
  which does use the cache; a cache hit returns byte-identical samples, so the
  hashes do not depend on cache state.

## Interface after the repaint and caching work

Same harness, same machine, three consecutive runs with nothing else running;
the figures are the median of those three runs.

| Scenario | Median | 95th percentile | Maximum | Repaints while idle |
| --- | ---: | ---: | ---: | ---: |
| idle on Home | 0.54 ms | 0.74 ms | 1.53 ms | 0 of 60 |
| typing, 100,000 characters | 1.58 ms | 2.65 ms | 4.19 ms | 0 of 60 |
| scrolling Settings | 0.96 ms | 1.47 ms | 1.81 ms | 60 of 60 |
| captions, 2,000 cues | 0.77 ms | 1.12 ms | 1.59 ms | 0 of 60 |
| dropdown open | 1.25 ms | 1.81 ms | 2.24 ms | 0 of 60 |
| export in progress | 0.81 ms | 1.06 ms | 1.30 ms | 60 of 60 |

Against the target of zero idle repaints and a 95th percentile at or under
4 ms in every scenario:

- **Zero repaints while idle: met** in all six scenarios.
- **95th percentile: met** in all six, between 0.74 ms and 2.65 ms against the
  4 ms target. The worst frame anywhere in the table is 4.19 ms, in typing.

The caption row is the one that took the work. Its 95th percentile read 6.04 ms
before the segment list was shared, with the same body of code otherwise drawn.

### What changed

- Repaints are asked for only while an export runs (33 ms, matching the
  thirty-times-a-second bar) or while the engine is loading (250 ms, text only).
  Nothing requests a repaint on an idle page.
- Text readouts read a clock that ticks four times a second; progress events are
  coalesced to the newest per frame and applied at most ten times a second.
- The draw function no longer touches the disk. Model sizes come from a cache
  refreshed when the window regains focus or the folder is rescanned, and the
  model, voice and phonemizer scan runs on its own thread so the window is shown
  before any of it finishes.
- Word and character counts, the planned chunk count and the duration estimate
  are cached per text, dictionary and speed. Above 20,000 bytes they are
  measured on a worker thread once the typist pauses; nothing is copied while
  the text is still changing.
- The caption cue list uses `ScrollArea::show_rows` with a fixed row height, so
  only the visible cues are built and laid out.
- The selected manifest's segment list is shared instead of copied. Every card
  on the Captions page copied the whole manifest, segment strings included, on
  every frame, and the page lays out every card whether or not it is scrolled
  into view. For a long export that was thousands of allocations a frame; it is
  now one reference count.
- An export clears the Windows process power throttle and asks the system to
  stay awake for its duration, and restores both when it ends, fails or is
  cancelled.
