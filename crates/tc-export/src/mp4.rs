use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tc_anim::camera::{camera_fx_active_in, evaluate_projection, evaluate_scene_camera};
use tc_audio::mix::mix_tracks_to_wav;
use tc_core::project::{LayerKind, OrientationMode, Project, Scene};
use tc_render::scene::{CpuFrameRenderer, RenderConfig};
use tc_render::terrain::dem_tiles_for_visual_coords;
use tc_render::tiles_pass::frustum_for_camera;
use tc_tiles::basemap::{basemap_by_id, TERRARIUM_ELEVATION};
use tc_tiles::fetcher::{TileManager, DEFAULT_FETCH_PARALLELISM};
use tc_tiles::flags::sanitize_flag_code;
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, TileCoord};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ExportError {
    #[error("Export cancelled by user")]
    Cancelled,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("Invalid project bundle: {0}")]
    InvalidBundle(String),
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
    pub asset_base_dir: Option<PathBuf>,
}

impl ExportSettings {
    pub fn default_for(output_path: PathBuf) -> Self {
        Self {
            output_path,
            crf: 18,
            preset: "medium".into(),
            wait_for_tiles_timeout: Duration::from_secs(6),
            fetch_online_tiles: true,
            asset_base_dir: None,
        }
    }
}

/// Resolve a potentially relative asset path against `base_dir`.
/// Absolute paths (or paths when `base_dir` is `None`) are returned unchanged.
pub fn resolve_asset_path(path: &Path, base_dir: Option<&Path>) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    match base_dir {
        Some(base) if !base.as_os_str().is_empty() => base.join(path),
        _ => path.to_path_buf(),
    }
}

/// Collect unique sanitized ISO alpha-2 flag codes referenced by Polygon and Callout layers.
pub fn collect_project_flag_codes(project: &Project) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for scene in &project.scenes {
        for layer in &scene.layers {
            let raw = match &layer.kind {
                LayerKind::Polygon { style, .. } => style.flag_code.as_deref(),
                LayerKind::Callout { style, .. } => style.flag_code.as_deref(),
                LayerKind::Overlay2D { style, .. } => style.flag_code.as_deref(),
                _ => None,
            };
            if let Some(code) = raw.and_then(sanitize_flag_code) {
                if seen.insert(code.clone()) {
                    out.push(code);
                }
            }
        }
    }
    out
}

/// Clone `project` with all relative external asset paths resolved against `base_dir`.
pub fn resolve_project_assets(project: &Project, base_dir: &Path) -> Project {
    let mut resolved = project.clone();
    if let Some(ref mut p) = resolved.settings.default_background.image_path {
        *p = resolve_asset_path(p, Some(base_dir));
    }
    if let Some(ref mut p) = resolved.settings.post_fx.watermark_path {
        *p = resolve_asset_path(p, Some(base_dir));
    }
    for track in &mut resolved.audio_tracks {
        track.path = resolve_asset_path(&track.path, Some(base_dir));
    }
    for scene in &mut resolved.scenes {
        if let Some(ref mut bg) = scene.background {
            if let Some(ref mut p) = bg.image_path {
                *p = resolve_asset_path(p, Some(base_dir));
            }
        }
        for layer in &mut scene.layers {
            match &mut layer.kind {
                LayerKind::Image { path, .. } => {
                    *path = resolve_asset_path(path, Some(base_dir));
                }
                LayerKind::Polygon { style, .. } => {
                    if let Some(ref mut p) = style.fill_image_path {
                        *p = resolve_asset_path(p, Some(base_dir));
                    }
                }
                LayerKind::Callout { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        *p = resolve_asset_path(p, Some(base_dir));
                    }
                }
                LayerKind::Overlay2D { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        *p = resolve_asset_path(p, Some(base_dir));
                    }
                }
                _ => {}
            }
        }
    }
    resolved
}

#[derive(Debug, Clone)]
pub struct ExportProgress {
    pub current_frame: u64,
    pub total_frames: u64,
    pub scene_name: String,
}

/// Deterministic multi-scene frame-by-frame exporter piping raw RGBA directly into FFmpeg H.264.
/// Runs completely on CPU via `CpuFrameRenderer` so headless Linux / Google Colab runtimes require no GPU.
pub async fn export_project_mp4(
    project: &Project,
    tiles: &TileManager,
    settings: &ExportSettings,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(ExportProgress) + Send,
) -> Result<(), ExportError> {
    let resolved_storage = settings
        .asset_base_dir
        .as_deref()
        .map(|base| resolve_project_assets(project, base));
    let project = resolved_storage.as_ref().unwrap_or(project);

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

    let mut renderer = CpuFrameRenderer::new();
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
                let pb = evaluate_projection(
                    &scene.camera_keyframes,
                    project.settings.projection,
                    t,
                );
                let frustum = frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.from);
                for coord in visible_tiles_for_frustum(&frustum) {
                    needed.insert(coord);
                    for parent in parent_tiles(coord, 2) {
                        needed.insert(parent);
                    }
                }
                if pb.is_blending() {
                    let frustum_to = frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.to);
                    for coord in visible_tiles_for_frustum(&frustum_to) {
                        needed.insert(coord);
                        for parent in parent_tiles(coord, 2) {
                            needed.insert(parent);
                        }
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
        if project.settings.terrain.enabled {
            let mut dem_set: HashSet<TileCoord> = HashSet::new();
            for coord in dem_tiles_for_visual_coords(&unique) {
                dem_set.insert(coord);
                for parent in parent_tiles(coord, 2) {
                    dem_set.insert(parent);
                }
            }
            let mut dem_unique: Vec<TileCoord> = dem_set.into_iter().collect();
            dem_unique.sort_by_key(|c| (c.z, c.y, c.x));
            let _ = tiles
                .ensure_tiles_concurrent(
                    &TERRARIUM_ELEVATION,
                    &dem_unique,
                    settings.wait_for_tiles_timeout,
                    DEFAULT_FETCH_PARALLELISM,
                    Some(&cancel),
                    |done, total| {
                        on_progress(ExportProgress {
                            current_frame: done as u64,
                            total_frames: (total as u64).max(1),
                            scene_name: format!("Finalizing terrain ({done}/{total})"),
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
        let flag_codes = collect_project_flag_codes(project);
        if !flag_codes.is_empty() {
            tiles
                .flags()
                .ensure_flags(&flag_codes, settings.wait_for_tiles_timeout)
                .await;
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
            let projection = evaluate_projection(
                &scene.camera_keyframes,
                project.settings.projection,
                t,
            );

            if settings.fetch_online_tiles {
                let frustum = frustum_for_camera(&cam, w, h, basemap.max_zoom, projection.from);
                let mut coords = visible_tiles_for_frustum(&frustum);
                if projection.is_blending() {
                    let frustum_to =
                        frustum_for_camera(&cam, w, h, basemap.max_zoom, projection.to);
                    let mut seen: HashSet<TileCoord> = coords.iter().copied().collect();
                    for coord in visible_tiles_for_frustum(&frustum_to) {
                        if seen.insert(coord) {
                            coords.push(coord);
                        }
                    }
                }
                let _ = tiles
                    .ensure_tiles_for_view(basemap, &coords, settings.wait_for_tiles_timeout)
                    .await;
            }

            let bg = scene.effective_background(&project.settings);
            let map_style = &project.settings.map_style;
            let post_fx = &project.settings.post_fx;
            let atmosphere = &project.settings.globe_atmosphere;
            let terrain = &project.settings.terrain;
            let graticule = &project.settings.graticule;
            let frame_seed = global_frame as u32;
            let use_mb = post_fx.motion_blur_enabled && post_fx.motion_blur_samples >= 2;
            let frame_bytes = if use_mb {
                let sample_ts = shutter_sample_times(
                    t,
                    post_fx.shutter_angle_deg,
                    fps,
                    post_fx.motion_blur_samples,
                    scene.duration_s,
                );
                let t0 = *sample_ts.first().unwrap_or(&t);
                let t1 = *sample_ts.last().unwrap_or(&t);
                if frame_has_motion(scene, t0, t1) {
                    let mut sub_frames = Vec::with_capacity(sample_ts.len());
                    for st in sample_ts {
                        let sub_cam = evaluate_scene_camera(scene, st);
                        let sub_projection = evaluate_projection(
                            &scene.camera_keyframes,
                            project.settings.projection,
                            st,
                        );
                        let sub_global_t = scene_start_s + st;
                        let bytes = renderer.render_rgba_bytes(
                            scene,
                            st,
                            &sub_cam,
                            basemap,
                            tiles,
                            bg,
                            map_style,
                            post_fx,
                            frame_seed,
                            &project.subtitles,
                            &project.subtitle_style,
                            sub_global_t,
                            sub_projection,
                            atmosphere,
                            terrain,
                            graticule,
                            cfg,
                            Some(t),
                        );
                        sub_frames.push(bytes);
                    }
                    average_rgba_frames(&sub_frames)
                } else {
                    renderer.render_rgba_bytes(
                        scene,
                        t,
                        &cam,
                        basemap,
                        tiles,
                        bg,
                        map_style,
                        post_fx,
                        frame_seed,
                        &project.subtitles,
                        &project.subtitle_style,
                        global_t,
                        projection,
                        atmosphere,
                        terrain,
                        graticule,
                        cfg,
                        None,
                    )
                }
            } else {
                renderer.render_rgba_bytes(
                    scene,
                    t,
                    &cam,
                    basemap,
                    tiles,
                    bg,
                    map_style,
                    post_fx,
                    frame_seed,
                    &project.subtitles,
                    &project.subtitle_style,
                    global_t,
                    projection,
                    atmosphere,
                    terrain,
                    graticule,
                    cfg,
                    None,
                )
            };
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

fn shortest_deg_delta(a: f64, b: f64) -> f64 {
    (b - a + 540.0).rem_euclid(360.0) - 180.0
}

/// Compute evenly spaced sub-frame times inside the shutter window clamped to `[0.0, duration_s]`.
pub fn shutter_sample_times(
    t: f64,
    shutter_angle_deg: f32,
    fps: u32,
    samples: u8,
    duration_s: f64,
) -> Vec<f64> {
    let fps_f = fps.max(1) as f64;
    let n = samples.clamp(2, 8) as usize;
    let shutter_s = (shutter_angle_deg.clamp(45.0, 360.0) as f64 / 360.0) / fps_f;
    let max_t = duration_s.max(0.0);
    let t0 = (t - shutter_s * 0.5).clamp(0.0, max_t);
    let t1 = (t + shutter_s * 0.5).clamp(0.0, max_t);
    if n == 1 || (t1 - t0).abs() <= 1e-12 {
        return vec![t0];
    }
    (0..n)
        .map(|i| t0 + (t1 - t0) * (i as f64 / (n - 1) as f64))
        .collect()
}

/// Returns `true` if the camera moves across `[t0, t1]` or any visible layer with `motion_blur`
/// enabled is animated via keyframes, `FollowPath`, or `parent_id` during that window.
pub fn frame_has_motion(scene: &Scene, t0: f64, t1: f64) -> bool {
    if t1 <= t0 + 1e-9 {
        return false;
    }
    if camera_fx_active_in(scene, t0, t1) {
        return true;
    }
    let c0 = evaluate_scene_camera(scene, t0);
    let c1 = evaluate_scene_camera(scene, t1);
    let cam_moving = shortest_deg_delta(c0.lon, c1.lon).abs() > 1e-4
        || (c1.lat - c0.lat).abs() > 1e-4
        || (c1.zoom - c0.zoom).abs() > 1e-4
        || (c1.pitch - c0.pitch).abs() > 1e-3
        || shortest_deg_delta(c0.bearing, c1.bearing).abs() > 1e-3
        || shortest_deg_delta(c0.roll, c1.roll).abs() > 1e-3;
    if cam_moving {
        return true;
    }
    scene.layers.iter().any(|layer| {
        if !layer.motion_blur || !scene.is_layer_effectively_visible(layer) {
            return false;
        }
        if t1 < layer.in_s || t0 > layer.out_s {
            return false;
        }
        let has_kfs = layer.keyframes.len() >= 2;
        let has_follow = matches!(&layer.kind, LayerKind::Image { path_layer_id: Some(_), .. })
            || layer
                .anchor()
                .is_some_and(|a| a.orientation == OrientationMode::FollowPath);
        let has_parent = layer.parent_id.is_some();
        has_kfs || has_follow || has_parent
    })
}

/// Average multiple equal-length RGBA byte buffers into a single motion-blurred frame.
pub fn average_rgba_frames(frames: &[Vec<u8>]) -> Vec<u8> {
    let Some(first) = frames.first() else {
        return Vec::new();
    };
    if frames.len() == 1 {
        return first.clone();
    }
    let len = first.len();
    let count = frames.len() as u32;
    let half = count / 2;
    let mut accum = vec![0u32; len];
    for frame in frames {
        for (dst, src) in accum.iter_mut().zip(frame.iter()) {
            *dst += *src as u32;
        }
    }
    accum
        .into_iter()
        .map(|sum| ((sum + half) / count).min(255) as u8)
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use tc_core::project::{Anchor, CameraKeyframe, EasingKind, Layer, LayerKeyframe};

    fn static_scene() -> Scene {
        let mut s = Scene::default_indonesia("Still");
        s.camera_keyframes = vec![CameraKeyframe {
            t: 0.0,
            lon: 110.0,
            lat: -2.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        }];
        s.layers.clear();
        s
    }

    #[test]
    fn adaptive_motion_blur_detects_stationary_vs_moving_camera_and_layer() {
        let mut scene = static_scene();
        let ts = shutter_sample_times(1.0, 180.0, 30, 4, scene.duration_s);
        assert_eq!(ts.len(), 4);
        assert!(!frame_has_motion(&scene, ts[0], ts[3]));

        // Moving camera triggers motion blur.
        scene.camera_keyframes.push(CameraKeyframe {
            t: 4.0,
            lon: 120.0,
            lat: -2.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        });
        assert!(frame_has_motion(&scene, ts[0], ts[3]));

        // Stationary camera + animated layer with motion_blur == false stays false.
        let mut scene_layer = static_scene();
        let mut pin = Layer::new(
            "Moving Pin",
            5.0,
            LayerKind::Pin {
                label: "P".into(),
                anchor: Anchor {
                    lon: 110.0,
                    lat: -2.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                color: [255, 255, 255, 255],
                radius_px: 8.0,
                marker_style: tc_core::project::PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: tc_core::project::default_pulse_period_s(),
                pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                pulse_rings: tc_core::project::default_pulse_rings(),
            },
        );
        pin.keyframes = vec![
            LayerKeyframe {
                t: 0.0,
                lon: 110.0,
                lat: -2.0,
                height: 0.0,
                scale: 1.0,
                opacity: 1.0,
            },
            LayerKeyframe {
                t: 2.0,
                lon: 115.0,
                lat: -2.0,
                height: 0.0,
                scale: 1.0,
                opacity: 1.0,
            },
        ];
        pin.motion_blur = false;
        scene_layer.layers.push(pin);
        assert!(!frame_has_motion(&scene_layer, ts[0], ts[3]));

        // Enabling motion_blur on that animated layer triggers motion blur.
        scene_layer.layers[0].motion_blur = true;
        assert!(frame_has_motion(&scene_layer, ts[0], ts[3]));

        // Active camera shake or drift triggers motion blur even on stationary keyframes.
        let mut scene_shake = static_scene();
        scene_shake
            .camera_fx
            .shakes
            .push(tc_core::project::CameraShakeEvent {
                t: 0.9,
                duration_s: 0.3,
                intensity: 0.8,
            });
        assert!(frame_has_motion(&scene_shake, ts[0], ts[3]));
        assert!(!frame_has_motion(&scene_shake, 2.0, 2.05));
    }

    #[test]
    fn average_rgba_frames_computes_accurate_channel_means() {
        let f0 = vec![0, 100, 200, 255];
        let f1 = vec![100, 200, 255, 255];
        let f2 = vec![200, 100, 100, 255];
        let f3 = vec![100, 0, 45, 255];
        let avg = average_rgba_frames(&[f0, f1, f2, f3]);
        assert_eq!(avg, vec![100, 100, 150, 255]);
    }

    #[test]
    fn resolve_asset_path_handles_relative_and_absolute_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let rel = Path::new("assets/ship.png");
        assert_eq!(resolve_asset_path(rel, Some(base)), base.join("assets/ship.png"));
        assert_eq!(resolve_asset_path(rel, None), PathBuf::from("assets/ship.png"));

        let abs = base.join("abs_logo.png");
        assert_eq!(resolve_asset_path(&abs, Some(Path::new("other_dir"))), abs);
    }

    #[test]
    fn resolve_project_assets_rewrites_all_external_file_fields() {
        use tc_core::project::{AudioRole, AudioTrack, MapBackground};
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        let mut project = Project::default_portrait("Rel Test");
        project.settings.default_background.image_path = Some(PathBuf::from("assets/def_bg.png"));
        project.settings.post_fx.watermark_path = Some(PathBuf::from("assets/wm.png"));
        let abs_audio = base.join("absolute.wav");
        project.audio_tracks.push(AudioTrack {
            id: "a1".into(),
            name: "VO".into(),
            role: AudioRole::Voiceover,
            path: PathBuf::from("assets/vo.wav"),
            start_s: 0.0,
            volume: 1.0,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
        });
        project.audio_tracks.push(AudioTrack {
            id: "a2".into(),
            name: "ABS".into(),
            role: AudioRole::Bgm,
            path: abs_audio.clone(),
            start_s: 0.0,
            volume: 1.0,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
        });
        project.scenes[0].background = Some(MapBackground {
            image_path: Some(PathBuf::from("assets/scene_bg.jpg")),
            ..MapBackground::default()
        });
        project.scenes[0].layers.push(Layer::new(
            "Ship",
            4.0,
            LayerKind::Image {
                path: PathBuf::from("assets/ship.png"),
                anchor: Anchor {
                    lon: 110.0,
                    lat: -2.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Poly Texture",
            4.0,
            LayerKind::Polygon {
                rings: vec![vec![[100.0, 0.0], [105.0, 0.0], [105.0, 5.0], [100.0, 0.0]]],
                style: tc_core::project::PolygonStyle {
                    fill_image_path: Some(PathBuf::from("assets/poly_tex.png")),
                    flag_code: Some("ID".into()),
                    ..tc_core::project::PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Flag Callout",
            4.0,
            LayerKind::Callout {
                title: "Indonesia".into(),
                subtitle: String::new(),
                anchor: Anchor {
                    lon: 110.0,
                    lat: -2.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                style: tc_core::project::CalloutStyle {
                    preset: tc_core::project::CalloutPreset::FlagCard,
                    image_path: Some(PathBuf::from("assets/callout_thumb.png")),
                    flag_code: Some("jp".into()),
                    ..tc_core::project::CalloutStyle::default()
                },
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Photo Overlay",
            4.0,
            LayerKind::Overlay2D {
                title: "Archive".into(),
                subtitle: "1945".into(),
                x_pct: 0.5,
                y_pct: 0.3,
                width_pct: 0.4,
                style: tc_core::project::Overlay2DStyle {
                    preset: tc_core::project::Overlay2DPreset::PhotoFrame,
                    image_path: Some(PathBuf::from("assets/overlay_photo.png")),
                    flag_code: Some("nl".into()),
                    ..tc_core::project::Overlay2DStyle::default()
                },
            },
        ));

        let resolved = resolve_project_assets(&project, base);
        assert_eq!(
            resolved.settings.default_background.image_path,
            Some(base.join("assets/def_bg.png"))
        );
        assert_eq!(
            resolved.settings.post_fx.watermark_path,
            Some(base.join("assets/wm.png"))
        );
        assert_eq!(resolved.audio_tracks[0].path, base.join("assets/vo.wav"));
        assert_eq!(resolved.audio_tracks[1].path, abs_audio);
        assert_eq!(
            resolved.scenes[0].background.as_ref().unwrap().image_path,
            Some(base.join("assets/scene_bg.jpg"))
        );
        match &resolved.scenes[0].layers[0].kind {
            LayerKind::Image { path, .. } => assert_eq!(*path, base.join("assets/ship.png")),
            _ => panic!("expected image layer"),
        }
        match &resolved.scenes[0].layers[1].kind {
            LayerKind::Polygon { style, .. } => {
                assert_eq!(style.fill_image_path, Some(base.join("assets/poly_tex.png")));
            }
            _ => panic!("expected polygon layer"),
        }
        match &resolved.scenes[0].layers[2].kind {
            LayerKind::Callout { style, .. } => {
                assert_eq!(style.image_path, Some(base.join("assets/callout_thumb.png")));
            }
            _ => panic!("expected callout layer"),
        }
        match &resolved.scenes[0].layers[3].kind {
            LayerKind::Overlay2D { style, .. } => {
                assert_eq!(style.image_path, Some(base.join("assets/overlay_photo.png")));
            }
            _ => panic!("expected overlay2d layer"),
        }
        assert_eq!(collect_project_flag_codes(&project), vec!["id", "jp", "nl"]);
    }
}
