//! A decoded sample, with the bytes of the file it came from so the plugin's state and a saved
//! kit can carry it (ADR 0004).

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// The longest sample that loads, in seconds. A pad sampler plays hits and loops, and this keeps
/// a wrongly chosen hour-long file from filling the memory and the saved project.
pub const MAX_SECONDS: f64 = 600.0;

/// The file types the dialogs offer.
pub const EXTENSIONS: &[&str] = &["wav", "wave", "aif", "aiff", "aifc", "flac"];

/// Points per channel in [`Sample::peaks`].
pub const PEAK_POINTS: usize = 1024;

pub struct Sample {
    /// The file's name, shown on the pad.
    pub name: String,
    /// Where it was loaded from, if it came from a file. Only shown: the audio comes from
    /// [`bytes`](Self::bytes).
    pub path: String,
    /// The original file, as read. This is what the state and a kit save.
    pub bytes: Arc<[u8]>,
    pub sample_rate: f32,
    /// The left and right channels. A mono file has the same data in both, so playback is the
    /// same for both; [`stereo`](Self::stereo) says which it was.
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub stereo: bool,
    /// The largest absolute value in each of [`PEAK_POINTS`] stretches, for the waveform.
    pub peaks: Vec<f32>,
}

impl std::fmt::Debug for Sample {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sample")
            .field("name", &self.name)
            .field("frames", &self.frames())
            .field("sample_rate", &self.sample_rate)
            .field("stereo", &self.stereo)
            .finish()
    }
}

impl Sample {
    pub fn frames(&self) -> usize {
        self.left.len()
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.sample_rate as f64
    }

    /// Reads and decodes a file.
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let extension = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase());
        Self::decode(
            name,
            path.to_string_lossy().into_owned(),
            bytes.into(),
            extension.as_deref(),
        )
    }

    /// Decodes a WAV, AIFF or FLAC file held in memory. `extension` is a hint; the contents
    /// decide.
    pub fn decode(
        name: String,
        path: String,
        bytes: Arc<[u8]>,
        extension: Option<&str>,
    ) -> Result<Self, String> {
        let source = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = extension {
            hint.with_extension(extension);
        }
        let probed = symphonia::default::get_probe()
            .format(&hint, source, &FormatOptions::default(), &MetadataOptions::default())
            .map_err(|e| format!("Not a WAV, AIFF or FLAC file ({e})"))?;
        let mut format = probed.format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or("The file has no audio")?;
        let track_id = track.id;
        let sample_rate = track.codec_params.sample_rate.ok_or("The file has no sample rate")?;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| format!("Unsupported audio format ({e})"))?;
        let max_frames = (MAX_SECONDS * sample_rate as f64) as usize;

        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut channels = 0;
        let mut buffer: Option<SampleBuffer<f32>> = None;
        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(SymphoniaError::ResetRequired) => break,
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id() != track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                // A damaged packet is skipped, as players do.
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let spec = *decoded.spec();
            channels = spec.channels.count();
            let buf = match &mut buffer {
                Some(buf) if buf.capacity() >= decoded.capacity() * channels => buf,
                _ => buffer.insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
            };
            buf.copy_interleaved_ref(decoded);
            for frame in buf.samples().chunks_exact(channels.max(1)) {
                left.push(frame[0]);
                right.push(*frame.get(1).unwrap_or(&frame[0]));
            }
            if left.len() >= max_frames {
                left.truncate(max_frames);
                right.truncate(max_frames);
                break;
            }
        }
        if left.is_empty() {
            return Err("The file has no audio".into());
        }
        let stereo = channels > 1;
        let peaks = peaks(&left, &right);
        Ok(Self {
            name,
            path,
            bytes,
            sample_rate: sample_rate as f32,
            left,
            right,
            stereo,
            peaks,
        })
    }

    /// A sample made in memory, for tests and generated sounds. Its bytes are a 32-bit float WAV
    /// file, so it saves like any other.
    pub fn from_frames(name: &str, sample_rate: f32, left: Vec<f32>, right: Option<Vec<f32>>) -> Self {
        let stereo = right.is_some();
        let right = right.unwrap_or_else(|| left.clone());
        let bytes = wav_bytes(sample_rate as u32, &left, stereo.then_some(&right[..]));
        let peaks = peaks(&left, &right);
        Self {
            name: name.to_owned(),
            path: String::new(),
            bytes: bytes.into(),
            sample_rate,
            left,
            right,
            stereo,
            peaks,
        }
    }

    /// The file extension the bytes should be saved with.
    pub fn extension(&self) -> &'static str {
        match self.bytes.get(..4) {
            Some(b"fLaC") => "flac",
            Some(b"FORM") => "aif",
            _ => "wav",
        }
    }
}

fn peaks(left: &[f32], right: &[f32]) -> Vec<f32> {
    let frames = left.len();
    (0..PEAK_POINTS)
        .map(|i| {
            let from = i * frames / PEAK_POINTS;
            let to = ((i + 1) * frames / PEAK_POINTS).max(from + 1).min(frames);
            (from..to)
                .map(|n| left[n].abs().max(right[n].abs()))
                .fold(0.0, f32::max)
        })
        .collect()
}

/// A 32-bit float WAV file.
pub fn wav_bytes(sample_rate: u32, left: &[f32], right: Option<&[f32]>) -> Vec<u8> {
    let channels: u16 = if right.is_some() { 2 } else { 1 };
    let data_len = left.len() as u32 * channels as u32 * 4;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 4).to_le_bytes());
    out.extend_from_slice(&(channels * 4).to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for (n, l) in left.iter().enumerate() {
        out.extend_from_slice(&l.to_le_bytes());
        if let Some(right) = right {
            out.extend_from_slice(&right[n].to_le_bytes());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_its_own_wav_bytes() {
        let left: Vec<f32> = (0..1000).map(|n| (n as f32 * 0.01).sin() * 0.5).collect();
        let right: Vec<f32> = left.iter().map(|x| -x).collect();
        let made = Sample::from_frames("tone", 44_100.0, left.clone(), Some(right.clone()));
        let decoded = Sample::decode("tone.wav".into(), String::new(), made.bytes.clone(), Some("wav")).unwrap();
        assert_eq!(decoded.sample_rate, 44_100.0);
        assert!(decoded.stereo);
        assert_eq!(decoded.left, left);
        assert_eq!(decoded.right, right);
        assert_eq!(decoded.extension(), "wav");
    }

    #[test]
    fn a_mono_file_plays_the_same_on_both_sides() {
        let made = Sample::from_frames("mono", 48_000.0, vec![0.25; 64], None);
        let decoded = Sample::decode("m.wav".into(), String::new(), made.bytes.clone(), None).unwrap();
        assert!(!decoded.stereo);
        assert_eq!(decoded.left, decoded.right);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let bytes: Arc<[u8]> = vec![1u8; 300].into();
        assert!(Sample::decode("x.wav".into(), String::new(), bytes, Some("wav")).is_err());
    }
}
