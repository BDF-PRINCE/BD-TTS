# Licences

BD-TTS itself is MIT licensed. It is built from, and ships with, other people's
work. This file lists everything that ends up in `dist\BD-TTS\`, plus the Rust
crates linked into the executable.

## Bundled files

| Component | Version | Licence | Notes |
| --- | --- | --- | --- |
| ONNX Runtime (`onnxruntime.dll`) | 1.22.0 | MIT | Unmodified official binary. Ships with ONNX Runtime's own third-party notices; see the project's `ThirdPartyNotices.txt`. |
| espeak-ng (`espeak\espeak-ng.dll`, `espeak\espeak-ng-data\`) | 1.52 | **GPLv3** | Unmodified library; the data folder is a trimmed subset (see below). |
| Inter (`Inter-Regular.ttf`, `Inter-Medium.ttf`, `Inter-Bold.ttf`) | v20 | SIL Open Font License 1.1 | Latin subset, compiled into the executable; licence text ships as `docs\Inter-OFL.txt`. |
| Playfair Display (`PlayfairDisplay-Bold.ttf`) | v40 | SIL Open Font License 1.1 | Latin subset, compiled into the executable; licence text ships as `docs\PlayfairDisplay-OFL.txt`. |

### espeak-ng and the GPL

espeak-ng is GPLv3. BD-TTS does not link against it at build time: the DLL is
loaded at run time with `LoadLibrary`/`dlopen` through `libloading`, and the app
works (minus speech) if the file is missing. The distributed DLL is unmodified;
its source is available from <https://github.com/espeak-ng/espeak-ng>.

If you redistribute `dist\BD-TTS\`, you are redistributing espeak-ng, so include
the GPLv3 text and keep the source offer intact:

- espeak-ng source: <https://github.com/espeak-ng/espeak-ng>
- GPLv3 text: <https://www.gnu.org/licenses/gpl-3.0.txt>

`scripts/package.ps1` copies `docs\README.md`, this file and both font licences,
but it does not bundle the GPLv3 text; add it before publishing a build that
contains `espeak\`.

### Trimmed espeak-ng data

The stock `espeak-ng-data` folder is about 18 MB. BD-TTS keeps only what English
synthesis needs, 1.6 MB in total:

```
espeak-ng-data/
  lang/              language definitions (kept: the English and base entries)
  voices/            voice definitions
  en_dict            English dictionary
  intonations        intonation patterns
  phondata           phoneme data
  phondata-manifest  manifest for phondata
  phonindex          index into phondata
  phontab            phoneme table
```

Removing the other languages does not change English output: the phoneme tests
compare token ids against the Python reference and pass with the trimmed data.
The data files are part of espeak-ng and stay under the GPLv3.

## The model

Kokoro v1.0 (`kokoro-v1.0.onnx`, `voices-v1.0.bin`) is Apache-2.0 but is **not**
distributed with BD-TTS. The app reads it from the user's models folder. Voice
style tables are the model's own data, in a NumPy `.npz` archive.

## Rust crates

Versions are the ones pinned in `Cargo.lock`; run `cargo metadata` for the exact
list including transitive crates, all of which are permissively licensed
(MIT / Apache-2.0 / BSD / ISC / Zlib / Unlicense) except the encoder noted below.

| Crate | Licence | Used for |
| --- | --- | --- |
| eframe / egui | MIT OR Apache-2.0 | window, widgets, text layout |
| rfd | MIT | native folder picker |
| ort | MIT OR Apache-2.0 | ONNX Runtime bindings |
| ndarray | MIT OR Apache-2.0 | tensor building |
| zip | MIT | reading the `.npz` voices archive |
| serde, toml | MIT OR Apache-2.0 | settings file |
| dirs | MIT OR Apache-2.0 | platform folders |
| tracing, tracing-subscriber, tracing-appender | MIT | logging |
| thiserror | MIT OR Apache-2.0 | error types |
| regex | MIT OR Apache-2.0 | phonemizer punctuation port |
| ebur128 | MIT | BS.1770 loudness and true peak |
| rubato | MIT OR Apache-2.0 | resampling to 44.1/48 kHz |
| hound | Apache-2.0 | WAV writing |
| flacenc | Apache-2.0 | FLAC writing |
| vorbis_rs | BSD-3-Clause | OGG Vorbis writing (builds its own libogg/libvorbis) |
| libloading | ISC | loading `espeak-ng.dll` at run time |
| **mp3lame-encoder** | **LGPL-3.0** | MP3 writing; wraps LAME |

### MP3 and the LGPL

`mp3lame-encoder` compiles the LAME library into the executable, and LAME is
LGPL-3.0. That makes the shipped binary a work that includes LGPL code. The
obligations are the usual ones: the LAME source must be available, and users must
be able to replace that part.

- LAME: <https://lame.sourceforge.io/> (LGPL-3.0)
- `mp3lame-encoder` crate: <https://crates.io/crates/mp3lame-encoder>

If you need a build that avoids the LGPL entirely, remove the `mp3lame-encoder`
dependency, drop the `Mp3` variant from `src/config.rs`, and delete the MP3 arm
in `src/engine/encode.rs`; the other three formats have no such requirement.

## Development-time downloads

A handful of files were fetched from the internet while the project was being
built, and are now checked in:

- `assets/fonts/Inter-*.ttf` and `assets/fonts/PlayfairDisplay-Bold.ttf`, plus
  their OFL texts, from the Google Fonts service (SIL OFL 1.1).
- `vendor/onnxruntime.dll`, copied from an existing ONNX Runtime installation
  (MIT, unmodified).

The application itself makes no network requests.
