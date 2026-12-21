use std::fs::File;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Audio decode error: {0}")]
    Decode(String),
    #[error("WAV write error: {0}")]
    Wav(#[from] hound::Error),
    #[error("No supported audio track found")]
    NoTrack,
}

#[derive(Debug, Clone)]
pub struct DecodedAudio {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved stereo `f32` samples normalized to `[-1.0, 1.0]`.
    pub samples: Vec<f32>,
}

pub fn decode_audio_file(path: &Path) -> Result<DecodedAudio, AudioError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or(AudioError::NoTrack)?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| AudioError::Decode(e.to_string()))?;

    let mut sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);
    let mut out_stereo: Vec<f32> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymphError::ResetRequired) => continue,
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphError::DecodeError(_)) => continue,
            Err(_) => break,
        };
        let spec = *decoded.spec();
        sample_rate = spec.rate;
        let ch = spec.channels.count().max(1);
        let cap = decoded.capacity() as u64;
        let buf = sample_buf.get_or_insert_with(|| SampleBuffer::<f32>::new(cap, spec));
        buf.copy_interleaved_ref(decoded);
        let raw = buf.samples();

        let frames = raw.len() / ch;
        out_stereo.reserve(frames * 2);
        for f in 0..frames {
            let l = raw[f * ch];
            let r = if ch >= 2 { raw[f * ch + 1] } else { l };
            out_stereo.push(l);
            out_stereo.push(r);
        }
    }

    Ok(DecodedAudio {
        sample_rate,
        channels: 2,
        samples: out_stereo,
    })
}

pub fn waveform_peaks(audio: &DecodedAudio, bins: usize) -> Vec<f32> {
    if bins == 0 {
        return Vec::new();
    }
    let ch = audio.channels.max(1) as usize;
    let total_frames = audio.samples.len() / ch;
    if total_frames == 0 {
        return vec![0.0; bins];
    }

    let mut peaks = Vec::with_capacity(bins);
    for b in 0..bins {
        let start = (b * total_frames) / bins;
        let end = (((b + 1) * total_frames) / bins).max(start + 1).min(total_frames);
        let mut max_amp = 0.0_f32;
        for f in start..end {
            for c in 0..ch {
                max_amp = max_amp.max(audio.samples[f * ch + c].abs());
            }
        }
        peaks.push(max_amp.clamp(0.0, 1.0));
    }
    peaks
}
