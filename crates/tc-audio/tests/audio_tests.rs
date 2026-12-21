use hound::{SampleFormat, WavSpec, WavWriter};
use std::f32::consts::PI;
use std::path::Path;
use tc_audio::decode::{decode_audio_file, waveform_peaks};
use tc_audio::mix::mix_tracks_to_wav;
use tc_core::project::{AudioRole, AudioTrack};

fn write_sine_wav(path: &Path, sr: u32, duration_s: f32, freq_hz: f32, amp: f32) {
    let spec = WavSpec {
        channels: 1,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut writer = WavWriter::create(path, spec).expect("create wav");
    let count = (sr as f32 * duration_s) as usize;
    for i in 0..count {
        let s = (2.0 * PI * freq_hz * (i as f32 / sr as f32)).sin() * amp;
        writer
            .write_sample((s * i16::MAX as f32) as i16)
            .expect("sample");
    }
    writer.finalize().expect("finalize");
}

#[test]
fn decode_wav_returns_expected_sample_count_and_peaks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = dir.path().join("tone.wav");
    write_sine_wav(&wav, 48_000, 0.5, 440.0, 0.5);

    let decoded = decode_audio_file(&wav).expect("decode");
    assert_eq!(decoded.sample_rate, 48_000);
    assert_eq!(decoded.channels, 2);
    assert_eq!(decoded.samples.len(), 24_000 * 2);

    let peaks = waveform_peaks(&decoded, 20);
    assert_eq!(peaks.len(), 20);
    assert!(peaks.iter().all(|&p| p > 0.4 && p <= 0.6));
}

#[test]
fn mix_tracks_applies_start_offset_volume_and_fade_envelope() {
    let dir = tempfile::tempdir().expect("tempdir");
    let wav = dir.path().join("tone.wav");
    let out = dir.path().join("mixed.wav");
    write_sine_wav(&wav, 48_000, 1.0, 440.0, 0.8);

    let track = AudioTrack {
        id: "t1".into(),
        name: "VO".into(),
        role: AudioRole::Voiceover,
        path: wav,
        start_s: 0.5,
        volume: 0.5,
        fade_in_s: 0.2,
        fade_out_s: 0.2,
    };

    mix_tracks_to_wav(&[track], 2.0, &out).expect("mix");
    let mixed = decode_audio_file(&out).expect("decode mixed");
    assert_eq!(mixed.sample_rate, 48_000);
    assert_eq!(mixed.samples.len(), 96_000 * 2);

    // First 0.25s before start_s=0.5 should be silent.
    let early_max = mixed.samples[..12_000]
        .iter()
        .map(|s| s.abs())
        .fold(0.0_f32, f32::max);
    assert!(early_max < 1e-4, "expected silence before start_s, got {early_max}");

    // Mid-clip around 1.0s (index ~48_000 frames) should be audible ~0.4 peak.
    let mid_slice = &mixed.samples[48_000 * 2..50_000 * 2];
    let mid_max = mid_slice.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    assert!(mid_max > 0.3 && mid_max < 0.5, "got mid_max={mid_max}");
}

#[test]
fn mix_empty_tracks_writes_valid_silent_wav_matching_duration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("silent.wav");
    mix_tracks_to_wav(&[], 1.25, &out).expect("mix empty");
    let decoded = decode_audio_file(&out).expect("decode silent");
    assert_eq!(decoded.sample_rate, 48_000);
    assert_eq!(decoded.samples.len(), (48_000.0 * 1.25) as usize * 2);
    assert!(decoded.samples.iter().all(|&s| s.abs() < 1e-5));
}
