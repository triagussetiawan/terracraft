use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tc_core::project::AudioTrack;
use tc_export::mp4::resolve_asset_path;

pub fn resolve_track_path(path: &Path, asset_base_dir: Option<&Path>) -> PathBuf {
    resolve_asset_path(path, asset_base_dir)
}

pub struct PreviewAudio {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    sinks: Vec<Sink>,
}

impl Default for PreviewAudio {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewAudio {
    pub fn new() -> Self {
        match OutputStream::try_default() {
            Ok((stream, handle)) => Self {
                _stream: Some(stream),
                handle: Some(handle),
                sinks: Vec::new(),
            },
            Err(_) => Self {
                _stream: None,
                handle: None,
                sinks: Vec::new(),
            },
        }
    }

    pub fn stop(&mut self) {
        for sink in self.sinks.drain(..) {
            sink.stop();
        }
    }

    pub fn play_from(
        &mut self,
        tracks: &[AudioTrack],
        global_time_s: f64,
        asset_base_dir: Option<&Path>,
    ) {
        self.stop();
        let Some(ref handle) = self.handle else {
            return;
        };
        for track in tracks {
            let resolved = resolve_track_path(&track.path, asset_base_dir);
            if !resolved.exists() {
                continue;
            }
            if global_time_s >= track.start_s {
                let offset = global_time_s - track.start_s;
                if let Some(sink) = spawn_sink(handle, &resolved, track.volume, offset) {
                    self.sinks.push(sink);
                }
            }
        }
    }
}

fn spawn_sink(
    handle: &OutputStreamHandle,
    path: &Path,
    volume: f32,
    offset_s: f64,
) -> Option<Sink> {
    let file = File::open(path).ok()?;
    let source = Decoder::new(BufReader::new(file)).ok()?;
    let sink = Sink::try_new(handle).ok()?;
    sink.set_volume(volume.clamp(0.0, 2.0));
    sink.append(source);
    if offset_s > 0.01 {
        let _ = sink.try_seek(Duration::from_secs_f64(offset_s));
    }
    Some(sink)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn resolve_track_path_handles_relative_absolute_and_none_base() {
        let base = Path::new("/bundle");
        assert_eq!(
            resolve_track_path(Path::new("audio/vo.wav"), Some(base)),
            PathBuf::from("/bundle").join("audio/vo.wav")
        );
        let abs = std::env::temp_dir().join("existing.wav");
        assert_eq!(resolve_track_path(&abs, Some(base)), abs);
        assert_eq!(
            resolve_track_path(Path::new("audio/vo.wav"), None),
            PathBuf::from("audio/vo.wav")
        );
    }
}
