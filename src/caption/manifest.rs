//! Timing manifests: what was actually spoken, and when.
//!
//! Every successful export writes one of these beside its spool data, outside
//! the audio folder. It records the real frame counts the spool produced, so
//! captions can later be generated instantly from measurements instead of
//! re-running any model. Version 2 also keeps the exported text, voice and
//! speed; version 1 files still load with sensible defaults. Nothing here ever
//! deletes an earlier manifest.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::error::{AppError, Result};
use crate::json::{field, Json};
use crate::paths;

use super::cues::{self, CueSettings, CueWord};
use super::srt::Cue;

/// Bumped only when an old file could be misread.
pub const MANIFEST_VERSION: u32 = 2;

/// One spoken segment and the window it occupies in the finished audio.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkTiming {
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
    pub paragraph_end: bool,
}

/// The manifest of one export.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub version: u32,
    pub audio: PathBuf,
    pub sample_rate: u32,
    pub duration_s: f64,
    pub text_hash: String,
    /// The text that was exported. Empty in a version 1 manifest.
    pub text: String,
    /// The voice used, e.g. `af_heart`. Empty in a version 1 manifest.
    pub voice: String,
    pub speed: f32,
    /// `<audio stem>.txt` when one was written next to the audio.
    pub text_path: Option<PathBuf>,
    /// `yyyymmdd-hhmmss`, local time, also part of the file name.
    pub created: String,
    /// Shared, not owned: the Captions page copies a manifest several times a
    /// frame, and cloning thousands of segment strings there cost more than
    /// the rest of the page. Copying one reference is free.
    pub chunks: Arc<Vec<ChunkTiming>>,
}

/// A row in the Captions source dropdown.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub manifest: Manifest,
    pub path: PathBuf,
}

impl Manifest {
    pub fn new(
        audio: PathBuf,
        sample_rate: u32,
        duration_s: f64,
        text: &str,
        voice: &str,
        speed: f32,
        chunks: Vec<ChunkTiming>,
    ) -> Self {
        Self {
            version: MANIFEST_VERSION,
            audio,
            sample_rate,
            duration_s,
            text_hash: text_hash(text),
            text: text.to_string(),
            voice: voice.to_string(),
            speed,
            text_path: None,
            created: paths::timestamp_compact(),
            chunks: Arc::new(chunks),
        }
    }

    /// The exported text. A version 1 manifest has none, so its measured
    /// segment texts are joined back together instead.
    pub fn raw_text(&self) -> String {
        if !self.text.trim().is_empty() {
            self.text.clone()
        } else {
            self.chunks
                .iter()
                .map(|chunk| chunk.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        }
    }

    /// Whether the given editor text is the text this manifest describes.
    pub fn matches_text(&self, text: &str) -> bool {
        self.text_hash == text_hash(text)
    }

    /// The audio file name without its extension, used as the caption default.
    pub fn audio_stem(&self) -> String {
        self.audio
            .file_stem()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "captions".to_string())
    }

    pub fn audio_name(&self) -> String {
        self.audio
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.audio.display().to_string())
    }

    /// Turns the measured segment windows into cues under the given settings.
    ///
    /// Within a segment the words are laid out across the measured window in
    /// proportion to their length. The window itself is never estimated, so cue
    /// starts stay exact at every chunk boundary and pause.
    pub fn cues(&self, settings: &CueSettings) -> Vec<Cue> {
        let mut words: Vec<CueWord> = Vec::new();
        for chunk in self.chunks.iter() {
            words.extend(chunk_words(chunk));
        }
        let audio_ms = (self.duration_s * 1_000.0).round().max(0.0) as u64;
        cues::build_cues(&words, audio_ms, settings)
    }
}

fn chunk_words(chunk: &ChunkTiming) -> Vec<CueWord> {
    let parts: Vec<&str> = chunk.text.split_whitespace().collect();
    if parts.is_empty() {
        return Vec::new();
    }
    let weights: Vec<f64> = parts
        .iter()
        .map(|word| word.chars().count() as f64 + 1.0)
        .collect();
    let total: f64 = weights.iter().sum::<f64>().max(1.0);
    let start_ms = (chunk.start_s * 1_000.0).round().max(0.0) as u64;
    let end_ms = (chunk.end_s * 1_000.0).round().max(0.0) as u64;
    let span = end_ms.saturating_sub(start_ms).max(parts.len() as u64);
    let mut consumed = 0.0f64;
    let mut out = Vec::with_capacity(parts.len());
    let last = parts.len() - 1;
    for (index, word) in parts.iter().enumerate() {
        let before = consumed;
        consumed += weights[index];
        let from = start_ms + (span as f64 * before / total) as u64;
        let to = if index == last {
            end_ms
        } else {
            start_ms + (span as f64 * consumed / total) as u64
        };
        let to = to.max(from + 1);
        out.push(CueWord {
            text: (*word).to_string(),
            start_ms: from,
            end_ms: to,
            sentence_end: ends_sentence(word),
            paragraph_end: chunk.paragraph_end && index == last,
        });
    }
    out
}

/// Whether a word closes a sentence for caption-breaking purposes.
fn ends_sentence(word: &str) -> bool {
    let trimmed = word.trim_end_matches(['"', '\'', '”', '’', ')', ']']);
    trimmed.ends_with(['.', '!', '?', '…'])
}

/// FNV-1a over the UTF-8 bytes, printed as 16 hex digits.
pub fn text_hash(text: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `<cache>/manifests`.
pub fn dir() -> PathBuf {
    paths::cache_dir().join("manifests")
}

/// Writes the manifest atomically. A serial keeps two exports in the same
/// second from overwriting each other, and old manifests are never pruned.
pub fn write(manifest: &Manifest) -> Result<PathBuf> {
    write_in(&dir(), manifest)
}

fn write_in(dir: &Path, manifest: &Manifest) -> Result<PathBuf> {
    fs::create_dir_all(dir).map_err(|e| AppError::io("create the manifest folder", dir, e))?;
    let stem = paths::sanitize_stem(&manifest.audio_stem()).unwrap_or_else(|| "export".to_string());
    let base = format!("{stem}-{}", manifest.created);
    let mut serial = 1u32;
    let mut target = dir.join(format!("{base}.json"));
    while target.exists() {
        target = dir.join(format!("{base}-{serial}.json"));
        serial += 1;
    }
    let temp = dir.join(format!(
        "{stem}-{}-{}-{}.json.partial",
        manifest.created,
        paths::serial(),
        serial
    ));
    let document = manifest.to_json();
    if let Err(e) = fs::write(&temp, document.as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("write the timing manifest", &temp, e));
    }
    if let Err(e) = paths::replace_file(&temp, &target) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(
            "move the timing manifest into place",
            &target,
            e,
        ));
    }
    Ok(target)
}

/// Replaces a manifest in place after a chunk regeneration. The audio path and
/// history timestamp stay the same, so the Captions tab and any open selection
/// keep pointing at the project that changed.
pub fn update(path: &Path, manifest: &Manifest) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp = parent.join(format!(
        "{}.punch-{}.partial",
        path.file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| "manifest".to_string()),
        paths::serial()
    ));
    if let Err(error) = fs::write(&temp, manifest.to_json().as_bytes()) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io(
            "write the updated timing manifest",
            &temp,
            error,
        ));
    }
    if let Err(error) = paths::replace_file(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(AppError::io("replace the timing manifest", path, error));
    }
    Ok(())
}

/// Reads one manifest back.
pub fn load(path: &Path) -> Result<Manifest> {
    let text =
        fs::read_to_string(path).map_err(|e| AppError::io("read the timing manifest", path, e))?;
    from_json(&text).map_err(|message| {
        AppError::msg(format!(
            "The timing manifest {} could not be read: {message}",
            path.display()
        ))
    })
}

/// Every readable manifest, newest first. Sorted by the manifest's own
/// timestamp, not by its file name.
pub fn list() -> Vec<Entry> {
    let dir = dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .filter_map(|path| {
            let manifest = load(&path).ok()?;
            Some(Entry { manifest, path })
        })
        .collect();
    out.sort_by(|a, b| {
        b.manifest
            .created
            .cmp(&a.manifest.created)
            .then_with(|| b.path.cmp(&a.path))
    });
    out
}

impl Manifest {
    /// Compact JSON, one field per line so the file stays readable.
    fn to_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\n");
        out.push_str(&format!("  \"version\": {},\n", self.version));
        out.push_str(&format!(
            "  \"audio\": {},\n",
            quote(&self.audio.display().to_string())
        ));
        out.push_str(&format!("  \"sample_rate\": {},\n", self.sample_rate));
        out.push_str(&format!("  \"duration_s\": {:.3},\n", self.duration_s));
        out.push_str(&format!("  \"text_hash\": {},\n", quote(&self.text_hash)));
        out.push_str(&format!("  \"text\": {},\n", quote(&self.text)));
        out.push_str(&format!("  \"voice\": {},\n", quote(&self.voice)));
        out.push_str(&format!("  \"speed\": {:.3},\n", self.speed));
        out.push_str(&format!(
            "  \"text_path\": {},\n",
            quote(
                &self
                    .text_path
                    .as_ref()
                    .map(|path| path.display().to_string())
                    .unwrap_or_default()
            )
        ));
        out.push_str(&format!("  \"created\": {},\n", quote(&self.created)));
        out.push_str("  \"chunks\": [");
        for (index, chunk) in self.chunks.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("\n    {");
            out.push_str(&format!("\"text\": {}, ", quote(&chunk.text)));
            out.push_str(&format!("\"start_s\": {:.3}, ", chunk.start_s));
            out.push_str(&format!("\"end_s\": {:.3}, ", chunk.end_s));
            out.push_str(&format!("\"paragraph_end\": {}", chunk.paragraph_end));
            out.push('}');
        }
        if !self.chunks.is_empty() {
            out.push_str("\n  ");
        }
        out.push_str("]\n}\n");
        out
    }
}

fn from_json(text: &str) -> std::result::Result<Manifest, String> {
    let value = Json::parse(text)?;
    let object = value.as_object()?;
    let version = object
        .get("version")
        .and_then(|v| v.as_u64().ok())
        .unwrap_or(0) as u32;
    if version != 1 && version != MANIFEST_VERSION {
        return Err(format!("unsupported manifest version {version}"));
    }
    let audio = PathBuf::from(field(object, "audio")?.as_str()?);
    let sample_rate = field(object, "sample_rate")?.as_u64()? as u32;
    let duration_s = field(object, "duration_s")?.as_f64()?;
    let text_hash = field(object, "text_hash")?.as_str()?.to_string();
    let text = object
        .get("text")
        .and_then(|v| v.as_str().ok())
        .unwrap_or_default()
        .to_string();
    let voice = object
        .get("voice")
        .and_then(|v| v.as_str().ok())
        .unwrap_or_default()
        .to_string();
    let speed = object
        .get("speed")
        .and_then(|v| v.as_f64().ok())
        .unwrap_or(1.0) as f32;
    let text_path = object
        .get("text_path")
        .and_then(|v| v.as_str().ok())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let created = field(object, "created")?.as_str()?.to_string();
    let chunks_value = field(object, "chunks")?;
    let chunks_array = chunks_value.as_array()?;
    let mut chunks = Vec::with_capacity(chunks_array.len());
    for item in chunks_array {
        let item = item.as_object()?;
        chunks.push(ChunkTiming {
            text: field(item, "text")?.as_str()?.to_string(),
            start_s: field(item, "start_s")?.as_f64()?,
            end_s: field(item, "end_s")?.as_f64()?,
            paragraph_end: field(item, "paragraph_end")?.as_bool()?,
        });
    }
    Ok(Manifest {
        version,
        audio,
        sample_rate,
        duration_s,
        text_hash,
        text,
        voice,
        speed,
        text_path,
        created,
        chunks: Arc::new(chunks),
    })
}

/// Escapes a string for the JSON writer. Every control character is escaped,
/// so a path or a story never produces a document the reader rejects.
fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(text: &str, start: f64, end: f64, paragraph_end: bool) -> ChunkTiming {
        ChunkTiming {
            text: text.to_string(),
            start_s: start,
            end_s: end,
            paragraph_end,
        }
    }

    fn sample() -> Manifest {
        Manifest::new(
            PathBuf::from("C:\\Music\\Story \"one\".mp3"),
            48_000,
            4.0,
            "One. Two, three.",
            "af_heart",
            1.0,
            vec![
                chunk("One.", 0.0, 1.2, false),
                chunk("Two, three.", 1.45, 3.25, true),
            ],
        )
    }

    #[test]
    fn a_manifest_survives_a_round_trip() {
        let manifest = sample();
        let text = manifest.to_json();
        let back = from_json(&text).expect("parse");
        assert_eq!(back, manifest);
        assert_eq!(back.raw_text(), "One. Two, three.");
        assert_eq!(back.voice, "af_heart");
        assert_eq!(back.speed, 1.0);
    }

    #[test]
    fn a_version_one_manifest_still_loads() {
        let json = r#"{
            "version": 1,
            "audio": "a.wav",
            "sample_rate": 24000,
            "duration_s": 1.0,
            "text_hash": "abc",
            "created": "20261104-123456",
            "chunks": [{"text": "Hello.", "start_s": 0.0, "end_s": 1.0, "paragraph_end": true}]
        }"#;
        let manifest = from_json(json).expect("v1 parses");
        assert_eq!(manifest.version, 1);
        assert_eq!(manifest.text, "");
        assert_eq!(manifest.voice, "");
        assert_eq!(manifest.speed, 1.0);
        assert_eq!(manifest.text_path, None);
        assert_eq!(manifest.raw_text(), "Hello.");
    }

    #[test]
    fn the_hash_notices_an_edited_text() {
        let manifest = sample();
        assert!(manifest.matches_text("One. Two, three."));
        assert!(!manifest.matches_text("One. Two, three. Four."));
    }

    #[test]
    fn cues_use_the_measured_chunk_windows() {
        let manifest = sample();
        let cues = manifest.cues(&CueSettings::default());
        assert_eq!(cues.len(), 2, "{cues:?}");
        assert_eq!(cues[0].start_ms, 0);
        assert_eq!(cues[0].text, "One.");
        assert_eq!(cues[1].start_ms, 1_450);
        assert_eq!(cues[1].start_ms - cues[0].end_ms, 250);
    }

    #[test]
    fn a_chunk_without_paragraph_break_does_not_end_the_cue() {
        let manifest = Manifest::new(
            PathBuf::from("a.wav"),
            24_000,
            2.0,
            "one two",
            "am_adam",
            1.0,
            vec![chunk("one two", 0.0, 2.0, false)],
        );
        let cues = manifest.cues(&CueSettings::default());
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "one two");
    }

    #[test]
    fn writes_are_atomic_and_never_prune_history() {
        let root = std::env::temp_dir().join(format!("bdtts-manifest-{}", paths::serial()));
        fs::create_dir_all(&root).expect("create");
        let mut manifest = sample();
        manifest.created = "20240101-000000".to_string();
        let first = write_in(&root, &manifest).expect("first");
        let second = write_in(&root, &manifest).expect("second");
        assert_ne!(first, second);
        assert!(first.exists() && second.exists());
        assert_eq!(
            fs::read_dir(&root)
                .expect("read")
                .filter_map(|e| e.ok())
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                .count(),
            2
        );
        for index in 0..25 {
            manifest.created = format!("20240102-{index:06}");
            write_in(&root, &manifest).expect("more");
        }
        assert_eq!(
            fs::read_dir(&root)
                .expect("read")
                .filter_map(|e| e.ok())
                .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("json"))
                .count(),
            27,
            "history must not be pruned"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn manifests_sort_by_theirs_own_timestamp() {
        let mut older = sample();
        older.created = "20240101-000000".into();
        let mut newer = sample();
        newer.created = "20240102-000000".into();
        let mut entries = [
            Entry {
                manifest: older,
                path: PathBuf::from("z.json"),
            },
            Entry {
                manifest: newer,
                path: PathBuf::from("a.json"),
            },
        ];
        entries.sort_by(|a, b| {
            b.manifest
                .created
                .cmp(&a.manifest.created)
                .then_with(|| b.path.cmp(&a.path))
        });
        assert_eq!(entries[0].path, PathBuf::from("a.json"));
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_panic() {
        assert!(from_json("{").is_err());
        assert!(from_json("{\"version\": 99}").is_err());
        assert!(from_json("not json").is_err());
        assert!(from_json("{}").is_err());
    }

    #[test]
    fn strings_with_quotes_and_newlines_round_trip() {
        let manifest = Manifest::new(
            PathBuf::from("a.wav"),
            24_000,
            1.0,
            "line",
            "am_adam",
            1.0,
            vec![chunk("say \"hi\"\\there\nnow", 0.0, 1.0, false)],
        );
        let back = from_json(&manifest.to_json()).expect("parse");
        assert_eq!(back.chunks[0].text, "say \"hi\"\\there\nnow");
    }

    #[test]
    fn the_hash_is_stable_and_sized() {
        let hash = text_hash("hello");
        assert_eq!(hash.len(), 16);
        assert_eq!(hash, text_hash("hello"));
        assert_ne!(hash, text_hash("hello "));
    }
}
