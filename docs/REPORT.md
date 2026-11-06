# BD-TTS: build report

Everything below was measured on this machine (Windows, rustc/cargo 1.99.1,
3 physical cores reported by the app) against the user's existing Kokoro v1.0
models. Nothing in the models folder was modified; it was opened read-only.

## What is here

A single native executable plus two runtime dependencies. No installer, no
Python, no Node, no webview, no network code.

| File | Size | Note |
| --- | ---: | --- |
| `BD-TTS.exe` (release) | 9,124 KB | 9,343,488 bytes, 9.0 MiB; `lto="fat"`, `codegen-units=1`, `strip=true`, `panic="abort"` |
| `BD-TTS.exe` (debug) | 43,004 KB | 44,036,096 bytes; development only |
| `onnxruntime.dll` | 18,837 KB | 19,288,888 bytes, 1.22.0, MIT, unmodified |
| `espeak-ng.dll` + `espeak-ng-data` | 1,304 KB | 1,334,927 bytes in 252 files, trimmed from ~18 MB |
| `Inter-*.ttf` + `PlayfairDisplay-Bold.ttf` | 246 KB | 249,676 bytes, compiled into the exe, OFL 1.1 |
| `app-icon.png`, `app.ico` | 290 KB | 296,262 bytes, the ICO is compiled into the exe by `build.rs` |
| `dist\BD-TTS\` total | 29,287 KB | 28.6 MiB including docs |

The UI fonts are embedded, so the packaged folder is 28.6 MiB of which 18.4 MiB
is ONNX Runtime and 1.3 MiB is espeak-ng. The app itself is under 10 MiB.

## Token parity with the Python reference

The phonemizer is a port of `phonemizer`'s pipeline onto espeak-ng, not a
reimplementation, so token ids match exactly. These are enforced by the unit
tests, which would fail on any drift:

| Sentence | Tokens |
| --- | ---: |
| Hello world. | 14 |
| The quick brown fox jumps over the lazy dog. | 53 |
| Mr. Smith paid $3.50 on Jan. 5, 2024! | 99 |
| She said, "Wait… what?" | 24 |
| Kokoro runs entirely offline on your machine. | 50 |

The id sequences themselves (for example `[50,83,54,156,57,135,16,65,156,87,
158,54,46,4]` for "Hello world.") are asserted against the Python ground truth in
`src/engine/phoneme.rs`, so the vocabulary mapping, the punctuation preservation
and the post-processing are all covered.

## Durations against the Python reference

Full precision model, `af_heart`, speed 1.0 (measured before the picker was
narrowed to `am_adam` and `af_alloy`):

| Sentence | Reference | Measured |
| --- | ---: | ---: |
| Hello world. | 1.65 s | **1.65 s** |
| The quick brown fox jumps over the lazy dog. | 3.30 s | **3.30 s** |
| Mr. Smith paid $3.50 on Jan. 5, 2024! | not recorded | 6.08 s |
| She said, "Wait… what?" | not recorded | 2.00 s |
| Kokoro runs entirely offline on your machine. | not recorded | 3.40 s |

The two documented figures match to the sample. The other three are recorded for
future comparison; asserting a guessed number would only test the guess.

## Speed

Release build, one 6.7-second export (two chunks, ~12 s of speech text):

| Model | Generation | RTF |
| --- | ---: | ---: |
| Kokoro 82M · Full Precision | 4.8 s | **0.70** |
| Kokoro 82M · Quantized (int8) | 38.8 s | **5.81** |

Debug build, same work, shows the effect of unoptimised Rust around the graph:

| Model | RTF (debug) |
| --- | ---: |
| Full precision | 1.07 – 1.33 depending on container |
| int8 | 5.57 |

So the full-precision model runs faster than real time on this CPU (0.70 RTF,
about 1.4× real time), and int8 is roughly eight times slower than fp32. The int8
graph is the smaller download but is only worth using when memory matters; the
app supports it, does not recommend it.

## Loudness

Target −16 LUFS, ceiling −1.5 dBTP, one linear gain with a peak safety scale-down:

| Export | Raw | Gain | Final | Peak | Peak limited |
| --- | ---: | ---: | ---: | ---: | --- |
| fp32, 9.9 s, 2 chunks | −25.3 LUFS | +5.7 dB | −19.6 LUFS | −1.5 dBTP | yes |
| fp32, 6.7 s | −25.4 LUFS | +5.7 dB | −19.7 LUFS | −1.5 dBTP | yes |
| int8, 6.7 s | −24.7 LUFS | +5.7 dB | −19.0 LUFS | −1.5 dBTP | yes |

Every export is peak limited: Kokoro's speech has roughly an 18 dB crest factor,
so with a −1.5 dBTP ceiling about −19.5 LUFS is the loudest this material can be
without clipping. Nothing is clipped or distorted; the app stops at the ceiling
and reports that it did. To land on −16 LUFS you would need a dynamic limiter,
which this app deliberately does not have. Users who want every file to hit the
target should set the target to −19 LUFS in Settings, where it is reachable.

Container sizes for the same 9.9 s of audio, MP3 at 192 kbps:

| Format | Size |
| --- | ---: |
| WAV (16-bit PCM 24 kHz) | 463 KB |
| FLAC | 231 KB |
| MP3 | 193 KB |
| OGG Vorbis | 70 KB |

## Tests

`cargo test` — 51 tests, all passing:

- phoneme/token parity for five sentences, including straight and curly punctuation
- 13 themes: text contrast ≥ 4.5:1, muted labels ≥ 4:1, accent/state ≥ 3:1;
  borders are hairlines by design, so they are only required to differ from
  every surface
- config clamping and corrupt-config recovery
- `.npy`/`.npz` parsing, model scanning, version normalisation
- chunking: abbreviations, decimals, ellipses, paragraph flags, 300-character
  target, phoneme splits that never lose a phoneme
- loudness: a known tone measures its known level, normalisation hits the target,
  hot input is peak limited instead of clipped, silence produces no NaN
- resampling keeps duration; spool round-trip; PCM16 clamps
- every container starts with its signature

`cargo test -- --ignored` — 5 checks that need the real models, all passing:

- durations against the reference (above)
- every format exports a valid, non-empty, correctly signed file with no
  `.partial` left behind and a true peak under the ceiling
- cancelling mid-export returns a cancellation and leaves nothing behind
- RTF per model (above)
- different voices produce different audio

## Verified vs not verified

Verified on this machine:

- token ids against the Python reference, byte for byte
- durations for the two documented sentences, exact
- all four containers produced, non-empty, correctly signed, deleted `.partial`
- cancellation leaves no files
- loudness and peak limiting, measured with `ebur128`
- start-up, both from `target\debug` and from the packaged `dist\BD-TTS`: the app
  ran for 9 s, wrote its config, logged two models found, `espeak-ng ready` and one
  model loaded, and created no crash note — so the packaged layout finds its own
  `espeak\` folder and `onnxruntime.dll`
- packaged layout: `dist\BD-TTS` assembled and its size table produced

Not verified here, and worth knowing before shipping:

- **GUI behaviour beyond start-up.** The window, sidebar, tabs, sliders and the
  export flow are implemented and compile, but no automated UI test drives them.
  A human should click through one export in the packaged build.
- **Rename retry under a real lock.** The five-attempt retry on Windows errors 5
  and 32 is implemented; it has not been exercised with a virus scanner actually
  holding the file.
- **Resampled exports end to end.** 44.1/48 kHz resampling is unit tested; no
  export was produced at those rates and played back in an external player.
- **FLAC/OGG in external players.** Only container signatures are checked, not
  playback in VLC or Windows Media Player.
- **int8 parity beyond one export.** int8 produced valid audio at the expected
  duration, but its token durations were not compared sentence by sentence to
  Python.
- **Very long documents.** Chunking is tested synthetically up to a few thousand
  characters; a book-length paste has not been run.
- **Non-English speech.** Only the two American English voices are offered; the
  other 52 voices in the archive are filtered out and no other language is
  supported. There is no Urdu voice in Kokoro v1.0.
- **High-DPI scaling and multi-monitor.** The window follows the system DPI but was
  verified at 100% only.

## Deviations and decisions worth recording

1. **espeak-ng is bundled, not reimplemented.** A pure-Rust G2P would not match
   the Python reference token for token. The DLL is loaded at run time, so a
   missing file is a readable message rather than a link error. Data was trimmed
   from ~18 MB to 1.3 MB with identical output.
2. **First run adopts the earlier install.** If the default models folder is
   empty, `%APPDATA%\com.peaktss.studio\models` is used, so no 300 MB download is
   needed. Nothing there is written to; that is why the log reports
   `models=2` from that path.
3. **Loudness uses a single gain, not a limiter.** The brief asked for no clipping;
   a limiter would reach −16 LUFS but colour the audio. The trade-off is the
   ~3 dB undershoot documented above, reported as `peak_limited`.
4. **MP3 means LAME.** `mp3lame-encoder` is LGPL-3.0 and is compiled in. See
   `docs/LICENSES.md`; dropping MP3 removes the only copyleft dependency in the
   Rust tree.
5. **Development downloads.** The Inter and Playfair Display fonts (OFL) and
   `onnxruntime.dll` (MIT, copied from an existing local install) were fetched
   during development. The app itself makes no network requests.
6. **OGG was included.** `vorbis_rs` compiled and worked cleanly, so all four
   formats are offered rather than the mandatory two.

## Suggested next steps

1. Click through one export in `dist\BD-TTS\BD-TTS.exe` and one at 48 kHz.
2. Lower the default loudness target to −19 LUFS so exports hit it instead of
   being peak limited.
3. Add a small `--export <text> --out <file>` mode so the release binary can be
   timed without the GUI; that is how the RTF numbers above would be re-measured
   after a change.
4. Decide the MP3 question (keep LAME and document the LGPL, or drop MP3).
