//! One error type, always carrying enough context to be shown in the UI.

use std::path::Path;

pub type Result<T> = std::result::Result<T, AppError>;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// A filesystem failure, reported as "what failed: path: OS error".
    #[error("{context} — {path}: {source}")]
    Io {
        context: String,
        path: String,
        source: std::io::Error,
    },
    /// Anything else, already phrased for a human.
    #[error("{0}")]
    Message(String),
    #[error("model error: {0}")]
    Model(String),
    #[error("audio error: {0}")]
    Audio(String),
    #[error("encoder error: {0}")]
    Encode(String),
    #[error("cancelled")]
    Cancelled,
}

impl AppError {
    pub fn io(context: impl Into<String>, path: &Path, source: std::io::Error) -> Self {
        AppError::Io {
            context: context.into(),
            path: path.display().to_string(),
            source,
        }
    }

    pub fn msg(text: impl Into<String>) -> Self {
        AppError::Message(text.into())
    }

    pub fn is_cancelled(&self) -> bool {
        matches!(self, AppError::Cancelled)
    }
}

impl From<String> for AppError {
    fn from(value: String) -> Self {
        AppError::Message(value)
    }
}

impl From<&str> for AppError {
    fn from(value: &str) -> Self {
        AppError::Message(value.to_string())
    }
}

impl From<ort::Error> for AppError {
    fn from(value: ort::Error) -> Self {
        AppError::Model(value.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(value: std::io::Error) -> Self {
        AppError::Message(value.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_name_the_path_and_the_os_error() {
        let err = AppError::io(
            "open model",
            Path::new("C:/models/kokoro.onnx"),
            std::io::Error::from_raw_os_error(2),
        );
        let text = err.to_string();
        assert!(text.contains("open model"), "{text}");
        assert!(text.contains("C:/models/kokoro.onnx"), "{text}");
        // The wording of the OS error differs per platform ("cannot find" on
        // Windows, "No such file or directory" on Linux), so compare against
        // the text this platform produced.
        let os_error = std::io::Error::from_raw_os_error(2).to_string();
        assert!(text.contains(&os_error), "{text}");
    }

    #[test]
    fn cancellation_is_recognisable() {
        assert!(AppError::Cancelled.is_cancelled());
        assert!(!AppError::msg("boom").is_cancelled());
    }
}
