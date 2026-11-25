//! A bounded on-disk cache for synthesised speech pieces.
//!
//! The model is deterministic for a given model file, voice, speed and token
//! sequence, so an identical piece never needs to run through ONNX twice. Raw
//! 24 kHz mono PCM is stored with a small header that repeats the key; a hash
//! only chooses the file name, and the key must match before audio is used.
//! Corrupt or truncated files are a miss, not an error: the export simply
//! synthesises that piece again.
//!
//! The cache is best-effort. A read-only or unwritable cache directory must
//! never stop an export, so every filesystem error here is ignored.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::paths;

/// File magic includes the format version. Bump it when the payload changes.
const MAGIC: &[u8; 8] = b"BDTTCCH1";
/// The cache may grow to this much before the oldest pieces are removed.
pub const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub bytes: u64,
    pub entries: usize,
}

impl CacheStats {
    pub fn size_label(self) -> String {
        let mb = self.bytes as f64 / (1024.0 * 1024.0);
        if mb >= 10.0 {
            format!("{mb:.0} MB")
        } else {
            format!("{mb:.1} MB")
        }
    }
}

/// A cache bound to one directory. One export owns one instance, so the byte
/// count stays consistent while it runs.
pub struct SynthesisCache {
    dir: PathBuf,
    bytes: u64,
    max_bytes: u64,
}

impl SynthesisCache {
    /// Opens the app cache, creating it when needed, and trims it to its limit.
    pub fn open() -> Self {
        let mut cache = Self::with_limit(paths::synthesis_cache_dir(), MAX_BYTES);
        cache.prune();
        cache
    }

    fn with_limit(dir: PathBuf, max_bytes: u64) -> Self {
        let _ = fs::create_dir_all(&dir);
        let bytes = stats_in(&dir).bytes;
        Self {
            dir,
            bytes,
            max_bytes,
        }
    }

    /// Reads a cached piece. A miss and a damaged file both return `None`; the
    /// damaged one is removed so it cannot waste space forever.
    pub fn get(&mut self, key: &str) -> Option<Vec<f32>> {
        let path = self.path_for(key);
        let data = fs::read(&path).ok()?;
        let samples = decode(key, &data);
        if samples.is_none() {
            if let Ok(meta) = fs::metadata(&path) {
                self.bytes = self.bytes.saturating_sub(meta.len());
            }
            let _ = fs::remove_file(&path);
        }
        samples
    }

    /// Stores one piece, atomically replacing any existing file for the key.
    pub fn put(&mut self, key: &str, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let path = self.path_for(key);
        let previous = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        let bytes = encode(key, samples);
        let temp = self
            .dir
            .join(format!(".{}-{}.tmp", hash_key(key), paths::serial()));
        let Ok(mut file) = fs::File::create(&temp) else {
            return;
        };
        if file.write_all(&bytes).is_err() || file.flush().is_err() {
            let _ = fs::remove_file(&temp);
            return;
        }
        drop(file);
        if fs::rename(&temp, &path).is_err() {
            // Another export may have written the same key first, or Windows
            // may have the destination open. Either way the old file is fine.
            let _ = fs::remove_file(&temp);
            return;
        }
        self.bytes = self.bytes.saturating_sub(previous) + bytes.len() as u64;
        self.prune();
    }

    /// Removes the oldest pieces until the cache fits its limit.
    pub fn prune(&mut self) {
        if self.bytes <= self.max_bytes {
            return;
        }
        let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("pcm") {
                    return None;
                }
                let meta = entry.metadata().ok()?;
                let modified = meta.modified().unwrap_or(UNIX_EPOCH);
                Some((path, meta.len(), modified))
            })
            .collect();
        files.sort_by_key(|(_, _, modified)| *modified);
        let mut total = self.bytes;
        for (path, len, _) in files {
            if total <= self.max_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
        self.bytes = total.min(self.bytes);
    }

    fn path_for(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{:016x}.pcm", hash_key(key)))
    }
}

/// Stable key parts for one ONNX run. The renderer of the key is here so the
/// export and the tests cannot drift apart.
pub fn token_key(model: &str, voice: &str, speed: f32, tokens: &[i64]) -> String {
    let mut key = format!("{model}\u{1f}{voice}\u{1f}{:08x}\u{1f}", speed.to_bits());
    for token in tokens {
        key.push_str(&token.to_string());
        key.push(',');
    }
    key
}

/// Model identity for the cache: the two data files, their size and modified
/// time, and the folder version. Replacing a model in place must not serve the
/// old model's audio.
pub fn model_key(onnx: &Path, voices: &Path, version: &str) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{version}",
        onnx.display(),
        file_stamp(onnx),
        voices.display(),
        file_stamp(voices)
    )
}

fn file_stamp(path: &Path) -> String {
    let Ok(meta) = fs::metadata(path) else {
        return "missing".to_string();
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    format!("{}:{modified}", meta.len())
}

/// Total size and piece count of the default cache.
pub fn stats() -> CacheStats {
    stats_in(&paths::synthesis_cache_dir())
}

/// Empties the default cache. Other cache subdirectories are left alone.
pub fn clear() -> CacheStats {
    let dir = paths::synthesis_cache_dir();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let is_piece = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext == "pcm" || ext == "tmp");
            if is_piece {
                let _ = fs::remove_file(path);
            }
        }
    }
    stats_in(&dir)
}

fn stats_in(dir: &Path) -> CacheStats {
    let mut stats = CacheStats::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return stats;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("pcm") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            stats.bytes += meta.len();
            stats.entries += 1;
        }
    }
    stats
}

fn hash_key(key: &str) -> u64 {
    // FNV-1a: tiny, stable across runs and platforms, and good enough to pick
    // a file name. The full key is repeated in the file header.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode(key: &str, samples: &[f32]) -> Vec<u8> {
    let key = key.as_bytes();
    let mut bytes = Vec::with_capacity(8 + 4 + key.len() + 8 + samples.len() * 4);
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&(key.len() as u32).to_le_bytes());
    bytes.extend_from_slice(key);
    bytes.extend_from_slice(&(samples.len() as u64).to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

fn decode(key: &str, data: &[u8]) -> Option<Vec<f32>> {
    if data.len() < 20 || &data[..8] != MAGIC {
        return None;
    }
    let key_len = u32::from_le_bytes(data.get(8..12)?.try_into().ok()?) as usize;
    let key_end = 12usize.checked_add(key_len)?;
    if data.get(12..key_end)? != key.as_bytes() {
        return None;
    }
    let count_end = key_end.checked_add(8)?;
    let count = u64::from_le_bytes(data.get(key_end..count_end)?.try_into().ok()?) as usize;
    let expected = count.checked_mul(4)?.checked_add(count_end)?;
    if data.len() != expected {
        return None;
    }
    let mut samples = Vec::with_capacity(count);
    for chunk in data.get(count_end..)?.chunks_exact(4) {
        samples.push(f32::from_le_bytes(chunk.try_into().ok()?));
    }
    // A bit-flipped payload can still have a valid header. Audio is finite;
    // anything else is damage, so fall back to synthesis instead of exporting
    // a NaN into the finished file.
    if samples.iter().any(|sample| !sample.is_finite()) {
        return None;
    }
    Some(samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "bd-tts-cache-{name}-{}-{}",
            std::process::id(),
            paths::serial()
        ))
    }

    fn samples(seed: f32) -> Vec<f32> {
        (0..2_000)
            .map(|index| seed + index as f32 * 0.001)
            .collect()
    }

    #[test]
    fn a_cached_piece_round_trips_exactly() {
        let dir = temp_dir("roundtrip");
        let mut cache = SynthesisCache::with_limit(dir.clone(), MAX_BYTES);
        let key = token_key("model", "af_heart", 1.0, &[1, 2, 3]);
        let audio = samples(0.25);
        cache.put(&key, &audio);
        assert_eq!(cache.get(&key), Some(audio));
        assert_eq!(stats_in(&dir).entries, 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_a_miss_and_is_removed() {
        let dir = temp_dir("damaged");
        let mut cache = SynthesisCache::with_limit(dir.clone(), MAX_BYTES);
        let key = token_key("model", "af_heart", 1.0, &[9]);
        cache.put(&key, &samples(0.0));
        let path = cache.path_for(&key);
        fs::write(&path, b"not a cache file").unwrap();
        assert_eq!(cache.get(&key), None);
        assert!(!path.exists(), "the damaged file should be removed");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_key_for_another_voice_or_speed_is_a_miss() {
        let dir = temp_dir("key");
        let mut cache = SynthesisCache::with_limit(dir.clone(), MAX_BYTES);
        cache.put(&token_key("m", "af_heart", 1.0, &[1, 2]), &samples(0.1));
        assert!(cache
            .get(&token_key("m", "af_heart", 1.1, &[1, 2]))
            .is_none());
        assert!(cache
            .get(&token_key("m", "am_michael", 1.0, &[1, 2]))
            .is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_cache_prunes_to_its_byte_limit() {
        let dir = temp_dir("prune");
        let piece = samples(0.5);
        let piece_bytes = encode("key", &piece).len() as u64;
        let mut cache = SynthesisCache::with_limit(dir.clone(), piece_bytes * 2);
        for voice in ["a", "b", "c"] {
            cache.put(&token_key("m", voice, 1.0, &[1]), &piece);
        }
        let stats = stats_in(&dir);
        assert!(stats.entries < 3, "nothing was pruned");
        assert!(stats.bytes <= piece_bytes * 2, "{stats:?}");
        let _ = fs::remove_dir_all(dir);
    }
}
