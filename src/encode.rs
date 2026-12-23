//! Saving CD sound (44.1 kHz, stereo, 16 bit) as MP3, FLAC or WAV.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::i18n::t;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Format {
    Mp3_320,
    Mp3_256,
    Mp3_192,
    Mp3_128,
    Flac,
    Wav,
}

impl Format {
    pub const ALL: [Format; 6] = [Format::Mp3_320, Format::Mp3_256, Format::Mp3_192, Format::Mp3_128, Format::Flac, Format::Wav];

    pub fn label(self) -> &'static str {
        match self {
            Format::Mp3_320 => t("MP3 · 320 kbit/s (beste Qualität)", "MP3 · 320 kbit/s (best quality)"),
            Format::Mp3_256 => "MP3 · 256 kbit/s",
            Format::Mp3_192 => "MP3 · 192 kbit/s",
            Format::Mp3_128 => t("MP3 · 128 kbit/s (klein)", "MP3 · 128 kbit/s (small)"),
            Format::Flac => t("FLAC · verlustfrei", "FLAC · lossless"),
            Format::Wav => t("WAV · unkomprimiert", "WAV · uncompressed"),
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Format::Flac => "flac",
            Format::Wav => "wav",
            _ => "mp3",
        }
    }

    /// Rough size of one minute of music, for the estimate in the window.
    pub fn bytes_per_minute(self) -> u64 {
        match self {
            Format::Mp3_320 => 2_400_000,
            Format::Mp3_256 => 1_920_000,
            Format::Mp3_192 => 1_440_000,
            Format::Mp3_128 => 960_000,
            Format::Flac => 6_300_000,
            Format::Wav => 10_584_000,
        }
    }
}

pub const RATE: u32 = 44_100;

/// Write interleaved stereo samples to `path` in the chosen format.
pub fn write(path: &Path, samples: &[i16], format: Format) -> Result<(), String> {
    let bytes = match format {
        Format::Wav => wav_bytes(samples),
        Format::Flac => flac_bytes(samples)?,
        Format::Mp3_320 => mp3_bytes(samples, mp3lame_encoder::Bitrate::Kbps320)?,
        Format::Mp3_256 => mp3_bytes(samples, mp3lame_encoder::Bitrate::Kbps256)?,
        Format::Mp3_192 => mp3_bytes(samples, mp3lame_encoder::Bitrate::Kbps192)?,
        Format::Mp3_128 => mp3_bytes(samples, mp3lame_encoder::Bitrate::Kbps128)?,
    };
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes()); // stereo
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

fn flac_bytes(samples: &[i16]) -> Result<Vec<u8>, String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("{e:?}"))?;
    let wide: Vec<i32> = samples.iter().map(|&s| s as i32).collect();
    let source = flacenc::source::MemSource::from_samples(&wide, 2, 16, RATE as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size).map_err(|e| format!("FLAC: {e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("FLAC: {e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    fix_flac_header(&mut bytes);
    Ok(bytes)
}

/// The encoder leaves out the "last metadata block" mark, so players can't
/// find where the sound starts. Set it on the last block before the audio,
/// and give the fixed block size as the smallest one too.
fn fix_flac_header(b: &mut [u8]) {
    if b.len() < 42 || &b[0..4] != b"fLaC" {
        return;
    }
    let mut pos = 4;
    loop {
        if pos + 4 > b.len() {
            return;
        }
        let len = u32::from_be_bytes([0, b[pos + 1], b[pos + 2], b[pos + 3]]) as usize;
        let next = pos + 4 + len;
        if b[pos] & 0x80 != 0 {
            break;
        }
        // audio frames start with the sync code 0xFFF8 / 0xFFF9
        if next + 1 >= b.len() || (b[next] == 0xFF && b[next + 1] & 0xFE == 0xF8) {
            b[pos] |= 0x80;
            break;
        }
        pos = next;
    }
    // STREAMINFO: min block size := max block size
    let (a, c) = (b[10], b[11]);
    b[8] = a;
    b[9] = c;
}

fn mp3_bytes(samples: &[i16], rate: mp3lame_encoder::Bitrate) -> Result<Vec<u8>, String> {
    use mp3lame_encoder::{Builder, FlushNoGap, InterleavedPcm, Quality};
    let err = |e: &dyn std::fmt::Debug| format!("MP3: {e:?}");
    let mut enc = Builder::new()
        .ok_or_else(|| t("MP3-Encoder lässt sich nicht starten", "MP3 encoder cannot start").to_string())?
        .with_num_channels(2)
        .map_err(|e| err(&e))?
        .with_sample_rate(RATE)
        .map_err(|e| err(&e))?
        .with_brate(rate)
        .map_err(|e| err(&e))?
        .with_quality(Quality::Best)
        .map_err(|e| err(&e))?
        .build()
        .map_err(|e| err(&e))?;
    let mut out = Vec::with_capacity(samples.len() / 4);
    // feed the encoder piece by piece so its buffer stays small
    for chunk in samples.chunks(2 * 1152 * 64) {
        out.reserve(mp3lame_encoder::max_required_buffer_size(chunk.len() / 2));
        enc.encode_to_vec(InterleavedPcm(chunk), &mut out).map_err(|e| err(&e))?;
    }
    out.reserve(7200);
    enc.flush_to_vec::<FlushNoGap>(&mut out).map_err(|e| err(&e))?;
    Ok(out)
}

/// Raw CD bytes (little-endian 16 bit, interleaved stereo) to samples.
pub fn cd_bytes_to_samples(raw: &[u8]) -> Vec<i16> {
    raw.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32) -> Vec<i16> {
        let n = (RATE as f32 * secs) as usize;
        let mut v = Vec::with_capacity(n * 2);
        for i in 0..n {
            let x = (std::f32::consts::TAU * 440.0 * i as f32 / RATE as f32).sin();
            v.push((x * 9000.0) as i16);
            v.push((x * 6000.0) as i16);
        }
        v
    }

    #[test]
    fn all_formats_write_playable_files_with_tags() {
        let dir = std::env::temp_dir().join(format!("mm-encode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples = tone(3.0);
        for f in [Format::Mp3_320, Format::Mp3_128, Format::Flac, Format::Wav] {
            let p = dir.join(format!("t-{:?}.{}", f, f.ext()));
            write(&p, &samples, f).unwrap();
            let size = std::fs::metadata(&p).unwrap().len();
            assert!(size > 10_000, "{f:?} only {size} bytes");
            // tags can be written afterwards
            let edit = crate::model::TagEdit {
                title: Some("Testlied".into()),
                artist: Some("Testband".into()),
                album: Some("Testalbum".into()),
                genre: Some("Rock".into()),
                year: Some(1999),
                track: Some(3),
                track_total: Some(12),
            };
            crate::model::write_tags(&p, &edit).unwrap();
            let m = crate::model::read_media(&p).unwrap();
            assert_eq!(m.title, "Testlied", "{f:?}");
            assert_eq!(m.artist, "Testband", "{f:?}");
            assert_eq!(m.genre, "Rock", "{f:?}");
            let d = m.duration.unwrap_or(0);
            assert!((2..=4).contains(&d), "{f:?} length {d}");
            // and the player can decode it
            let file = std::fs::File::open(&p).unwrap();
            let dec = rodio::Decoder::builder()
                .with_data(std::io::BufReader::new(file))
                .with_hint(f.ext())
                .build()
                .unwrap_or_else(|e| panic!("{f:?}: {e}"));
            let n = rodio::Source::channels(&dec).get();
            assert_eq!(n, 2, "{f:?}");
            let count = dec.count();
            assert!(count > RATE as usize * 2 * 2, "{f:?} decoded {count}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod flac_probe {
    use super::Cleanup;
    #[test]
    fn flac_decodes_before_and_after_tags() {
        let dir = std::env::temp_dir().join(format!("mm-flac-{}", std::process::id()));
        let _cleanup = Cleanup(dir.clone());
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.flac");
        let samples: Vec<i16> = (0..44_100 * 2 * 2).map(|i| ((i as f32 * 0.05).sin() * 8000.0) as i16).collect();
        super::write(&p, &samples, super::Format::Flac).unwrap();
        let open = |seek: bool| {
            let file = std::fs::File::open(&p).unwrap();
            let len = file.metadata().unwrap().len();
            let mut b = rodio::Decoder::builder().with_data(std::io::BufReader::new(file)).with_hint("flac");
            if seek {
                b = b.with_seekable(true).with_byte_len(len);
            }
            b.build().map(|d| d.count()).map_err(|e| e.to_string())
        };
        assert_eq!(open(false), Ok(176_400));
        assert_eq!(open(true), Ok(176_400));
        crate::model::write_tags(&p, &crate::model::TagEdit { title: Some("x".into()), ..Default::default() }).unwrap();
        assert_eq!(open(false), Ok(176_400));
        assert_eq!(open(true), Ok(176_400));
    }
}

#[cfg(test)]
struct Cleanup(std::path::PathBuf);
#[cfg(test)]
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
