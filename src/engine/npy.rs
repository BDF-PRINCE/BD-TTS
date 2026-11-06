//! Minimal reader for NumPy `.npy` arrays, and `.npz` archives (a zip of them).
//!
//! Only what the voices file needs: little-endian f32 (and f16 for safety)
//! with C-order data. Anything else is rejected with a readable message.

use std::io::Read;
use std::path::Path;

use crate::error::{AppError, Result};

/// A parsed `.npy` array: its shape and its samples as f32.
#[derive(Debug, Clone)]
pub struct NpyF32 {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

impl NpyF32 {
    /// Row-major slice for the given index on the first axis.
    #[cfg(test)]
    pub fn row(&self, index: usize) -> Option<&[f32]> {
        let first = *self.shape.first()?;
        if index >= first {
            return None;
        }
        let row_len: usize = self.shape[1..].iter().product::<usize>().max(1);
        let start = index * row_len;
        self.data.get(start..start + row_len)
    }

    pub fn rows(&self) -> usize {
        self.shape.first().copied().unwrap_or(0)
    }
}

fn parse_header(bytes: &[u8], path: &Path) -> Result<(Vec<usize>, &'static str, usize)> {
    if bytes.len() < 10 || &bytes[0..6] != b"\x93NUMPY" {
        return Err(AppError::Message(format!(
            "{}: not a NumPy array (bad magic)",
            path.display()
        )));
    }
    let major = bytes[6];
    let header_len = if major == 1 {
        u16::from_le_bytes([bytes[8], bytes[9]]) as usize
    } else if major >= 2 && bytes.len() >= 12 {
        u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize
    } else {
        return Err(AppError::Message(format!(
            "{}: unsupported .npy version {major}",
            path.display()
        )));
    };
    let header_start = if major == 1 { 10 } else { 12 };
    let header_end = header_start + header_len;
    if bytes.len() < header_end {
        return Err(AppError::Message(format!(
            "{}: truncated .npy header",
            path.display()
        )));
    }
    let header = std::str::from_utf8(&bytes[header_start..header_end])
        .map_err(|_| AppError::Message(format!("{}: .npy header is not UTF-8", path.display())))?;

    if !header.contains("'fortran_order': False") {
        return Err(AppError::Message(format!(
            "{}: Fortran-ordered arrays are not supported",
            path.display()
        )));
    }

    let descr_start = header.find("'descr':").ok_or_else(|| {
        AppError::Message(format!("{}: .npy header has no descr", path.display()))
    })?;
    let descr_rest = &header[descr_start..];
    let dtype = if descr_rest.contains("<f4") || descr_rest.contains("|f4") {
        "f32"
    } else if descr_rest.contains("<f2") {
        "f16"
    } else {
        let shown = descr_rest
            .split('\'')
            .nth(3)
            .unwrap_or("unknown")
            .to_string();
        return Err(AppError::Message(format!(
            "{}: unsupported dtype {shown} (expected <f4)",
            path.display()
        )));
    };

    let shape_start = header.find("'shape':").ok_or_else(|| {
        AppError::Message(format!("{}: .npy header has no shape", path.display()))
    })?;
    let shape_rest = &header[shape_start..];
    let open = shape_rest.find('(').ok_or_else(|| {
        AppError::Message(format!("{}: malformed .npy shape", path.display()))
    })?;
    let close = shape_rest.find(')').ok_or_else(|| {
        AppError::Message(format!("{}: malformed .npy shape", path.display()))
    })?;
    if close <= open {
        return Err(AppError::Message(format!(
            "{}: malformed .npy shape",
            path.display()
        )));
    }
    let mut shape = Vec::new();
    for part in shape_rest[open + 1..close].split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let value: usize = part.parse().map_err(|_| {
            AppError::Message(format!("{}: bad dimension {part:?}", path.display()))
        })?;
        shape.push(value);
    }
    Ok((shape, dtype, header_end))
}

/// Parses a standalone `.npy` buffer.
pub fn parse(bytes: &[u8], path: &Path) -> Result<NpyF32> {
    let (shape, dtype, offset) = parse_header(bytes, path)?;
    let count: usize = shape.iter().product::<usize>();
    let payload = &bytes[offset..];
    let mut data = Vec::with_capacity(count);
    match dtype {
        "f32" => {
            if payload.len() < count * 4 {
                return Err(AppError::Message(format!(
                    "{}: expected {count} f32 samples, found {} bytes",
                    path.display(),
                    payload.len()
                )));
            }
            for chunk in payload.chunks_exact(4).take(count) {
                data.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        _ => {
            if payload.len() < count * 2 {
                return Err(AppError::Message(format!(
                    "{}: expected {count} f16 samples, found {} bytes",
                    path.display(),
                    payload.len()
                )));
            }
            for chunk in payload.chunks_exact(2).take(count) {
                data.push(half_to_f32(u16::from_le_bytes([chunk[0], chunk[1]])));
            }
        }
    }
    Ok(NpyF32 { shape, data })
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = ((bits >> 15) & 1) as u32;
    let exponent = ((bits >> 10) & 0x1F) as u32;
    let mantissa = (bits & 0x3FF) as u32;
    let value = if exponent == 0 {
        (mantissa as f32) * 2f32.powi(-24)
    } else if exponent == 31 {
        if mantissa == 0 {
            f32::INFINITY
        } else {
            f32::NAN
        }
    } else {
        (1.0 + mantissa as f32 / 1024.0) * 2f32.powi(exponent as i32 - 15)
    };
    if sign == 1 {
        -value
    } else {
        value
    }
}

/// Loads one array out of a `.npz` (zip) archive without touching the others.
pub fn load_from_npz(archive_path: &Path, voice: &str) -> Result<NpyF32> {
    let file = std::fs::File::open(archive_path)
        .map_err(|e| AppError::io("open voices file", archive_path, e))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| AppError::Message(format!("{}: {e}", archive_path.display())))?;
    // Some exports store voices without the .npy suffix.
    let candidates = [format!("{voice}.npy"), voice.to_string()];
    let mut bytes: Option<Vec<u8>> = None;
    for name in &candidates {
        if let Ok(mut entry) = zip.by_name(name) {
            let mut buffer = Vec::with_capacity(entry.size() as usize);
            entry
                .read_to_end(&mut buffer)
                .map_err(|e| AppError::io("read voice data", archive_path, e))?;
            bytes = Some(buffer);
            break;
        }
    }
    let bytes = bytes.ok_or_else(|| {
        AppError::Message(format!(
            "{}: voice {voice:?} not found in the archive",
            archive_path.display()
        ))
    })?;
    parse(&bytes, archive_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn header(dtype: &str, shape: &str, version: u8) -> Vec<u8> {
        let mut dict = format!(
            "{{'descr': '{dtype}', 'fortran_order': False, 'shape': {shape}, }}\n"
        );
        while (dict.len() + 10) % 64 != 0 {
            dict.push(' ');
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"\x93NUMPY");
        out.push(version);
        out.push(0);
        if version == 1 {
            out.extend_from_slice(&(dict.len() as u16).to_le_bytes());
        } else {
            out.extend_from_slice(&(dict.len() as u32).to_le_bytes());
        }
        out.extend_from_slice(dict.as_bytes());
        out
    }

    #[test]
    fn reads_a_two_by_three_float_array() {
        let mut bytes = header("<f4", "(2, 3)", 1);
        for v in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let path = Path::new("test.npy");
        let arr = parse(&bytes, path).expect("parse");
        assert_eq!(arr.shape, vec![2, 3]);
        assert_eq!(arr.row(0), Some(&[1.0, 2.0, 3.0][..]));
        assert_eq!(arr.row(1), Some(&[4.0, 5.0, 6.0][..]));
        assert!(arr.row(2).is_none());
    }

    #[test]
    fn reads_version_two_headers() {
        let mut bytes = header("<f4", "(1,)", 2);
        bytes.extend_from_slice(&7.5f32.to_le_bytes());
        let arr = parse(&bytes, Path::new("v2.npy")).expect("parse");
        assert_eq!(arr.shape, vec![1]);
        assert_eq!(arr.data, vec![7.5]);
    }

    #[test]
    fn rejects_garbage() {
        let err = parse(b"not a npy file", Path::new("bad.npy")).unwrap_err();
        assert!(err.to_string().contains("bad.npy"));
    }

    #[test]
    fn reads_a_voice_from_an_npz() {
        let dir = std::env::temp_dir().join(format!("bdtts-npz-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("voices.bin");
        {
            let file = std::fs::File::create(&path).expect("create");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("af_heart.npy", options).expect("start");
            let mut bytes = header("<f4", "(2, 2)", 1);
            for v in [0.1f32, 0.2, 0.3, 0.4] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            zip.write_all(&bytes).expect("write");
            zip.finish().expect("finish");
        }
        let arr = load_from_npz(&path, "af_heart").expect("load");
        assert_eq!(arr.shape, vec![2, 2]);
        assert!((arr.row(1).map(|r| r[1]).unwrap_or(0.0) - 0.4).abs() < 1e-6);
        let err = load_from_npz(&path, "af_missing").unwrap_err();
        assert!(err.to_string().contains("not found"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
