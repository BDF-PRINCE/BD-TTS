//! Filesystem locations and small path helpers shared across the app.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const APP_DIR_NAME: &str = "BD-TTS";

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// A process-unique number for scratch file names.
///
/// A timestamp alone is not enough: two exports started within the same second
/// (or a retry after an error) would share a spool name, and the clean-up of the
/// first would delete the second one's audio.
pub fn serial() -> u64 {
    SERIAL.fetch_add(1, Ordering::Relaxed)
}

/// `%APPDATA%\BD-TTS` (or the platform equivalent).
pub fn data_dir() -> PathBuf {
    match dirs::data_dir() {
        Some(d) => d.join(APP_DIR_NAME),
        None => PathBuf::from(APP_DIR_NAME),
    }
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn log_dir() -> PathBuf {
    data_dir().join("logs")
}

/// Scratch space for spool files; never used for finished exports.
pub fn cache_dir() -> PathBuf {
    match dirs::cache_dir() {
        Some(d) => d.join(APP_DIR_NAME),
        None => data_dir().join("cache"),
    }
}

pub fn spool_dir() -> PathBuf {
    cache_dir().join("spool")
}

/// Synthesised speech pieces, reused by later exports.
pub fn synthesis_cache_dir() -> PathBuf {
    cache_dir().join("synthesis")
}

pub fn default_models_dir() -> PathBuf {
    data_dir().join("models")
}

/// The editor draft, restored on the next start after a crash.
pub fn draft_path() -> PathBuf {
    data_dir().join("draft.txt")
}

/// Crash-safe editor, queue and partial-job state.
pub fn session_path() -> PathBuf {
    data_dir().join("session.sqlite3")
}

/// Local JSON voice profiles.
pub fn presets_path() -> PathBuf {
    data_dir().join("voice-prefs.json")
}

/// Encrypted OAuth refresh token for YouTube.
pub fn youtube_token_path() -> PathBuf {
    data_dir().join("youtube.token")
}

/// Short voice and preset auditions; safe to delete at any time.
pub fn preview_dir() -> PathBuf {
    cache_dir().join("previews")
}

/// The user's Music folder, or the home folder if Music cannot be found.
pub fn default_export_dir() -> PathBuf {
    if let Some(music) = dirs::audio_dir() {
        if music.is_dir() {
            return music;
        }
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

/// The previous release's model folder, used once on first run so existing
/// installs keep working without re-downloading a 300 MB model.
pub fn legacy_models_dir() -> Option<PathBuf> {
    let roaming = dirs::data_dir()?;
    let candidate = roaming.join("com.peaktss.studio").join("models");
    if candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

/// Replaces `dest` with `src`, retrying the rename on the two Windows errors
/// that mean "a virus scanner or another process has the file open".
///
/// Windows: 5 = ACCESS_DENIED, 32 = SHARING_VIOLATION.
pub fn replace_file(src: &Path, dest: &Path) -> io::Result<()> {
    let mut last = None;
    for attempt in 0..5 {
        match fs::rename(src, dest) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let retryable = matches!(e.raw_os_error(), Some(5) | Some(32));
                if !retryable || attempt == 4 {
                    last = Some(e);
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
                last = Some(e);
            }
        }
    }
    let err = last.unwrap_or_else(|| io::Error::other("rename failed"));
    // A copy+delete fallback keeps exports working across volumes.
    if err.raw_os_error() == Some(18) {
        fs::copy(src, dest)?;
        let _ = fs::remove_file(src);
        return Ok(());
    }
    Err(err)
}

/// `YYYYMMDD-HHMMSS` in local time, used for default file names and backups.
pub fn timestamp_compact() -> String {
    let (y, mo, d, h, mi, s) = local_now();
    format!("{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")
}

fn local_now() -> (i32, u32, u32, u32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Windows exposes local time through the C runtime; keep it dependency
    // free and fall back to UTC if the offset is unavailable.
    let offset = local_offset_seconds();
    let total = secs + i64::from(offset);
    let days = total.div_euclid(86_400);
    let rem = total.rem_euclid(86_400);
    let (y, mo, d) = civil_from_days(days);
    (
        y,
        mo,
        d,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

#[cfg(windows)]
fn local_offset_seconds() -> i32 {
    use std::cell::Cell;
    thread_local! {
        static CACHE: Cell<Option<i32>> = const { Cell::new(None) };
    }
    CACHE.with(|c| {
        if let Some(v) = c.get() {
            return v;
        }
        let offset = crate::sys::utc_offset_seconds().unwrap_or(0);
        c.set(Some(offset));
        offset
    })
}

#[cfg(not(windows))]
fn local_offset_seconds() -> i32 {
    0
}

/// Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y } as i32, m, d)
}

/// Shortens `path` in the middle so it survives a narrow panel.
pub fn middle_ellipsis(path: &str, max_chars: usize) -> String {
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return path.to_string();
    }
    // The ellipsis is one character wide.
    let keep_left = (max_chars - 1) / 2;
    let keep_right = max_chars - 1 - keep_left;
    let left: String = chars[..keep_left].iter().collect();
    let right: String = chars[chars.len() - keep_right..].iter().collect();
    format!("{left}…{right}")
}

/// Turns the first words of the text into a file name stem.
///
/// Keeps letters, digits, spaces, dashes and underscores; collapses runs of
/// spaces to one; trims to `MAX_STEM` characters at a word boundary when
/// possible. Returns `None` when nothing usable remains.
pub const MAX_STEM: usize = 40;

pub fn sanitize_stem(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut last_space = false;
    for ch in text.chars() {
        let mapped = match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => Some(ch),
            ' ' | '\t' | '\n' | '\r' => Some(' '),
            // Fold the accented letters we can, drop the rest.
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' => Some('a'),
            'è' | 'é' | 'ê' | 'ë' => Some('e'),
            'ì' | 'í' | 'î' | 'ï' => Some('i'),
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' => Some('o'),
            'ù' | 'ú' | 'û' | 'ü' => Some('u'),
            'ç' => Some('c'),
            'ñ' => Some('n'),
            'ß' => Some('s'),
            '’' | '\'' | '‘' => None,
            _ => {
                if ch.is_ascii_punctuation() {
                    Some(' ')
                } else if ch.is_alphanumeric() {
                    // Non-ASCII letters are kept as-is; the filesystem accepts them.
                    Some(ch)
                } else {
                    None
                }
            }
        };
        if let Some(c) = mapped {
            if c == ' ' {
                if !last_space && !out.is_empty() {
                    out.push(' ');
                    last_space = true;
                }
            } else {
                out.push(c);
                last_space = false;
            }
            if out.chars().count() > MAX_STEM {
                break;
            }
        }
    }
    let trimmed = out.trim_matches(' ').trim_matches('_').trim_matches('-');
    if trimmed.is_empty() {
        return None;
    }
    let mut stem: String = trimmed.chars().take(MAX_STEM).collect();
    if trimmed.chars().count() > MAX_STEM {
        if let Some(cut) = stem.rfind(' ') {
            if cut > 12 {
                stem.truncate(cut);
            }
        }
    }
    let stem = stem.trim_end_matches([' ', '-', '_']).to_string();
    if stem.is_empty() {
        None
    } else {
        Some(stem)
    }
}

/// Picks `<stem>.<ext>`, or `<stem> (1).<ext>`, `<stem> (2).<ext>`… when taken.
pub fn unique_output_path(folder: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = folder.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    for n in 1..=9_999 {
        let candidate = folder.join(format!("{stem} ({n}).{ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    folder.join(format!("{stem}.{}.{ext}", timestamp_compact()))
}

/// Removes `.partial` files this app left behind in the spool folder.
pub fn clean_spool_dir() {
    let dir = spool_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with("bdtts-") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// `HH:MM:SS` local time now.
pub fn clock_now() -> String {
    clock_after(0)
}

/// `HH:MM:SS` local time `seconds` from now, used for an ETA.
pub fn clock_after(seconds: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let total = now.saturating_add(seconds) as i64 + i64::from(local_offset_seconds());
    format_clock(total.rem_euclid(86_400) as u64)
}

fn format_clock(seconds_of_day: u64) -> String {
    let hours = (seconds_of_day / 3_600) % 24;
    let minutes = (seconds_of_day % 3_600) / 60;
    let seconds = seconds_of_day % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

/// Moves the working draft out of the way at start-up so the editor opens
/// empty, without destroying what was typed in the previous session.
pub fn archive_draft() {
    let draft = draft_path();
    let folder = data_dir().join("history").join("drafts");
    match archive_draft_at(&draft, &folder) {
        Ok(Some(path)) => tracing::info!(path = %path.display(), "previous draft archived"),
        Ok(None) => {}
        Err(error) => tracing::warn!(
            draft = %draft.display(),
            error = %error,
            "the previous draft could not be archived"
        ),
    }
}

/// Archives a non-empty draft file into `folder`. An empty draft is removed.
/// A missing draft is not an error.
pub fn archive_draft_at(draft: &Path, folder: &Path) -> io::Result<Option<PathBuf>> {
    match fs::read_to_string(draft) {
        Ok(text) if !text.trim().is_empty() => {
            fs::create_dir_all(folder)?;
            let stem = format!("draft-{}", timestamp_compact());
            let target = unique_output_path(folder, &stem, "txt");
            fs::rename(draft, &target)?;
            Ok(Some(target))
        }
        Ok(_) => {
            let _ = fs::remove_file(draft);
            Ok(None)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_keeps_first_words_and_limits_length() {
        assert_eq!(
            sanitize_stem("Hello, world! This is a test.").as_deref(),
            Some("Hello world This is a test")
        );
        assert_eq!(sanitize_stem("   ...   "), None);
        assert_eq!(sanitize_stem(""), None);
        let long =
            sanitize_stem("The quick brown fox jumps over the lazy dog and keeps running far away")
                .expect("stem");
        assert!(long.chars().count() <= MAX_STEM, "got {long:?}");
        assert!(!long.contains(".."));
    }

    #[test]
    fn sanitize_handles_path_separators_and_colons() {
        let stem = sanitize_stem("C:\\temp\\file: name*here?").expect("stem");
        assert!(!stem.contains(['\\', ':', '*', '?', '/']), "got {stem:?}");
    }

    #[test]
    fn unique_paths_do_not_collide() {
        let dir = std::env::temp_dir().join(format!("bdtts-uniq-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let first = unique_output_path(&dir, "clip", "wav");
        assert_eq!(first.file_name().and_then(|s| s.to_str()), Some("clip.wav"));
        fs::write(&first, b"x").expect("write");
        let second = unique_output_path(&dir, "clip", "wav");
        assert_eq!(
            second.file_name().and_then(|s| s.to_str()),
            Some("clip (1).wav")
        );
        fs::write(&second, b"x").expect("write");
        let third = unique_output_path(&dir, "clip", "wav");
        assert_eq!(
            third.file_name().and_then(|s| s.to_str()),
            Some("clip (2).wav")
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn middle_ellipsis_shortens_long_paths() {
        let short = "C:\\a.wav";
        assert_eq!(middle_ellipsis(short, 40), short);
        let long = "C:\\Users\\main\\Music\\Some Very Long Folder Name\\nested\\output.wav";
        let cut = middle_ellipsis(long, 24);
        assert_eq!(cut.chars().count(), 24);
        assert!(cut.contains('…'));
        assert!(cut.ends_with("output.wav"));
    }

    #[test]
    fn the_draft_lives_in_the_data_folder() {
        let path = draft_path();
        let dir = data_dir();
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("draft.txt"));
    }

    #[test]
    fn timestamps_are_sortable_strings() {
        let stamp = timestamp_compact();
        assert_eq!(stamp.len(), 15, "got {stamp}");
        assert_eq!(stamp.as_bytes()[8], b'-');
    }

    #[test]
    fn clocks_are_zero_padded_and_wrap_a_day() {
        assert_eq!(format_clock(0), "00:00:00");
        assert_eq!(format_clock(3_661), "01:01:01");
        assert_eq!(format_clock(86_399), "23:59:59");
        assert_eq!(clock_now().len(), 8);
        assert_eq!(clock_after(60).len(), 8);
    }

    #[test]
    fn a_draft_is_archived_instead_of_loaded() {
        let root = std::env::temp_dir().join(format!("bdtts-draft-{}", serial()));
        let history = root.join("history").join("drafts");
        fs::create_dir_all(&root).expect("create");
        let draft = root.join("draft.txt");
        fs::write(&draft, "a story from yesterday").expect("write draft");

        let archived = archive_draft_at(&draft, &history)
            .expect("archive")
            .expect("a non-empty draft is kept");
        assert!(
            !draft.exists(),
            "the working draft must move out of the way"
        );
        assert_eq!(
            fs::read_to_string(&archived).expect("read archive"),
            "a story from yesterday"
        );
        assert_eq!(archived.parent(), Some(history.as_path()));

        // A second start with no draft is a quiet no-op.
        assert!(archive_draft_at(&draft, &history)
            .expect("missing draft")
            .is_none());

        // An empty draft has no history worth keeping.
        fs::write(&draft, "   \n").expect("write empty");
        assert!(archive_draft_at(&draft, &history)
            .expect("empty draft")
            .is_none());
        assert!(!draft.exists());
        let _ = fs::remove_dir_all(root);
    }
}
