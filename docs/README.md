# BD-TTS

A small text-to-speech app for Windows, built in Rust. It runs Kokoro v1.0
(82M) through ONNX Runtime, reads phonemes with espeak-ng, and writes WAV, MP3,
FLAC or OGG files. Speech generation is entirely local; the optional Reddit
import is the only feature that uses the network, and there is no telemetry.

- Single native window (egui/eframe, glow backend), about a 9 MB release binary.
- Model work happens on a worker thread, so the window never stops responding.
- Every export can be cancelled; nothing half-written is left behind.
- 13 themes with contrast checked by tests; two bundled OFL fonts (Inter for the
  interface, Playfair Display for the wordmark).

## Running it

```powershell
cargo run --release
```

The first start needs a model (see below). The app looks for one in
`%APPDATA%\BD-TTS\models`, and, on a machine that already used the earlier Peak
TTS build, adopts `%APPDATA%\com.peaktss.studio\models` instead of asking for a
300 MB download. Nothing in that folder is modified.

## Building a distributable

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package.ps1
```

This builds the release binary and lays out `dist\BD-TTS\`:

| Path | What it is |
| --- | --- |
| `BD-TTS.exe` | the app |
| `onnxruntime.dll` | ONNX Runtime 1.22.0 (MIT) |
| `espeak\espeak-ng.dll` | espeak-ng (GPLv3) |
| `espeak\espeak-ng-data\` | trimmed voice data, 1.6 MB |
| `docs\` | this file, `LICENSES.md`, both font licences |

The UI font is compiled into the executable, so the folder is complete as it
stands: copy it anywhere, no installer and no runtime to install.

`-Zip` additionally writes `dist\BD-TTS-<version>-win64.zip`. `-SkipBuild` reuses
an existing `target\release\bd-tts.exe`.

The window icon comes from `resources\app-icon.png`, converted to
`resources\app.ico` by `scripts/make_icon.py` and compiled into the executable by
`build.rs` (plus the built-in runtime icon), so Explorer, the taskbar and the
window all show it. That step uses the Windows SDK's `rc.exe`; without it the
build still succeeds and keeps the default icon.

## Models

A model folder holds one `.onnx` graph and one voices archive (`voices-v1.0.bin`,
a NumPy `.npz` of `<voice>.npy` style tables). The app scans the models folder and
its immediate subfolders, so this works:

```
%APPDATA%\BD-TTS\models\
  kokoro-v1.0.fp32\kokoro-v1.0.fp32.onnx   voices-v1.0.bin
  kokoro-v1.0.int8\kokoro-v1.0.int8.onnx   voices-v1.0.bin
```

The model picker lists every graph it finds; the full-precision and int8 builds
of Kokoro v1.0 are both supported (int8 is smaller, slower on most CPUs, and the
names of its inputs differ, which the app detects). Anything that is not a Kokoro
v1.0 export is rejected with a message naming the missing input.

Two voices are offered, male first: `am_adam` (American male) and `af_alloy`
(American female). The voices archive carries 54; the rest are filtered out on
purpose so the picker stays short. The espeak-ng language follows the voice
(`af_*`/`am_*` → `en-us`).

## Using it

Home has the text on the left and the export controls on the right.

1. Pick a model and a voice.
2. Paste or type text. Sentences are grouped into chunks of about 300
   characters; a chunk that exceeds the model's 510-token limit is split again at
   a clause boundary.
3. Choose a format: WAV (16-bit PCM), MP3 (LAME, 128/192/256/320 kbps), FLAC or
   OGG Vorbis. `Ctrl+Enter` starts the export.
4. The progress bar shows which chunk is being generated, with a Cancel button
   next to it.

The finished file is written as `<name>.<ext>.partial`, closed, then renamed into
place. The rename retries when a virus scanner holds the file open, so a
successful export is always a complete file. The `File name` box on the Home tab
names the file; leave it empty and a name is derived from the first words of the
text. An existing file is never overwritten — a numbered suffix is added.

Loudness is matched across exports: one linear gain, with a −1.5 dBTP true-peak
ceiling. If reaching the target would clip, the gain is reduced to the ceiling
instead and the export reports `peak_limited` in the log, so a quiet recording is
never distorted to hit a number.

## Settings

| Group | Settings |
| --- | --- |
| Appearance | 13 themes and an accent colour |
| Folders | models folder, default export folder, both with `Open` |
| Audio | pause after a sentence / paragraph, loudness normalisation and target, sample rate (24 kHz native, or 44.1/48 kHz resampled) |
| Performance | CPU threads for inference, minutes of idleness before the model is unloaded |
| About | version, log folder, settings file |

## Reddit Import

The **Import** button above the story editor opens **Reddit Import**. It reads a
public Reddit post and its comments, lets you choose what to keep, shows a
cleaned narration preview, and imports that text into the normal editor — the
same text box, voices and export settings you already use. No audio is generated
during extraction.

1. **Paste a link.** `reddit.com`, `www.reddit.com`, `old.reddit.com`,
   `m.reddit.com`, `/s/` share links and `redd.it` short links are normalised;
   only reddit.com hosts are ever contacted.
2. **Choose content.** Post only, post plus all comments, post plus top comments,
   comments only, or individually selected comments. Limit the list to 10, 25,
   50, 100 or every available comment, sort by Top, Best, New or Old, and hide
   deleted or removed comments.
3. **Preview and import.** Toggle the title, subreddit introduction, usernames,
   pauses, the spoken transition and URL removal, then click **Import to TTS**.
   An empty editor receives the text immediately; otherwise you choose Replace
   or Append. The editor takes focus and the existing word/character counters
   update, after which you can edit and export normally.

Cleaning removes Reddit interface lines, Markdown emphasis and markers, HTML
entities, emoji, tracking/bare URLs and excess blank lines. Markdown links keep
their readable text. Comment hierarchy is preserved as nested replies, and the
preview and import use exactly the same pipeline.

### Credentials and setup

Reddit no longer answers its public JSON addresses for every connection: many
networks, VPNs and data-centre IPs now get HTTP 403 for `www.reddit.com/*.json`
even though the same post opens in a browser, and a JS challenge guards the HTML
page. An **installed-app client ID** is the supported way through — it is
anonymous (no account signs in, no password or secret is stored) and it is what
the importer falls back to. Without one, the Clipboard tab is the way in.

The app uses a descriptive `User-Agent`, at most one request per second, a 15 s
timeout, a 5 MB response cap and exponential backoff on HTTP 429. If Reddit
refuses the request (for example HTTP 403 when no client ID is configured or the
post is in a private or quarantined subreddit, HTTP 429 when rate-limited, or
HTTP 404 for a deleted post), the exact reason is shown; the app never
substitutes mock content.

An **installed-app client ID** lets the importer fetch through Reddit's OAuth
endpoint. Create one at
<https://www.reddit.com/prefs/apps> (type: *installed app*), then either:

- Settings → Network → **Reddit client ID**, or
- set the environment variable **`BD_TTS_REDDIT_CLIENT_ID`** before starting the
  app.

Only the client ID is used — this flow needs no client secret, and none is
stored. Environment variables are read at start-up and the settings value takes
precedence. The device identifier Reddit's installed-app grant expects is
generated once and kept in `%APPDATA%\BD-TTS\reddit-device-id.txt`.

Every value is clamped when it is read and when it is written, so a hand-edited
or stale `config.toml` cannot put the app in an unusable state. A config that
cannot be parsed is moved aside as `config.bad-<timestamp>` and the defaults are
used, with a note in the UI.

## Files and logs

| Location | Contents |
| --- | --- |
| `%APPDATA%\BD-TTS\config.toml` | settings |
| `%APPDATA%\BD-TTS\logs\bd-tts.log.<date>` | one line per start-up and per export |
| `%APPDATA%\BD-TTS\logs\crash-<timestamp>.txt` | written by the panic hook |
| `%APPDATA%\BD-TTS\models` | default model folder |
| `%LOCALAPPDATA%\BD-TTS\spool` | scratch audio, cleared at start-up |

Logging never takes the app down: if the log file cannot be created, messages go
to stderr and the app carries on.

## Troubleshooting

**The status card says "No model found".** The models folder is empty or holds no
`.onnx` + voices pair. Settings → Folders → `Open` shows what the app sees; use
`Choose…` to point it elsewhere. The folder needs both files.

**"espeak-ng was not found".** When running from source, `vendor\espeak\` must
exist next to the project. In a packaged build it is `espeak\` next to the
executable. Set `BD_TTS_ESPEAK_DIR` to override the search.

**"Could not load ONNX Runtime".** `onnxruntime.dll` belongs next to the
executable. When running from source the app also looks in `vendor\`.

**An export fails with a path in the message.** The message names the file, the
folder and the OS error, for example "write spool file C:\...\x.f32: Access is
denied (os error 5)". That is the piece of information needed to fix it: usually
a permissions problem or a folder that no longer exists.

**Leftover `.partial` files.** A crash or a forced power-off can leave one in the
export folder. They are deleted on the next successful export of the same name;
they are never read back.

## Privacy

No telemetry exists. Text, audio and settings stay on the machine. The only
outbound requests are made by Reddit Import, and only after you click **Fetch
Reddit post**: `reddit.com` (or `oauth.reddit.com` when a client ID is set) is
contacted for the link you pasted. The importer sends no cookies and does not
download media. Network access during development was also used for the Inter
and Playfair Display fonts.

## Development

```powershell
cargo test                      # 51 unit tests: phonemes, themes, config, audio, encoders
cargo test -- --ignored --nocapture   # real-model checks, needs ~350 MB of models
cargo clippy --all-targets
```

The ignored tests measure durations against the Python reference, exercise every
container, cancel mid-export, compare two voices, and print the real-time factor
for each model found. `BD_TTS_MODELS` points them at another models folder.

Token parity is enforced by unit tests: the token ids for five reference
sentences must match the Python `phonemizer` + Kokoro vocabulary exactly. The
espeak-ng pipeline is a port of `phonemizer`'s punctuation preservation and
post-processing, not a rewrite, which is why the ids match instead of merely
sounding similar.

Layout:

```
src/
  main.rs          entry point, logging, panic hook
  app.rs           state, frame loop, event handling
  theme.rs         13 palettes, design tokens, contrast helpers
  config.rs        settings, clamping, recovery
  models.rs        model and voice discovery
  paths.rs         file locations, safe replace, naming
  sys.rs           CPU count, shell integration
  ui/              sidebar, home, settings, widgets
  engine/
    phoneme.rs     espeak-ng FFI + phonemizer port
    vocab.rs       vocabulary, 510-token limit
    chunker.rs     text and phoneme splitting
    session.rs     ONNX Runtime session
    audio.rs       spool, loudness, resampling
    encode.rs      WAV/MP3/FLAC/OGG
    export.rs      the export pipeline
    worker.rs      the engine thread
```

## Licences

See `docs/LICENSES.md`. In short: the app's own code is MIT; espeak-ng is GPLv3
and ships as an unmodified DLL; ONNX Runtime is MIT; the bundled Inter and Playfair
Display fonts are under the SIL Open Font License; the Kokoro model is Apache-2.0
and is not distributed with
the app.
