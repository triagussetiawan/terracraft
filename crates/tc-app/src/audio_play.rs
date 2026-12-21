use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;
use tc_core::project::AudioTrack;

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

    pub fn play_from(&mut self, tracks: &[AudioTrack], global_time_s: f64) {
        self.stop();
        let Some(ref handle) = self.handle else {
            return;
        };
        for track in tracks {
            if !track.path.exists() {
                continue;
            }
            if global_time_s >= track.start_s {
                let offset = global_time_s - track.start_s;
                if let Some(sink) = spawn_sink(handle, &track.path, track.volume, offset) {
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
