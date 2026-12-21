use tc_anim::camera::CameraState;
use tc_core::project::{Layer, LayerKind, PolygonStyle, Scene};
use tc_render::gpu::GpuContext;
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_tiles::basemap::basemap_by_id;
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::TileManager;

fn make_scene_with_box(dim_outside: f32) -> (Scene, CameraState) {
    let mut scene = Scene::default_indonesia("Render Test");
    scene.camera_keyframes.clear();
    scene.layers.push(Layer::new(
        "Red Box",
        10.0,
        LayerKind::Polygon {
            rings: vec![vec![
                [112.0, -1.0],
                [117.0, -1.0],
                [117.0, 3.0],
                [112.0, 3.0],
                [112.0, -1.0],
            ]],
            style: PolygonStyle {
                fill: [240, 20, 20, 255],
                stroke: [255, 255, 255, 255],
                stroke_width: 2.0,
                glow: 0.0,
                dim_outside,
            },
            draw_on_s: None,
        },
    ));
    let cam = CameraState {
        lon: 114.5,
        lat: 1.0,
        zoom: 6.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    (scene, cam)
}

#[test]
fn headless_render_produces_expected_rgba_size_and_paints_polygon_color() {
    let ctx = GpuContext::new_headless().expect("headless wgpu");
    let mut renderer = SceneRenderer::new(&ctx.device, &ctx.queue, wgpu::TextureFormat::Rgba8Unorm);
    let dir = tempfile::tempdir().expect("tempdir");
    let tiles = TileManager::new(DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024), 1);
    let (scene, cam) = make_scene_with_box(0.0);
    let cfg = RenderConfig {
        width: 256,
        height: 256,
        draft: false,
    };

    let bytes = renderer
        .render_rgba_bytes(&ctx, &scene, 0.0, &cam, basemap_by_id("carto_dark"), &tiles, cfg)
        .expect("render rgba");
    assert_eq!(bytes.len(), 256 * 256 * 4);

    let center_idx = (128 * 256 + 128) * 4;
    let r = bytes[center_idx];
    let g = bytes[center_idx + 1];
    let b = bytes[center_idx + 2];
    assert!(r > 200 && g < 50 && b < 50, "expected red center pixel, got ({r},{g},{b})");
}

#[test]
fn dim_outside_darkens_background_outside_polygon() {
    let ctx = GpuContext::new_headless().expect("headless wgpu");
    let mut renderer = SceneRenderer::new(&ctx.device, &ctx.queue, wgpu::TextureFormat::Rgba8Unorm);
    let dir = tempfile::tempdir().expect("tempdir");
    let tiles = TileManager::new(DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024), 1);
    let cfg = RenderConfig {
        width: 256,
        height: 256,
        draft: false,
    };

    let (scene_base, cam) = make_scene_with_box(0.0);
    let base = renderer
        .render_rgba_bytes(&ctx, &scene_base, 0.0, &cam, basemap_by_id("carto_dark"), &tiles, cfg)
        .expect("base render");

    let (scene_dim, _) = make_scene_with_box(0.65);
    let dimmed = renderer
        .render_rgba_bytes(&ctx, &scene_dim, 0.0, &cam, basemap_by_id("carto_dark"), &tiles, cfg)
        .expect("dim render");

    // Top-left corner (2, 2) is outside the polygon
    let idx = (2 * 256 + 2) * 4;
    let lum = |b: &[u8]| b[idx] as u32 + b[idx + 1] as u32 + b[idx + 2] as u32;
    assert!(
        lum(&dimmed) < lum(&base),
        "expected outside pixel darkened: base={} dimmed={}",
        lum(&base),
        lum(&dimmed)
    );
}
