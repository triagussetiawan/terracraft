use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tc_anim::camera::evaluate_scene_camera;
use tc_audio::mix::mix_tracks_to_wav;
use tc_core::project::Project;
use tc_render::gpu::GpuContext;
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_render::tiles_pass::frustum_for_camera;
use tc_tiles::basemap::basemap_by_id;
use tc_tiles::fetcher::{TileManager, DEFAULT_FETCH_PARALLELISM};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, TileCoord};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("Export cancelled by user")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Audio error: {0}")]
    Audio(#[from] tc_audio::decode::AudioError),
    #[error("Render error: {0}")]
    Render(#[from] tc_render::gpu::RenderError),
    #[error("FFmpeg failed with exit status: {0}")]
    FfmpegFailed(String),
}

#[derive(Debug, Clone)]
pub struct ExportSettings {
    pub output_path: PathBuf,
    pub crf: u8,
    pub preset: String,
    pub wait_for_tiles_timeout: Duration,
    pub fetch_online_tiles: bool,
}

impl ExportSettings {
    pub fn default_for(output_path: PathBuf) -> Self {
        Self {
            output_path,
            crf: 18,
            preset: "medium".into(),
            wait_for_tiles_timeout: Duration::from_secs(6),
            fetch_online_tiles: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportProgress {
    pub current_frame: u64,
    pub total_frames: u64,
    pub scene_name: String,
}

/// Deterministic multi-scene frame-by-frame exporter piping raw RGBA directly into FFmpeg H.264.
pub async fn export_project_mp4(
    project: &Project,
    tiles: &TileManager,
    settings: &ExportSettings,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(ExportProgress) + Send,
) -> Result<(), ExportError> {
    let w = project.meta.width.max(2);
    let h = project.meta.height.max(2);
    let fps = project.meta.fps.max(1);
    let total_duration = project.total_duration_s();
    let total_frames = (total_duration * fps as f64).round().max(1.0) as u64;

    if let Some(parent) = settings.output_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    let temp_wav = if !project.audio_tracks.is_empty() {
        let wav_path = settings.output_path.with_extension("tc_mix.wav");
        mix_tracks_to_wav(&project.audio_tracks, total_duration, &wav_path)?;
        Some(wav_path)
    } else {
        None
    };

    let ctx = GpuContext::new_headless()?;
    let mut renderer = SceneRenderer::new(&ctx.device, &ctx.queue, wgpu::TextureFormat::Rgba8Unorm);
    let basemap = basemap_by_id(&project.settings.basemap_id);

    // Finalize phase: pre-fetch & verify all unique tiles (plus z-1/z-2 parent fallbacks)
    // across every actual export frame before encoding.
    if settings.fetch_online_tiles {
        let mut needed: HashSet<TileCoord> = HashSet::new();
        for scene in &project.scenes {
            let scene_frames = (scene.duration_s.max(0.0) * fps as f64).round() as u64;
            for f in 0..scene_frames {
                let t = f as f64 / fps as f64;
                let cam = evaluate_scene_camera(scene, t);
                let frustum = frustum_for_camera(&cam, w, h, basemap.max_zoom);
                for coord in visible_tiles_for_frustum(&frustum) {
                    needed.insert(coord);
                    for parent in parent_tiles(coord, 2) {
                        needed.insert(parent);
                    }
                }
            }
        }
        let mut unique: Vec<TileCoord> = needed.into_iter().collect();
        // Fetch lower-zoom parent fallback tiles first so any transient child failure is covered.
        unique.sort_by_key(|c| (c.z, c.y, c.x));
        let _ = tiles
            .ensure_tiles_concurrent(
                basemap,
                &unique,
                settings.wait_for_tiles_timeout,
                DEFAULT_FETCH_PARALLELISM,
                Some(&cancel),
                |done, total| {
                    on_progress(ExportProgress {
                        current_frame: done as u64,
                        total_frames: (total as u64).max(1),
                        scene_name: format!("Finalizing tiles ({done}/{total})"),
                    });
                },
            )
            .await;
        if cancel.load(Ordering::Relaxed) {
            if let Some(ref wav) = temp_wav {
                let _ = std::fs::remove_file(wav);
            }
            return Err(ExportError::Cancelled);
        }
    }

    let mut cmd = hidden_command("ffmpeg");
    cmd.args([
        "-y",
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{w}x{h}"),
        "-r",
        &fps.to_string(),
        "-i",
        "pipe:0",
    ]);
    if let Some(ref wav) = temp_wav {
        cmd.args(["-i", &wav.to_string_lossy(), "-c:a", "aac", "-b:a", "192k", "-shortest"]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-crf",
        &settings.crf.to_string(),
        "-preset",
        &settings.preset,
        "-movflags",
        "+faststart",
        &settings.output_path.to_string_lossy(),
    ]);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| ExportError::FfmpegFailed("missing stdin pipe".into()))?;

    let mut global_frame = 0u64;
    let mut scene_start_s = 0.0_f64;
    let cfg = RenderConfig {
        width: w,
        height: h,
        draft: false,
    };

    for scene in &project.scenes {
        let scene_frames = (scene.duration_s.max(0.0) * fps as f64).round() as u64;
        for f in 0..scene_frames {
            if cancel.load(Ordering::Relaxed) {
                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
                if let Some(ref wav) = temp_wav {
                    let _ = std::fs::remove_file(wav);
                }
                return Err(ExportError::Cancelled);
            }

            let t = f as f64 / fps as f64;
            let global_t = scene_start_s + t;
            let cam = evaluate_scene_camera(scene, t);

            if settings.fetch_online_tiles {
                let frustum = frustum_for_camera(&cam, w, h, basemap.max_zoom);
                let coords = visible_tiles_for_frustum(&frustum);
                let _ = tiles
                    .ensure_tiles_for_view(basemap, &coords, settings.wait_for_tiles_timeout)
                    .await;
            }

            let bg = scene.effective_background(&project.settings);
            let map_style = &project.settings.map_style;
            let frame_bytes = renderer.render_rgba_bytes(
                &ctx,
                scene,
                t,
                &cam,
                basemap,
                tiles,
                bg,
                map_style,
                &project.subtitles,
                &project.subtitle_style,
                global_t,
                cfg,
            )?;
            stdin.write_all(&frame_bytes)?;

            global_frame += 1;
            on_progress(ExportProgress {
                current_frame: global_frame,
                total_frames,
                scene_name: scene.name.clone(),
            });
        }
        scene_start_s += scene.duration_s.max(0.0);
    }

    drop(stdin);
    let output = child.wait_with_output()?;
    if let Some(ref wav) = temp_wav {
        let _ = std::fs::remove_file(wav);
    }

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        return Err(ExportError::FfmpegFailed(stderr));
    }

    Ok(())
}

/// Spawn a subprocess without popping up a console window on Windows.
fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
