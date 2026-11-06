# Synchronized subtitle export

BD-TTS can write a SubRip (`.srt`) file next to the exported audio. The captions
are short (usually two words), use the **words you typed**, and are timed against
the **finished export audio** — after normalisation, resampling and the speed
setting, not against a theoretical timeline rebuilt from the text.

The feature is off by default. Tick **Export captions (.srt)** on the Home tab,
export as usual, and you get:

```
Music/BD-TTS story.wav
Music/BD-TTS story.srt
```

The subtitle replaces the audio's extension, so `story.mp3` also becomes
`story.srt` — never `story.mp3.srt`. The audio is written first and is never
affected by anything that happens afterwards.

## What happens during an export

1. Kokoro synthesises the story, chunks are joined with the sentence and
   paragraph pauses, and the speed setting is applied — exactly as before.
2. The finished samples are loudness-normalised and resampled to the chosen
   sample rate, then encoded to the chosen format and moved into place.
3. Only then does the caption stage begin, working from that same final sample
   buffer:
   * it is resampled to 16 kHz mono f32 for the recogniser (a sample-rate
     conversion, so the duration — and therefore every timestamp — is unchanged);
   * `ggml-base.en.bin` is located, or downloaded once;
   * whisper.cpp transcribes the audio with token timestamps enabled;
   * the recognised words are aligned to your words;
   * every one of your words gets an interval, interpolated locally where the
     recogniser did not match;
   * the words are grouped into 1–3 word cues and written as UTF-8 `.srt`.

If step 3 fails for any reason — no network for the model download, a corrupt
model, recognition trouble, a permissions error — the audio is kept and the
reason is shown under the export button with the prefix `Captions:`.

## Model

| | |
|---|---|
| File | `ggml-base.en.bin` (English-only base model, ~148 MB) |
| Location | `%APPDATA%\BD-TTS\whisper\ggml-base.en.bin` (platform data dir) |
| Source | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en.bin` |
| Downloaded | Once, on the first export with captions enabled |
| Verified | ggml magic number + exact byte count from `Content-Length`; no official checksum is published, so this is format-level validation, not a cryptographic one |

The download goes to a `.download` temporary file and is only renamed into place
after validation, so an interrupted transfer can never be mistaken for a model.
Three attempts are made; each failure is reported.

The model is **not** bundled with the executable and **not** stored next to it, so
the app stays small and a packaged install finds the model after the first
download.

## Caption rules

* Two words per cue by default; one or three when the text or the speech needs it.
* A cue never spans a sentence end, a paragraph break, or a pause of 400 ms or
  more.
* Cues never overlap; if estimated boundaries cross, the earlier cue is shortened.
* Cues shorter than 120 ms are widened into the following silence only, never past
  the next cue.
* Punctuation, spelling, abbreviations (`28F`, `AITA`, `TL;DR`, `MIL`) and
  hyphenated words come from your text, never from the transcript.
* The last cue never runs past the end of the audio.

## Accuracy, honestly

Token timestamps in whisper.cpp are experimental; DTW alignment heads for
`base.en` improve them, but they remain estimates. Expect the start of a cue to
be within roughly 100 ms of the voice in clean speech, and a little more on
unusual words or strong accents. There is no cumulative drift, because unmatched
words are interpolated *locally* between their neighbours rather than the whole
file being stretched to fit.

## Importing into VN Video Editor

1. Export the audio with **Export captions (.srt)** ticked.
2. In VN, add the audio to the timeline.
3. Import the `.srt` through VN's subtitle/text import and place it on a text track.
4. Style it once (font, size, thick outline, vertical position), then apply that
   style to all cues.

Because the cues are two words long, use a large, thick "classic YouTube" style;
VN's "apply to all" keeps the styling consistent.

## Building from source

`whisper-rs` compiles whisper.cpp, so a source build needs CMake and libclang
(for bindgen). Both are kept project-local under `tools/`, and
[`.cargo/config.toml`](../.cargo/config.toml) points the build at them — a plain
`cargo build` needs no environment variables set by hand:

```toml
[env]
LIBCLANG_PATH = { value = "tools/libclang/clang/native", relative = true }
CMAKE = { value = "tools/cmake-3.31.6-windows-x86_64/bin/cmake.exe", relative = true }
```

Paths are resolved against the project root. Prepare `tools/` once:

```powershell
# libclang for bindgen — the PyPI wheel carries the DLL
py -3 -m pip install --target tools/libclang libclang

# portable CMake, no admin install: unzip
#   cmake-3.31.6-windows-x86_64.zip  ->  tools/cmake-3.31.6-windows-x86_64
```

`tools/` is build-only and is ignored by git (about 300 MB). If it is missing,
the build stops in `whisper-rs-sys` with *"Unable to find libclang"*; recreate it
with the commands above, or set `LIBCLANG_PATH` yourself. A system-wide CMake is
fine too: drop the `CMAKE` line and it is found on `PATH`.

* **A C++ compiler** (MSVC on Windows, GCC/Clang elsewhere) is still required.
* If bindgen cannot run at all, `WHISPER_DONT_GENERATE_BINDINGS=1` uses the
  crate's pre-generated bindings — but those are Linux layouts and fail the
  C-library size assertions on Windows, so libclang is the supported path there.

Prebuilt releases do not need any of this: the compiler runs once, when the
installer is built.

## Limitations

* English only (`base.en`, `set_language("en")`, translation disabled).
* No model picker: `base.en` is the default and the only one wired up. `small.en`
  would be a drop-in change to [`MODEL_FILE`](../src/caption/model.rs) if accuracy
  on hard audio mattered more than speed.
* Cancelling during the caption stage cancels the whole export, matching the
  existing behaviour of cancelling during synthesis: the audio file is removed so
  no half-finished export is left behind.
* The story text is never sent anywhere; recognition runs locally.
