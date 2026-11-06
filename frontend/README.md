# BD-TTS — PySide6 frontend

This is the new desktop frontend for BD-TTS. It keeps the tested Rust engine
(Kokoro/ONNX, espeak-ng, loudness, encoding, manifests) and replaces the
interface layer with a responsive PySide6 application.

## Run it

The Rust engine must be built once so the frontend can find its bridge binary.

```powershell
cargo build --release

py -3 -m venv .venv
.venv\Scripts\python -m pip install -r frontend\requirements.txt
.venv\Scripts\python frontend\run.py
```

The client looks for `target/release/bd-tts.exe`, then `target/debug/bd-tts.exe`.
Set `BD_TTS_ENGINE` to an absolute executable path to override that.

To use development models, place an `.onnx` graph and its voices `.bin` in
`%APPDATA%\BD-TTS\models` (or in the folder named by `BD_TTS_MODELS`). Real
synthesis is performed by the existing Rust engine; the Python process does not
load ONNX itself.

## What is in the UI

- **Generator** — script, model, voice, format, speed and output folder, with a
  measured chunk counter, elapsed time and re-derived ETA.
- **Captions Editor** — a split pane with a seekable waveform, transport,
  virtualized editable cues, inline timestamps and SRT export. The newest
  manifest starts loading as the window appears.
- **Production Queue** — batch entry, sequential jobs, per-job status and output,
  pause/cancel and retry-friendly error surfaces.
- **Benchmarks** — measured run tiles, live throughput/realtime plots and a
  50-run history table.
- **Global status bar** — Kokoro state (green ready, yellow processing, red
  error), live CPU/memory metrics and engine restart control.

## Architecture

```
PySide6 process (GUI thread)
        │  JSON command lines
        ▼
QProcess ──► bd-tts --engine-bridge
                 │
                 ├─ Kokoro ONNX session
                 ├─ chunking + synthesis + cache
                 ├─ loudness / resample / encode
                 └─ timing manifest
```

- `bdtts_ui/engine.py` is the only path that talks to the engine. It writes
  `{"cmd":"generate",...}` and receives progress/finished events on Qt signals.
- `bdtts_ui/workers.py` owns waveform decoding in a `QThread`, manifest/task work
  in `QThreadPool`, and system metrics.
- `bdtts_ui/models.py` contains the manifest parser, cue builder and
  `QAbstractListModel`/`QAbstractTableModel` implementations.
- `bdtts_ui/widgets.py` contains the cached waveform canvas, custom delegates and
  the fixed status bar. `theme.py` builds one QSS stylesheet and caches painted
  icons.

No widget is moved with raw coordinates; pages use layout managers and 8/16 px
spacing tokens. The waveform's base paint is cached to a device-pixel-ratio-aware
`QPixmap`; playhead updates only repaint the thin overlay.

## Verification

```powershell
.venv\Scripts\python -m unittest discover -s frontend\tests -v
cargo test --no-fail-fast
```

The Qt tests run offscreen and cover the cue builder, numeric ETA updates, latest
manifest selection, inline cue timing edits, virtual list usage, worker-thread
execution, status-bar centering at multiple widths, minimum-size layout fit and
the Rust bridge handshake. The bridge test is skipped if the Rust binary has not
been built.

Real 60 FPS during Kokoro synthesis cannot be measured without the model files;
the synthesis path is nevertheless outside the GUI process and all reported
progress comes from measured engine events.
