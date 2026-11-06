//! Kokoro inference: phonemes, tokenisation, synthesis and audio finishing.

pub mod audio;
pub mod cache;
pub mod chunker;
pub mod encode;
pub mod export;
pub mod npy;
pub mod phoneme;
pub mod progress;
pub mod punch;
pub mod session;
pub mod vocab;
pub mod worker;

#[cfg(test)]
mod real_tests;
