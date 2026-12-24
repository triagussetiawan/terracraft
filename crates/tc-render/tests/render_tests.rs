use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use tc_anim::anchor::{camera_view_proj, viewport_scale, world_pixels};
use tc_anim::camera::CameraState;
use tc_core::project::{BackgroundMode, Layer, LayerKind, MapBackground, PolygonStyle, Scene};
use tc_geo::projection::lonlat_to_mercator;
use tc_render::gpu::GpuContext;
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_render::tiles_pass::{frustum_for_camera, render_tiles_pass, BackgroundCache};
use tc_render::vector_pass::{filter_polygon_rings, render_vector_layers};
use tc_tiles::basemap::basemap_by_id;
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
            cfg,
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
            cfg,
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
            cfg,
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
                let frustum = frustum_for_camera(&cam, w, h, 18);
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
    let frustum = frustum_for_camera(&cam, w, h, bm.max_zoom);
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
    render_tiles_pass(&mut pixmap, &cam, bm, &tiles, None, false, &bg, &mut bg_cache);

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
    render_tiles_pass(&mut pixmap, &cam, bm, &tiles, None, false, &bg, &mut bg_cache);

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
    render_tiles_pass(&mut pixmap, &cam, bm, &tiles, None, false, &bg_img, &mut bg_cache);
    let left = px_rgb(&pixmap, 4, 40);
    let right = px_rgb(&pixmap, 36, 40);
    assert!(left[1] > 180 && left[0] < 60, "expected green left side, got {left:?}");
    assert!(right[0] > 200 && right[1] > 180, "expected yellow right side, got {right:?}");

    // Missing image must fall back cleanly to color_top.
    let bg_missing = MapBackground {
        image_path: Some(dir.path().join("does_not_exist.png")),
        ..bg_img
    };
    render_tiles_pass(&mut pixmap, &cam, bm, &tiles, None, false, &bg_missing, &mut bg_cache);
    assert_eq!(px_rgb(&pixmap, 20, 40), [77, 88, 99]);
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
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        );
        render_vector_layers(&mut pixmap, &cam, &[layer], 0.0);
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
