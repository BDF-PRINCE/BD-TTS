# BD-TTS

An offline text-to-speech desktop app: it runs the **Kokoro v1.0 (82M)** model
through ONNX Runtime, phonemises with **espeak-ng**, and writes WAV, MP3, FLAC or
OGG files. Speech generation is entirely local — the optional Reddit import is
the only network feature, and there is no telemetry.

There are two interfaces on top of the same tested Rust engine:

- a native **egui/eframe** window (the shipped `bd-tts` binary, ~9 MB release),
- a newer **PySide6** frontend that drives that binary over JSON lines.

## Features

- Model work runs on a worker thread, so the window never stops responding.
- Every export is cancellable and nothing half-written is left behind: files are
  written as `<name>.<ext>.partial`, closed, then renamed into place.
- Loudness is matched across exports with a −1.5 dBTP true-peak ceiling.
- 13 themes with contrast checked by tests; two bundled OFL fonts (Inter for the
  interface, Playfair Display for the wordmark).
- Captions editor with a seekable waveform and SRT export, a production queue,
  and measured benchmark runs.

## Requirements

- Rust 1.87 or newer.
- Linux needs the X11/Wayland development packages for `eframe`.
- A Kokoro v1.0 model folder (one `.onnx` graph plus `voices-v1.0.bin`), placed in
  `%APPDATA%\BD-TTS\models` (Windows), `~/.local/share/BD-TTS/models` (Linux), or
  wherever `BD_TTS_MODELS` points.

## Running it

```powershell
cargo run --release
```

Use `--profile fast` for day-to-day release-speed builds; `release` is fat-LTO
and meant for final binaries.

> **Paths containing a space.** `mp3lame-sys`'s autotools install splits the path
> at the space and the build fails. Either clone somewhere without spaces, or set
> `CARGO_TARGET_DIR` to a space-free directory (this checkout keeps that in an
> untracked `.cargo/config.toml`).

## Building a distributable

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package.ps1
```

This builds the release binary and lays out `dist\BD-TTS\` with `BD-TTS.exe`,
`onnxruntime.dll`, the espeak-ng DLL and data, and documentation. Copy that
folder anywhere; there is no installer and no runtime to install.

`-Zip` also writes `dist\BD-TTS-<version>-win64.zip`; `-SkipBuild` reuses an
existing `target\release\bd-tts.exe`.

## The PySide6 frontend

Build the Rust binary first so the frontend can find its bridge.

```powershell
cargo build --release
py -3 -m venv .venv
.venv\Scripts\python -m pip install -r frontend\requirements.txt
.venv\Scripts\python frontend\run.py
```

It looks for the engine next to the Cargo target directory (including a
`target-dir` configured in `.cargo/config.toml`), then `dist\BD-TTS\`. Set
`BD_TTS_ENGINE` to an absolute path to override that.

## Tests

```powershell
cargo test
cargo clippy --all-targets
.venv\Scripts\python -m unittest discover -s frontend\tests -v
```

`cargo test` covers 238 unit tests. `cargo test -- --ignored` additionally runs
the real-model and network checks, which need ~350 MB of models and access to
reddit.com.

## Layout

| Path | What it is |
| --- | --- |
| `src/` | the Rust engine, egui interface and benchmark binaries |
| `frontend/` | the PySide6 interface and its tests |
| `assets/` | icons and the two bundled fonts |
| `resources/` | source images for the icon scripts |
| `scripts/` | icon generation and packaging scripts |
| `vendor/` | ONNX Runtime DLL and espeak-ng + its data |
| `docs/golden.json` | reference hashes for the benchmark suite |

## Licence

MIT — see [LICENSE](LICENSE). BD-TTS bundles third-party work under its own
terms, notably **espeak-ng** (GPLv3), **ONNX Runtime** (MIT), **egui/eframe**
(MIT/Apache-2.0) and **Qt for Python** (LGPLv3); the full list is in
[CREDITS.md](CREDITS.md). Model weights are not distributed with this repository.
