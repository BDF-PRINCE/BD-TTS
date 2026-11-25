# BD-TTS — agent notes

## Running it (this checkout)
- **Build blocker (worked around in `.cargo/config.toml`):** this checkout lives at `.../Documents/Ai Projects/BD-TTS` — the space in `Ai Projects` breaks `cargo build`/`cargo run`. `mp3lame-sys`'s autotools `make install` splits the path at the space and dies with `install: target 'Projects/BD-TTS/...': No such file or directory`. The fix is to keep build output on a space-free path. `.cargo/config.toml` is **gitignored** and sets `[build] target-dir = "../../../bdtts-target"`, so plain `cargo build`/`cargo run` work here. On a fresh clone, either clone to a space-free path or recreate that file / set `CARGO_TARGET_DIR`. A symlink is not enough: Cargo resolves the physical working directory.
- Verified: plain `cargo build` from the repo succeeds and the binary launches with `DISPLAY=:1` (a display is required).
- `cargo run` starts the GUI app: `default-run = "bd-tts"` is set because the crate has three binaries. Benchmarks need an explicit bin and feature: `cargo run --release --features bench --bin bench-ui` or `... --bin bench-engine -- --model <models dir> --text story.txt`.
- Linux builds need eframe's `x11`/`wayland` features (keep them in `Cargo.toml`); without them winit has no backend.
- Use `--profile fast` for day-to-day release-speed builds; `release` is fat-LTO/strip/`panic = "abort"` and final-only. Never judge speed from `dev` (dependencies are already `opt-level = 3` there).

## Two UIs
- `README.md` covers the app, build and packaging. `frontend/` is the newer PySide6 UI; it drives the Rust binary over JSON lines (`bd-tts --engine-bridge`), and `bdtts_ui/engine.py` is the only engine client.
- Frontend: build the Rust binary first, then `.venv\Scripts\python frontend\run.py`. It resolves the binary through `bdtts_ui/paths.py` (`CARGO_TARGET_DIR`, the `target-dir` in `.cargo/config.toml`, `target/`, then `dist/BD-TTS`), or an absolute `BD_TTS_ENGINE` override. Tests: `.venv\Scripts\python -m unittest discover -s frontend/tests -v`.

## Verification
- `cargo test` (238 unit tests) also asserts `Packager.toml` version matches `Cargo.toml` and that the espeak resource path is `vendor/espeak/espeak-ng-data` — keep both in sync or tests fail.
- `cargo test -- --ignored --nocapture` runs real-model and network checks (~350 MB of models); `BD_TTS_MODELS` redirects the model folder.
- `cargo clippy --all-targets` and `cargo fmt --check` should both be clean.
- `.gitattributes` normalises text to LF; a CRLF working tree is not a code change.

## Runtime data and overrides
- Models: `%APPDATA%\BD-TTS\models` or `BD_TTS_MODELS`; each model dir needs one `.onnx` graph plus `voices-v1.0.bin`.
- From source, espeak data is `vendor/espeak/` next to the project and ONNX Runtime is `onnxruntime.dll` in `vendor/`; override with `BD_TTS_ESPEAK_DIR`. Other env overrides: `BD_TTS_DATA_DIR`, `BD_TTS_CACHE_DIR`, `BD_TTS_EXPORT_DIR`, `BD_TTS_BENCHMARKS`, `BD_TTS_REDDIT_CLIENT_ID`.
- `un-needed/` is a gitignored scratch folder for material that is not part of the source tree.
