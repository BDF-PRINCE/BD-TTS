# Changelog

## 0.4.0

- **The model stays resident.** Kokoro is loaded once and reused across exports,
  and changing the CPU thread count reloads it immediately. Idle unloading is
  off by default.
- **Faster, steadier generation.** Text is packed into roughly 100–200 estimated
  tokens, short paragraphs are merged instead of producing micro-chunks, and
  paragraph and `[long pause]` boundaries are preserved as separate segments.
- **Live progress.** Home shows the current stage, `n / total` chunks, elapsed
  time, a measured s/chunk rate, dynamic remaining time, ETA clock and Cancel;
  the same job follows the user on other tabs. A new Benchmark tab keeps the
  last ten runs with RTF, characters per second, CPU use and provider details.
- **Captions grew into an editor.** The newest export and its text are selected
  automatically; cues can be edited inline, sought and played back, and exported
  as SRT, VTT or ASS. History is never pruned, and a saved captions file is left
  untouched by a new generation.
- **Clean start-up.** The editor starts empty while a non-empty `draft.txt` is
  archived under `history/drafts/`; audio, manifests and saved captions remain.

## 0.3.0

- **Reddit Import reaches the comments.** The panel now reads a post and its
  nested replies through the public post endpoint, expands `more` placeholders
  for "All available", and keeps the result in a short-lived in-memory cache.
  Share, `old.reddit`, mobile and `redd.it` links are normalised to one
  canonical post URL.
- **Choose exactly what to import.** Post only, post plus all or top comments,
  comments only, or individually selected comments; 10/25/50/100/all limits;
  Top/Best/New/Old ordering; and a hide-deleted filter.
- **Narration formatting.** Optional title, subreddit introduction, usernames,
  short comment pauses, a longer post-to-comments pause, the spoken
  "Here are the comments." transition, and complete URL or username removal.
  A live preview shows the exact text before import.
- **Existing editor, one data path.** Import replaces or appends through the
  current editor state, after confirmation when text already exists. Extraction
  never generates audio; the imported text stays editable and works with every
  voice, speed, format and pause setting.
- **Clearer failures and setup.** Invalid, private, deleted, rate-limited and
  oversized requests report the actual reason. `BD_TTS_REDDIT_CLIENT_ID` can
  supply the optional installed-app client ID without writing it to settings.
  A 401/403 now names Reddit's client-ID requirement instead of guessing at a
  private subreddit, with a link to the app page under both the refusal and
  Settings → Network.
- **One-time note on start-up.** While the import is on and has no client ID, a
  note explains why Fetch would return HTTP 403, with **Add Reddit API** (opens
  Settings, scrolled to Network), **Stay anonymous**, and a **Do not show
  again** box that is remembered in `config.toml`.

## 0.2.0

The layout rebuild. The window now decides the layout instead of the other way
around, so nothing is laid out against a stale or wrongly scaled size.

- **Layout rebuild.** The root is a fixed 220 px side panel plus a central panel
  that takes exactly the remainder; all content sits in one centred column of at
  most 1280 px with 24 px padding. No fixed heights remain, so the editor, the
  settings cards and the pinned export bar all follow the window at 900×600,
  1280×720 and 1920×1080. Below 900 px of content width Home stacks the editor
  above the settings.
- **Scrolling fixes.** One vertical `ScrollArea` per region, each with its own
  `id_salt` and `auto_shrink([false, false])`, always the outermost widget of
  the region so the wheel also works over the margins. The Home right column
  scrolls its cards while the Export bar stays pinned below them, so the export
  controls are reachable at every size.
- **Zoom.** Applied once through `set_zoom_factor` at start-up and only again
  when the setting changes. `pixels_per_point` is never set by hand and the
  viewport inner rect is never divided by the scale a second time.
- **Scroll bars take layout space.** The whole app uses egui's solid scroll
  style (10 px bar, 8 px gutter, never floating), so a bar can no longer be
  drawn on top of text or a card border. The outer `ScrollArea` around the Home
  left column is gone: the editor's own bar is the only one in that column, the
  word counter sits outside the scrolled box, and the right column and Settings
  follow the same rule.
- **Headers line up.** The sidebar lost its accent bar and tagline; the wordmark
  and the nav icons now share one left edge, and the sidebar header and the page
  title row are both 72 px, so their dividers sit on the same y.
- **Status card.** 16 px bottom margin and the nav inset, driven by the engine
  events every page shares: Loading, Ready, Generating · chunk n of N, Idle,
  Error (short reason, full text in the tooltip) and No model, with the second
  line naming the device and model. The editor keeps 24 px below it.
- **Charcoal Dark theme.** The old near-black with a blue tint is replaced by
  neutral charcoal steps (page `#1e1e1e`, sidebar `#191919`, card `#272727`,
  input `#2f2f2f`, border white at 9 %, text `#e8e8e8`, secondary `#a8a8a8`) that
  keep 4.5:1 for text and 3:1 for borders and icons. The other 12 themes are
  unchanged.
- **Settings.** No over-scroll any more: the scrollable height is the real
  content plus 24 px. Audio (pause after sentence and paragraph, loudness
  normalisation with LUFS target, output sample rate), Performance (CPU threads,
  unload after idle minutes), Network and About are back next to Appearance and
  Folders, and every folder row uses one grid: 240 px label column, flexible
  middle-ellipsised path, right-aligned buttons.
- **Captions tab.** A new tab between Home and Settings. Every successful audio
  export writes a timing manifest (real sample counts plus the inserted pauses)
  to `<cache>/manifests/<stem>-<timestamp>.json`, newest 20 kept. The tab picks
  one of those exports and writes a timed `.srt` atomically — 42 characters per
  line, at most two lines, one second minimum, sentence splits, timing offset —
  without any inference and without touching the audio export. Audio export no
  longer has a caption toggle and never writes `.srt` itself.
- **Reddit import.** Import a post, a subreddit listing or the clipboard from
  the Home header. Only reddit.com and redd.it hosts are fetched, over a
  blocking rustls client with a 15 s timeout, 5 MB cap, at most three redirects,
  one request per second and exponential backoff on 429, always on a cancellable
  worker thread. Network settings add the enable switch, an optional installed-app
  client ID and "Hide NSFW posts". Selected posts are cleaned, pasted as one
  undoable edit, and carry a copyable source line; the editor autosaves to
  `draft.txt` and is restored at start-up.
- **Icon.** The window and the executable use the bundled icon, decoded from
  the PNG at start-up and embedded as a resource on Windows.
- **Status card wording.** Two lines that always name the model
  (`CPU · Kokoro 82M v1.0.0`), so a bare model version can never be mistaken
  for the app version.
- **Version.** 0.2.0 is the single source of truth: `Cargo.toml`, the About
  page, the executable's `FileVersion`/`ProductVersion` (`0.2.0.0`) and the
  packager config all read the same value.
