use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use tc_tiles::basemap::basemap_by_id;
use tc_tiles::cache::{is_valid_image_bytes, DiskTileCache};
use tc_tiles::fetcher::{TileLookup, TileManager, DEFAULT_MEM_CACHE_TILES};
use tc_tiles::frustum::{
    frustum_ray_mercator, parent_tile, parent_tiles, visible_tiles, visible_tiles_for_frustum,
    CameraFrustum, TileCoord, DEFAULT_MAX_VISIBLE_TILES,
};

fn make_png_bytes(color: [u8; 4]) -> Vec<u8> {
    let img = RgbaImage::from_pixel(4, 4, Rgba(color));
    let mut buf = Vec::new();
    img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .expect("encode png");
    buf
}

#[test]
fn visible_tiles_wraps_x_across_antimeridian_and_clamps_y() {
    let tiles = visible_tiles(179.9, 85.0, 4.0, 1080, 1920, 18);
    assert!(!tiles.is_empty());
    let max_idx = 1u32 << tiles[0].z;
    assert!(tiles.iter().all(|t| t.x < max_idx && t.y < max_idx));
    assert!(tiles.iter().any(|t| t.x == 0));
    assert!(tiles.iter().any(|t| t.x == max_idx - 1));
}

#[test]
fn parent_tile_divides_xy_by_2_and_none_at_z0() {
    assert_eq!(parent_tile(TileCoord { z: 0, x: 0, y: 0 }), None);
    assert_eq!(
        parent_tile(TileCoord { z: 5, x: 13, y: 21 }),
        Some(TileCoord { z: 4, x: 6, y: 10 })
    );
}

#[test]
fn invalid_html_error_body_is_rejected_by_image_validation_and_never_cached() {
    let html = b"<html><body>429 Too Many Requests</body></html>";
    assert!(!is_valid_image_bytes(html));

    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 1024 * 1024);
    let coord = TileCoord { z: 2, x: 1, y: 1 };
    assert!(cache.put("esri_world_imagery", coord, html).is_err());
    assert!(cache.get("esri_world_imagery", coord).is_none());

    let png = make_png_bytes([10, 20, 30, 255]);
    assert!(is_valid_image_bytes(&png));
    cache.put("esri_world_imagery", coord, &png).expect("valid png");
    assert_eq!(cache.get("esri_world_imagery", coord), Some(png));
}

#[test]
fn disk_cache_evicts_oldest_tiles_when_exceeding_max_bytes() {
    let png = make_png_bytes([40, 80, 120, 255]);
    let cap = (png.len() * 2 + 1) as u64;
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), cap);

    let c1 = TileCoord { z: 3, x: 0, y: 0 };
    let c2 = TileCoord { z: 3, x: 1, y: 0 };
    let c3 = TileCoord { z: 3, x: 2, y: 0 };
    cache.put("esri_world_imagery", c1, &png).expect("put c1");
    std::thread::sleep(std::time::Duration::from_millis(25));
    cache.put("esri_world_imagery", c2, &png).expect("put c2");
    std::thread::sleep(std::time::Duration::from_millis(25));
    cache.put("esri_world_imagery", c3, &png).expect("put c3");

    let evicted = cache.evict_over_limit().expect("evict");
    assert!(evicted >= png.len() as u64);
    assert!(cache.get("esri_world_imagery", c1).is_none());
    assert!(cache.get("esri_world_imagery", c3).is_some());
}

#[test]
fn lookup_falls_back_to_parent_tile_when_child_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let cache = DiskTileCache::new(dir.path().to_path_buf(), 10 * 1024 * 1024);
    let parent = TileCoord { z: 2, x: 1, y: 1 };
    let child = TileCoord { z: 3, x: 2, y: 2 };
    let png = make_png_bytes([200, 100, 50, 255]);
    cache.put("esri_world_imagery", parent, &png).expect("seed parent");

    let manager = TileManager::new(cache, 2);
    let bm = basemap_by_id("esri_world_imagery");
    match manager.lookup_cached_or_fallback(bm, child) {
        TileLookup::Fallback { tile, .. } => assert_eq!(tile, parent),
        other => panic!("expected Fallback to parent tile, got {other:?}"),
    }
}

fn tile_covers_mercator(tiles: &[TileCoord], mx: f64, my: f64) -> bool {
    tiles.iter().any(|t| {
        let (min_x, min_y, max_x, max_y) = t.mercator_bounds();
        mx >= min_x && mx <= max_x && my >= min_y && my <= max_y
    })
}

fn portrait_frustum(zoom: f64, pitch_deg: f64, bearing_deg: f64) -> CameraFrustum {
    let eff_zoom = zoom + (1920.0_f64 / 640.0).log2();
    CameraFrustum {
        lon: 114.5,
        lat: 0.5,
        zoom: eff_zoom,
        pitch_deg,
        bearing_deg,
        roll_deg: 0.0,
        fov_deg: 45.0,
        width: 1080,
        height: 1920,
        max_zoom: 18,
        is_globe: false,
    }
}

#[test]
fn portrait_tilted_rotated_camera_covers_center_and_all_corners() {
    let samples = [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
    for zoom in [5.5, 6.5, 7.5] {
        for pitch in [25.0, 45.0] {
            for bearing in [-4.0, 35.0] {
                let f = portrait_frustum(zoom, pitch, bearing);
                let tiles = visible_tiles_for_frustum(&f);
                assert!(!tiles.is_empty());
                assert!(
                    tiles.len() <= DEFAULT_MAX_VISIBLE_TILES,
                    "exceeded tile cap for zoom={zoom} pitch={pitch} bearing={bearing}: {}",
                    tiles.len()
                );
                let z0 = tiles[0].z;
                assert!(tiles.iter().all(|t| t.z == z0));

                for (nx, ny) in samples {
                    let (mx, my) = frustum_ray_mercator(&f, nx, ny)
                        .expect("corner ray should hit z=0 plane");
                    assert!(
                        tile_covers_mercator(&tiles, mx, my),
                        "missing tile at ndc=({nx},{ny}) mx={mx:.4} my={my:.4} for zoom={zoom} pitch={pitch} bearing={bearing} (z={z0}, count={})",
                        tiles.len()
                    );
                }

                // First tile should be closest to camera center (center-out order).
                let (cx, cy) = tc_geo::projection::lonlat_to_mercator(f.lon, f.lat);
                let dist2 = |t: TileCoord| {
                    let (x0, y0, x1, y1) = t.mercator_bounds();
                    let dx = (x0 + x1) * 0.5 - cx;
                    let dy = (y0 + y1) * 0.5 - cy;
                    dx * dx + dy * dy
                };
                assert!(
                    dist2(tiles[0]) <= dist2(*tiles.last().unwrap()),
                    "tiles are not ordered center-out"
                );
            }
        }
    }
}

#[test]
fn bearing_crossing_one_degree_has_no_discontinuous_jump() {
    let angles = [0.5, 0.75, 1.0, 1.25, 1.5];
    let mut sets = Vec::new();
    for b in angles {
        let f = portrait_frustum(5.5, 45.0, b);
        let tiles = visible_tiles_for_frustum(&f);
        assert!(tiles.len() <= DEFAULT_MAX_VISIBLE_TILES);
        for (nx, ny) in [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let (mx, my) = frustum_ray_mercator(&f, nx, ny).unwrap();
            assert!(tile_covers_mercator(&tiles, mx, my));
        }
        sets.push(tiles);
    }

    let z_ref = sets[0][0].z;
    assert!(sets.iter().all(|s| s.iter().all(|t| t.z == z_ref)));

    let min_len = sets.iter().map(|s| s.len()).min().unwrap();
    let max_len = sets.iter().map(|s| s.len()).max().unwrap();
    assert!(
        max_len - min_len <= (min_len / 5).max(8),
        "discontinuous tile count jump across 0.5..1.5 deg: min={min_len}, max={max_len}, counts={:?}",
        sets.iter().map(|s| s.len()).collect::<Vec<_>>()
    );
}

#[test]
fn extreme_pitch_70_steps_zoom_down_within_tile_cap() {
    for bearing in [0.0, 35.0] {
        let f = portrait_frustum(6.5, 70.0, bearing);
        let z_target = f.zoom.round().clamp(0.0, f.max_zoom as f64) as u8;
        let tiles = visible_tiles_for_frustum(&f);
        assert!(!tiles.is_empty());
        assert!(
            tiles.len() <= DEFAULT_MAX_VISIBLE_TILES,
            "extreme pitch exceeded cap: {}",
            tiles.len()
        );
        let chosen_z = tiles[0].z;
        assert!(
            chosen_z < z_target,
            "expected zoom step-down at pitch=70 (target={z_target}, got={chosen_z})"
        );
        for (nx, ny) in [(0.0, 0.0), (-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            if let Some((mx, my)) = frustum_ray_mercator(&f, nx, ny) {
                assert!(
                    tile_covers_mercator(&tiles, mx, my),
                    "missing ground corner ndc=({nx},{ny}) at pitch=70 bearing={bearing} (z={chosen_z})"
                );
            }
        }
    }
}

#[test]
fn parent_tiles_and_lru_cap_match_expectations() {
    let parents = parent_tiles(TileCoord { z: 7, x: 40, y: 60 }, 2);
    assert_eq!(
        parents,
        vec![
            TileCoord { z: 6, x: 20, y: 30 },
            TileCoord { z: 5, x: 10, y: 15 },
        ]
    );
    assert!(parent_tiles(TileCoord { z: 0, x: 0, y: 0 }, 2).is_empty());
    assert_eq!(DEFAULT_MEM_CACHE_TILES, 512);
}
