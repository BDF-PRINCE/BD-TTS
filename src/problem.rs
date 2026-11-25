//! Human-readable problems for the interface.
//!
//! Errors from the engine, the OS and the file system are useful in a log and
//! hostile in a window: they name paths, syscalls and library internals. This
//! module keeps that text out of the UI by turning it into a short title, one
//! plain sentence, and a useful next step. The technical message still reaches
//! the log; it is never rendered in a label or a tooltip.

/// The part of the app that failed, which chooses the fallback wording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Export,
    Model,
    Folder,
    Playback,
    Captions,
    Import,
    Engine,
    Settings,
}

/// A short, user-facing error with a next step. Never contains raw errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub title: String,
    pub message: String,
    pub hint: String,
}

impl Problem {
    pub fn custom(
        title: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            hint: hint.into(),
        }
    }

    pub fn export(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Export)
    }

    pub fn model(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Model)
    }

    pub fn playback(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Playback)
    }

    pub fn captions(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Captions)
    }

    pub fn import(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Import)
    }

    pub fn engine(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Engine)
    }

    pub fn settings(raw: impl Into<String>) -> Self {
        from_raw(raw.into(), Area::Settings)
    }

    /// The folder the user picked is not there any more.
    pub fn missing_folder() -> Self {
        Self::custom(
            "That folder is missing",
            "The chosen folder no longer exists.",
            "Choose an existing folder, or create it first.",
        )
    }

    /// Text controls were used before there was anything to work with.
    pub fn empty_text() -> Self {
        Self::custom(
            "Nothing to read yet",
            "The editor is empty.",
            "Write or paste a story, then try again.",
        )
    }

    pub fn no_voice() -> Self {
        Self::custom(
            "Choose a voice",
            "An export needs one of the available voices.",
            "Pick a voice from the list, then export again.",
        )
    }

    pub fn no_captions() -> Self {
        Self::custom(
            "No captions to write",
            "Every cue is empty or has no duration.",
            "Rebuild the cues from timings, then export again.",
        )
    }

    pub fn no_caption_name() -> Self {
        Self::custom(
            "Name the caption file",
            "The caption file needs a name.",
            "Type a file name in Destination, then export again.",
        )
    }
}

/// Turns one raw message into friendly copy. The match order matters: the most
/// specific causes are checked before the broad folder and engine fallbacks.
fn from_raw(raw: String, area: Area) -> Problem {
    let lower = raw.to_ascii_lowercase();

    if lower.contains("client id") || lower.contains("http 403") || lower.contains("status 403") {
        return Problem::custom(
            "Reddit needs an app ID",
            "Reddit only returns a thread to a registered app.",
            "Add a free Reddit app ID in Settings → Network, or paste the thread yourself.",
        );
    }
    if lower.contains("paste a reddit link") {
        return Problem::custom(
            "Paste a post link first",
            "The import needs the address of a Reddit post.",
            "Copy the post link from Reddit, paste it above, then fetch.",
        );
    }
    if lower.contains("rate limit") || lower.contains("http 429") || lower.contains("status 429") {
        return Problem::custom(
            "Reddit is asking us to wait",
            "Too many requests arrived in a short time.",
            "Wait a minute, then try the import again.",
        );
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return Problem::custom(
            "The request took too long",
            "The other side did not answer in time.",
            "Check the connection and try again.",
        );
    }
    if lower.contains("no text") || lower.contains("nothing to read") {
        return Problem::empty_text();
    }
    if lower.contains("choose a voice") {
        return Problem::no_voice();
    }
    if lower.contains("still loading") {
        return Problem::custom(
            "The model is still loading",
            "Kokoro needs a moment before it can generate speech.",
            "Wait for the status card to say Ready, then try again.",
        );
    }
    if lower.contains("already running") {
        return Problem::custom(
            "An export is already running",
            "Only one job can use the model at a time.",
            "Wait for this export to finish, then start the next one.",
        );
    }
    if lower.contains("file name") && lower.contains("caption") {
        return Problem::no_caption_name();
    }
    if lower.contains("no speech to caption") || lower.contains("no cues") {
        return Problem::no_captions();
    }
    if lower.contains("espeak") || lower.contains("phonem") {
        return Problem::custom(
            "The pronunciation engine is missing",
            "Speech cannot be prepared without it.",
            "Reinstall BD-TTS, or point BD_TTS_ESPEAK_DIR at an espeak-ng folder.",
        );
    }
    if lower.contains("voice") && !lower.contains("no voice") {
        return Problem::custom(
            "That voice could not be loaded",
            "The voice data is missing or unreadable.",
            "Pick another voice, or check the model's voices file.",
        );
    }
    if lower.contains("model")
        || lower.contains("onnx")
        || lower.contains("tensor")
        || lower.contains("inference")
        || lower.contains("execution provider")
    {
        return Problem::custom(
            "The speech model could not run",
            "Kokoro stopped before it could produce audio.",
            "Reload the model in Settings, or choose another model folder.",
        );
    }
    if lower.contains("no space") || lower.contains("disk full") {
        return Problem::custom(
            "There is no room on the disk",
            "The file could not be written.",
            "Free some space, then try again.",
        );
    }
    if lower.contains("permission")
        || lower.contains("access is denied")
        || lower.contains("os error 5")
    {
        return Problem::custom(
            "Windows would not allow that",
            "The app cannot write to this location.",
            "Choose a folder you own, or check its permissions.",
        );
    }
    if lower.contains("no audio output")
        || lower.contains("audio device")
        || lower.contains("output device")
        || lower.contains("no device")
    {
        return Problem::custom(
            "No audio output was found",
            "Playback needs a connected output device.",
            "Connect speakers or headphones, then press Play again.",
        );
    }
    if lower.contains("decode") || lower.contains("unsupported audio") {
        return Problem::custom(
            "This audio could not be played",
            "The file is damaged or uses an unsupported encoding.",
            "Export the story again, then reopen Captions.",
        );
    }
    if lower.contains("no speech") || lower.contains("could not be produced") {
        return Problem::custom(
            "No speech came out of that text",
            "The chosen voice could not pronounce these words.",
            "Try different wording or another voice.",
        );
    }
    if lower.contains("could not open") || lower.contains("open the folder") {
        return match area {
            Area::Playback => Problem::custom(
                "That audio file could not be opened",
                "The file is missing or another program has it locked.",
                "Export the story again, then reopen Captions.",
            ),
            Area::Captions => Problem::custom(
                "That caption file could not be opened",
                "The file is missing or another program has it locked.",
                "Choose another destination, then export again.",
            ),
            _ => Problem::custom(
                "That folder could not be opened",
                "Windows did not hand the folder to the file browser.",
                "Open it manually from File Explorer.",
            ),
        };
    }
    if lower.contains("folder")
        || lower.contains("directory")
        || lower.contains("path")
        || lower.contains("create_dir")
    {
        return match area {
            Area::Captions => Problem::custom(
                "The caption folder is unavailable",
                "The file could not be written there.",
                "Choose another folder in Destination, then export again.",
            ),
            Area::Folder => Problem::custom(
                "That folder could not be opened",
                "Windows did not hand the folder to the file browser.",
                "Open it manually from File Explorer.",
            ),
            _ => Problem::custom(
                "The export folder is unavailable",
                "Nothing could be written there.",
                "Choose an existing folder under Output, then try again.",
            ),
        };
    }

    match area {
        Area::Export => Problem::custom(
            "The export stopped",
            "The audio could not be finished.",
            "Your text is safe. Check the export folder and try again.",
        ),
        Area::Model => Problem::custom(
            "The model could not be loaded",
            "Kokoro is not ready to generate speech.",
            "Choose another model folder in Settings, then reload.",
        ),
        Area::Folder => Problem::custom(
            "That folder could not be opened",
            "Windows did not hand the folder to the file browser.",
            "Open it manually from File Explorer.",
        ),
        Area::Playback => Problem::custom(
            "Playback stopped",
            "The audio could not be played.",
            "Try again, or restart the app if it keeps happening.",
        ),
        Area::Captions => Problem::custom(
            "The captions were not saved",
            "The subtitle file could not be written.",
            "Check the destination and try again.",
        ),
        Area::Import => Problem::custom(
            "The import did not finish",
            "The post could not be read.",
            "Try the link again, or paste the text from the Clipboard tab.",
        ),
        Area::Engine => Problem::custom(
            "The speech engine needs attention",
            "Kokoro stopped before it could finish.",
            "Reload the model in Settings. Details are in the log.",
        ),
        Area::Settings => Problem::custom(
            "That setting could not be applied",
            "The app could not use this value.",
            "Change it again; if it persists, use the default.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(problem: &Problem) -> String {
        format!("{} {} {}", problem.title, problem.message, problem.hint)
    }

    #[test]
    fn raw_paths_and_os_errors_never_reach_the_ui() {
        let raw = r"create the output folder 'C:\Users\main\Secret\export' failed: Access is denied. (os error 5)";
        let problem = Problem::export(raw);
        let shown = joined(&problem);
        assert!(!shown.contains("C:\\"), "{shown}");
        assert!(!shown.contains("os error"), "{shown}");
        assert_eq!(problem.title, "Windows would not allow that");
    }

    #[test]
    fn onnx_failures_become_a_model_problem() {
        let problem = Problem::engine(
            "inference failed on C:/models/kokoro.onnx: Non-zero status code returned while running FusedMatMul",
        );
        assert_eq!(problem.title, "The speech model could not run");
        assert!(!joined(&problem).contains("FusedMatMul"));
        assert!(!joined(&problem).contains("C:/"));
    }

    #[test]
    fn a_missing_reddit_id_offers_the_settings_page() {
        let problem = Problem::import("Reddit answered HTTP 403: client ID is required");
        assert_eq!(problem.title, "Reddit needs an app ID");
        assert!(problem.hint.contains("Settings"));
    }

    #[test]
    fn playback_open_failures_stay_about_audio() {
        let problem = Problem::playback(
            "Could not open C:\\Users\\main\\Music\\story.mp3: The system cannot find the file specified.",
        );
        assert_eq!(problem.title, "That audio file could not be opened");
        assert!(!joined(&problem).contains("C:\\"), "{}", joined(&problem));
        let device = Problem::playback("The audio device could not be opened: no device");
        assert_eq!(device.title, "No audio output was found");
    }

    #[test]
    fn empty_text_has_one_clear_next_step() {
        let problem = Problem::export("There is no text to generate.");
        assert_eq!(problem, Problem::empty_text());
    }

    #[test]
    fn every_fallback_is_a_complete_sentence_with_a_hint() {
        let areas = [
            Area::Export,
            Area::Model,
            Area::Folder,
            Area::Playback,
            Area::Captions,
            Area::Import,
            Area::Engine,
            Area::Settings,
        ];
        for area in areas {
            let problem = from_raw("something unexpected".into(), area);
            assert!(!problem.title.is_empty(), "{area:?}");
            assert!(
                problem.message.ends_with('.'),
                "{area:?}: {}",
                problem.message
            );
            assert!(problem.hint.ends_with('.'), "{area:?}: {}", problem.hint);
        }
    }
}
