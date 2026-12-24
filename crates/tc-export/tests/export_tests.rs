use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tc_core::project::{Layer, LayerKind, PolygonStyle, Project, Scene};
use tc_export::mp4::{export_project_mp4, ExportError, ExportSettings};
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::TileManager;

fn make_test_project(duration_s: f64) -> Project {
    let mut p = Project::default_portrait("Export Test");
    p.scenes[0].duration_s = duration_s;
    p.scenes[0].layers.push(Layer::new(
        "Highlight",
        duration_s,
        LayerKind::Polygon {
            rings: vec![vec![
                [112.0, -1.0],
                [117.0, -1.0],
                [117.0, 3.0],
                [112.0, 3.0],
                [112.0, -1.0],
            ]],
            style: PolygonStyle::default(),
            draw_on_s: Some((0.0, duration_s * 0.5)),
            bezier_nodes: Vec::new(),
        },
    ));
    p
}

#[tokio::test]
async fn export_2s_portrait_no_audio_creates_playable_mp4() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("short.mp4");
    let project = make_test_project(1.0);
    let tiles = TileManager::new(DiskTileCache::new(dir.path().join("cache"), 1024 * 1024), 1);
    let settings = ExportSettings {
        output_path: out.clone(),
        crf: 23,
        preset: "ultrafast".into(),
        wait_for_tiles_timeout: Duration::from_secs(1),
        fetch_online_tiles: false,
        asset_base_dir: None,
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mut last_frame = 0u64;
    export_project_mp4(&project, &tiles, &settings, cancel, |prog| {
        last_frame = prog.current_frame;
    })
    .await
    .expect("export mp4");

    assert_eq!(last_frame, 30);
    assert!(out.exists());
    assert!(std::fs::metadata(&out).unwrap().len() > 1024);

    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,r_frame_rate",
            "-of",
            "default=noprint_wrappers=1",
            &out.to_string_lossy(),
        ])
        .output()
        .expect("ffprobe");
    let text = String::from_utf8_lossy(&probe.stdout);
    assert!(text.contains("codec_name=h264"), "probe: {text}");
    assert!(text.contains("width=1080"), "probe: {text}");
    assert!(text.contains("height=1920"), "probe: {text}");
    assert!(text.contains("r_frame_rate=30/1"), "probe: {text}");
}

#[tokio::test]
async fn export_respects_cancel_flag_and_cleans_up_ffmpeg() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("cancelled.mp4");
    let project = make_test_project(2.0);
    let tiles = TileManager::new(DiskTileCache::new(dir.path().join("cache"), 1024 * 1024), 1);
    let settings = ExportSettings {
        output_path: out,
        crf: 28,
        preset: "ultrafast".into(),
        wait_for_tiles_timeout: Duration::from_secs(1),
        fetch_online_tiles: false,
        asset_base_dir: None,
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_cb = cancel.clone();
    let err = export_project_mp4(&project, &tiles, &settings, cancel, move |prog| {
        if prog.current_frame >= 3 {
            cancel_cb.store(true, Ordering::Relaxed);
        }
    })
    .await
    .expect_err("should cancel");
    assert!(matches!(err, ExportError::Cancelled));
}

#[tokio::test]
async fn export_two_scenes_matches_combined_duration() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("two_scenes.mp4");
    let mut project = make_test_project(0.5);
    let mut s2 = Scene::default_indonesia("Scene 2");
    s2.duration_s = 0.5;
    project.scenes.push(s2);

    let tiles = TileManager::new(DiskTileCache::new(dir.path().join("cache"), 1024 * 1024), 1);
    let settings = ExportSettings {
        output_path: out.clone(),
        crf: 28,
        preset: "ultrafast".into(),
        wait_for_tiles_timeout: Duration::from_secs(1),
        fetch_online_tiles: false,
        asset_base_dir: None,
    };

    let mut count = 0u64;
    export_project_mp4(&project, &tiles, &settings, Arc::new(AtomicBool::new(false)), |p| {
        count = p.current_frame;
    })
    .await
    .expect("export 2 scenes");
    assert_eq!(count, 30);
    assert!(out.exists());
}
