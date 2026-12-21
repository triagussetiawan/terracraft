use crate::decode::{decode_audio_file, AudioError};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::path::Path;
use tc_core::project::AudioTrack;

pub const MIX_SAMPLE_RATE: u32 = 48_000;

pub fn mix_tracks_to_wav(
    tracks: &[AudioTrack],
    total_duration_s: f64,
    out_wav: &Path,
) -> Result<(), AudioError> {
    let total_frames = (total_duration_s.max(0.0) * MIX_SAMPLE_RATE as f64).round() as usize;
    let mut mix_buf = vec![0.0_f32; total_frames * 2];

    for track in tracks {
        if !track.path.exists() {
            continue;
        }
        let decoded = decode_audio_file(&track.path)?;
        let src_frames = decoded.samples.len() / 2;
        if src_frames == 0 {
            continue;
        }

        let ratio = decoded.sample_rate as f64 / MIX_SAMPLE_RATE as f64;
        let out_clip_frames = (src_frames as f64 / ratio).round() as usize;
        let start_frame = (track.start_s.max(0.0) * MIX_SAMPLE_RATE as f64).round() as usize;
        let fade_in_frames = (track.fade_in_s.max(0.0) * MIX_SAMPLE_RATE as f64) as usize;
        let fade_out_frames = (track.fade_out_s.max(0.0) * MIX_SAMPLE_RATE as f64) as usize;

        for i in 0..out_clip_frames {
            let dst = start_frame + i;
            if dst >= total_frames {
                break;
            }
            let src_pos = i as f64 * ratio;
            let s0 = (src_pos.floor() as usize).min(src_frames - 1);
            let s1 = (s0 + 1).min(src_frames - 1);
            let frac = (src_pos - s0 as f64) as f32;

            let l = decoded.samples[s0 * 2] * (1.0 - frac) + decoded.samples[s1 * 2] * frac;
            let r =
                decoded.samples[s0 * 2 + 1] * (1.0 - frac) + decoded.samples[s1 * 2 + 1] * frac;

            let mut env = track.volume.max(0.0);
            if fade_in_frames > 0 && i < fade_in_frames {
                env *= i as f32 / fade_in_frames as f32;
            }
            if fade_out_frames > 0 && i + fade_out_frames > out_clip_frames {
                let rem = out_clip_frames.saturating_sub(i);
                env *= rem as f32 / fade_out_frames as f32;
            }

            mix_buf[dst * 2] += l * env;
            mix_buf[dst * 2 + 1] += r * env;
        }
    }

    if let Some(parent) = out_wav.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let spec = WavSpec {
        channels: 2,
        sample_rate: MIX_SAMPLE_RATE,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(out_wav, spec)?;
    for s in mix_buf {
        let clamped = s.clamp(-1.0, 1.0);
        writer.write_sample((clamped * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}
