//! Model discovery: an `.onnx` next to a voices `.bin` is a Kokoro model.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::error::{AppError, Result};

/// How the ONNX graph was exported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    Full,
    Int8,
}

impl Precision {
    pub fn label(self) -> &'static str {
        match self {
            Precision::Full => "Full Precision",
            Precision::Int8 => "Quantized (int8)",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelInfo {
    /// Stable identifier persisted in the config (`<dir>|<onnx file name>`).
    pub id: String,
    pub dir: PathBuf,
    pub onnx: PathBuf,
    pub voices: PathBuf,
    pub title: String,
    pub precision: Precision,
    pub version: String,
}

impl ModelInfo {
    /// "Kokoro 82M · Full Precision"
    pub fn display(&self) -> String {
        format!("{} · {}", self.title, self.precision.label())
    }

    /// Version short form for the status card ("1.0.0").
    pub fn short_version(&self) -> String {
        self.version.clone()
    }
}

/// Scans `dir` and its immediate subfolders for models.
pub fn scan(dir: &Path) -> Vec<ModelInfo> {
    let mut found = Vec::new();
    if let Some(model) = model_in_dir(dir) {
        found.push(model);
    }
    if let Ok(entries) = fs::read_dir(dir) {
        let mut subdirs: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.path())
            .collect();
        subdirs.sort();
        for sub in subdirs {
            if let Some(model) = model_in_dir(&sub) {
                found.push(model);
            }
        }
    }
    found.sort_by_key(|a| a.display());
    found
}

/// A folder is a model when it holds one `.onnx` and one voices `.bin`.
/// Folders with several `.onnx` files yield one model per graph, all sharing
/// the first voices file.
pub fn model_in_dir(dir: &Path) -> Option<ModelInfo> {
    let entries = fs::read_dir(dir).ok()?;
    let mut onnx_files: Vec<PathBuf> = Vec::new();
    let mut voices_file: Option<PathBuf> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "onnx" => onnx_files.push(path),
            "bin"
                if voices_file.is_none() => {
                    voices_file = Some(path);
                }
            _ => {}
        }
    }
    onnx_files.sort();
    let voices = voices_file?;
    let onnx = onnx_files.into_iter().next()?;
    let precision = precision_of(&onnx);
    let version = version_of(dir, &onnx);
    let title = title_of(&onnx);
    let id = format!(
        "{}|{}",
        dir.to_string_lossy(),
        onnx
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    );
    Some(ModelInfo {
        id,
        dir: dir.to_path_buf(),
        onnx,
        voices,
        title,
        precision,
        version,
    })
}

fn precision_of(onnx: &Path) -> Precision {
    let name = onnx
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if name.contains("int8")
        || name.contains("q8")
        || name.contains("quant")
        || name.contains("u8")
    {
        Precision::Int8
    } else {
        Precision::Full
    }
}

/// "Kokoro 82M" derived from the model folder or file name when it carries a
/// parameter count.
fn title_of(onnx: &Path) -> String {
    let name = onnx.to_string_lossy().to_ascii_lowercase();
    let re = match Regex::new(r"(\d+)\s*m(?:\b|-)") {
        Ok(re) => re,
        Err(_) => return "Kokoro".to_string(),
    };
    if let Some(caps) = re.captures(&name) {
        if let Some(m) = caps.get(1) {
            return format!("Kokoro {}M", m.as_str());
        }
    }
    "Kokoro".to_string()
}

/// Reads the version from `model.json`/`.installed.json` when present,
/// otherwise from the file name (`v1.0` becomes `1.0.0`).
fn version_of(dir: &Path, onnx: &Path) -> String {
    for name in ["model.json", ".installed.json", "config.json"] {
        let path = dir.join(name);
        if let Ok(text) = fs::read_to_string(&path) {
            if let Some(v) = version_from_json(&text) {
                return v;
            }
        }
    }
    let file = onnx
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    version_from_name(&file).unwrap_or_else(|| "1.0.0".to_string())
}

fn version_from_json(text: &str) -> Option<String> {
    let re = Regex::new(r#""(?:version|modelVersion)"\s*:\s*"([^"]+)""#).ok()?;
    let caps = re.captures(text)?;
    let raw = caps.get(1)?.as_str();
    normalize_version(raw)
}

fn version_from_name(name: &str) -> Option<String> {
    let re = Regex::new(r"(?i)v(\d+)(?:[._](\d+))?(?:[._](\d+))?").ok()?;
    let caps = re.captures(name)?;
    let major = caps.get(1)?.as_str().to_string();
    let minor = caps.get(2).map(|m| m.as_str()).unwrap_or("0");
    let patch = caps.get(3).map(|m| m.as_str()).unwrap_or("0");
    Some(format!("{major}.{minor}.{patch}"))
}

/// "1.0 (fp32)" -> "1.0.0"; "v1.0.2" -> "1.0.2"; keeps the first three parts.
fn normalize_version(raw: &str) -> Option<String> {
    let re = Regex::new(r"(\d+)(?:\.(\d+))?(?:\.(\d+))?").ok()?;
    let caps = re.captures(raw)?;
    let major = caps.get(1)?.as_str().to_string();
    let minor = caps.get(2).map(|m| m.as_str()).unwrap_or("0");
    let patch = caps.get(3).map(|m| m.as_str()).unwrap_or("0");
    Some(format!("{major}.{minor}.{patch}"))
}

/// The prefix of a Kokoro voice id (`af_heart` -> `af`).
pub fn voice_prefix(voice: &str) -> &str {
    match voice.split_once('_') {
        Some((prefix, _)) => prefix,
        None => voice,
    }
}

/// Readable name for a voice prefix, as used in the dropdown.
pub fn prefix_label(prefix: &str) -> &'static str {
    match prefix {
        "af" => "American Female",
        "am" => "American Male",
        "bf" => "British Female",
        "bm" => "British Male",
        "ef" => "Spanish Female",
        "em" => "Spanish Male",
        "ff" => "French Female",
        "hf" => "Hindi Female",
        "hm" => "Hindi Male",
        "if" => "Italian Female",
        "im" => "Italian Male",
        "jf" => "Japanese Female",
        "jm" => "Japanese Male",
        "pf" => "Portuguese Female",
        "pm" => "Portuguese Male",
        "zf" => "Chinese Female",
        "zm" => "Chinese Male",
        _ => "Other",
    }
}

/// Display label for one voice, e.g. `af_heart` -> "Heart".
pub fn voice_label(voice: &str) -> String {
    let name = match voice.split_once('_') {
        Some((_, rest)) => rest,
        None => voice,
    };
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => voice.to_string(),
    }
}

/// espeak-ng language for a voice prefix: `a*` is US English, `b*` British.
pub fn espeak_language(voice: &str) -> &'static str {
    match voice_prefix(voice) {
        "bf" | "bm" => "en-gb",
        "af" | "am" => "en-us",
        // Non-English Kokoro voices are out of scope; the model still needs a
        // language, and en-us is the least surprising fallback.
        _ => "en-us",
    }
}

/// The voices this build offers, in the order the picker shows them.
///
/// Kokoro v1.0 ships 54 voices across nine languages. This app deliberately
/// exposes one American male and one American female voice; the rest stay in
/// the model file, unused.
pub const VOICES: [&str; 2] = ["am_adam", "af_alloy"];

/// Voices stored in a `.bin` (NumPy `.npz`) archive, grouped by prefix.
pub fn list_voices(voices_path: &Path) -> Result<BTreeMap<String, Vec<String>>> {
    let bytes = fs::read(voices_path).map_err(|e| AppError::io("read voices file", voices_path, e))?;
    let reader = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(reader)
        .map_err(|e| AppError::Message(format!("{}: {e}", voices_path.display())))?;
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for i in 0..archive.len() {
        let entry = match archive.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                return Err(AppError::Message(format!(
                    "{}: {e}",
                    voices_path.display()
                )))
            }
        };
        let name = match entry.name() {
            Ok(name) => name.to_string(),
            Err(_) => continue,
        };
        if !name.ends_with(".npy") {
            continue;
        }
        let stem = name.trim_end_matches(".npy");
        if stem.is_empty() {
            continue;
        }
        grouped
            .entry(voice_prefix(stem).to_string())
            .or_default()
            .push(stem.to_string());
    }
    // Only the offered voices survive, so the picker stays short even when the
    // archive carries every voice the model shipped with.
    let mut ordered: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for voice in VOICES {
        let prefix = voice_prefix(voice);
        if grouped
            .get(prefix)
            .is_some_and(|list| list.iter().any(|v| v == voice))
        {
            ordered
                .entry(prefix.to_string())
                .or_default()
                .push(voice.to_string());
        }
    }
    Ok(ordered)
}

/// Total bytes of the model's files, for the settings panel.
pub fn model_size(model: &ModelInfo) -> u64 {
    let mut total = 0;
    for p in [&model.onnx, &model.voices] {
        if let Ok(meta) = fs::metadata(p) {
            total += meta.len();
        }
    }
    total
}

/// Human readable size, e.g. "338 MB".
pub fn human_size(bytes: u64) -> String {
    const MB: f64 = 1_048_576.0;
    if bytes as f64 >= MB {
        format!("{:.0} MB", bytes as f64 / MB)
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_normalised_to_three_parts() {
        assert_eq!(normalize_version("1.0 (fp32)").as_deref(), Some("1.0.0"));
        assert_eq!(normalize_version("v1.0.2").as_deref(), Some("1.0.2"));
        assert_eq!(version_from_name("kokoro-v1.0.onnx").as_deref(), Some("1.0.0"));
        assert_eq!(
            version_from_name("kokoro-v1.0.int8.onnx").as_deref(),
            Some("1.0.0")
        );
        assert_eq!(
            version_from_name("kokoro-82m-v1.2.1.onnx").as_deref(),
            Some("1.2.1")
        );
        assert_eq!(version_from_name("model.onnx"), None);
    }

    #[test]
    fn titles_and_precision_come_from_the_file_name() {
        let full = Path::new("kokoro-82m-v1.0-fp32/kokoro-v1.0.onnx");
        assert_eq!(title_of(full), "Kokoro 82M");
        assert_eq!(precision_of(full), Precision::Full);
        let int8 = Path::new("kokoro-82m-v1.0-int8/kokoro-v1.0.int8.onnx");
        assert_eq!(precision_of(int8), Precision::Int8);
        assert_eq!(precision_of(Path::new("x/unknown.onnx")), Precision::Full);
        let m = ModelInfo {
            id: "a".into(),
            dir: PathBuf::from("d"),
            onnx: full.to_path_buf(),
            voices: PathBuf::from("v.bin"),
            title: title_of(full),
            precision: Precision::Full,
            version: "1.0.0".into(),
        };
        assert_eq!(m.display(), "Kokoro 82M · Full Precision");
    }

    #[test]
    fn voice_helpers_group_by_prefix() {
        assert_eq!(voice_prefix("af_heart"), "af");
        assert_eq!(prefix_label("af"), "American Female");
        assert_eq!(prefix_label("bm"), "British Male");
        assert_eq!(voice_label("af_heart"), "Heart");
        assert_eq!(voice_label("bf_alice"), "Alice");
        assert_eq!(espeak_language("bf_alice"), "en-gb");
        assert_eq!(espeak_language("af_heart"), "en-us");
        assert_eq!(espeak_language("bm_george"), "en-gb");
    }

    #[test]
    fn only_the_offered_voices_are_listed() {
        use std::io::Write as _;

        let dir = std::env::temp_dir().join(format!("bdtts-voices-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("voices.bin");
        {
            let file = fs::File::create(&path).expect("create");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            for name in ["af_heart.npy", "af_alloy.npy", "am_adam.npy", "bm_george.npy"] {
                zip.start_file(name, options).expect("start file");
                zip.write_all(&[0u8; 4]).expect("write");
            }
            zip.finish().expect("finish");
        }
        let list = list_voices(&path).expect("list voices");
        assert_eq!(list.get("am"), Some(&vec!["am_adam".to_string()]));
        assert_eq!(list.get("af"), Some(&vec!["af_alloy".to_string()]));
        assert_eq!(list.len(), 2, "other voices must be filtered out");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_ignores_folders_without_both_files() {
        let root = std::env::temp_dir().join(format!("bdtts-scan-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let good = root.join("kokoro-82m-v1.0-fp32");
        let half = root.join("incomplete");
        fs::create_dir_all(&good).expect("mkdir");
        fs::create_dir_all(&half).expect("mkdir");
        fs::write(good.join("kokoro-v1.0.onnx"), b"x").expect("write");
        fs::write(good.join("voices-v1.0.bin"), b"x").expect("write");
        fs::write(half.join("kokoro-v1.0.onnx"), b"x").expect("write");
        let found = scan(&root);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Kokoro 82M");
        assert_eq!(found[0].version, "1.0.0");
        let _ = fs::remove_dir_all(root);
    }
}
