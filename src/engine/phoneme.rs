//! Grapheme-to-phoneme using `espeak-ng`, loaded at run time.
//!
//! The pipeline mirrors the Python reference exactly:
//!   1. [`Punctuation`] strips punctuation from the text and remembers where it
//!      was, so the words are phonemised on their own;
//!   2. every fragment goes through `espeak_TextToPhonemes` in IPA mode with
//!      `_` as the phoneme separator and punctuation disabled;
//!   3. the punctuation is put back, then symbols outside the model vocabulary
//!      are dropped.
//!
//! Doing it in that order is what makes the token ids identical to the ones
//! produced by the Python `phonemizer` package, which is what the model was
//! trained on.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use libloading::Library;

use crate::error::{AppError, Result};

/// `espeak_AUDIO_OUTPUT_SYNCHRONOUS`
const AUDIO_OUTPUT_SYNCHRONOUS: i32 = 0x02;
/// `espeakCHARS_UTF8`
const TEXT_MODE_UTF8: i32 = 1;
/// IPA output with `_` between phonemes: `(ord('_') << 8) | 0x02`.
const PHONEMES_MODE: i32 = 0x5F02;

/// Marks phonemizer treats as punctuation by default.
const PUNCTUATION_MARKS: &str = ";:,.!?¡¿—…\"«»“”(){}[]";

#[repr(C)]
struct EspeakVoice {
    name: *const std::os::raw::c_char,
    languages: *const std::os::raw::c_char,
    identifier: *const std::os::raw::c_char,
}

type FnInitialize = unsafe extern "C" fn(i32, i32, *const std::os::raw::c_char, i32) -> i32;
type FnListVoices = unsafe extern "C" fn(*const EspeakVoice) -> *const *const EspeakVoice;
type FnSetVoiceByName = unsafe extern "C" fn(*const std::os::raw::c_char) -> i32;
type FnTextToPhonemes =
    unsafe extern "C" fn(*mut *const std::os::raw::c_char, i32, i32) -> *const std::os::raw::c_char;

/// espeak-ng keeps process-global state that cannot be initialised twice in
/// one process, so the library is loaded once and shared behind a mutex.
fn instance() -> &'static Mutex<Option<Espeak>> {
    static INSTANCE: OnceLock<Mutex<Option<Espeak>>> = OnceLock::new();
    INSTANCE.get_or_init(|| Mutex::new(None))
}

/// Runs `f` with the process-wide espeak-ng instance, loading it on first use.
pub fn with_espeak<R>(f: impl FnOnce(&mut Espeak) -> Result<R>) -> Result<R> {
    let cell = instance();
    let mut guard = cell.lock().map_err(|_| {
        AppError::Message("espeak-ng state is unusable after a previous failure".into())
    })?;
    if guard.is_none() {
        *guard = Some(Espeak::load()?);
    }
    match guard.as_mut() {
        Some(espeak) => f(espeak),
        None => Err(AppError::Message("espeak-ng is unavailable".into())),
    }
}

/// Loads espeak-ng if it has not been loaded yet, so the UI can report a
/// missing installation without waiting for the first export.
pub fn ensure_loaded() -> Result<()> {
    with_espeak(|_| Ok(()))
}

/// A loaded espeak-ng library plus its voice table.
pub struct Espeak {
    // Kept alive for the lifetime of the function pointers below.
    _library: Library,
    set_voice_by_name: FnSetVoiceByName,
    text_to_phonemes: FnTextToPhonemes,
    list_voices: FnListVoices,
    /// "en-us" -> "gmw/en-US"
    languages: HashMap<String, String>,
    current: Option<String>,
    pub data_dir: PathBuf,
    pub version_rate: i32,
}

impl Espeak {
    /// Loads the espeak-ng shared library and its data, searching next to the
    /// executable first so a packaged build never depends on the working
    /// directory.
    pub fn load() -> Result<Self> {
        let (dll, data) = locate_espeak().ok_or_else(|| {
            AppError::Message(format!(
                "espeak-ng was not found. Expected {} and espeak-ng-data next to the executable \
                 (looked in {}).",
                library_names().join(" / "),
                describe_search_paths()
            ))
        })?;
        Self::load_from(&dll, &data)
    }

    pub fn load_from(dll: &Path, data: &Path) -> Result<Self> {
        // SAFETY: the library stays alive inside `self` for as long as any of
        // the copied function pointers can be called.
        let library = unsafe { Library::new(dll) }.map_err(|e| {
            AppError::Message(format!(
                "Could not load espeak-ng from {}: {e}",
                dll.display()
            ))
        })?;

        let initialize: FnInitialize =
            unsafe { load_symbol(&library, b"espeak_Initialize\0", dll)? };
        let set_voice_by_name: FnSetVoiceByName =
            unsafe { load_symbol(&library, b"espeak_SetVoiceByName\0", dll)? };
        let text_to_phonemes: FnTextToPhonemes =
            unsafe { load_symbol(&library, b"espeak_TextToPhonemes\0", dll)? };
        let list_voices: FnListVoices =
            unsafe { load_symbol(&library, b"espeak_ListVoices\0", dll)? };

        let data_c = c_string(&data.to_string_lossy())?;
        // SAFETY: valid NUL-terminated path string; returns the sample rate on
        // success (> 0) or a negative error code.
        let rate = unsafe { initialize(AUDIO_OUTPUT_SYNCHRONOUS, 0, data_c.as_ptr(), 0) };
        if rate <= 0 {
            return Err(AppError::Message(format!(
                "espeak-ng failed to initialise with data at {} (code {rate})",
                data.display()
            )));
        }

        let mut espeak = Self {
            _library: library,
            set_voice_by_name,
            text_to_phonemes,
            list_voices,
            languages: HashMap::new(),
            current: None,
            data_dir: data.to_path_buf(),
            version_rate: rate,
        };
        tracing::debug!(
            data = %espeak.data_dir.display(),
            sample_rate = espeak.version_rate,
            "espeak-ng initialised"
        );
        espeak.languages = espeak.build_voice_table();
        if espeak.languages.is_empty() {
            return Err(AppError::Message(format!(
                "espeak-ng started but listed no voices; the data folder at {} looks incomplete",
                data.display()
            )));
        }
        Ok(espeak)
    }

    fn build_voice_table(&mut self) -> HashMap<String, String> {
        let mut table = HashMap::new();
        // SAFETY: espeak returns a NULL-terminated array of voice pointers.
        let head = unsafe { (self.list_voices)(std::ptr::null()) };
        if head.is_null() {
            return table;
        }
        let mut index = 0usize;
        loop {
            // SAFETY: walking a NULL-terminated array.
            let entry = unsafe { *head.add(index) };
            if entry.is_null() {
                break;
            }
            let voice = unsafe { &*entry };
            let languages = c_str(voice.languages);
            let identifier = c_str(voice.identifier);
            let language = languages.get(1..).unwrap_or("").to_string();
            let identifier = identifier.replace('\\', "/");
            if identifier.starts_with("mb/") {
                index += 1;
                continue;
            }
            if !language.is_empty() {
                table.entry(language).or_insert(identifier);
            }
            index += 1;
            if index > 4_000 {
                break;
            }
        }
        table
    }

    /// Selects the first voice for an espeak language code (`en-us`, `en-gb`).
    fn set_voice(&mut self, language: &str) -> Result<()> {
        if self.current.as_deref() == Some(language) {
            return Ok(());
        }
        let identifier = self.languages.get(language).ok_or_else(|| {
            AppError::Message(format!(
                "espeak-ng has no voice for {language:?} (available: {} languages)",
                self.languages.len()
            ))
        })?;
        let name = c_string(identifier)?;
        // SAFETY: valid NUL-terminated voice identifier.
        let status = unsafe { (self.set_voice_by_name)(name.as_ptr()) };
        if status != 0 {
            return Err(AppError::Message(format!(
                "espeak-ng could not select voice {identifier:?} (code {status})"
            )));
        }
        self.current = Some(language.to_string());
        Ok(())
    }

    /// Raw `espeak_TextToPhonemes`, joined over all returned fragments.
    fn raw_phonemes(&mut self, text: &str) -> Result<String> {
        let text_c = c_string(text)?;
        let mut cursor: *const std::os::raw::c_char = text_c.as_ptr();
        let mut parts: Vec<String> = Vec::new();
        let mut guard = 0;
        while !cursor.is_null() {
            // SAFETY: `cursor` points inside `text_c`, which outlives the loop.
            let out =
                unsafe { (self.text_to_phonemes)(&mut cursor, TEXT_MODE_UTF8, PHONEMES_MODE) };
            if !out.is_null() {
                let fragment = c_str(out);
                if !fragment.is_empty() {
                    parts.push(fragment);
                }
            }
            guard += 1;
            if guard > 10_000 {
                break;
            }
        }
        Ok(parts.join(" "))
    }

    /// One fragment, post-processed the way `EspeakBackend` does it.
    fn fragment_to_phonemes(&mut self, fragment: &str) -> Result<String> {
        let raw = self.raw_phonemes(fragment)?;
        Ok(postprocess_line(&raw))
    }

    /// Text -> phoneme string for the given espeak language, punctuation kept.
    pub fn phonemize(&mut self, text: &str, language: &str) -> Result<String> {
        if text.trim().is_empty() {
            return Ok(String::new());
        }
        self.set_voice(language)?;

        let (fragments, marks) = preserve(text);
        let mut phonemized: Vec<String> = Vec::with_capacity(fragments.len());
        for fragment in &fragments {
            phonemized.push(self.fragment_to_phonemes(fragment)?);
        }
        if phonemized.is_empty() {
            return Ok(String::new());
        }
        Ok(restore(phonemized, &marks).join("\n"))
    }
}

fn c_string(text: &str) -> Result<CString> {
    CString::new(text).map_err(|e| {
        AppError::Message(format!(
            "text contains a NUL byte and cannot be phonemised: {e}"
        ))
    })
}

fn c_str(ptr: *const std::os::raw::c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: espeak returns NUL-terminated UTF-8 strings.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

unsafe fn load_symbol<T: Copy>(library: &Library, name: &[u8], dll: &Path) -> Result<T> {
    // SAFETY: the caller guarantees `T` matches the symbol's signature.
    let symbol = unsafe { library.get::<T>(name) };
    match symbol {
        Ok(symbol) => Ok(*symbol),
        Err(e) => {
            let name = String::from_utf8_lossy(name)
                .trim_end_matches('\0')
                .to_string();
            Err(AppError::Message(format!(
                "{}: missing espeak-ng symbol {name} ({e})",
                dll.display()
            )))
        }
    }
}

/// File names the espeak-ng shared library can have on this platform.
fn library_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["espeak-ng.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libespeak-ng.dylib"]
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        &["libespeak-ng.so", "libespeak-ng.so.1"]
    }
}

/// Folders searched for the library, most specific first.
fn library_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(dir) = std::env::var("BD_TTS_ESPEAK_DIR") {
        dirs.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("espeak"));
            // Development builds run from `target/<profile>/`; the assets stay
            // in the project tree so `cargo run --release` works without a
            // copy step.
            let mut up = dir.parent().map(|p| p.to_path_buf());
            for _ in 0..4 {
                let Some(current) = up else { break };
                dirs.push(current.join("vendor").join("espeak"));
                dirs.push(current.join("vendor"));
                up = current.parent().map(|p| p.to_path_buf());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("vendor").join("espeak"));
        dirs.push(cwd.join("vendor"));
    }
    dirs.push(PathBuf::from("vendor").join("espeak"));
    dirs.push(PathBuf::from("vendor"));
    // A system-wide install keeps the library and its voice data in different
    // folders, so both are checked.
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/lib"));
        dirs.push(PathBuf::from("/usr/local/lib"));
        dirs.push(PathBuf::from("/usr/lib64"));
        dirs.push(PathBuf::from("/usr/lib/x86_64-linux-gnu"));
    }
    dirs
}

/// Voice data folders checked, in order, for a library living in `lib_dir`.
fn data_dirs(lib_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        lib_dir.join("espeak-ng-data"),
        lib_dir.join("espeak").join("espeak-ng-data"),
    ];
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/share/espeak-ng-data"));
        dirs.push(PathBuf::from("/usr/local/share/espeak-ng-data"));
        dirs.push(PathBuf::from("/usr/lib/espeak-ng-data"));
    }
    dirs
}

/// Where espeak-ng lives, as `(library, espeak-ng-data)`.
pub fn locate_espeak() -> Option<(PathBuf, PathBuf)> {
    for dir in library_dirs() {
        for name in library_names() {
            let library = dir.join(name);
            if !library.is_file() {
                continue;
            }
            let lib_dir = library.parent().unwrap_or(dir.as_path());
            if let Some(data) = data_dirs(lib_dir).into_iter().find(|d| d.is_dir()) {
                return Some((library, data));
            }
        }
    }
    None
}

fn describe_search_paths() -> String {
    let mut shown = Vec::new();
    for dir in library_dirs() {
        shown.push(dir.display().to_string());
    }
    shown.join(", ")
}

/// True when the character is ASCII whitespace or a Unicode space separator.
fn is_space(ch: char) -> bool {
    ch.is_whitespace()
}

fn is_mark(ch: char) -> bool {
    PUNCTUATION_MARKS.contains(ch)
}

/// A mark that is not acting as a decimal separator between two digits.
fn is_decimal_separator(ch: char) -> bool {
    ch == ',' || ch == '.'
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Position {
    Begin,
    End,
    Inside,
    Alone,
}

#[derive(Clone, Debug)]
struct Mark {
    index: usize,
    text: String,
    position: Position,
}

/// Port of `phonemizer.Punctuation.preserve`.
///
/// Returns the text fragments to phonemise (punctuation and the whitespace
/// around it removed) plus the marks needed to put it all back.
fn preserve(text: &str) -> (Vec<String>, Vec<Mark>) {
    let chars: Vec<char> = text.chars().collect();
    let spans = mark_spans(&chars);

    if spans.is_empty() {
        return (vec![text.to_string()], Vec::new());
    }

    let mut marks: Vec<Mark> = Vec::with_capacity(spans.len());
    for (i, (start, end)) in spans.iter().enumerate() {
        let group: String = chars[*start..*end].iter().collect();
        let position = if i == 0 && text.starts_with(&group) {
            Position::Begin
        } else if i + 1 == spans.len() && text.ends_with(&group) {
            Position::End
        } else {
            Position::Inside
        };
        marks.push(Mark {
            index: 0,
            text: group,
            position,
        });
    }

    // The whole line is punctuation: nothing to phonemise.
    if marks.len() == 1 && marks[0].text == text {
        marks[0].position = Position::Alone;
        return (Vec::new(), marks);
    }

    let mut fragments = Vec::with_capacity(marks.len() + 1);
    let mut rest = text.to_string();
    for mark in &marks {
        match rest.find(&mark.text) {
            Some(at) => {
                fragments.push(rest[..at].to_string());
                rest = rest[at + mark.text.len()..].to_string();
            }
            None => {
                fragments.push(String::new());
            }
        }
    }
    fragments.push(rest);
    fragments.retain(|f| !f.is_empty());
    (fragments, marks)
}

/// Equivalent of `(\s*(?:MARKS)+\s*)+` without lookaround support.
fn mark_spans(chars: &[char]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        match one_repetition(chars, i) {
            Some(mut end) => {
                let start = i;
                while let Some(next) = one_repetition(chars, end) {
                    end = next;
                }
                spans.push((start, end));
                i = end;
            }
            None => i += 1,
        }
    }
    spans
}

/// `\s* M+ \s*`, returning the end index when at least one mark was seen.
fn one_repetition(chars: &[char], start: usize) -> Option<usize> {
    let mut i = start;
    while i < chars.len() && is_space(chars[i]) {
        i += 1;
    }
    let mut marks = 0usize;
    while i < chars.len() && qualifies_as_mark(chars, i) {
        i += 1;
        marks += 1;
    }
    if marks == 0 {
        return None;
    }
    while i < chars.len() && is_space(chars[i]) {
        i += 1;
    }
    Some(i)
}

fn qualifies_as_mark(chars: &[char], index: usize) -> bool {
    let ch = chars[index];
    if !is_mark(ch) {
        return false;
    }
    if !is_decimal_separator(ch) {
        return true;
    }
    let prev_digit = index > 0 && chars[index - 1].is_ascii_digit();
    let next_digit = index + 1 < chars.len() && chars[index + 1].is_ascii_digit();
    !(prev_digit && next_digit)
}

/// Port of `phonemizer.Punctuation.restore` with word separator `" "`.
fn restore(mut text: Vec<String>, marks: &[Mark]) -> Vec<String> {
    let mut marks = marks.to_vec();
    let mut out: Vec<String> = Vec::new();
    let mut pos = 0usize;

    loop {
        if text.is_empty() && marks.is_empty() {
            break;
        }
        if marks.is_empty() {
            for line in text.drain(..) {
                out.push(line);
            }
            break;
        }
        if text.is_empty() {
            let joined: String = marks.iter().map(|m| m.text.as_str()).collect();
            out.push(joined);
            marks.clear();
            continue;
        }

        let current = marks[0].clone();
        if current.index == pos {
            marks.remove(0);
            let mark = current.text.clone();
            if let Some(first) = text.first_mut() {
                if let Some(stripped) = first.strip_suffix(' ') {
                    *first = stripped.to_string();
                }
            }
            match current.position {
                Position::Begin => {
                    text[0] = format!("{mark}{}", text[0]);
                }
                Position::End => {
                    let line = format!("{}{}", text[0], mark);
                    out.push(line);
                    text.remove(0);
                    pos += 1;
                }
                Position::Alone => {
                    out.push(mark);
                    pos += 1;
                }
                Position::Inside => {
                    if text.len() == 1 {
                        text[0] = format!("{}{}", text[0], mark);
                    } else {
                        let first = text.remove(0);
                        text[0] = format!("{first}{mark}{}", text[0]);
                    }
                }
            }
        } else {
            out.push(text.remove(0));
            pos += 1;
        }
    }
    out
}

fn underscore_run() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"_+").unwrap_or_else(|_| {
            // The pattern is a literal; this fallback cannot be reached.
            regex::Regex::new("_").unwrap_or_else(|_| unreachable!())
        })
    })
}

fn underscore_space() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"_ ")
            .unwrap_or_else(|_| regex::Regex::new(" ").unwrap_or_else(|_| unreachable!()))
    })
}

/// Port of `EspeakBackend._postprocess_line` for `strip = true`, `tie = None`.
fn postprocess_line(line: &str) -> String {
    let line = line.trim().replace('\n', " ").replace("  ", " ");
    let line = underscore_run().replace_all(&line, "_");
    let line = underscore_space().replace_all(&line, " ");
    if line.is_empty() {
        return String::new();
    }
    let mut out = String::with_capacity(line.len());
    for word in line.split(' ') {
        let word = word.trim().replace('_', "");
        out.push_str(&word);
        out.push(' ');
    }
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_separators_are_not_punctuation() {
        let (fragments, marks) = preserve("it costs 3.50 today");
        assert_eq!(fragments, vec!["it costs 3.50 today"]);
        assert!(marks.is_empty());

        let (fragments, marks) = preserve("it costs 3,50 today.");
        assert_eq!(fragments, vec!["it costs 3,50 today"]);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].text, ".");
        assert_eq!(marks[0].position, Position::End);
    }

    #[test]
    fn preserve_splits_around_punctuation() {
        let (fragments, marks) = preserve("She said, “Wait… what?”");
        assert_eq!(fragments, vec!["She said", "Wait", "what"]);
        // Adjacent marks joined by a space form one match, as in phonemizer.
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0].text, ", “");
        assert_eq!(marks[1].text, "… ");
        assert_eq!(marks[2].text, "?”");
        assert_eq!(marks[2].position, Position::End);
    }

    #[test]
    fn restore_puts_punctuation_back_in_place() {
        let marks = vec![
            Mark {
                index: 0,
                text: ", ".to_string(),
                position: Position::Inside,
            },
            Mark {
                index: 0,
                text: "!".to_string(),
                position: Position::End,
            },
        ];
        let out = restore(vec!["həlˈoʊ".to_string(), "wˈɜːld".to_string()], &marks);
        assert_eq!(out, vec!["həlˈoʊ, wˈɜːld!"]);
    }

    #[test]
    fn postprocessing_matches_the_python_backend() {
        assert_eq!(postprocess_line("h_ə_l_ˈoʊ w_ˈɜːld\n"), "həlˈoʊ wˈɜːld");
        assert_eq!(postprocess_line("   "), "");
        assert_eq!(postprocess_line("_ _"), " ");
    }

    /// The five sentences from the brief. Token ids were produced by
    /// kokoro-onnx's Python tokenizer; ours must match exactly.
    const EXPECTED: [(&str, &[i64]); 5] = [
        (
            "Hello world.",
            &[50, 83, 54, 156, 57, 135, 16, 65, 156, 87, 158, 54, 46, 4],
        ),
        (
            "The quick brown fox jumps over the lazy dog.",
            &[
                81, 83, 16, 53, 65, 156, 102, 53, 16, 44, 123, 156, 43, 135, 56, 16, 48, 156, 69,
                158, 53, 61, 16, 46, 147, 156, 138, 55, 58, 61, 16, 157, 57, 135, 64, 85, 16, 81,
                83, 16, 54, 156, 47, 102, 68, 51, 16, 46, 156, 69, 158, 92, 4,
            ],
        ),
        (
            "Mr. Smith paid $3.50 on Jan. 5, 2024!",
            &[
                55, 156, 102, 61, 62, 85, 4, 16, 61, 55, 156, 102, 119, 16, 58, 156, 47, 102, 46,
                16, 46, 156, 69, 158, 54, 85, 16, 119, 123, 156, 51, 158, 16, 58, 76, 102, 56, 62,
                16, 48, 156, 43, 102, 64, 16, 68, 156, 51, 83, 123, 57, 135, 16, 157, 76, 56, 16,
                46, 147, 156, 72, 56, 4, 16, 48, 156, 43, 102, 64, 3, 16, 62, 156, 63, 158, 16,
                119, 156, 43, 135, 68, 83, 56, 46, 16, 62, 65, 156, 86, 56, 62, 51, 16, 48, 156,
                76, 158, 123, 5,
            ],
        ),
        (
            "She said, “Wait… what?”",
            &[
                131, 51, 158, 16, 61, 156, 86, 46, 3, 16, 14, 65, 156, 47, 102, 62, 10, 16, 65,
                157, 138, 62, 6, 15,
            ],
        ),
        (
            "Kokoro runs entirely offline on your machine.",
            &[
                53, 83, 53, 156, 76, 158, 123, 57, 135, 16, 123, 156, 138, 56, 68, 16, 86, 56, 62,
                156, 43, 102, 85, 54, 51, 16, 156, 76, 48, 54, 43, 102, 56, 16, 157, 76, 56, 16,
                52, 135, 123, 16, 55, 83, 131, 156, 51, 158, 56, 4,
            ],
        ),
    ];

    /// Skipped unless espeak-ng is available next to the project.
    #[test]
    fn tokens_match_the_python_reference() {
        let mut all = Vec::new();
        let result = with_espeak(|espeak| {
            for (sentence, expected) in EXPECTED {
                let phonemes = espeak.phonemize(sentence, "en-us")?;
                let known = crate::engine::vocab::known_phonemes(&phonemes);
                let tokens = crate::engine::vocab::phonemes_to_tokens(&known);
                all.push((sentence, known, tokens, expected));
            }
            Ok(())
        });
        if result.is_err() {
            eprintln!("skipping: espeak-ng not available ({:?})", result.err());
            return;
        }
        for (sentence, known, tokens, expected) in all {
            assert_eq!(
                tokens.as_slice(),
                expected,
                "\nsentence: {sentence}\nphonemes: {known}\nexpected: {expected:?}\nactual:   {tokens:?}"
            );
        }
    }

    #[test]
    fn british_voice_uses_en_gb() {
        let Ok((us, gb)) = with_espeak(|espeak| {
            Ok((
                espeak.phonemize("Hello world.", "en-us")?,
                espeak.phonemize("Hello world.", "en-gb")?,
            ))
        }) else {
            eprintln!("skipping: espeak-ng not available");
            return;
        };
        assert_ne!(us, gb, "en-gb should differ from en-us");
        assert!(gb.contains('ə'), "got {gb:?}");
    }
}
