use image::{ImageFormat, Rgba, RgbaImage};
use std::io::Cursor;
use tc_tiles::basemap::basemap_by_id;
use tc_tiles::cache::{is_valid_image_bytes, DiskTileCache};
use tc_tiles::fetcher::{TileLookup, TileManager};
use tc_tiles::frustum::{parent_tile, visible_tiles, TileCoord};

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
