//! The ONNX Runtime session: one graph kept alive between exports.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ort::session::Session;
use ort::value::Tensor;

use crate::error::{AppError, Result};
use crate::models::ModelInfo;

use super::npy;

/// File names the ONNX Runtime shared library can have on this platform.
fn library_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["onnxruntime.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libonnxruntime.dylib"]
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        &["libonnxruntime.so", "libonnxruntime.so.1"]
    }
}

/// Locates the ONNX Runtime library next to the executable (or in `vendor/`
/// while running from a development build), falling back to a system install.
pub fn locate_onnxruntime() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("vendor"));
            let mut up = dir.parent().map(|p| p.to_path_buf());
            for _ in 0..4 {
                let Some(current) = up else { break };
                dirs.push(current.join("vendor"));
                up = current.parent().map(|p| p.to_path_buf());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("vendor"));
        dirs.push(cwd);
    }
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    {
        dirs.push(PathBuf::from("/usr/lib"));
        dirs.push(PathBuf::from("/usr/local/lib"));
        dirs.push(PathBuf::from("/usr/lib64"));
        dirs.push(PathBuf::from("/usr/lib/x86_64-linux-gnu"));
    }
    for dir in dirs {
        for name in library_names() {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn environment() -> Result<&'static ort::environment::Environment> {
    static ENV: OnceLock<std::result::Result<ort::environment::Environment, String>> =
        OnceLock::new();
    let entry = ENV.get_or_init(|| {
        let result = match locate_onnxruntime() {
            Some(path) => ort::init_from(&path)
                .map_err(|e| format!("Could not load ONNX Runtime from {}: {e}", path.display()))?
                .build()
                .map_err(|e| format!("Could not start ONNX Runtime: {e}")),
            None => ort::init().build().map_err(|e| {
                format!(
                    "ONNX Runtime ({}) was not found next to the executable and could not \
                         be loaded from the system path: {e}",
                    library_names().join(" / ")
                )
            }),
        };
        result
    });
    match entry {
        Ok(env) => Ok(env),
        Err(message) => Err(AppError::Model(message.clone())),
    }
}

/// A loaded Kokoro graph plus the currently selected voice style table.
pub struct Kokoro {
    session: Session,
    tokens_input: String,
    audio_output: String,
    style_dim: usize,
    voice_rows: Vec<f32>,
    /// What is currently in `voice_rows`, so an unchanged voice is not read
    /// from the archive again on the next export.
    voice_key: Option<(PathBuf, String)>,
    pub rows: usize,
    pub path: PathBuf,
}

impl Kokoro {
    /// Opens the graph and reads its input/output signature.
    ///
    /// Fails when the file is not a Kokoro v1 export: the inputs must include
    /// a token tensor, a style tensor and a speed scalar.
    pub fn load(model: &ModelInfo, threads: usize) -> Result<Self> {
        let env = environment()?;
        if !model.onnx.is_file() {
            return Err(AppError::Message(format!(
                "Model file not found: {}",
                model.onnx.display()
            )));
        }
        let session = Session::builder(env)
            .map_err(|e| AppError::Model(format!("{}: {e}", model.onnx.display())))?
            .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
            .map_err(|e| AppError::Model(format!("{}: {e}", model.onnx.display())))?
            .with_intra_threads(threads.max(1))
            .map_err(|e| AppError::Model(format!("{}: {e}", model.onnx.display())))?
            .commit_from_file(&model.onnx)
            .map_err(|e| {
                AppError::Model(format!("Could not load {}: {e}", model.onnx.display()))
            })?;

        let mut tokens_input = None;
        let mut has_style = false;
        let mut has_speed = false;
        for input in session.inputs() {
            match input.name() {
                "tokens" | "input_ids" => tokens_input = Some(input.name().to_string()),
                "style" => has_style = true,
                "speed" => has_speed = true,
                _ => {}
            }
        }
        let tokens_input = tokens_input.ok_or_else(|| {
            AppError::Model(format!(
                "{} does not look like a Kokoro model: no tokens input",
                model.onnx.display()
            ))
        })?;
        if !has_style || !has_speed {
            return Err(AppError::Model(format!(
                "{} is missing the style or speed input; this app expects a Kokoro v1.0 export",
                model.onnx.display()
            )));
        }
        // The audio tensor is the first output; prefer it by name when the export
        // names it, which newer ones do.
        let audio_output = session
            .outputs()
            .iter()
            .find(|o| o.name() == "audio")
            .map(|o| o.name().to_string())
            .or_else(|| session.outputs().first().map(|o| o.name().to_string()))
            .ok_or_else(|| {
                AppError::Model(format!(
                    "{} has no outputs; it is not a usable Kokoro model",
                    model.onnx.display()
                ))
            })?;

        Ok(Self {
            session,
            tokens_input,
            audio_output,
            style_dim: 0,
            voice_rows: Vec::new(),
            voice_key: None,
            rows: 0,
            path: model.onnx.clone(),
        })
    }

    /// Loads the style table for one voice from the model's voices file.
    pub fn set_voice(&mut self, voices_path: &Path, voice: &str) -> Result<()> {
        let key = (voices_path.to_path_buf(), voice.to_string());
        if self.voice_key.as_ref() == Some(&key) {
            return Ok(());
        }
        let array = npy::load_from_npz(voices_path, voice)?;
        let rows = array.rows();
        if rows == 0 {
            return Err(AppError::Model(format!(
                "{}: voice {voice:?} is empty",
                voices_path.display()
            )));
        }
        // The voices archive stores one row of `(1, 256)` per token count, so the
        // style vector is everything after the row axis, flattened.
        let style_dim: usize = array.shape.iter().skip(1).product();
        if style_dim == 0 {
            return Err(AppError::Model(format!(
                "{}: voice {voice:?} has an unexpected shape {:?}",
                voices_path.display(),
                array.shape
            )));
        }
        self.style_dim = style_dim;
        self.voice_rows = array.data;
        self.rows = rows;
        self.voice_key = Some(key);
        Ok(())
    }

    /// Style vector for `len` tokens: row `min(len, rows) - 1`, as in the
    /// Python reference.
    fn style_row(&self, len: usize) -> Result<Vec<f32>> {
        if self.style_dim == 0 || self.voice_rows.is_empty() {
            return Err(AppError::Model("no voice has been loaded".into()));
        }
        let index = len.min(self.rows).max(1) - 1;
        let start = index * self.style_dim;
        let end = start + self.style_dim;
        self.voice_rows
            .get(start..end)
            .map(|slice| slice.to_vec())
            .ok_or_else(|| AppError::Model("voice style table is truncated".into()))
    }

    /// Runs the graph once. `tokens` must already be limited to 510 entries.
    pub fn synthesize(&mut self, tokens: &[i64], speed: f32) -> Result<Vec<f32>> {
        if tokens.is_empty() {
            return Err(AppError::Model("nothing to synthesise".into()));
        }
        if tokens.len() > super::vocab::MAX_TOKENS {
            return Err(AppError::Model(format!(
                "{} tokens exceeds the {}-token limit",
                tokens.len(),
                super::vocab::MAX_TOKENS
            )));
        }
        let mut padded: Vec<i64> = Vec::with_capacity(tokens.len() + 2);
        padded.push(0);
        padded.extend_from_slice(tokens);
        padded.push(0);

        let style = self.style_row(tokens.len())?;
        let style_shape = vec![1i64, self.style_dim as i64];
        let tokens_shape = vec![1i64, padded.len() as i64];

        let tokens_tensor = Tensor::from_array((tokens_shape, padded))
            .map_err(|e| AppError::Model(e.to_string()))?;
        let style_tensor =
            Tensor::from_array((style_shape, style)).map_err(|e| AppError::Model(e.to_string()))?;
        let speed_tensor = Tensor::from_array((vec![1i64], vec![speed]))
            .map_err(|e| AppError::Model(e.to_string()))?;

        let outputs = self
            .session
            .run(ort::inputs![
                self.tokens_input.as_str() => tokens_tensor,
                "style" => style_tensor,
                "speed" => speed_tensor,
            ])
            .map_err(|e| {
                AppError::Model(format!("inference failed on {}: {e}", self.path.display()))
            })?;

        let output = outputs
            .get(self.audio_output.as_str())
            .ok_or_else(|| AppError::Model("the model produced no audio output".into()))?;
        let (_, data) = output
            .try_extract_tensor::<f32>()
            .map_err(|e| AppError::Model(format!("unexpected audio tensor: {e}")))?;
        if data.is_empty() {
            return Err(AppError::Model(
                "the model returned an empty audio buffer".into(),
            ));
        }
        Ok(data.to_vec())
    }
}

/// Name shown in the status card for the execution provider.
pub fn provider_label() -> &'static str {
    "CPU"
}
