//! Captions without speech recognition.
//!
//! The audio pipeline already knows exactly how many samples it wrote for every
//! chunk and every pause, so captions need no model, no second pass and no
//! network: [`manifest`] records those measurements during export, and
//! [`cues`] turns them into cues on demand. [`srt`] formats and writes the file.
//!
//! This is why the export path never touches `.srt`: audio is one product,
//! captions are another, and either can be produced without the other.

pub mod cues;
pub mod formats;
pub mod manifest;
pub mod srt;
