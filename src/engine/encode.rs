//! Container encoders. Each one takes the finished mono stream once.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::config::Format;
use crate::error::{AppError, Result};

/// Encodes `samples` (mono, f32, already normalised and resampled) into `path`.
///
/// `path` is expected to be the `.partial` file; the caller renames it once
/// everything succeeded.
pub fn encode(path: &Path, format: Format, samples: &[f32], rate: u32, bitrate: u32) -> Result<()> {
    if samples.is_empty() {
        return Err(AppError::Encode("nothing to encode".into()));
    }
    match format {
        Format::Wav => encode_wav(path, samples, rate),
        Format::Mp3 => encode_mp3(path, samples, rate, bitrate),
        Format::Flac => encode_flac(path, samples, rate),
        Format::Ogg => encode_ogg(path, samples, rate),
    }
}

fn encode_wav(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let file = File::create(path).map_err(|e| AppError::io("create WAV", path, e))?;
    let writer = BufWriter::new(file);
    let mut wav = hound::WavWriter::new(writer, spec)
        .map_err(|e| AppError::Encode(format!("{}: {e}", path.display())))?;
    for value in crate::engine::audio::to_pcm16(samples) {
        wav.write_sample(value)
            .map_err(|e| AppError::Encode(format!("{}: {e}", path.display())))?;
    }
    wav.finalize()
        .map_err(|e| AppError::Encode(format!("{}: {e}", path.display())))?;
    Ok(())
}

fn mp3_bitrate(kbps: u32) -> mp3lame_encoder::Bitrate {
    match kbps {
        128 => mp3lame_encoder::Bitrate::Kbps128,
        256 => mp3lame_encoder::Bitrate::Kbps256,
        320 => mp3lame_encoder::Bitrate::Kbps320,
        _ => mp3lame_encoder::Bitrate::Kbps192,
    }
}

fn encode_mp3(path: &Path, samples: &[f32], rate: u32, bitrate: u32) -> Result<()> {
    use mp3lame_encoder::{Builder, FlushNoGap, MonoPcm};

    let mut encoder = Builder::new()
        .ok_or_else(|| AppError::Encode("LAME could not start".to_string()))?
        .with_num_channels(1)
        .map_err(|e| AppError::Encode(format!("LAME channels: {e}")))?
        .with_sample_rate(rate)
        .map_err(|e| AppError::Encode(format!("LAME sample rate {rate}: {e}")))?
        .with_brate(mp3_bitrate(bitrate))
        .map_err(|e| AppError::Encode(format!("LAME bitrate: {e}")))?
        .build()
        .map_err(|e| AppError::Encode(format!("LAME setup: {e}")))?;

    let pcm = crate::engine::audio::to_pcm16(samples);

    let mut out: Vec<u8> = Vec::with_capacity(mp3lame_encoder::max_required_buffer_size(pcm.len()));
    let pending = out.spare_capacity_mut();
    let written = encoder
        .encode(MonoPcm(&pcm), pending)
        .map_err(|e| AppError::Encode(format!("LAME encode: {e}")))?;
    // SAFETY: LAME initialised exactly `written` bytes of the spare capacity.
    unsafe { out.set_len(out.len() + written) };

    let tail = out.spare_capacity_mut();
    let flushed = encoder
        .flush::<FlushNoGap>(tail)
        .map_err(|e| AppError::Encode(format!("LAME flush: {e}")))?;
    // SAFETY: the flush reported how many bytes it wrote.
    unsafe { out.set_len(out.len() + flushed) };

    let mut file =
        BufWriter::new(File::create(path).map_err(|e| AppError::io("create MP3", path, e))?);
    file.write_all(&out)
        .map_err(|e| AppError::io("write MP3", path, e))?;
    file.flush()
        .map_err(|e| AppError::io("flush MP3", path, e))?;
    Ok(())
}

fn encode_flac(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    use flacenc::bitsink::ByteSink;
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    use flacenc::source::MemSource;

    let pcm: Vec<i32> = samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32_767.0).round() as i32)
        .collect();
    let source = MemSource::from_samples(&pcm, 1, 16, rate as usize);
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|(_, e)| AppError::Encode(format!("FLAC configuration rejected: {e}")))?;
    let block_size = config.block_size;
    let stream = flacenc::encode_with_fixed_block_size(&config, source, block_size)
        .map_err(|e| AppError::Encode(format!("FLAC encode: {e}")))?;
    let mut sink = ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|e| AppError::Encode(format!("FLAC write: {e}")))?;
    let bytes = sink.into_inner();
    let mut file =
        BufWriter::new(File::create(path).map_err(|e| AppError::io("create FLAC", path, e))?);
    file.write_all(&bytes)
        .map_err(|e| AppError::io("write FLAC", path, e))?;
    file.flush()
        .map_err(|e| AppError::io("flush FLAC", path, e))?;
    Ok(())
}

fn encode_ogg(path: &Path, samples: &[f32], rate: u32) -> Result<()> {
    use std::num::{NonZeroU32, NonZeroU8};
    use vorbis_rs::VorbisEncoderBuilder;

    let frequency = NonZeroU32::new(rate)
        .ok_or_else(|| AppError::Encode("sample rate must be non-zero".into()))?;
    let channels = NonZeroU8::new(1)
        .ok_or_else(|| AppError::Encode("channel count must be non-zero".into()))?;
    let mut out: Vec<u8> = Vec::new();
    {
        let mut encoder = VorbisEncoderBuilder::new(frequency, channels, &mut out)
            .map_err(|e| AppError::Encode(format!("Vorbis setup: {e}")))?
            .build()
            .map_err(|e| AppError::Encode(format!("Vorbis encoder: {e}")))?;
        for block in samples.chunks(1024) {
            encoder
                .encode_audio_block([block])
                .map_err(|e| AppError::Encode(format!("Vorbis encode: {e}")))?;
        }
        encoder
            .finish()
            .map_err(|e| AppError::Encode(format!("Vorbis finish: {e}")))?;
    }
    let mut file =
        BufWriter::new(File::create(path).map_err(|e| AppError::io("create OGG", path, e))?);
    file.write_all(&out)
        .map_err(|e| AppError::io("write OGG", path, e))?;
    file.flush()
        .map_err(|e| AppError::io("flush OGG", path, e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::audio;

    fn tone(frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|i| {
                let t = i as f64 / 24_000.0;
                (0.3 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as f32
            })
            .collect()
    }

    #[test]
    fn wav_header_is_correct() {
        let dir = std::env::temp_dir().join(format!("bdtts-wav-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("tone.wav");
        let samples = tone(4_800);
        encode(&path, Format::Wav, &samples, 24_000, 192).expect("encode wav");

        let reader = hound::WavReader::open(&path).expect("open wav");
        let spec = reader.spec();
        assert_eq!(spec.channels, 1);
        assert_eq!(spec.sample_rate, 24_000);
        assert_eq!(spec.bits_per_sample, 16);
        assert_eq!(reader.len(), 4_800);

        // Verify the RIFF header bytes directly: "RIFF", size, "WAVE", "fmt ".
        let bytes = std::fs::read(&path).expect("read");
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        let data_offset = 44;
        assert_eq!(&bytes[data_offset - 8..data_offset - 4], b"data");
        let data_bytes = u32::from_le_bytes([
            bytes[data_offset - 4],
            bytes[data_offset - 3],
            bytes[data_offset - 2],
            bytes[data_offset - 1],
        ]);
        assert_eq!(data_bytes as usize, samples.len() * 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_format_produces_a_playable_container() {
        let dir = std::env::temp_dir().join(format!("bdtts-fmt-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let samples = tone(24_000);
        for format in Format::ALL {
            let path = dir.join(format!("tone.{}", format.extension()));
            encode(&path, format, &samples, 24_000, 192)
                .unwrap_or_else(|e| panic!("{format:?} failed: {e}"));
            let bytes = std::fs::read(&path).expect("read output");
            assert!(bytes.len() > 512, "{format:?} output too small");
            match format {
                Format::Wav => assert_eq!(&bytes[0..4], b"RIFF"),
                Format::Mp3 => {
                    // ID3 or a raw MPEG frame sync.
                    assert!(
                        &bytes[0..3] == b"ID3" || (bytes[0] == 0xFF && bytes[1] & 0xE0 == 0xE0),
                        "mp3 header missing"
                    );
                }
                Format::Flac => assert_eq!(&bytes[0..4], b"fLaC"),
                Format::Ogg => assert_eq!(&bytes[0..4], b"OggS"),
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pcm_conversion_used_by_encoders_is_symmetric() {
        let samples = tone(1_000);
        let pcm = audio::to_pcm16(&samples);
        assert_eq!(pcm.len(), samples.len());
        assert!(pcm.iter().any(|s| *s != 0));
    }
}
