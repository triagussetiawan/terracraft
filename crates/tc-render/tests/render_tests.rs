use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use tc_anim::anchor::{camera_view_proj, viewport_scale, world_pixels};
use tc_anim::camera::CameraState;
use tc_core::project::{
    Anchor, BackgroundMode, BlendModeKind, CalloutPreset, CalloutStyle, FontFamily,
    GlobeAtmosphere, Layer, LayerGroup, LayerKeyframe, LayerKind, MapBackground, MapStyle,
    OrientationMode, PolygonStyle, PostFxSettings, ProjectionMode, RouteStyle, Scene, SubtitleCue,
    SubtitleStyle, TerrainSettings, TextStyle,
};
use tc_geo::projection::lonlat_to_mercator;
use tc_render::anchor_pass::{
    counter_leader_target, elbow_leader_knee, format_callout_counter, render_anchor_layers,
    resolve_parent_delta, text_shadow_radius_px, AnchorAssets,
};
use tc_render::gpu::GpuContext;
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_render::terrain::{encode_terrarium_rgb, is_3d_relief_active, ElevationField};
use tc_render::tiles_pass::{
    compute_depth_haze_factor, frustum_for_camera, render_tiles_pass, BackgroundCache,
};
use tc_render::vector_pass::{filter_polygon_rings, render_vector_layers};
use tc_tiles::basemap::{basemap_by_id, TERRARIUM_ELEVATION};
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::TileManager;
use tc_tiles::frustum::{frustum_ray_mercator, parent_tile, visible_tiles_for_frustum};
use tiny_skia::Pixmap;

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
                mainland_only: false,
                min_island_ratio: 0.0,
                ..PolygonStyle::default()
            },
            draw_on_s: None,
            bezier_nodes: Vec::new(),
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

    let bg = MapBackground::default();
    let bytes = renderer
        .render_rgba_bytes(
            &ctx,
            &scene,
            0.0,
            &cam,
            basemap_by_id("carto_dark"),
            &tiles,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            0,
            &[],
            &SubtitleStyle::default(),
            0.0,
            tc_anim::camera::ProjectionBlend::single(ProjectionMode::Mercator),
            &GlobeAtmosphere::default(),
            &TerrainSettings::default(),
            &tc_core::project::GraticuleSettings::default(),
            cfg,
            None,
        )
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

    let bg = MapBackground::default();
    let (scene_base, cam) = make_scene_with_box(0.0);
    let base = renderer
        .render_rgba_bytes(
            &ctx,
            &scene_base,
            0.0,
            &cam,
            basemap_by_id("carto_dark"),
            &tiles,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            0,
            &[],
            &SubtitleStyle::default(),
            0.0,
            tc_anim::camera::ProjectionBlend::single(ProjectionMode::Mercator),
            &GlobeAtmosphere::default(),
            &TerrainSettings::default(),
            &tc_core::project::GraticuleSettings::default(),
            cfg,
            None,
        )
        .expect("base render");

    let (scene_dim, _) = make_scene_with_box(0.65);
    let dimmed = renderer
        .render_rgba_bytes(
            &ctx,
            &scene_dim,
            0.0,
            &cam,
            basemap_by_id("carto_dark"),
            &tiles,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            0,
            &[],
            &SubtitleStyle::default(),
            0.0,
            tc_anim::camera::ProjectionBlend::single(ProjectionMode::Mercator),
            &GlobeAtmosphere::default(),
            &TerrainSettings::default(),
            &tc_core::project::GraticuleSettings::default(),
            cfg,
            None,
        )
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

#[test]
fn frustum_ray_matches_camera_view_proj_inverse() {
    let w = 1080u32;
    let h = 1920u32;
    for pitch in [0.0, 25.0, 45.0] {
        for bearing in [-4.0, 35.0] {
            for roll in [0.0, 12.0] {
                let cam = CameraState {
                    lon: 114.5,
                    lat: 0.5,
                    zoom: 5.5,
                    pitch,
                    bearing,
                    roll,
                    fov: 45.0,
                };
                let frustum = frustum_for_camera(&cam, w, h, 18, ProjectionMode::Mercator);
                let inv_vp = camera_view_proj(&cam, w as f32, h as f32).inverse();
                let world_px = world_pixels(cam.zoom) * viewport_scale(h as f64);
                let (cam_mx, cam_my) = lonlat_to_mercator(cam.lon, cam.lat);

                for (nx, ny) in [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                    let (mx_f, my_f) = frustum_ray_mercator(&frustum, nx, ny).expect("hit");
                    let p0 = inv_vp * glam::Vec4::new(nx as f32, ny as f32, 0.0, 1.0);
                    let p1 = inv_vp * glam::Vec4::new(nx as f32, ny as f32, 1.0, 1.0);
                    let a = p0.truncate() / p0.w;
                    let b = p1.truncate() / p1.w;
                    let t = -a.z / (b.z - a.z);
                    let hit = a + (b - a) * t;
                    let mx_vp = (cam_mx + hit.x as f64 / world_px).rem_euclid(1.0);
                    let my_vp = (cam_my - hit.y as f64 / world_px).clamp(0.0005, 0.9995);

                    let mut dx = (mx_f - mx_vp).abs();
                    if dx > 0.5 {
                        dx = 1.0 - dx;
                    }
                    let dy = (my_f - my_vp).abs();
                    assert!(
                        dx < 1e-4 && dy < 1e-4,
                        "mismatch at pitch={pitch} bearing={bearing} roll={roll} ndc=({nx},{ny}): frustum=({mx_f:.6},{my_f:.6}) vp=({mx_vp:.6},{my_vp:.6})"
                    );
                }
            }
        }
    }
}

fn make_solid_png(color: [u8; 4]) -> Vec<u8> {
    let img = RgbaImage::from_pixel(4, 4, Rgba(color));
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .expect("encode png");
    buf
}

#[test]
fn render_tiles_pass_uses_parent_fallback_when_target_tile_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let cam = CameraState {
        lon: 114.5,
        lat: 0.5,
        zoom: 5.5,
        pitch: 25.0,
        bearing: -4.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 270u32;
    let h = 480u32;
    let frustum = frustum_for_camera(&cam, w, h, bm.max_zoom, ProjectionMode::Mercator);
    let coords = visible_tiles_for_frustum(&frustum);
    assert!(coords.len() >= 2);

    // Seed parent tiles for the entire frustum in green, and only the center tile in red.
    let green = make_solid_png([20, 220, 40, 255]);
    let red = make_solid_png([220, 30, 30, 255]);
    for &c in &coords {
        if let Some(p) = parent_tile(c) {
            cache.put(bm.id, p, &green).expect("seed parent");
        }
    }
    cache.put(bm.id, coords[0], &red).expect("seed center");

    let tiles = TileManager::new(cache, 2);
    let mut pixmap = Pixmap::new(w, h).expect("pixmap");
    let mut bg_cache = BackgroundCache::default();
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &MapBackground::default(),
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    // Verify center painted red (target) and corners painted green (parent fallback, not ocean blue).
    let data = pixmap.data();
    let pixel = |x: u32, y: u32| {
        let idx = ((y * w + x) * 4) as usize;
        [data[idx], data[idx + 1], data[idx + 2]]
    };
    let c_px = pixel(w / 2, h / 2);
    assert!(c_px[0] > 180 && c_px[1] < 80, "expected red center, got {c_px:?}");
    for (x, y) in [(10, 10), (w - 10, 10), (10, h - 10), (w - 10, h - 10)] {
        let p = pixel(x, y);
        assert!(
            p[1] > 180 && p[0] < 80,
            "expected green parent fallback at ({x},{y}), got {p:?}"
        );
    }
}

fn px_rgb(pixmap: &Pixmap, x: u32, y: u32) -> [u8; 3] {
    let idx = ((y * pixmap.width() + x) * 4) as usize;
    let d = pixmap.data();
    [d[idx], d[idx + 1], d[idx + 2]]
}

#[test]
fn polar_outside_mercator_preserves_solid_background_and_fades_edge() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    // Zoomed out right on the north edge so top half has raw_my < 0.0 and center has raw_my > 0.0
    let cam = CameraState {
        lon: 0.0,
        lat: 85.0,
        zoom: 1.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 200u32;
    let h = 200u32;
    let bright_red = make_solid_png([250, 20, 20, 255]);
    // Seed zoom 0..2 tiles so the entire valid Mercator area is red.
    for z in 0..=2u8 {
        let n = 1u32 << z;
        for ty in 0..n {
            for tx in 0..n {
                cache
                    .put(bm.id, tc_tiles::frustum::TileCoord { z, x: tx, y: ty }, &bright_red)
                    .expect("seed tile");
            }
        }
    }
    let tiles = TileManager::new(cache, 1);
    let bg = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [12, 34, 210, 255],
        color_bottom: [0, 0, 0, 255],
        image_path: None,
        edge_fade: 0.10,
    };
    let mut pixmap = Pixmap::new(w, h).expect("pixmap");
    let mut bg_cache = BackgroundCache::default();
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    // Top row is well north of raw_my = 0.0: must stay pure custom solid background, NOT red streak.
    let top = px_rgb(&pixmap, w / 2, 2);
    assert_eq!(top, [12, 34, 210], "expected solid background north of pole, got {top:?}");

    // Bottom row is well south of the fade band: must be pure red tile.
    let bot = px_rgb(&pixmap, w / 2, h - 2);
    assert!(bot[0] > 230 && bot[2] < 40, "expected red tile south of fade, got {bot:?}");

    // Near the polar edge fade band, pixels must blend between blue background and red tile.
    let has_blend = (0..h).any(|y| {
        let p = px_rgb(&pixmap, w / 2, y);
        p[0] > 40 && p[0] < 210 && p[2] > 50 && p[2] < 190
    });
    assert!(has_blend, "expected smooth polar edge blend between blue background and red tile");
}

#[test]
fn polar_outside_mercator_preserves_vertical_gradient_background() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let cam = CameraState {
        lon: 0.0,
        lat: 0.0,
        zoom: 2.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let tiles = TileManager::new(cache, 1);
    let bg = MapBackground {
        mode: BackgroundMode::Gradient,
        color_top: [200, 10, 20, 255],
        color_bottom: [10, 20, 220, 255],
        image_path: None,
        edge_fade: 0.035,
    };
    let w = 64u32;
    let h = 100u32;
    let mut pixmap = Pixmap::new(w, h).expect("pixmap");
    let mut bg_cache = BackgroundCache::default();
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    let top = px_rgb(&pixmap, 32, 0);
    let mid = px_rgb(&pixmap, 32, 50);
    let bot = px_rgb(&pixmap, 32, h - 1);
    assert_eq!(top, [200, 10, 20]);
    assert_eq!(bot, [10, 20, 220]);
    assert!(mid[0] > 80 && mid[0] < 130, "expected midpoint red blend, got {mid:?}");
    assert!(mid[2] > 100 && mid[2] < 150, "expected midpoint blue blend, got {mid:?}");
}

#[test]
fn image_background_cover_fits_and_falls_back_when_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let img_path = dir.path().join("bg.png");
    // 4x2 wide image: left half green, right half yellow. On a 2x4 tall viewport,
    // cover-fit crops left/right edges so the center seam sits cleanly at x = w/2.
    let mut img = RgbaImage::new(40, 20);
    for y in 0..20 {
        for x in 0..40 {
            let color = if x < 20 {
                Rgba([20, 220, 40, 255])
            } else {
                Rgba([240, 220, 20, 255])
            };
            img.put_pixel(x, y, color);
        }
    }
    img.save(&img_path).expect("save bg png");

    let cache = DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let tiles = TileManager::new(cache, 1);
    let cam = CameraState {
        lon: 0.0,
        lat: 0.0,
        zoom: 2.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut bg_cache = BackgroundCache::default();
    let mut pixmap = Pixmap::new(40, 80).expect("pixmap");
    let bg_img = MapBackground {
        mode: BackgroundMode::Image,
        color_top: [77, 88, 99, 255],
        color_bottom: [0, 0, 0, 255],
        image_path: Some(img_path),
        edge_fade: 0.0,
    };
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg_img,
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );
    let left = px_rgb(&pixmap, 4, 40);
    let right = px_rgb(&pixmap, 36, 40);
    assert!(left[1] > 180 && left[0] < 60, "expected green left side, got {left:?}");
    assert!(right[0] > 200 && right[1] > 180, "expected yellow right side, got {right:?}");

    // Missing image must fall back cleanly to color_top.
    let bg_missing = MapBackground {
        image_path: Some(dir.path().join("does_not_exist.png")),
        ..bg_img
    };
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg_missing,
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );
    assert_eq!(px_rgb(&pixmap, 20, 40), [77, 88, 99]);
}

#[test]
fn apply_map_style_rgb_covers_identity_grayscale_sepia_and_deterministic_grain() {
    use tc_core::project::MapStyle;
    use tc_render::tiles_pass::apply_map_style_rgb;

    let sample = [100, 145, 210];
    let identity = MapStyle::default();
    assert!(identity.is_identity());
    assert_eq!(apply_map_style_rgb(sample, &identity, 17, 42), sample);

    let mono = MapStyle {
        saturation: 0.0,
        ..MapStyle::default()
    };
    assert!(!mono.is_identity());
    let mono_rgb = apply_map_style_rgb(sample, &mono, 17, 42);
    assert_eq!(mono_rgb[0], mono_rgb[1]);
    assert_eq!(mono_rgb[1], mono_rgb[2]);

    let sepia = MapStyle {
        sepia: 1.0,
        ..MapStyle::default()
    };
    let sepia_rgb = apply_map_style_rgb(sample, &sepia, 17, 42);
    assert!(
        sepia_rgb[0] >= sepia_rgb[1] && sepia_rgb[1] >= sepia_rgb[2],
        "expected warm sepia ordering r >= g >= b, got {sepia_rgb:?}"
    );
    assert!(sepia_rgb[0] > sample[0] && sepia_rgb[2] < sample[2]);

    let grained = MapStyle {
        paper_grain: 0.18,
        ..MapStyle::default()
    };
    let g1 = apply_map_style_rgb([128, 128, 128], &grained, 123, 456);
    let g2 = apply_map_style_rgb([128, 128, 128], &grained, 123, 456);
    assert_eq!(g1, g2, "paper grain must be deterministic for the same (px, py)");
    let differs_somewhere = (0..16u32).any(|x| {
        apply_map_style_rgb([128, 128, 128], &grained, x, 456) != [128, 128, 128]
    });
    assert!(differs_somewhere, "paper grain should perturb pixels when > 0");
}

#[test]
fn render_tiles_pass_styles_tiles_without_tinting_background() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let cam = CameraState {
        lon: 0.0,
        lat: 85.0,
        zoom: 3.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 64u32;
    let h = 128u32;
    let bright_blue = make_solid_png([20, 90, 235, 255]);
    for z in 0..=4u8 {
        let n = 1u32 << z;
        for ty in 0..n {
            for tx in 0..n {
                cache
                    .put(bm.id, tc_tiles::frustum::TileCoord { z, x: tx, y: ty }, &bright_blue)
                    .expect("seed tile");
            }
        }
    }
    let tiles = TileManager::new(cache, 1);
    let bg = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [12, 34, 210, 255],
        color_bottom: [0, 0, 0, 255],
        image_path: None,
        edge_fade: 0.0,
    };
    let style = MapStyle {
        sepia: 1.0,
        ..MapStyle::default()
    };
    let mut pixmap = Pixmap::new(w, h).expect("pixmap");
    let mut bg_cache = BackgroundCache::default();
    render_tiles_pass(
        &mut pixmap,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &style,
        &PostFxSettings::default(),
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    assert_eq!(px_rgb(&pixmap, w / 2, 2), [12, 34, 210], "background must remain untinted");
    let tile_px = px_rgb(&pixmap, w / 2, h - 2);
    assert!(
        tile_px[0] >= tile_px[1] && tile_px[1] >= tile_px[2],
        "expected sepia-styled tile pixel, got {tile_px:?}"
    );
}

fn rect_ring(lon0: f64, lat0: f64, w: f64, h: f64) -> Vec<[f64; 2]> {
    vec![
        [lon0, lat0],
        [lon0 + w, lat0],
        [lon0 + w, lat0 + h],
        [lon0, lat0 + h],
        [lon0, lat0],
    ]
}

#[test]
fn filter_polygon_rings_supports_all_major_mainland_and_edge_cases() {
    // 100-unit mainland, 10-unit major island, 0.5-unit tiny islet (all near equator)
    let mainland = rect_ring(0.0, 0.0, 10.0, 10.0);
    let major_island = rect_ring(20.0, 0.0, 10.0_f64.sqrt(), 10.0_f64.sqrt());
    let tiny_islet = rect_ring(30.0, 0.0, 0.5, 1.0);
    let rings = vec![mainland.clone(), major_island.clone(), tiny_islet.clone()];

    // All (false, 0.0) returns all 3 rings in order
    let all_style = PolygonStyle {
        mainland_only: false,
        min_island_ratio: 0.0,
        ..PolygonStyle::default()
    };
    let res_all = filter_polygon_rings(&rings, &all_style);
    assert_eq!(res_all.len(), 3);
    assert_eq!(res_all[0], &mainland);
    assert_eq!(res_all[1], &major_island);
    assert_eq!(res_all[2], &tiny_islet);

    // Major (false, 0.03) returns mainland + major island (hides 0.5% tiny islet)
    let major_style = PolygonStyle {
        mainland_only: false,
        min_island_ratio: 0.03,
        ..PolygonStyle::default()
    };
    let res_major = filter_polygon_rings(&rings, &major_style);
    assert_eq!(res_major.len(), 2);
    assert_eq!(res_major[0], &mainland);
    assert_eq!(res_major[1], &major_island);

    // Mainland (true, 0.0) returns only the single largest ring (even if not first)
    let reordered = vec![tiny_islet.clone(), mainland.clone(), major_island.clone()];
    let mainland_style = PolygonStyle {
        mainland_only: true,
        min_island_ratio: 0.0,
        ..PolygonStyle::default()
    };
    let res_mainland = filter_polygon_rings(&reordered, &mainland_style);
    assert_eq!(res_mainland.len(), 1);
    assert_eq!(res_mainland[0], &mainland);

    // Ratio clamped to 1.0 still keeps at least the largest ring
    let clamped_style = PolygonStyle {
        mainland_only: false,
        min_island_ratio: 1.5,
        ..PolygonStyle::default()
    };
    let res_clamped = filter_polygon_rings(&reordered, &clamped_style);
    assert_eq!(res_clamped.len(), 1);
    assert_eq!(res_clamped[0], &mainland);

    // Empty input returns empty
    let empty: Vec<Vec<[f64; 2]>> = Vec::new();
    assert!(filter_polygon_rings(&empty, &mainland_style).is_empty());
    assert!(filter_polygon_rings(&empty, &all_style).is_empty());

    // High-latitude cosine correction: equal lon/lat degrees at 0 deg is much larger than at 70 deg
    let eq_ring = rect_ring(0.0, 0.0, 2.0, 2.0);
    let polar_ring = rect_ring(0.0, 70.0, 2.0, 2.0);
    let lat_rings = vec![polar_ring, eq_ring.clone()];
    let lat_res = filter_polygon_rings(&lat_rings, &mainland_style);
    assert_eq!(lat_res.len(), 1);
    assert_eq!(lat_res[0], &eq_ring);
}

#[test]
fn render_vector_layers_skips_filtered_island_rings_for_fill_and_dim_mask() {
    let mainland = rect_ring(-4.0, -2.0, 4.0, 4.0);
    let small_island = rect_ring(3.0, -0.5, 1.0, 1.0);
    let cam = CameraState {
        lon: 0.0,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };

    let render_with = |mainland_only: bool| {
        let mut pixmap = Pixmap::new(320, 240).expect("pixmap");
        let layer = Layer::new(
            "Archipelago",
            10.0,
            LayerKind::Polygon {
                rings: vec![mainland.clone(), small_island.clone()],
                style: PolygonStyle {
                    fill: [255, 0, 0, 255],
                    stroke: [255, 0, 0, 255],
                    stroke_width: 2.0,
                    glow: 0.0,
                    dim_outside: 0.0,
                    mainland_only,
                    min_island_ratio: 0.0,
                    ..PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        );
        let mut scene = Scene::default_indonesia("Archipelago Test");
        scene.layers.push(layer);
        let mut assets = AnchorAssets::new();
        render_vector_layers(&mut pixmap, &cam, &scene, 0.0, ProjectionMode::Mercator, None, &mut assets, None, None);
        pixmap
    };

    let all_px = render_with(false);
    let mainland_px = render_with(true);

    // At lon=+3.5, lat=0.0 (to the right of center), check if any pixel on right half is painted red.
    let count_red = |pm: &Pixmap, x_start: u32, x_end: u32| -> usize {
        let mut count = 0;
        for y in 80..160 {
            for x in x_start..x_end {
                let idx = ((y * pm.width() + x) * 4) as usize;
                if pm.data()[idx] > 200 && pm.data()[idx + 1] < 40 {
                    count += 1;
                }
            }
        }
        count
    };

    // Sanity check: mainland painted in both
    assert!(count_red(&all_px, 120, 160) > 100);
    assert!(count_red(&mainland_px, 120, 160) > 100);
    // Small island area on the right (x > 170) is painted when All, empty when Mainland Only
    assert!(count_red(&all_px, 175, 240) > 20);
    assert_eq!(count_red(&mainland_px, 175, 240), 0);
}

#[test]
fn render_vector_layers_hides_polygon_when_group_hidden() {
    let mut scene = Scene::default_indonesia("Hidden Group Test");
    let group = LayerGroup {
        id: "g-hidden".into(),
        name: "Hidden".into(),
        visible: false,
        locked: false,
        collapsed: false,
    };
    let mut layer = Layer::new(
        "Box",
        10.0,
        LayerKind::Polygon {
            rings: vec![rect_ring(-2.0, -2.0, 4.0, 4.0)],
            style: PolygonStyle {
                fill: [255, 0, 0, 255],
                stroke: [255, 0, 0, 255],
                stroke_width: 2.0,
                glow: 0.0,
                dim_outside: 0.0,
                mainland_only: false,
                min_island_ratio: 0.0,
                ..PolygonStyle::default()
            },
            draw_on_s: None,
            bezier_nodes: Vec::new(),
        },
    );
    layer.group_id = Some(group.id.clone());
    scene.groups.push(group);
    scene.layers.push(layer);

    let cam = CameraState {
        lon: 0.0,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };

    let mut hidden_pm = Pixmap::new(160, 120).expect("pixmap");
    let mut assets = AnchorAssets::new();
    render_vector_layers(&mut hidden_pm, &cam, &scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    assert!(hidden_pm.data().iter().all(|&b| b == 0));

    scene.groups[0].visible = true;
    let mut visible_pm = Pixmap::new(160, 120).expect("pixmap");
    render_vector_layers(&mut visible_pm, &cam, &scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    assert!(visible_pm.data().iter().any(|&b| b > 200));
}

#[test]
fn resolve_parent_delta_follows_parent_keyframes_and_follow_path_route() {
    // Case 1: Parent moves via LayerKeyframe
    let mut parent_kf = Layer::new(
        "Ship",
        10.0,
        LayerKind::Image {
            path: std::path::PathBuf::from("nonexistent.png"),
            anchor: Anchor {
                lon: 100.0,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            width_px: 32.0,
            height_px: 32.0,
            path_layer_id: None,
        },
    );
    parent_kf.keyframes = vec![
        LayerKeyframe {
            t: 0.0,
            lon: 100.0,
            lat: 0.0,
            height: 0.0,
            scale: 1.0,
            opacity: 1.0,
        },
        LayerKeyframe {
            t: 10.0,
            lon: 110.0,
            lat: 4.0,
            height: 20.0,
            scale: 1.0,
            opacity: 1.0,
        },
    ];
    let mut child = Layer::new(
        "Label",
        10.0,
        LayerKind::Text {
            text: "Fleet".into(),
            anchor: Anchor {
                lon: 100.5,
                lat: 0.5,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style: TextStyle::default(),
            path_points: Vec::new(),
        },
    );
    child.parent_id = Some(parent_kf.id.clone());

    let layers_kf = vec![parent_kf, child.clone()];
    let (dlon, dlat, dh) = resolve_parent_delta(&layers_kf[1], &layers_kf, 5.0);
    assert!((dlon - 5.0).abs() < 1e-4, "expected dlon ~5.0, got {dlon}");
    assert!((dlat - 2.0).abs() < 1e-4, "expected dlat ~2.0, got {dlat}");
    assert!((dh - 10.0).abs() < 1e-4, "expected dh ~10.0, got {dh}");

    // Case 2: Parent Image moves via FollowPath Route
    let route = Layer::new(
        "Voyage",
        10.0,
        LayerKind::Route {
            points: vec![[100.0, 0.0], [120.0, 0.0]],
            style: RouteStyle::default(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    );
    let parent_route = Layer::new(
        "ShipOnRoute",
        10.0,
        LayerKind::Image {
            path: std::path::PathBuf::from("nonexistent.png"),
            anchor: Anchor {
                lon: 100.0,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::FollowPath,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            width_px: 32.0,
            height_px: 32.0,
            path_layer_id: Some(route.id.clone()),
        },
    );
    let mut child2 = child;
    child2.parent_id = Some(parent_route.id.clone());

    let layers_rt = vec![route, parent_route, child2];
    let (rdlon, rdlat, rdh) = resolve_parent_delta(&layers_rt[2], &layers_rt, 5.0);
    assert!((rdlon - 10.0).abs() < 1e-3, "expected rdlon ~10.0, got {rdlon}");
    assert!(rdlat.abs() < 1e-4, "expected rdlat ~0.0, got {rdlat}");
    assert!(rdh.abs() < 1e-4, "expected rdh ~0.0, got {rdh}");

    // Case 3: Defensive cycle safety (does not infinite loop)
    let mut cyc_a = layers_rt[2].clone();
    let mut cyc_b = layers_rt[2].clone();
    cyc_a.id = "cyc-a".into();
    cyc_b.id = "cyc-b".into();
    cyc_a.parent_id = Some("cyc-b".into());
    cyc_b.parent_id = Some("cyc-a".into());
    let cyc_layers = vec![cyc_a, cyc_b];
    let (clon, clat, ch) = resolve_parent_delta(&cyc_layers[0], &cyc_layers, 5.0);
    assert_eq!((clon, clat, ch), (0.0, 0.0, 0.0));
}

#[test]
fn vector_fade_in_skips_at_start_and_scales_alpha_midway() {
    let (mut scene, cam) = make_scene_with_box(0.5);
    scene.layers[0].in_s = 1.0;
    scene.layers[0].out_s = 10.0;
    scene.layers[0].fade_in_s = 2.0;

    let mut start_pm = Pixmap::new(160, 120).expect("pixmap");
    let mut assets = AnchorAssets::new();
    render_vector_layers(&mut start_pm, &cam, &scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    assert!(start_pm.data().iter().all(|&b| b == 0));

    let mut mid_pm = Pixmap::new(160, 120).expect("pixmap");
    render_vector_layers(&mut mid_pm, &cam, &scene, 2.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    let mut full_pm = Pixmap::new(160, 120).expect("pixmap");
    render_vector_layers(&mut full_pm, &cam, &scene, 5.0, ProjectionMode::Mercator, None, &mut assets, None, None);

    let mid_sum: u64 = mid_pm.data().iter().map(|&b| b as u64).sum();
    let full_sum: u64 = full_pm.data().iter().map(|&b| b as u64).sum();
    assert!(mid_sum > 0 && mid_sum < full_sum);
}

#[test]
fn standing_3d_pin_renders_shadow_and_elevation_stem_and_respects_fade() {
    let mut scene = Scene::default_indonesia("3D Pin");
    scene.layers.push(Layer::new(
        "Elevated Pin",
        10.0,
        LayerKind::Pin {
            label: "".into(),
            anchor: Anchor {
                lon: 114.5,
                lat: 0.0,
                height: 80.0,
                orientation: OrientationMode::Standing3D,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: true,
                show_stem: true,
            },
            color: [255, 80, 80, 255],
            radius_px: 8.0,
            marker_style: tc_core::project::PinMarkerStyle::Dot,
            pulse_enabled: false,
            pulse_period_s: tc_core::project::default_pulse_period_s(),
            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
            pulse_rings: tc_core::project::default_pulse_rings(),
        },
    ));
    scene.layers[0].fade_in_s = 2.0;
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 45.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut assets = AnchorAssets::new();

    let mut zero_pm = Pixmap::new(200, 200).expect("pixmap");
    render_anchor_layers(&mut zero_pm, &cam, &scene, 0.0, &mut assets, ProjectionMode::Mercator, None, None, None, None);
    assert!(zero_pm.data().iter().all(|&b| b == 0));

    let mut full_pm = Pixmap::new(200, 200).expect("pixmap");
    render_anchor_layers(&mut full_pm, &cam, &scene, 5.0, &mut assets, ProjectionMode::Mercator, None, None, None, None);
    assert!(full_pm.data().iter().any(|&b| b > 200));

    // Compare against no-shadow/no-stem to confirm shadow & stem draw extra pixels.
    let mut plain_scene = scene.clone();
    if let Some(a) = plain_scene.layers[0].anchor_mut() {
        a.show_shadow = false;
        a.show_stem = false;
    }
    let mut plain_pm = Pixmap::new(200, 200).expect("pixmap");
    render_anchor_layers(&mut plain_pm, &cam, &plain_scene, 5.0, &mut assets, ProjectionMode::Mercator, None, None, None, None);
    let full_nz = full_pm.pixels().iter().filter(|p| p.alpha() > 0).count();
    let plain_nz = plain_pm.pixels().iter().filter(|p| p.alpha() > 0).count();
    assert!(full_nz > plain_nz, "expected shadow+stem pixels: full={full_nz}, plain={plain_nz}");
}

#[test]
fn format_callout_counter_interpolates_with_ease_out_and_formats_affixes() {
    assert_eq!(
        format_callout_counter(1492.0, 1815.0, 0, "", "", 0.0),
        "1492"
    );
    // Ease-out cubic at 0.5 -> 0.875: 1492 + 323 * 0.875 = 1774.625 -> 1775
    assert_eq!(
        format_callout_counter(1492.0, 1815.0, 0, "", "", 0.5),
        "1775"
    );
    assert_eq!(
        format_callout_counter(1492.0, 1815.0, 0, "", "", 1.0),
        "1815"
    );
    // Decimal with prefix and suffix + progress clamping
    assert_eq!(format_callout_counter(0.0, 1.5, 1, "$", "M", -0.2), "$0.0M");
    assert_eq!(format_callout_counter(0.0, 1.5, 1, "$", "M", 0.5), "$1.3M");
    assert_eq!(format_callout_counter(0.0, 1.5, 1, "$", "M", 1.4), "$1.5M");
}

#[test]
fn callout_presets_render_pixels_and_respect_fade() {
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let anchor = Anchor {
        lon: 114.5,
        lat: 0.0,
        height: 0.0,
        orientation: OrientationMode::Billboard,
        ref_zoom: Some(5.0),
        scale_with_zoom: false,
        show_shadow: false,
        show_stem: false,
    };
    let mut assets = AnchorAssets::new();

    for preset in [
        CalloutPreset::Card,
        CalloutPreset::LeaderLabel,
        CalloutPreset::EraBadge,
        CalloutPreset::Counter,
    ] {
        let mut scene = Scene::default_indonesia("Callout Test");
        let mut layer = Layer::new(
            "Callout",
            10.0,
            LayerKind::Callout {
                title: "Spice Trade".into(),
                subtitle: "Maluku Islands".into(),
                anchor,
                style: CalloutStyle {
                    preset,
                    ..CalloutStyle::default()
                },
            },
        );
        layer.fade_in_s = 1.0;
        scene.layers.push(layer);

        let mut faded = Pixmap::new(640, 360).expect("pixmap");
        render_anchor_layers(&mut faded, &cam, &scene, 0.0, &mut assets, ProjectionMode::Mercator, None, None, None, None);
        assert!(
            faded.data().iter().all(|&b| b == 0),
            "expected no pixels at fade-in start for {preset:?}"
        );

        let mut visible = Pixmap::new(640, 360).expect("pixmap");
        render_anchor_layers(&mut visible, &cam, &scene, 5.0, &mut assets, ProjectionMode::Mercator, None, None, None, None);
        let nz = visible.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(
            nz > 100,
            "expected callout pixels for {preset:?}, got {nz}"
        );
    }
}

#[test]
fn parallel_scanline_tiles_pass_is_pixel_exact_across_full_draft_and_odd_dims() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let cam = CameraState {
        lon: 114.5,
        lat: 0.5,
        zoom: 5.5,
        pitch: 22.0,
        bearing: -15.0,
        roll: 6.0,
        fov: 45.0,
    };
    let w = 131u32;
    let h = 97u32;
    let frustum = frustum_for_camera(&cam, w, h, bm.max_zoom, ProjectionMode::Mercator);
    let coords = visible_tiles_for_frustum(&frustum);
    assert!(coords.len() >= 3);

    // Seed parent tiles in green, first half of target tiles with textured RGB, leave one missing.
    let green = make_solid_png([25, 195, 65, 255]);
    let mut grad_img = RgbaImage::new(8, 8);
    for y in 0..8u32 {
        for x in 0..8u32 {
            grad_img.put_pixel(x, y, Rgba([(x * 30) as u8, (y * 30) as u8, 200, 255]));
        }
    }
    let mut grad_png = Vec::new();
    grad_img
        .write_to(&mut std::io::Cursor::new(&mut grad_png), ImageFormat::Png)
        .expect("encode grad png");

    for (i, &c) in coords.iter().enumerate() {
        if i % 2 == 0 {
            cache.put(bm.id, c, &grad_png).expect("seed target");
        } else if i == 1 {
            // Leave both target and parent missing to exercise scanline miss-caching.
            continue;
        } else if let Some(p) = parent_tile(c) {
            cache.put(bm.id, p, &green).expect("seed parent");
        }
    }

    let tiles = TileManager::new(cache, 1);
    let bg = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [10, 20, 35, 255],
        color_bottom: [10, 20, 35, 255],
        image_path: None,
        edge_fade: 0.04,
    };
    let style = MapStyle {
        contrast: 1.15,
        saturation: 0.85,
        paper_grain: 0.08,
        ..MapStyle::default()
    };

    for draft in [false, true] {
        let mut bg_cache = BackgroundCache::default();
        let mut pm1 = Pixmap::new(w, h).expect("pixmap");
        let mut pm2 = Pixmap::new(w, h).expect("pixmap");
        render_tiles_pass(
            &mut pm1,
            &cam,
            bm,
            &tiles,
            None,
            draft,
            &bg,
            &style,
            &PostFxSettings::default(),
            false,
            ProjectionMode::Mercator,
            &GlobeAtmosphere::default(),
            &TerrainSettings::default(),
            None,
            false,
            &mut bg_cache,
        );
        render_tiles_pass(
            &mut pm2,
            &cam,
            bm,
            &tiles,
            None,
            draft,
            &bg,
            &style,
            &PostFxSettings::default(),
            false,
            ProjectionMode::Mercator,
            &GlobeAtmosphere::default(),
            &TerrainSettings::default(),
            None,
            false,
            &mut bg_cache,
        );
        assert_eq!(pm1.data(), pm2.data(), "render_tiles_pass must be deterministic (draft={draft})");

        // Build pure sequential reference using the exact pre-PERF-01 formula.
        let mut expected = Pixmap::new(w, h).expect("pixmap");
        for px in expected.data_mut().chunks_exact_mut(4) {
            px[0] = bg.color_top[0];
            px[1] = bg.color_top[1];
            px[2] = bg.color_top[2];
            px[3] = 255;
        }
        let mut loaded = std::collections::HashMap::new();
        for &c in &coords {
            match tiles.lookup_cached_or_fallback(bm, c) {
                tc_tiles::fetcher::TileLookup::Ready(img) => {
                    loaded.insert(c, img);
                }
                tc_tiles::fetcher::TileLookup::Fallback { image, tile } => {
                    loaded.entry(tile).or_insert(image);
                }
                tc_tiles::fetcher::TileLookup::Pending => {}
            }
        }
        let z_target = coords.iter().map(|c| c.z).max().unwrap_or(0);
        let vp = camera_view_proj(&cam, w as f32, h as f32);
        let inv_vp = vp.inverse();
        let res_scale = viewport_scale(h as f64);
        let world_px = world_pixels(cam.zoom) * res_scale;
        let (cam_mx, cam_my) = lonlat_to_mercator(cam.lon, cam.lat);
        let stride = if draft { 2u32 } else { 1u32 };
        let edata = expected.data_mut();
        for py in (0..h).step_by(stride as usize) {
            let ndc_y = 1.0 - 2.0 * ((py as f32 + 0.5) / h as f32);
            for px in (0..w).step_by(stride as usize) {
                let ndc_x = 2.0 * ((px as f32 + 0.5) / w as f32) - 1.0;
                let p_near = inv_vp * glam::Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
                let p_far = inv_vp * glam::Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
                if p_near.w.abs() < 1e-6 || p_far.w.abs() < 1e-6 {
                    continue;
                }
                let a = p_near.truncate() / p_near.w;
                let b = p_far.truncate() / p_far.w;
                let dz = b.z - a.z;
                if dz.abs() < 1e-6 {
                    continue;
                }
                let t = -a.z / dz;
                if t < 0.0 {
                    continue;
                }
                let hit = a + (b - a) * t;
                if !hit.x.is_finite() || !hit.y.is_finite() {
                    continue;
                }
                let mx = (cam_mx + hit.x as f64 / world_px).rem_euclid(1.0);
                let raw_my = cam_my - hit.y as f64 / world_px;
                if !(0.0..=1.0).contains(&raw_my) {
                    continue;
                }
                let alpha = tc_render::tiles_pass::polar_edge_alpha(raw_my, bg.edge_fade);
                if alpha <= 0.0 {
                    continue;
                }
                let my = raw_my.clamp(0.0, 0.999_999);
                let mut sampled = None;
                for z in (0..=z_target).rev() {
                    let n = (1u32 << z) as f64;
                    let tx = (mx * n).floor().clamp(0.0, n - 1.0) as u32;
                    let ty = (my * n).floor().clamp(0.0, n - 1.0) as u32;
                    if let Some(img) = loaded.get(&tc_tiles::frustum::TileCoord { z, x: tx, y: ty }) {
                        let iw = img.width() as f64;
                        let ih = img.height() as f64;
                        let u = ((mx * n) - tx as f64).clamp(0.0, 0.99999) * (iw - 1.0);
                        let v = ((my * n) - ty as f64).clamp(0.0, 0.99999) * (ih - 1.0);
                        let x0 = u.floor() as u32;
                        let y0 = v.floor() as u32;
                        let x1 = (x0 + 1).min(img.width() - 1);
                        let y1 = (y0 + 1).min(img.height() - 1);
                        let fx = (u - x0 as f64) as f32;
                        let fy = (v - y0 as f64) as f32;
                        let p00 = img.get_pixel(x0, y0).0;
                        let p10 = img.get_pixel(x1, y0).0;
                        let p01 = img.get_pixel(x0, y1).0;
                        let p11 = img.get_pixel(x1, y1).0;
                        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                        let mut out = [0u8; 3];
                        for c in 0..3 {
                            let top = lerp(p00[c] as f32, p10[c] as f32, fx);
                            let bot = lerp(p01[c] as f32, p11[c] as f32, fx);
                            out[c] = lerp(top, bot, fy).clamp(0.0, 255.0) as u8;
                        }
                        sampled = Some(out);
                        break;
                    }
                }
                let Some(raw_rgb) = sampled else {
                    continue;
                };
                let rgb = tc_render::tiles_pass::apply_map_style_rgb(raw_rgb, &style, px, py);
                for dy in 0..stride {
                    let yy = py + dy;
                    if yy >= h {
                        break;
                    }
                    for dx in 0..stride {
                        let xx = px + dx;
                        if xx >= w {
                            break;
                        }
                        let idx = ((yy * w + xx) * 4) as usize;
                        edata[idx] = rgb[0];
                        edata[idx + 1] = rgb[1];
                        edata[idx + 2] = rgb[2];
                        edata[idx + 3] = 255;
                    }
                }
            }
        }

        // Verify exact pixel-for-pixel match with sequential reference.
        assert_eq!(
            pm1.data(),
            expected.data(),
            "parallel scanline tiles pass must match sequential reference (draft={draft})"
        );
    }
}

#[test]
fn globe_mode_renders_tile_atmosphere_and_culls_antipode_pin() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 4 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let green_png = make_solid_png([30, 140, 60, 255]);
    cache
        .put(bm.id, tc_tiles::frustum::TileCoord { z: 0, x: 0, y: 0 }, &green_png)
        .expect("seed z0");
    let tiles = TileManager::new(cache, 1);

    let cam = CameraState {
        lon: 20.0,
        lat: 10.0,
        zoom: 1.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 128u32;
    let h = 128u32;
    let bg = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [8, 12, 22, 255],
        color_bottom: [8, 12, 22, 255],
        image_path: None,
        edge_fade: 0.0,
    };
    let atmo = GlobeAtmosphere {
        enabled: true,
        color: [95, 165, 255, 255],
        intensity: 0.85,
    };

    // 1. Tile + space background + outer atmosphere halo
    let mut pm = Pixmap::new(w, h).expect("pixmap");
    let mut bg_cache = BackgroundCache::default();
    render_tiles_pass(
        &mut pm,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        false,
        ProjectionMode::Globe,
        &atmo,
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    let center = px_rgb(&pm, w / 2, h / 2);
    assert!(center[1] > 120 && center[0] < 60, "expected green globe center, got {center:?}");
    let corner = px_rgb(&pm, 2, 2);
    assert_eq!(corner, [8, 12, 22], "far space corner must preserve background");

    // Walk right from center until first pixel outside sphere; verify outer glow tint exceeds space bg.
    let mut saw_halo = false;
    for x in (w / 2)..w {
        let p = px_rgb(&pm, x, h / 2);
        if p[2] > bg.color_top[2] + 20 && p[1] < 130 && p[0] < 90 {
            saw_halo = true;
            break;
        }
    }
    assert!(saw_halo, "expected atmosphere halo tint near globe limb");

    // 2. Anchor backface culling: front pin draws red, antipode pin draws nothing.
    let mut assets = AnchorAssets::new();
    let mut scene_anti = Scene::default_indonesia("Anti");
    scene_anti.layers.push(Layer::new(
        "Antipode Pin",
        10.0,
        LayerKind::Pin {
            label: "".into(),
            anchor: Anchor {
                lon: cam.lon + 180.0,
                lat: -cam.lat,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            color: [255, 30, 30, 255],
            radius_px: 20.0,
            marker_style: tc_core::project::PinMarkerStyle::Dot,
            pulse_enabled: false,
            pulse_period_s: tc_core::project::default_pulse_period_s(),
            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
            pulse_rings: tc_core::project::default_pulse_rings(),
        },
    ));
    let mut pm_anti = Pixmap::new(w, h).expect("pixmap");
    render_anchor_layers(&mut pm_anti, &cam, &scene_anti, 0.0, &mut assets, ProjectionMode::Globe, None, None, None, None);
    assert!(
        pm_anti.data().iter().all(|&b| b == 0),
        "antipode pin must be completely culled"
    );

    let mut scene_front = Scene::default_indonesia("Front");
    scene_front.layers.push(Layer::new(
        "Front Pin",
        10.0,
        LayerKind::Pin {
            label: "".into(),
            anchor: Anchor {
                lon: cam.lon,
                lat: cam.lat,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            color: [255, 30, 30, 255],
            radius_px: 20.0,
            marker_style: tc_core::project::PinMarkerStyle::Dot,
            pulse_enabled: false,
            pulse_period_s: tc_core::project::default_pulse_period_s(),
            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
            pulse_rings: tc_core::project::default_pulse_rings(),
        },
    ));
    let mut pm_front = Pixmap::new(w, h).expect("pixmap");
    render_anchor_layers(&mut pm_front, &cam, &scene_front, 0.0, &mut assets, ProjectionMode::Globe, None, None, None, None);
    let fc = px_rgb(&pm_front, w / 2, h / 2);
    assert!(fc[0] > 200 && fc[1] < 80, "front pin must render red at center, got {fc:?}");
}

#[test]
fn blend_pixmaps_rgba_interpolates_accurately_at_0_half_and_1() {
    use tc_render::scene::blend_pixmaps_rgba;

    let mut dst = Pixmap::new(4, 4).expect("dst");
    let mut src = Pixmap::new(4, 4).expect("src");
    for px in dst.data_mut().chunks_exact_mut(4) {
        px.copy_from_slice(&[20, 40, 200, 255]);
    }
    for px in src.data_mut().chunks_exact_mut(4) {
        px.copy_from_slice(&[220, 140, 0, 255]);
    }

    let mut out0 = dst.clone();
    blend_pixmaps_rgba(&mut out0, &src, 0.0);
    assert_eq!(&out0.data()[0..4], &[20, 40, 200, 255]);

    let mut out_mid = dst.clone();
    blend_pixmaps_rgba(&mut out_mid, &src, 0.5);
    assert_eq!(&out_mid.data()[0..4], &[120, 90, 100, 255]);

    let mut out1 = dst.clone();
    blend_pixmaps_rgba(&mut out1, &src, 1.0);
    assert_eq!(&out1.data()[0..4], &[220, 140, 0, 255]);
}

#[test]
fn cpu_frame_renderer_crossfade_blends_projections_and_applies_postfx_once() {
    use tc_anim::camera::ProjectionBlend;
    use tc_render::scene::CpuFrameRenderer;

    let dir = tempfile::tempdir().expect("tempdir");
    let tiles = TileManager::new(DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024), 1);
    let mut renderer = CpuFrameRenderer::new();
    let (scene, mut cam) = make_scene_with_box(0.0);
    cam.zoom = 1.5; // wide view so Globe curvature vs Mercator flat box differ visibly at corners
    let cfg = RenderConfig {
        width: 128,
        height: 128,
        draft: false,
    };
    let bg = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [20, 30, 45, 255],
        color_bottom: [20, 30, 45, 255],
        image_path: None,
        edge_fade: 0.0,
    };
    let atmo = GlobeAtmosphere::default();

    let pm_flat = renderer.compose_pixmap(
        &scene,
        0.0,
        &cam,
        basemap_by_id("carto_dark"),
        &tiles,
        None,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        0,
        &[],
        &SubtitleStyle::default(),
        0.0,
        ProjectionBlend::single(ProjectionMode::Mercator),
        &atmo,
        &TerrainSettings::default(),
        &tc_core::project::GraticuleSettings::default(),
        cfg,
        None,
    );
    let pm_globe = renderer.compose_pixmap(
        &scene,
        0.0,
        &cam,
        basemap_by_id("carto_dark"),
        &tiles,
        None,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        0,
        &[],
        &SubtitleStyle::default(),
        0.0,
        ProjectionBlend::single(ProjectionMode::Globe),
        &atmo,
        &TerrainSettings::default(),
        &tc_core::project::GraticuleSettings::default(),
        cfg,
        None,
    );
    let pm_mid = renderer.compose_pixmap(
        &scene,
        0.0,
        &cam,
        basemap_by_id("carto_dark"),
        &tiles,
        None,
        &bg,
        &MapStyle::default(),
        &PostFxSettings::default(),
        0,
        &[],
        &SubtitleStyle::default(),
        0.0,
        ProjectionBlend {
            from: ProjectionMode::Mercator,
            to: ProjectionMode::Globe,
            blend: 0.5,
        },
        &atmo,
        &TerrainSettings::default(),
        &tc_core::project::GraticuleSettings::default(),
        cfg,
        None,
    );

    // Find a pixel where Flat and Globe differ and verify midpoint is the average of the two.
    let mut found_diff = false;
    for i in (0..pm_flat.data().len()).step_by(4) {
        let fr = pm_flat.data()[i] as i32;
        let gr = pm_globe.data()[i] as i32;
        if (fr - gr).abs() > 30 {
            let mr = pm_mid.data()[i] as i32;
            let expected = (fr + gr) / 2;
            assert!(
                (mr - expected).abs() <= 1,
                "expected blended red ~{expected} between {fr} and {gr}, got {mr}"
            );
            found_diff = true;
            break;
        }
    }
    assert!(found_diff, "expected at least one pixel differing between Mercator and Globe");
}

fn make_dem_png(elev_fn: impl Fn(u32, u32) -> f32) -> Vec<u8> {
    let mut img = RgbaImage::new(256, 256);
    for y in 0..256u32 {
        for x in 0..256u32 {
            img.put_pixel(x, y, Rgba(encode_terrarium_rgb(elev_fn(x, y))));
        }
    }
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .expect("encode dem png");
    buf
}

fn make_dem_image(elev_fn: impl Fn(u32, u32) -> f32) -> std::sync::Arc<RgbaImage> {
    let mut img = RgbaImage::new(256, 256);
    for y in 0..256u32 {
        for x in 0..256u32 {
            img.put_pixel(x, y, Rgba(encode_terrarium_rgb(elev_fn(x, y))));
        }
    }
    std::sync::Arc::new(img)
}

#[test]
fn terrain_hillshade_neutral_on_flat_and_directional_on_cone() {
    use std::collections::HashMap;
    use tc_tiles::frustum::TileCoord;

    let settings = TerrainSettings {
        enabled: true,
        relief_3d: true,
        exaggeration: 2.0,
        hillshade_strength: 0.7,
        sun_azimuth_deg: 315.0, // NW light
        sun_altitude_deg: 35.0,
    };

    // Flat plane at 500 m -> exact 1.0 multiplier across all pixels
    let mut flat_tiles = HashMap::new();
    flat_tiles.insert(TileCoord { z: 8, x: 128, y: 128 }, make_dem_image(|_, _| 500.0));
    let flat_field = ElevationField::from_tiles(flat_tiles, 8, settings.exaggeration);
    let n = (1u32 << 8) as f64;
    let mx_c = (128.0 + 0.5) / n;
    let my_c = (128.0 + 0.5) / n;
    let s_flat = flat_field.hillshade_multiplier(mx_c, my_c, &settings);
    assert!((s_flat - 1.0).abs() < 1e-4, "flat ground must be neutral 1.0, got {s_flat}");

    // Sloped cone centered in tile (128, 128): NW flank faces sun (> 1.0), SE flank shadowed (< 1.0)
    let mut cone_tiles = HashMap::new();
    cone_tiles.insert(
        TileCoord { z: 8, x: 128, y: 128 },
        make_dem_image(|x, y| {
            let dx = x as f32 - 128.0;
            let dy = y as f32 - 128.0;
            (6000.0 - dx.hypot(dy) * 70.0).max(0.0)
        }),
    );
    let cone_field = ElevationField::from_tiles(cone_tiles, 8, settings.exaggeration);
    let mx_nw = (128.0 + 96.0 / 255.0) / n;
    let my_nw = (128.0 + 96.0 / 255.0) / n;
    let mx_se = (128.0 + 160.0 / 255.0) / n;
    let my_se = (128.0 + 160.0 / 255.0) / n;
    let s_nw = cone_field.hillshade_multiplier(mx_nw, my_nw, &settings);
    let s_se = cone_field.hillshade_multiplier(mx_se, my_se, &settings);
    assert!(s_nw > 1.0, "NW sun-facing flank should be > 1.0, got {s_nw}");
    assert!(s_se < 1.0, "SE shadowed flank should be < 1.0, got {s_se}");
}

#[test]
fn terrain_ray_march_flat_and_globe_displace_peak_and_disabled_is_identical() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 16 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");

    let cam = CameraState {
        lon: 86.92,
        lat: 27.98,
        zoom: 9.0,
        pitch: 45.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 128u32;
    let h = 128u32;
    let gray_png = make_solid_png([140, 140, 140, 255]);
    // Put a bright green patch at the peak center tile (z=9) and seed z=0..9 visual tiles
    let frustum_flat = frustum_for_camera(&cam, w, h, bm.max_zoom, ProjectionMode::Mercator);
    for c in visible_tiles_for_frustum(&frustum_flat) {
        cache.put(bm.id, c, &gray_png).expect("seed visual");
    }
    let frustum_globe = frustum_for_camera(&cam, w, h, bm.max_zoom, ProjectionMode::Globe);
    for c in visible_tiles_for_frustum(&frustum_globe) {
        cache.put(bm.id, c, &gray_png).expect("seed visual globe");
    }
    // Seed a steep synthetic mountain DEM covering the viewport
    let dem_png = make_dem_png(|x, y| {
        let dx = x as f32 - 128.0;
        let dy = y as f32 - 128.0;
        (8500.0 - dx.hypot(dy) * 140.0).max(0.0)
    });
    for c in tc_render::terrain::dem_tiles_for_frustum(&frustum_flat) {
        cache.put(TERRARIUM_ELEVATION.id, c, &dem_png).expect("seed dem flat");
    }
    for c in tc_render::terrain::dem_tiles_for_frustum(&frustum_globe) {
        cache.put(TERRARIUM_ELEVATION.id, c, &dem_png).expect("seed dem globe");
    }

    let tiles = TileManager::new(cache, 1);
    let bg = MapBackground::default();
    let disabled = TerrainSettings::default();
    assert!(!disabled.enabled);
    assert!(is_3d_relief_active(
        &TerrainSettings { enabled: true, ..disabled.clone() },
        &cam,
        false
    ));
    assert!(!is_3d_relief_active(
        &TerrainSettings { enabled: true, ..disabled.clone() },
        &cam,
        true
    ));

    let enabled = TerrainSettings {
        enabled: true,
        relief_3d: true,
        exaggeration: 4.0,
        hillshade_strength: 0.7,
        sun_azimuth_deg: 315.0,
        sun_altitude_deg: 35.0,
    };

    for proj in [ProjectionMode::Mercator, ProjectionMode::Globe] {
        let frustum = frustum_for_camera(&cam, w, h, bm.max_zoom, proj);
        let elev = ElevationField::load_for_frustum(&frustum, &tiles, None, enabled.exaggeration);
        assert!(!elev.is_empty(), "expected loaded DEM for {proj:?}");

        let mut bg_cache = BackgroundCache::default();
        let mut pm_off_a = Pixmap::new(w, h).unwrap();
        let mut pm_off_b = Pixmap::new(w, h).unwrap();
        render_tiles_pass(
            &mut pm_off_a,
            &cam,
            bm,
            &tiles,
            None,
            false,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            false,
            proj,
            &GlobeAtmosphere::default(),
            &disabled,
            None,
            false,
            &mut bg_cache,
        );
        render_tiles_pass(
            &mut pm_off_b,
            &cam,
            bm,
            &tiles,
            None,
            false,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            false,
            proj,
            &GlobeAtmosphere::default(),
            &disabled,
            Some(&elev),
            false,
            &mut bg_cache,
        );
        assert_eq!(pm_off_a.data(), pm_off_b.data(), "disabled terrain must not change output");

        let mut pm_on = Pixmap::new(w, h).unwrap();
        render_tiles_pass(
            &mut pm_on,
            &cam,
            bm,
            &tiles,
            None,
            false,
            &bg,
            &MapStyle::default(),
            &PostFxSettings::default(),
            false,
            proj,
            &GlobeAtmosphere::default(),
            &enabled,
            Some(&elev),
            true,
            &mut bg_cache,
        );
        assert_ne!(
            pm_on.data(),
            pm_off_a.data(),
            "enabled 3D relief terrain must visibly shade and displace pixels for {proj:?}"
        );
    }
}

#[test]
fn terrain_draping_raises_anchor_screen_y_on_tilted_peak() {
    use std::collections::HashMap;
    use tc_tiles::frustum::TileCoord;

    let cam = CameraState {
        lon: 86.92,
        lat: 27.98,
        zoom: 10.0,
        pitch: 45.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let (mx, my) = lonlat_to_mercator(cam.lon, cam.lat);
    let n = (1u32 << 9) as f64;
    let tx = (mx * n).floor() as u32;
    let ty = (my * n).floor() as u32;
    let mut tiles_map = HashMap::new();
    tiles_map.insert(TileCoord { z: 9, x: tx, y: ty }, make_dem_image(|_, _| 5000.0));
    let elev = ElevationField::from_tiles(tiles_map, 9, 1.8);

    let mut scene = Scene::default_indonesia("Anchor Drape");
    scene.layers.push(Layer::new(
        "Summit Pin",
        10.0,
        LayerKind::Pin {
            label: "".into(),
            anchor: Anchor {
                lon: cam.lon,
                lat: cam.lat,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            color: [255, 40, 40, 255],
            radius_px: 5.0,
            marker_style: tc_core::project::PinMarkerStyle::Dot,
            pulse_enabled: false,
            pulse_period_s: tc_core::project::default_pulse_period_s(),
            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
            pulse_rings: tc_core::project::default_pulse_rings(),
        },
    ));

    let centroid_y = |pm: &Pixmap| -> f32 {
        let w = pm.width();
        let h = pm.height();
        let mut sum_y = 0.0_f64;
        let mut count = 0.0_f64;
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let d = pm.data();
                if d[idx] > 200 && d[idx + 1] < 80 {
                    sum_y += y as f64;
                    count += 1.0;
                }
            }
        }
        assert!(count > 0.0, "expected red pin pixels");
        (sum_y / count) as f32
    };

    let mut assets = AnchorAssets::new();
    for proj in [ProjectionMode::Mercator, ProjectionMode::Globe] {
        let mut pm_flat = Pixmap::new(256, 256).unwrap();
        let mut pm_draped = Pixmap::new(256, 256).unwrap();
        render_anchor_layers(&mut pm_flat, &cam, &scene, 0.0, &mut assets, proj, None, None, None, None);
        render_anchor_layers(&mut pm_draped, &cam, &scene, 0.0, &mut assets, proj, Some(&elev), None, None, None);
        let y_flat = centroid_y(&pm_flat);
        let y_draped = centroid_y(&pm_draped);
        assert!(
            y_draped < y_flat - 5.0,
            "draped anchor over 5000m peak must project higher (smaller sy) for {proj:?}: flat={y_flat}, draped={y_draped}"
        );
    }
}

#[test]
fn counter_callout_locks_progress_to_counter_time_s() {
    let mut scene = Scene::default_indonesia("Counter Lock");
    scene.layers.push(Layer::new(
        "Counter",
        10.0,
        LayerKind::Callout {
            title: "Population".into(),
            subtitle: "".into(),
            anchor: Anchor {
                lon: 114.5,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: Some(5.0),
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style: CalloutStyle {
                preset: CalloutPreset::Counter,
                counter_start: 0.0,
                counter_end: 1000.0,
                counter_decimals: 0,
                ..CalloutStyle::default()
            },
        },
    ));
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut assets = AnchorAssets::new();
    let main_t = 2.0;
    let sub_t = 6.0;

    let mut pm_main = Pixmap::new(480, 320).expect("pixmap");
    render_anchor_layers(
        &mut pm_main,
        &cam,
        &scene,
        main_t,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );

    let mut pm_locked = Pixmap::new(480, 320).expect("pixmap");
    render_anchor_layers(
        &mut pm_locked,
        &cam,
        &scene,
        sub_t,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        Some(main_t),
        None,
        None,
    );

    let mut pm_unlocked = Pixmap::new(480, 320).expect("pixmap");
    render_anchor_layers(
        &mut pm_unlocked,
        &cam,
        &scene,
        sub_t,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );

    assert_eq!(
        pm_locked.data(),
        pm_main.data(),
        "counter locked to Some(main_t) must match frame rendered at main_t"
    );
    assert_ne!(
        pm_locked.data(),
        pm_unlocked.data(),
        "counter locked to Some(main_t) must differ from unlocked sub_t render"
    );
}

#[test]
fn counter_leader_and_elbow_knee_never_overshoot_anchor_segment() {
    let ax = 200.0_f32;
    let ay = 200.0_f32;
    let card_w = 140.0_f32;
    let card_h = 80.0_f32;

    for (label, ox, oy) in [
        ("downward", 10.0_f32, 120.0_f32),
        ("upward", -10.0_f32, -120.0_f32),
        ("sideways", 80.0_f32, 30.0_f32),
    ] {
        let ex = ax + ox;
        let ey = ay + oy;
        let card_x = ex - card_w * 0.5;
        let card_y = ey - card_h * 0.5;
        let (tx, ty, use_elbow, actual_dir) =
            counter_leader_target(ax, ex, ey, card_x, card_y, card_w, card_h, ox, oy);

        if label == "downward" {
            assert!(!use_elbow, "downward offset should attach directly to top edge");
            assert!((tx - ex).abs() < 1e-4 && (ty - card_y).abs() < 1e-4);
        } else if label == "upward" {
            assert!(!use_elbow, "upward offset should attach directly to bottom edge");
            assert!((tx - ex).abs() < 1e-4 && (ty - (card_y + card_h)).abs() < 1e-4);
        } else {
            assert!(use_elbow, "sideways offset should use elbow leader");
            assert!((tx - card_x).abs() < 1e-4 && (ty - ey).abs() < 1e-4);
            assert_eq!(actual_dir, 1.0);
        }

        if let Some((kx, _ky)) = elbow_leader_knee(ax, ay, tx, ty, actual_dir) {
            let lo = ax.min(tx);
            let hi = ax.max(tx);
            assert!(
                kx > lo && kx < hi,
                "{label}: knee kx={kx} must lie strictly inside ({lo}, {hi})"
            );
        }
    }

    // Mismatched direction sign must skip the knee instead of folding backward.
    assert_eq!(elbow_leader_knee(200.0, 200.0, 140.0, 320.0, 1.0), None);
    assert_eq!(elbow_leader_knee(200.0, 200.0, 260.0, 320.0, -1.0), None);
    // Sideways card overlapping ax horizontally picks the nearest edge with matching dir.
    let (tx, _ty, use_elbow, actual_dir) =
        counter_leader_target(200.0, 240.0, 230.0, 170.0, 190.0, 140.0, 80.0, 40.0, 30.0);
    assert!(use_elbow);
    assert_eq!(tx, 170.0);
    assert_eq!(actual_dir, -1.0);
    if let Some((kx, _)) = elbow_leader_knee(200.0, 200.0, tx, 230.0, actual_dir) {
        assert!(kx > 170.0 && kx < 200.0, "overlapping knee kx={kx} must stay in (170, 200)");
    }

    // Pixel check: downward counter leader must stay on top edge without drawing a sideways triangle left of the card.
    let mut scene = Scene::default_indonesia("Counter Down");
    scene.layers.push(Layer::new(
        "Counter",
        10.0,
        LayerKind::Callout {
            title: "GDP".into(),
            subtitle: "".into(),
            anchor: Anchor {
                lon: 114.5,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: Some(5.0),
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style: CalloutStyle {
                preset: CalloutPreset::Counter,
                offset_px: [10.0, 120.0],
                accent_color: [255, 40, 40, 255],
                bg_color: [20, 24, 32, 240],
                counter_start: 10.0,
                counter_end: 20.0,
                ..CalloutStyle::default()
            },
        },
    ));
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut assets = AnchorAssets::new();
    let w = 640u32;
    let h = 640u32; // REF_VIEWPORT_HEIGHT -> rs = 1.0
    let mut pm = Pixmap::new(w, h).expect("pixmap");
    render_anchor_layers(
        &mut pm,
        &cam,
        &scene,
        5.0,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );
    // Between the anchor (320, 320) and the card top (~y = 405), the direct leader stays
    // strictly near x = 320..330 with zero stray pixels folded left of the anchor.
    let mut stray_left = 0usize;
    let mut leader_hits = 0usize;
    for y in 332..392 {
        for x in 100..312 {
            let idx = (y * w as usize + x) * 4;
            if pm.data()[idx] > 200 && pm.data()[idx + 1] < 80 {
                stray_left += 1;
            }
        }
        for x in 316..336 {
            let idx = (y * w as usize + x) * 4;
            if pm.data()[idx] > 200 && pm.data()[idx + 1] < 80 {
                leader_hits += 1;
            }
        }
    }
    assert_eq!(stray_left, 0, "found {stray_left} stray backward leader pixels left of anchor");
    assert!(leader_hits > 20, "expected direct downward leader pixels, got {leader_hits}");
}

#[test]
fn standing_3d_text_shadow_radius_is_compact_for_long_labels() {
    for rs in [1.0_f32, 2.0_f32] {
        let rx_long = text_shadow_radius_px(48.0 * rs, 30, rs);
        assert!(
            rx_long <= 36.0 * rs + 1e-4,
            "30-char label shadow_rx={rx_long} exceeded cap {} for rs={rs}",
            36.0 * rs
        );
        assert!(rx_long >= 8.0 * rs - 1e-4);

        let rx_huge = text_shadow_radius_px(120.0 * rs, 60, rs);
        assert!(
            (rx_huge - 36.0 * rs).abs() < 1e-4,
            "large label shadow_rx={rx_huge} should clamp to {}",
            36.0 * rs
        );
    }

    // Also verify rendered pixel footprint stays compact at reference height 1080 (rs = 1.0).
    let long_text = "ArchipelagoOfThirtyCharacters!";
    assert_eq!(long_text.chars().count(), 30);
    let make_scene = |show_shadow: bool| {
        let mut scene = Scene::default_indonesia("Text Shadow");
        scene.layers.push(Layer::new(
            "Long Label",
            10.0,
            LayerKind::Text {
                text: long_text.into(),
                anchor: Anchor {
                    lon: 114.5,
                    lat: 0.0,
                    height: 0.0,
                    orientation: OrientationMode::Standing3D,
                    ref_zoom: Some(5.0),
                    scale_with_zoom: false,
                    show_shadow,
                    show_stem: false,
                },
                style: TextStyle {
                    font_family: FontFamily::Sans,
                    color: [255, 255, 255, 255],
                    font_size: 48.0,
                    stroke_color: [0, 0, 0, 0],
                    stroke_width: 0.0,
                    letter_spacing: 0.0,
                },
                path_points: Vec::new(),
            },
        ));
        scene
    };
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 45.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut assets = AnchorAssets::new();
    let w = 640u32;
    let h = 640u32; // REF_VIEWPORT_HEIGHT -> rs = 1.0
    let mut with_shadow = Pixmap::new(w, h).expect("pixmap");
    let mut without_shadow = Pixmap::new(w, h).expect("pixmap");
    render_anchor_layers(
        &mut with_shadow,
        &cam,
        &make_scene(true),
        5.0,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );
    render_anchor_layers(
        &mut without_shadow,
        &cam,
        &make_scene(false),
        5.0,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );

    let cx = (w / 2) as i32;
    let mut max_dx = 0i32;
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let i = ((y * w as i32 + x) * 4) as usize;
            if with_shadow.data()[i + 3] != without_shadow.data()[i + 3] {
                max_dx = max_dx.max((x - cx).abs());
            }
        }
    }
    assert!(max_dx > 0, "expected shadow pixels to be rendered");
    assert!(
        max_dx <= 38,
        "Standing3D text shadow half-width {max_dx}px exceeded compact 36px cap (+AA)"
    );
}

#[test]
fn bundled_fonts_load_with_distinct_widths_and_render_text_and_subtitles() {
    use ab_glyph::{Font, PxScale, ScaleFont};

    let sample = "1815 TerraCraft";
    let scale = PxScale::from(40.0);
    let measure = |family: FontFamily| -> f32 {
        let font = tc_render::fonts::bundled_font(family);
        let scaled = font.as_scaled(scale);
        sample
            .chars()
            .map(|ch| {
                let gid = scaled.glyph_id(ch);
                assert_ne!(gid.0, 0, "missing glyph '{ch}' in {family:?}");
                scaled.h_advance(gid)
            })
            .sum()
    };

    let w_sans = measure(FontFamily::Sans);
    let w_serif = measure(FontFamily::Serif);
    let w_cond = measure(FontFamily::Condensed);
    let w_mono = measure(FontFamily::Mono);

    for (label, w) in [
        ("sans", w_sans),
        ("serif", w_serif),
        ("condensed", w_cond),
        ("mono", w_mono),
    ] {
        assert!(w > 100.0, "expected positive width for {label}, got {w}");
    }
    assert!(
        w_cond < w_sans && w_cond < w_mono,
        "expected Condensed ({w_cond}) narrower than Sans ({w_sans}) and Mono ({w_mono})"
    );
    assert!(
        (w_sans - w_serif).abs() > 1.0 && (w_sans - w_mono).abs() > 1.0,
        "expected distinct widths across families: sans={w_sans}, serif={w_serif}, mono={w_mono}"
    );

    // Render Text with Serif and verify non-empty pixels differ from Sans.
    let render_text_pm = |family: FontFamily| -> Pixmap {
        let mut scene = Scene::default_indonesia("Font Test");
        scene.camera_keyframes.clear();
        scene.layers.push(Layer::new(
            "Serif Label",
            10.0,
            LayerKind::Text {
                text: sample.into(),
                anchor: Anchor {
                    lon: 114.5,
                    lat: 0.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: Some(5.0),
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                style: TextStyle {
                    font_family: family,
                    color: [255, 255, 255, 255],
                    font_size: 48.0,
                    stroke_color: [0, 0, 0, 220],
                    stroke_width: 0.0,
                    letter_spacing: 0.0,
                },
                path_points: Vec::new(),
            },
        ));
        let cam = CameraState {
            lon: 114.5,
            lat: 0.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
        };
        let mut assets = AnchorAssets::new();
        let mut pm = Pixmap::new(640, 360).expect("pixmap");
        render_anchor_layers(
            &mut pm,
            &cam,
            &scene,
            5.0,
            &mut assets,
            ProjectionMode::Mercator,
            None,
            None,
            None,
            None,
        );
        pm
    };

    let pm_sans = render_text_pm(FontFamily::Sans);
    let pm_serif = render_text_pm(FontFamily::Serif);
    let serif_nz = pm_serif.pixels().iter().filter(|p| p.alpha() > 0).count();
    assert!(serif_nz > 100, "expected Serif text pixels, got {serif_nz}");
    assert_ne!(
        pm_sans.data(),
        pm_serif.data(),
        "expected Serif and Sans text renders to differ"
    );

    // Render Subtitle with Condensed and verify non-empty pixels differ from Mono.
    let cues = vec![SubtitleCue::new(0.0, 5.0, sample)];
    let mut sub_cond = Pixmap::new(480, 320).expect("pixmap");
    let mut sub_mono = Pixmap::new(480, 320).expect("pixmap");
    tc_render::subtitle_pass::render_subtitles_pass(
        &mut sub_cond,
        &cues,
        &SubtitleStyle {
            font_family: FontFamily::Condensed,
            bg_pill: false,
            ..SubtitleStyle::default()
        },
        1.0,
    );
    tc_render::subtitle_pass::render_subtitles_pass(
        &mut sub_mono,
        &cues,
        &SubtitleStyle {
            font_family: FontFamily::Mono,
            bg_pill: false,
            ..SubtitleStyle::default()
        },
        1.0,
    );
    let cond_nz = sub_cond.pixels().iter().filter(|p| p.alpha() > 0).count();
    assert!(cond_nz > 100, "expected Condensed subtitle pixels, got {cond_nz}");
    assert_ne!(
        sub_cond.data(),
        sub_mono.data(),
        "expected Condensed and Mono subtitle renders to differ"
    );
}

#[test]
fn polygon_hatch_is_clipped_to_mask_and_pin_pulse_expands_beyond_radius() {
    // 1. Polygon diagonal hatch modifies pixels strictly inside the polygon mask.
    let w = 320u32;
    let h = 240u32;
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let rect = vec![
        [111.0, -3.0],
        [118.0, -3.0],
        [118.0, 3.0],
        [111.0, 3.0],
        [111.0, -3.0],
    ];
    let make_poly_scene = |hatch_enabled: bool| {
        let mut s = Scene::default_indonesia("Hatch Test");
        s.layers.push(Layer::new(
            "Zone",
            10.0,
            LayerKind::Polygon {
                rings: vec![rect.clone()],
                style: PolygonStyle {
                    fill: [200, 40, 40, 120],
                    stroke: [255, 255, 255, 255],
                    stroke_width: 0.0,
                    glow: 0.0,
                    dim_outside: 0.0,
                    mainland_only: false,
                    min_island_ratio: 0.0,
                    hatch_enabled,
                    hatch_angle_deg: 45.0,
                    hatch_spacing_px: 10.0,
                    hatch_width_px: 3.0,
                    hatch_color: [255, 255, 255, 220],
                    ..PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        s
    };

    let mut assets = AnchorAssets::new();
    let mut pm_plain = Pixmap::new(w, h).expect("pixmap");
    let mut pm_hatch = Pixmap::new(w, h).expect("pixmap");
    render_vector_layers(&mut pm_plain, &cam, &make_poly_scene(false), 0.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    render_vector_layers(&mut pm_hatch, &cam, &make_poly_scene(true), 0.0, ProjectionMode::Mercator, None, &mut assets, None, None);

    let mut changed_inside = 0usize;
    let mut changed_outside = 0usize;
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let same = pm_plain.data()[idx..idx + 4] == pm_hatch.data()[idx..idx + 4];
            if !same {
                if pm_plain.data()[idx + 3] > 0 {
                    changed_inside += 1;
                } else {
                    changed_outside += 1;
                }
            }
        }
    }
    assert!(
        changed_inside > 100,
        "expected hatch pixels inside polygon fill, got {changed_inside}"
    );
    assert_eq!(
        changed_outside, 0,
        "hatch must never paint outside polygon mask, got {changed_outside} stray pixels"
    );

    // Also confirm Globe mode executes hatch path and modifies interior pixels cleanly.
    let mut pm_globe_plain = Pixmap::new(w, h).expect("pixmap");
    let mut pm_globe_hatch = Pixmap::new(w, h).expect("pixmap");
    render_vector_layers(&mut pm_globe_plain, &cam, &make_poly_scene(false), 0.0, ProjectionMode::Globe, None, &mut assets, None, None);
    render_vector_layers(&mut pm_globe_hatch, &cam, &make_poly_scene(true), 0.0, ProjectionMode::Globe, None, &mut assets, None, None);
    assert_ne!(
        pm_globe_plain.data(),
        pm_globe_hatch.data(),
        "Globe mode polygon hatch must alter rendered pixels"
    );

    // 2. Pin radar pulse rings draw visible pixels beyond radius_px at elapsed_s = 0.4.
    let mut assets = AnchorAssets::new();
    let make_pin_scene = |pulse_enabled: bool| {
        let mut s = Scene::default_indonesia("Pulse Test");
        s.layers.push(Layer::new(
            "Capital",
            10.0,
            LayerKind::Pin {
                label: "".into(),
                anchor: Anchor {
                    lon: cam.lon,
                    lat: cam.lat,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                color: [255, 80, 80, 255],
                radius_px: 8.0,
                marker_style: tc_core::project::PinMarkerStyle::Dot,
                pulse_enabled,
                pulse_period_s: 1.6,
                pulse_max_radius_px: 64.0,
                pulse_rings: 2,
            },
        ));
        s
    };

    let mut pm_no_pulse = Pixmap::new(w, h).expect("pixmap");
    let mut pm_pulse = Pixmap::new(w, h).expect("pixmap");
    let t = 0.4;
    render_anchor_layers(
        &mut pm_no_pulse,
        &cam,
        &make_pin_scene(false),
        t,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );
    render_anchor_layers(
        &mut pm_pulse,
        &cam,
        &make_pin_scene(true),
        t,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );

    let cx = (w as f32) * 0.5;
    let cy = (h as f32) * 0.5;
    let mut outer_diff = 0usize;
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            // Well outside pin radius (even scaled halo at low res)
            if d >= 10.0 {
                let idx = ((y * w + x) * 4) as usize;
                if pm_no_pulse.data()[idx..idx + 4] != pm_pulse.data()[idx..idx + 4] {
                    outer_diff += 1;
                }
            }
        }
    }
    assert!(
        outer_diff > 20,
        "expected expanding radar pulse ring pixels beyond pin body at t=0.4s, got {outer_diff}"
    );
}

#[test]
fn depth_haze_factor_math_and_horizon_pixel_shift() {
    // Zero at pitch <= 10° or strength == 0.0
    assert_eq!(compute_depth_haze_factor(0.0, 2.5, 0.8, false), 0.0);
    assert_eq!(compute_depth_haze_factor(10.0, 2.5, 0.8, false), 0.0);
    assert_eq!(compute_depth_haze_factor(45.0, 2.5, 0.0, false), 0.0);
    assert_eq!(compute_depth_haze_factor(10.0, 0.9, 0.8, true), 0.0);
    assert_eq!(compute_depth_haze_factor(45.0, 0.9, 0.0, true), 0.0);

    // Monotonic with distance in Flat Mercator and grazing angle in Globe, clamped <= 0.92
    let f_near = compute_depth_haze_factor(45.0, 1.0, 0.8, false);
    let f_mid = compute_depth_haze_factor(45.0, 2.0, 0.8, false);
    let f_far = compute_depth_haze_factor(45.0, 4.0, 0.8, false);
    assert_eq!(f_near, 0.0);
    assert!(f_mid > f_near && f_far > f_mid);
    assert!(compute_depth_haze_factor(75.0, 100.0, 1.0, false) <= 0.92 + 1e-6);

    let g_center = compute_depth_haze_factor(45.0, 0.0, 0.8, true);
    let g_mid = compute_depth_haze_factor(45.0, 0.5, 0.8, true);
    let g_limb = compute_depth_haze_factor(45.0, 0.98, 0.8, true);
    assert_eq!(g_center, 0.0);
    assert!(g_mid > g_center && g_limb > g_mid);
    assert!(compute_depth_haze_factor(75.0, 1.0, 1.0, true) <= 0.92 + 1e-6);

    // Pixel shift test: tilted 55° flat view shifts upper horizon pixel toward depth_haze_color
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let bm = basemap_by_id("esri_world_imagery");
    let dark_tile = make_solid_png([24, 38, 44, 255]);
    for z in 0..=4u8 {
        let n = 1u32 << z;
        for ty in 0..n {
            for tx in 0..n {
                cache
                    .put(bm.id, tc_tiles::frustum::TileCoord { z, x: tx, y: ty }, &dark_tile)
                    .expect("seed tile");
            }
        }
    }
    let tiles = TileManager::new(cache, 1);
    let cam = CameraState {
        lon: 110.0,
        lat: 0.0,
        zoom: 4.0,
        pitch: 55.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let w = 160u32;
    let h = 120u32;
    let bg = MapBackground::default();
    let fx_off = PostFxSettings::default();
    let fx_on = PostFxSettings {
        depth_haze: 0.8,
        depth_haze_color: [190, 215, 245, 255],
        ..PostFxSettings::default()
    };

    let mut bg_cache = BackgroundCache::default();
    let mut pm_off = Pixmap::new(w, h).unwrap();
    let mut pm_on = Pixmap::new(w, h).unwrap();
    let mut pm_draft = Pixmap::new(w, h).unwrap();
    render_tiles_pass(
        &mut pm_off,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &MapStyle::default(),
        &fx_off,
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );
    render_tiles_pass(
        &mut pm_on,
        &cam,
        bm,
        &tiles,
        None,
        false,
        &bg,
        &MapStyle::default(),
        &fx_on,
        false,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );
    render_tiles_pass(
        &mut pm_draft,
        &cam,
        bm,
        &tiles,
        None,
        true,
        &bg,
        &MapStyle::default(),
        &fx_on,
        true,
        ProjectionMode::Mercator,
        &GlobeAtmosphere::default(),
        &TerrainSettings::default(),
        None,
        false,
        &mut bg_cache,
    );

    let top_off = px_rgb(&pm_off, w / 2, 2);
    let top_on = px_rgb(&pm_on, w / 2, 2);
    let mid_top_on = px_rgb(&pm_on, w / 2, 20);
    let bot_off = px_rgb(&pm_off, w / 2, h - 10);
    let bot_on = px_rgb(&pm_on, w / 2, h - 10);
    assert!(
        top_on[0] > top_off[0] + 25 && top_on[2] > top_off[2] + 35,
        "expected upper horizon pixel to shift toward haze color: off={top_off:?}, on={top_on:?}"
    );
    assert!(
        top_on[2] > mid_top_on[2],
        "haze must increase closer to horizon: top={top_on:?}, lower={mid_top_on:?}"
    );
    assert_eq!(
        bot_on, bot_off,
        "foreground pixel closer than center must remain haze-free"
    );

    let top_draft = px_rgb(&pm_draft, w / 2, 2);
    assert_eq!(
        top_draft, top_off,
        "draft_fx=true must skip depth haze cleanly"
    );
}

#[test]
fn ani01_route_marching_dash_comet_and_polygon_wipe_render() {
    use tc_core::project::{EntranceAnim, RouteStyle};

    let w = 320u32;
    let h = 240u32;
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };

    // 1. Animated dashed route shifts pixels between t = 0.0 and t = 0.25
    let mut dash_scene = Scene::default_indonesia("Dash Route");
    dash_scene.layers.push(Layer::new(
        "Shipping",
        10.0,
        LayerKind::Route {
            points: vec![[108.0, 0.0], [121.0, 0.0]],
            style: RouteStyle {
                color: [255, 210, 60, 255],
                width: 8.0,
                dashed: true,
                dash_speed_px_s: 60.0,
                arrow_head: false,
                casing_width: 2.0,
                glow: 4.0,
                chevron_enabled: true,
                ..RouteStyle::default()
            },
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    ));
    let mut pm_t0 = Pixmap::new(w, h).unwrap();
    let mut pm_t25 = Pixmap::new(w, h).unwrap();
    let mut assets = AnchorAssets::new();
    render_vector_layers(&mut pm_t0, &cam, &dash_scene, 0.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    render_vector_layers(&mut pm_t25, &cam, &dash_scene, 0.25, ProjectionMode::Mercator, None, &mut assets, None, None);
    assert_ne!(
        pm_t0.data(),
        pm_t25.data(),
        "animated dashed route with chevrons must shift pixels between t=0.0 and t=0.25"
    );

    // 2. Comet pulse draws bright white pixels along the route path
    let mut no_comet_scene = Scene::default_indonesia("No Comet");
    let base_route = RouteStyle {
        color: [20, 60, 140, 255],
        width: 8.0,
        dashed: false,
        arrow_head: false,
        ..RouteStyle::default()
    };
    no_comet_scene.layers.push(Layer::new(
        "Trade",
        10.0,
        LayerKind::Route {
            points: vec![[108.0, 0.0], [121.0, 0.0]],
            style: base_route.clone(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    ));
    let mut comet_scene = Scene::default_indonesia("Comet");
    comet_scene.layers.push(Layer::new(
        "Trade",
        10.0,
        LayerKind::Route {
            points: vec![[108.0, 0.0], [121.0, 0.0]],
            style: RouteStyle {
                comet_enabled: true,
                comet_period_s: 2.0,
                comet_color: [255, 255, 255, 255],
                ..base_route
            },
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    ));
    let mut pm_plain = Pixmap::new(w, h).unwrap();
    let mut pm_comet = Pixmap::new(w, h).unwrap();
    render_vector_layers(&mut pm_plain, &cam, &no_comet_scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    render_vector_layers(&mut pm_comet, &cam, &comet_scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    let bright_comet_px = (0..(w * h) as usize)
        .filter(|&i| {
            let idx = i * 4;
            pm_comet.data()[idx] > pm_plain.data()[idx].saturating_add(120)
                && pm_comet.data()[idx + 1] > pm_plain.data()[idx + 1].saturating_add(120)
        })
        .count();
    assert!(
        bright_comet_px > 20,
        "expected bright comet pulse pixels along route at t=1.0s, got {bright_comet_px}"
    );

    // Confirm Globe mode also executes comet/chevron/casing/dash path cleanly
    let mut pm_globe_comet = Pixmap::new(w, h).unwrap();
    let mut pm_globe_plain = Pixmap::new(w, h).unwrap();
    render_vector_layers(&mut pm_globe_plain, &cam, &no_comet_scene, 1.0, ProjectionMode::Globe, None, &mut assets, None, None);
    render_vector_layers(&mut pm_globe_comet, &cam, &comet_scene, 1.0, ProjectionMode::Globe, None, &mut assets, None, None);
    assert_ne!(
        pm_globe_plain.data(),
        pm_globe_comet.data(),
        "Globe mode comet pulse must alter rendered pixels"
    );

    // 3. WipeLeftToRight leaves the right side of the polygon fill uncolored at u = 0.4
    let rect = vec![
        [109.0, -3.0],
        [120.0, -3.0],
        [120.0, 3.0],
        [109.0, 3.0],
        [109.0, -3.0],
    ];
    let mut wipe_scene = Scene::default_indonesia("Wipe");
    let mut wipe_layer = Layer::new(
        "Empire",
        10.0,
        LayerKind::Polygon {
            rings: vec![rect],
            style: PolygonStyle {
                fill: [220, 90, 70, 200],
                stroke: [255, 255, 255, 0],
                stroke_width: 0.0,
                glow: 0.0,
                ..PolygonStyle::default()
            },
            draw_on_s: None,
            bezier_nodes: Vec::new(),
        },
    );
    wipe_layer.in_s = 0.0;
    wipe_layer.anim_in_s = 1.0;
    wipe_layer.entrance_anim = EntranceAnim::WipeLeftToRight;
    wipe_scene.layers.push(wipe_layer);

    let mut pm_full = Pixmap::new(w, h).unwrap();
    render_vector_layers(&mut pm_full, &cam, &wipe_scene, 1.0, ProjectionMode::Mercator, None, &mut assets, None, None);
    let mid_y = h / 2;
    let filled_xs: Vec<u32> = (0..w)
        .filter(|&x| pm_full.pixel(x, mid_y).unwrap().alpha() > 100)
        .collect();
    assert!(filled_xs.len() > 40, "full polygon must span >40px horizontally, got {}", filled_xs.len());
    let min_x = *filled_xs.first().unwrap();
    let max_x = *filled_xs.last().unwrap();
    let left_x = min_x + (max_x - min_x) / 4;
    let right_x = min_x + ((max_x - min_x) * 9) / 10;

    let mut pm_wipe = Pixmap::new(w, h).unwrap();
    // At u = 0.4, ease_out_cubic = 1 - 0.6^3 = 0.784 -> 90% across bbox must be uncolored
    render_vector_layers(&mut pm_wipe, &cam, &wipe_scene, 0.4, ProjectionMode::Mercator, None, &mut assets, None, None);
    let left_alpha = pm_wipe.pixel(left_x, mid_y).unwrap().alpha();
    let right_wipe_alpha = pm_wipe.pixel(right_x, mid_y).unwrap().alpha();
    assert!(left_alpha > 100, "left side of wiped polygon should be filled, got alpha={left_alpha}");
    assert_eq!(
        right_wipe_alpha, 0,
        "right side (x={right_x}, bbox {min_x}..{max_x}) of wiped polygon should stay uncolored at u=0.4, got alpha={right_wipe_alpha}"
    );
}

#[test]
fn polygon_flag_fill_clips_to_mask_and_lift_extrudes_upward_with_shadow() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Write a bright green synthetic image used as fill_image_path.
    let img_path = dir.path().join("green_flag.png");
    let mut flag_img = RgbaImage::new(64, 40);
    for y in 0..40 {
        for x in 0..64 {
            let color = if y < 20 {
                Rgba([220, 30, 30, 255])
            } else {
                Rgba([250, 250, 250, 255])
            };
            flag_img.put_pixel(x, y, color);
        }
    }
    flag_img.save(&img_path).expect("save flag");

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let rect = vec![
        [111.0, -2.5],
        [118.0, -2.5],
        [118.0, 2.5],
        [111.0, 2.5],
        [111.0, -2.5],
    ];
    let w = 320u32;
    let h = 320u32;
    let mut assets = AnchorAssets::new();

    // 1. Flag-fill paints red top / white bottom strictly inside polygon mask.
    let mut flag_scene = Scene::default_indonesia("Flag Fill");
    flag_scene.layers.push(Layer::new(
        "Flag Poly",
        10.0,
        LayerKind::Polygon {
            rings: vec![rect.clone()],
            style: PolygonStyle {
                fill: [0, 0, 0, 0],
                stroke: [255, 255, 255, 0],
                stroke_width: 0.0,
                glow: 0.0,
                fill_image_path: Some(img_path),
                fill_image_opacity: 1.0,
                ..PolygonStyle::default()
            },
            draw_on_s: None,
            bezier_nodes: Vec::new(),
        },
    ));
    let mut pm_flag = Pixmap::new(w, h).expect("pixmap");
    render_vector_layers(
        &mut pm_flag,
        &cam,
        &flag_scene,
        1.0,
        ProjectionMode::Mercator,
        None,
        &mut assets,
        None,
        None,
    );
    let top_in = pm_flag.pixel(w / 2, h / 2 - 20).unwrap();
    let bot_in = pm_flag.pixel(w / 2, h / 2 + 20).unwrap();
    assert!(
        top_in.red() > 180 && top_in.green() < 60,
        "expected red top half of flag inside polygon, got {top_in:?}"
    );
    assert!(
        bot_in.red() > 200 && bot_in.green() > 200 && bot_in.blue() > 200,
        "expected white bottom half of flag inside polygon, got {bot_in:?}"
    );
    let corner_out = pm_flag.pixel(8, 8).unwrap();
    assert_eq!(corner_out.alpha(), 0, "flag-fill must not leak outside polygon mask");

    // 2. 3D lift_px = 16.0 shifts top silhouette upward and draws drop shadow / side wall below base.
    let make_lift_scene = |lift_px: f32| {
        let mut s = Scene::default_indonesia("Lift");
        s.layers.push(Layer::new(
            "Lift Poly",
            10.0,
            LayerKind::Polygon {
                rings: vec![rect.clone()],
                style: PolygonStyle {
                    fill: [230, 170, 60, 255],
                    stroke: [255, 255, 255, 255],
                    stroke_width: 2.0,
                    glow: 0.0,
                    lift_px,
                    lift_side_color: [25, 35, 55, 240],
                    lift_shadow: 0.75,
                    ..PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        s
    };
    let mut pm_flat = Pixmap::new(w, h).expect("pixmap");
    let mut pm_lifted = Pixmap::new(w, h).expect("pixmap");
    render_vector_layers(
        &mut pm_flat,
        &cam,
        &make_lift_scene(0.0),
        1.0,
        ProjectionMode::Mercator,
        None,
        &mut assets,
        None,
        None,
    );
    render_vector_layers(
        &mut pm_lifted,
        &cam,
        &make_lift_scene(16.0),
        1.0,
        ProjectionMode::Mercator,
        None,
        &mut assets,
        None,
        None,
    );
    let top_y = |pm: &Pixmap| -> u32 {
        (0..h)
            .find(|&y| pm.pixel(w / 2, y).unwrap().alpha() > 20)
            .unwrap()
    };
    let bot_y = |pm: &Pixmap| -> u32 {
        (0..h)
            .rev()
            .find(|&y| pm.pixel(w / 2, y).unwrap().alpha() > 20)
            .unwrap()
    };
    let flat_top = top_y(&pm_flat);
    let lifted_top = top_y(&pm_lifted);
    let flat_bot = bot_y(&pm_flat);
    let lifted_bot = bot_y(&pm_lifted);
    assert!(
        lifted_top + 4 < flat_top,
        "lifted top edge must move upward: flat_top={flat_top}, lifted_top={lifted_top}"
    );
    assert!(
        lifted_bot >= flat_bot + 1,
        "drop shadow must extend below base polygon: flat_bot={flat_bot}, lifted_bot={lifted_bot}"
    );
}

#[test]
fn vis04_new_callout_presets_render_non_empty_distinct_pixels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let thumb_path = dir.path().join("thumb.png");
    let thumb = RgbaImage::from_pixel(30, 20, Rgba([40, 120, 240, 255]));
    thumb.save(&thumb_path).expect("save thumb");

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let anchor = Anchor {
        lon: 114.5,
        lat: 0.0,
        height: 0.0,
        orientation: OrientationMode::Billboard,
        ref_zoom: Some(5.0),
        scale_with_zoom: false,
        show_shadow: false,
        show_stem: false,
    };
    let mut assets = AnchorAssets::new();
    let presets = [
        CalloutPreset::FlagCard,
        CalloutPreset::StatBar,
        CalloutPreset::BracketStamp,
        CalloutPreset::PillTag,
    ];
    let mut rendered: Vec<Vec<u8>> = Vec::new();
    for preset in presets {
        let mut scene = Scene::default_indonesia("VIS-04 Callout");
        scene.layers.push(Layer::new(
            "Callout",
            10.0,
            LayerKind::Callout {
                title: "INDONESIA".into(),
                subtitle: "1945".into(),
                anchor,
                style: CalloutStyle {
                    preset,
                    image_path: Some(thumb_path.clone()),
                    stat_a_label: "Fleet A".into(),
                    stat_a_value: 80.0,
                    stat_b_label: "Fleet B".into(),
                    stat_b_value: 35.0,
                    ..CalloutStyle::default()
                },
            },
        ));
        let mut pm = Pixmap::new(640, 360).expect("pixmap");
        render_anchor_layers(
            &mut pm,
            &cam,
            &scene,
            8.0,
            &mut assets,
            ProjectionMode::Mercator,
            None,
            None,
            None,
            None,
        );
        let nz = pm.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(nz > 150, "expected pixels for {preset:?}, got {nz}");
        rendered.push(pm.data().to_vec());
    }
    for i in 0..rendered.len() {
        for j in (i + 1)..rendered.len() {
            assert_ne!(
                rendered[i], rendered[j],
                "presets {:?} and {:?} must render distinct visuals",
                presets[i], presets[j]
            );
        }
    }
}

#[test]
fn vis05_graticule_renders_lines_in_flat_and_globe() {
    use tc_core::project::GraticuleSettings;
    use tc_render::vector_pass::render_graticule;

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 2.5,
        pitch: 15.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let grat = GraticuleSettings {
        enabled: true,
        step_deg: 15.0,
        color: [220, 235, 255, 160],
        width_px: 2.0,
    };
    let grat_off = GraticuleSettings::default();

    for mode in [ProjectionMode::Mercator, ProjectionMode::Globe] {
        let mut pm_off = Pixmap::new(360, 240).expect("pixmap");
        render_graticule(&mut pm_off, &cam, &grat_off, mode);
        assert_eq!(
            pm_off.pixels().iter().filter(|p| p.alpha() > 0).count(),
            0,
            "disabled graticule must draw nothing"
        );

        let mut pm_on = Pixmap::new(360, 240).expect("pixmap");
        render_graticule(&mut pm_on, &cam, &grat, mode);
        let nz = pm_on.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(nz > 400, "expected visible graticule lines in {mode:?}, got {nz}");
    }
}

#[test]
fn vis05_curved_text_and_pin_marker_styles_render_distinct_pixels() {
    use tc_core::project::PinMarkerStyle;

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let mut assets = AnchorAssets::new();

    // Curved text along diagonal/curved path
    let mut scene_curved = Scene::default_indonesia("Curved Text");
    scene_curved.layers.push(Layer::new(
        "Sea Name",
        10.0,
        LayerKind::Text {
            text: "JAVA SEA".into(),
            anchor: Anchor {
                lon: 114.5,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: Some(5.0),
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style: TextStyle {
                font_size: 38.0,
                letter_spacing: 6.0,
                ..TextStyle::default()
            },
            path_points: vec![[108.0, -2.0], [114.5, 1.8], [121.0, -1.5]],
        },
    ));
    let mut pm_curved = Pixmap::new(640, 360).expect("pixmap");
    render_anchor_layers(
        &mut pm_curved,
        &cam,
        &scene_curved,
        1.0,
        &mut assets,
        ProjectionMode::Mercator,
        None,
        None,
        None,
        None,
    );
    let nz_curved = pm_curved.pixels().iter().filter(|p| p.alpha() > 0).count();
    assert!(nz_curved > 120, "expected curved text pixels, got {nz_curved}");

    // TargetReticle & Shockwave render visibly distinct from Dot
    let anchor = Anchor {
        lon: 114.5,
        lat: 0.0,
        height: 0.0,
        orientation: OrientationMode::Billboard,
        ref_zoom: Some(5.0),
        scale_with_zoom: false,
        show_shadow: false,
        show_stem: false,
    };
    let styles = [
        PinMarkerStyle::Dot,
        PinMarkerStyle::TargetReticle,
        PinMarkerStyle::Shockwave,
    ];
    let mut bufs = Vec::new();
    for marker_style in styles {
        let mut s = Scene::default_indonesia("Pin Styles");
        s.layers.push(Layer::new(
            "Pin",
            10.0,
            LayerKind::Pin {
                label: String::new(),
                anchor,
                color: [255, 110, 90, 255],
                radius_px: 14.0,
                marker_style,
                pulse_enabled: false,
                pulse_period_s: 1.0,
                pulse_max_radius_px: 48.0,
                pulse_rings: 2,
            },
        ));
        let mut pm = Pixmap::new(240, 240).expect("pixmap");
        render_anchor_layers(
            &mut pm,
            &cam,
            &s,
            0.2,
            &mut assets,
            ProjectionMode::Mercator,
            None,
            None,
            None,
            None,
        );
        let nz = pm.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(nz > 50, "expected pixels for {marker_style:?}, got {nz}");
        bufs.push(pm.data().to_vec());
    }
    assert_ne!(bufs[0], bufs[1], "Dot and TargetReticle must differ");
    assert_ne!(bufs[0], bufs[2], "Dot and Shockwave must differ");
    assert_ne!(bufs[1], bufs[2], "TargetReticle and Shockwave must differ");
}

#[test]
fn vis05_overlay2d_presets_render_and_respect_timing() {
    use tc_core::project::{Overlay2DPreset, Overlay2DStyle};
    use tc_render::overlay_pass::render_overlay2d_layers;

    let dir = tempfile::tempdir().expect("tempdir");
    let photo_path = dir.path().join("archival.png");
    let photo = RgbaImage::from_pixel(40, 25, Rgba([60, 140, 210, 255]));
    photo.save(&photo_path).expect("save photo");

    let mut assets = AnchorAssets::new();
    let presets = [
        Overlay2DPreset::ChapterTitle,
        Overlay2DPreset::PhotoFrame,
        Overlay2DPreset::FactBox,
    ];
    let mut rendered = Vec::new();
    for preset in presets {
        let mut scene = Scene::default_indonesia("Overlay Test");
        let mut layer = Layer::new(
            "Overlay",
            6.0,
            LayerKind::Overlay2D {
                title: "Chapter One".into(),
                subtitle: "Age of Discovery across the archipelago".into(),
                x_pct: 0.5,
                y_pct: 0.35,
                width_pct: 0.55,
                style: Overlay2DStyle {
                    preset,
                    font_family: FontFamily::Serif,
                    image_path: Some(photo_path.clone()),
                    ..Overlay2DStyle::default()
                },
            },
        );
        layer.in_s = 1.0;
        layer.out_s = 4.0;
        scene.layers.push(layer);

        // Outside [in_s, out_s] draws nothing
        let mut pm_before = Pixmap::new(640, 360).expect("pixmap");
        render_overlay2d_layers(&mut pm_before, &scene, 0.5, &mut assets, None, None);
        assert_eq!(pm_before.pixels().iter().filter(|p| p.alpha() > 0).count(), 0);

        let mut pm_after = Pixmap::new(640, 360).expect("pixmap");
        render_overlay2d_layers(&mut pm_after, &scene, 4.5, &mut assets, None, None);
        assert_eq!(pm_after.pixels().iter().filter(|p| p.alpha() > 0).count(), 0);

        // Inside [in_s, out_s] renders distinct non-empty card
        let mut pm_on = Pixmap::new(640, 360).expect("pixmap");
        render_overlay2d_layers(&mut pm_on, &scene, 2.0, &mut assets, None, None);
        let nz = pm_on.pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(nz > 400, "expected pixels for {preset:?}, got {nz}");
        rendered.push(pm_on.data().to_vec());
    }
    assert_ne!(rendered[0], rendered[1]);
    assert_ne!(rendered[0], rendered[2]);
    assert_ne!(rendered[1], rendered[2]);
}

#[test]
fn polygon_fill_image_scale_edge_extend_and_offset() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Saudi-style synthetic flag: green outer border with bright white center stripe.
    let img_path = dir.path().join("green_border_flag.png");
    let mut flag_img = RgbaImage::new(64, 40);
    for y in 0..40 {
        for x in 0..64 {
            let color = if (20..44).contains(&x) && (12..28).contains(&y) {
                Rgba([250, 250, 250, 255])
            } else {
                Rgba([0, 140, 60, 255])
            };
            flag_img.put_pixel(x, y, color);
        }
    }
    flag_img.save(&img_path).expect("save flag");

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let rect = vec![
        [111.0, -2.5],
        [118.0, -2.5],
        [118.0, 2.5],
        [111.0, 2.5],
        [111.0, -2.5],
    ];
    let w = 320u32;
    let h = 320u32;
    let mut assets = AnchorAssets::new();

    let mut render_case = |scale: f32, offset_x: f32, edge_extend: bool| -> Pixmap {
        let mut s = Scene::default_indonesia("Scale Test");
        s.layers.push(Layer::new(
            "Poly",
            10.0,
            LayerKind::Polygon {
                rings: vec![rect.clone()],
                style: PolygonStyle {
                    fill: [20, 60, 220, 255],
                    stroke: [0, 0, 0, 0],
                    stroke_width: 0.0,
                    glow: 0.0,
                    fill_image_path: Some(img_path.clone()),
                    fill_image_opacity: 1.0,
                    fill_image_scale: scale,
                    fill_image_offset_x: offset_x,
                    fill_image_offset_y: 0.0,
                    fill_image_edge_extend: edge_extend,
                    ..PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        let mut pm = Pixmap::new(w, h).expect("pixmap");
        render_vector_layers(
            &mut pm,
            &cam,
            &s,
            1.0,
            ProjectionMode::Mercator,
            None,
            &mut assets,
            None,
            None,
        );
        pm
    };

    // Find polygon horizontal span at vertical center.
    let pm_ext = render_case(0.45, 0.0, true);
    let mid_y = h / 2;
    let xs: Vec<u32> = (0..w)
        .filter(|&x| pm_ext.pixel(x, mid_y).unwrap().alpha() > 200)
        .collect();
    let min_x = *xs.first().unwrap();
    let max_x = *xs.last().unwrap();
    let outer_x = min_x + 6;
    let center_x = (min_x + max_x) / 2;

    // edge_extend=true fills outer region with green border color.
    let p_ext_outer = pm_ext.pixel(outer_x, mid_y).unwrap();
    assert!(
        p_ext_outer.green() > 110 && p_ext_outer.blue() < 100,
        "edge_extend=true must extend green border, got {p_ext_outer:?}"
    );
    let p_ext_center = pm_ext.pixel(center_x, mid_y).unwrap();
    assert!(
        p_ext_center.red() > 220 && p_ext_center.green() > 220 && p_ext_center.blue() > 220,
        "scaled flag center should still be white, got {p_ext_center:?}"
    );

    // edge_extend=false reveals blue style.fill underneath outside scaled image bounds.
    let pm_no_ext = render_case(0.45, 0.0, false);
    let p_no_ext_outer = pm_no_ext.pixel(outer_x, mid_y).unwrap();
    assert!(
        p_no_ext_outer.blue() > 180 && p_no_ext_outer.red() < 60,
        "edge_extend=false must reveal blue fill underneath, got {p_no_ext_outer:?}"
    );

    // Positive offset_x shifts the white center stripe to the right.
    let pm_shifted = render_case(0.45, 0.25, true);
    let mean_white_x = |pm: &Pixmap| -> f32 {
        let mut sum = 0.0f32;
        let mut count = 0.0f32;
        for &x in &xs {
            let p = pm.pixel(x, mid_y).unwrap();
            if p.red() > 200 && p.green() > 200 && p.blue() > 200 {
                sum += x as f32;
                count += 1.0;
            }
        }
        assert!(count > 0.0, "expected white stripe pixels");
        sum / count
    };
    let cx0 = mean_white_x(&pm_ext);
    let cx1 = mean_white_x(&pm_shifted);
    assert!(
        cx1 > cx0 + 15.0,
        "positive X offset must shift image right: cx0={cx0}, cx1={cx1}"
    );
}

#[test]
fn polygon_blend_modes_produce_distinct_expected_pixels() {
    let dir = tempfile::tempdir().expect("tempdir");
    let img_path = dir.path().join("blend_src.png");
    // Neutral-warm source color [180, 120, 60] for clear mathematical separation.
    let img = RgbaImage::from_pixel(32, 32, Rgba([180, 120, 60, 255]));
    img.save(&img_path).expect("save src");

    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.5,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let rect = vec![
        [111.0, -2.5],
        [118.0, -2.5],
        [118.0, 2.5],
        [111.0, 2.5],
        [111.0, -2.5],
    ];
    let w = 160u32;
    let h = 160u32;
    let mut assets = AnchorAssets::new();

    // Base destination pixel: mid-cool grey-blue [100, 140, 200, 255].
    let mut render_blend = |mode: BlendModeKind, use_image: bool| -> [u8; 4] {
        let mut s = Scene::default_indonesia("Blend");
        let style = if use_image {
            PolygonStyle {
                fill: [0, 0, 0, 0],
                stroke: [0, 0, 0, 0],
                stroke_width: 0.0,
                glow: 0.0,
                fill_image_path: Some(img_path.clone()),
                fill_image_opacity: 1.0,
                blend_mode: mode,
                ..PolygonStyle::default()
            }
        } else {
            PolygonStyle {
                fill: [180, 120, 60, 255],
                stroke: [0, 0, 0, 0],
                stroke_width: 0.0,
                glow: 0.0,
                blend_mode: mode,
                ..PolygonStyle::default()
            }
        };
        s.layers.push(Layer::new(
            "Poly",
            10.0,
            LayerKind::Polygon {
                rings: vec![rect.clone()],
                style,
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        let mut pm = Pixmap::new(w, h).expect("pixmap");
        pm.fill(tiny_skia::Color::from_rgba8(100, 140, 200, 255));
        render_vector_layers(
            &mut pm,
            &cam,
            &s,
            1.0,
            ProjectionMode::Mercator,
            None,
            &mut assets,
            None,
            None,
        );
        let p = pm.pixel(w / 2, h / 2).unwrap();
        [p.red(), p.green(), p.blue(), p.alpha()]
    };

    for use_image in [false, true] {
        let normal = render_blend(BlendModeKind::Normal, use_image);
        let multiply = render_blend(BlendModeKind::Multiply, use_image);
        let screen = render_blend(BlendModeKind::Screen, use_image);
        let overlay = render_blend(BlendModeKind::Overlay, use_image);
        let add = render_blend(BlendModeKind::Add, use_image);

        // Normal overwrites dst with src [180, 120, 60].
        assert_eq!(normal, [180, 120, 60, 255], "use_image={use_image}");
        // Multiply darkens every channel: (100*180/255 ≈ 71, 140*120/255 ≈ 66, 200*60/255 ≈ 47).
        assert!(multiply[0] < 80 && multiply[1] < 75 && multiply[2] < 55, "multiply={multiply:?}");
        // Screen brightens every channel above max(src, dst): r>180, g>140, b>200.
        assert!(screen[0] > 200 && screen[1] > 190 && screen[2] > 205, "screen={screen:?}");
        // Add sums channels capped at 255: (255, 255, 255).
        assert_eq!(add, [255, 255, 255, 255], "add={add:?}");
        // Overlay must differ from Normal, Multiply, Screen, and Add.
        assert_ne!(overlay, normal, "overlay == normal");
        assert_ne!(overlay, multiply, "overlay == multiply");
        assert_ne!(overlay, screen, "overlay == screen");
        assert_ne!(overlay, add, "overlay == add");
        // Verify Overlay red channel: dst=100/255 <= 0.5 -> 2*(100/255)*(180/255)*255 ≈ 141.
        assert!((overlay[0] as i32 - 141).abs() <= 2, "overlay={overlay:?}");
    }
}
