use tc_geo::projection::lonlat_to_mercator;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileCoord {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileCoord {
    /// Normalized Web Mercator bounds `(min_mx, min_my, max_mx, max_my)` in `[0.0, 1.0]`.
    pub fn mercator_bounds(self) -> (f64, f64, f64, f64) {
        let n = (1u64 << self.z) as f64;
        (
            self.x as f64 / n,
            self.y as f64 / n,
            (self.x + 1) as f64 / n,
            (self.y + 1) as f64 / n,
        )
    }
}

pub fn parent_tile(coord: TileCoord) -> Option<TileCoord> {
    if coord.z == 0 {
        return None;
    }
    Some(TileCoord {
        z: coord.z - 1,
        x: coord.x / 2,
        y: coord.y / 2,
    })
}

/// Choose integer tile zoom level and return visible tiles wrapped across the antimeridian.
pub fn visible_tiles(
    lon: f64,
    lat: f64,
    zoom: f64,
    width: u32,
    height: u32,
    max_zoom: u8,
) -> Vec<TileCoord> {
    let z = zoom.round().clamp(0.0, max_zoom as f64) as u8;
    let n = 1i64 << z;
    let world_px = 256.0 * (2.0_f64.powf(zoom.max(0.0)));
    let (cx, cy) = lonlat_to_mercator(lon, lat);

    // Add a small margin so tilted/rotated views don't expose missing edge tiles.
    let half_w = (width as f64 * 0.65) / world_px;
    let half_h = (height as f64 * 0.65) / world_px;

    let min_tx = ((cx - half_w) * n as f64).floor() as i64;
    let max_tx = ((cx + half_w) * n as f64).floor() as i64;
    let min_ty = (((cy - half_h) * n as f64).floor() as i64).clamp(0, n - 1);
    let max_ty = (((cy + half_h) * n as f64).floor() as i64).clamp(0, n - 1);

    let mut out = Vec::new();
    let max_span = (max_tx - min_tx + 1).min(n);
    for dx in 0..max_span {
        let tx = (min_tx + dx).rem_euclid(n) as u32;
        for ty in min_ty..=max_ty {
            out.push(TileCoord {
                z,
                x: tx,
                y: ty as u32,
            });
        }
    }
    out
}
