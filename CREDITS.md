# Credits

## BD-TTS

Created and maintained by **BDF-PRINCE** — [github.com/BDF-PRINCE](https://github.com/BDF-PRINCE).

Copyright (c) 2026 BDF-PRINCE. Released under the MIT License (see [LICENSE](LICENSE)).

## Speech model and engines

- **Kokoro-82M** — the text-to-speech model BD-TTS runs. Created by hexgrad.
  Model weights are downloaded separately and are not distributed with this
  repository.
- **ONNX Runtime** (Microsoft) — inference runtime for the Kokoro graph.
  MIT License. Redistributed as `vendor/onnxruntime.dll`.
- **espeak-ng** — phonemisation and the `espeak-ng-data` voice/phoneme files
  bundled in `vendor/espeak/`. espeak-ng is GPLv3; see its own licence for the
  terms that apply to that data and library.

## User interfaces

- **egui / eframe** by Emil Ernerfeldt and contributors — the original Rust
  desktop interface. MIT / Apache-2.0.
- **PySide6 (Qt for Python)**, © The Qt Company — the newer Python frontend.
  LGPLv3, with Qt's own licensing terms for the underlying Qt libraries.

## Rust crates

BD-TTS is built on the open-source Rust ecosystem. Its direct dependencies
include `ndarray`, `ort`, `rodio`, `hound`, `mp3lame-encoder`, `flacenc`,
`vorbis_rs`, `rubato`, `ebur128`, `rusqlite`, `serde`, `serde_json`, `toml`,
`tracing`, `regex`, `zip`, `png`, `ureq`, `rfd`, `libloading` and `sha2`,
each under its own licence (predominantly MIT and Apache-2.0). The complete
resolved set, with versions, is recorded in
[Cargo.lock](Cargo.lock); each crate's licence text ships with the crate.

## Fonts and artwork

- **Inter** — SIL Open Font License 1.1 (`assets/fonts/OFL-Inter.txt`).
- **Playfair Display** — SIL Open Font License 1.1
  (`assets/fonts/OFL-PlayfairDisplay.txt`).
- Application icons in `assets/` and `resources/`.

## Packaging

- **cargo-packager** — installer formats for Windows, Linux and AppImage.

If you believe a project or person is missing from this list, please open an
issue and it will be added.
