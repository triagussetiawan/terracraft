use std::collections::HashSet;
use tc_geo::projection::lonlat_to_mercator;

pub const DEFAULT_MAX_VISIBLE_TILES: usize = 256;
const MIN_MERCATOR_Y: f64 = 0.0005;
const MAX_MERCATOR_Y: f64 = 0.9995;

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

/// Camera parameters describing the exact 2.5D perspective frustum over the `z = 0` Mercator plane.
/// Mirrors `tc_anim::anchor::camera_view_proj` in pure `f64` so `tc-tiles` stays dependency-clean.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFrustum {
    pub lon: f64,
    pub lat: f64,
    /// Effective zoom matching `cam.zoom + viewport_scale(height).log2()`.
    pub zoom: f64,
    pub pitch_deg: f64,
    pub bearing_deg: f64,
    pub roll_deg: f64,
    pub fov_deg: f64,
    pub width: u32,
    pub height: u32,
    pub max_zoom: u8,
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

/// Return up to `levels` ancestor tiles (`z - 1`, `z - 2`, ...) covering `coord`.
pub fn parent_tiles(coord: TileCoord, levels: u8) -> Vec<TileCoord> {
    let mut out = Vec::with_capacity(levels as usize);
    let mut cur = coord;
    for _ in 0..levels {
        if let Some(p) = parent_tile(cur) {
            out.push(p);
            cur = p;
        } else {
            break;
        }
    }
    out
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
    visible_tiles_for_camera(lon, lat, zoom, 0.0, 0.0, width, height, max_zoom)
}

/// Camera-aware tile selector using exact ray-plane frustum projection onto `z = 0`
/// with a 1-tile safety pad, center-out ordering, and graceful zoom step-down if needed.
#[allow(clippy::too_many_arguments)]
pub fn visible_tiles_for_camera(
    lon: f64,
    lat: f64,
    zoom: f64,
    pitch_deg: f64,
    bearing_deg: f64,
    width: u32,
    height: u32,
    max_zoom: u8,
) -> Vec<TileCoord> {
    visible_tiles_for_frustum(&CameraFrustum {
        lon,
        lat,
        zoom,
        pitch_deg,
        bearing_deg,
        roll_deg: 0.0,
        fov_deg: 45.0,
        width,
        height,
        max_zoom,
    })
}

/// Project a normalized device coordinate `(ndc_x, ndc_y) in [-1, 1]^2` onto normalized
/// Web Mercator `(mx, my)` with `mx in [0, 1)` and `my` clamped to polar bounds.
/// Returns `None` if the ray points at or above the horizon.
pub fn frustum_ray_mercator(frustum: &CameraFrustum, ndc_x: f64, ndc_y: f64) -> Option<(f64, f64)> {
    let basis = CameraBasis::from_frustum(frustum);
    let (dmx, my) = basis.ray_to_mercator_offset(ndc_x, ndc_y)?;
    let (cx, _) = lonlat_to_mercator(frustum.lon, frustum.lat);
    Some(((cx + dmx).rem_euclid(1.0), my))
}

/// Exact camera-frustum tile selector shared by preview rendering and MP4 export.
/// - Projects viewport rays onto the `z = 0` Mercator plane (no bearing discontinuity).
/// - Dilates covered tiles by a 1-tile safety pad so rotated/tilted corners never clip.
/// - If the visible set exceeds `DEFAULT_MAX_VISIBLE_TILES`, steps `z` down by 1 until
///   the full visible frustum fits cleanly inside the budget (never drops columns).
/// - Orders returned tiles center-out (closest to camera center first).
pub fn visible_tiles_for_frustum(frustum: &CameraFrustum) -> Vec<TileCoord> {
    let basis = CameraBasis::from_frustum(frustum);
    let (cx, cy) = lonlat_to_mercator(frustum.lon, frustum.lat);
    let z_start = frustum.zoom.round().clamp(0.0, frustum.max_zoom as f64) as u8;
    let max_tiles = DEFAULT_MAX_VISIBLE_TILES;

    // Sample a 16x16 grid of NDC cells (17x17 rays) across the viewport.
    const GRID: usize = 16;
    let mut grid = [[None; GRID + 1]; GRID + 1];
    let mut dirs = [[Vec3::ZERO; GRID + 1]; GRID + 1];
    for j in 0..=GRID {
        let ndc_y = -1.0 + 2.0 * (j as f64 / GRID as f64);
        for i in 0..=GRID {
            let ndc_x = -1.0 + 2.0 * (i as f64 / GRID as f64);
            let dir = basis.ray_dir(ndc_x, ndc_y);
            dirs[j][i] = dir;
            grid[j][i] = basis.intersect_dir(dir);
        }
    }

    // Collect unwrapped Mercator bounding boxes `(min_mx, max_mx, min_my, max_my)` for every
    // visible NDC sub-cell, interpolating right up to the horizon line if a cell straddles it.
    let mut cell_bounds: Vec<(f64, f64, f64, f64)> = Vec::with_capacity(GRID * GRID);
    for j in 0..GRID {
        for i in 0..GRID {
            let corners = [
                (dirs[j][i], grid[j][i]),
                (dirs[j][i + 1], grid[j][i + 1]),
                (dirs[j + 1][i], grid[j + 1][i]),
                (dirs[j + 1][i + 1], grid[j + 1][i + 1]),
            ];
            let edges = [(0, 1), (2, 3), (0, 2), (1, 3)];

            let mut min_mx = f64::INFINITY;
            let mut max_mx = f64::NEG_INFINITY;
            let mut min_my = f64::INFINITY;
            let mut max_my = f64::NEG_INFINITY;
            let mut any = false;

            let mut push = |dmx: f64, my: f64| {
                let mx = cx + dmx;
                min_mx = min_mx.min(mx);
                max_mx = max_mx.max(mx);
                min_my = min_my.min(my);
                max_my = max_my.max(my);
                any = true;
            };

            for &(_, hit) in &corners {
                if let Some((dmx, my)) = hit {
                    push(dmx, my);
                }
            }
            // If an edge straddles the horizon (dir.z crosses -EPS), include the near-horizon point.
            const HORIZON_EPS: f64 = 1e-4;
            for &(a, b) in &edges {
                let da = corners[a].0;
                let db = corners[b].0;
                let below_a = da.z < -HORIZON_EPS;
                let below_b = db.z < -HORIZON_EPS;
                if below_a != below_b {
                    let denom = db.z - da.z;
                    if denom.abs() > 1e-12 {
                        let t = ((-HORIZON_EPS) - da.z) / denom;
                        if (0.0..=1.0).contains(&t) {
                            let d = da.lerp(db, t);
                            if let Some((dmx, my)) = basis.intersect_dir(d) {
                                push(dmx, my);
                            }
                        }
                    }
                }
            }

            if any {
                cell_bounds.push((min_mx, max_mx, min_my, max_my));
            }
        }
    }

    // Fallback: always include the camera center point.
    if cell_bounds.is_empty() {
        cell_bounds.push((cx, cx, cy.clamp(MIN_MERCATOR_Y, MAX_MERCATOR_Y), cy.clamp(MIN_MERCATOR_Y, MAX_MERCATOR_Y)));
    }

    for z in (0..=z_start).rev() {
        let n = 1i64 << z;
        let nf = n as f64;
        let mut unique: HashSet<(u32, u32)> = HashSet::new();
        let mut overflow = false;

        'cells: for &(min_mx, max_mx, min_my, max_my) in &cell_bounds {
            let min_tx = (min_mx * nf).floor() as i64 - 1;
            let max_tx = (max_mx * nf).floor() as i64 + 1;
            let min_ty = (((min_my * nf).floor() as i64) - 1).clamp(0, n - 1);
            let max_ty = (((max_my * nf).floor() as i64) + 1).clamp(0, n - 1);
            let span_x = (max_tx - min_tx + 1).min(n);

            for dx in 0..span_x {
                let tx = (min_tx + dx).rem_euclid(n) as u32;
                for ty in min_ty..=max_ty {
                    unique.insert((tx, ty as u32));
                    if unique.len() > max_tiles {
                        overflow = true;
                        break 'cells;
                    }
                }
            }
        }

        if !overflow || z == 0 {
            let mut out: Vec<TileCoord> = unique
                .into_iter()
                .map(|(x, y)| TileCoord { z, x, y })
                .collect();
            out.sort_by(|a, b| {
                let da = tile_center_dist2(*a, nf, cx, cy);
                let db = tile_center_dist2(*b, nf, cx, cy);
                da.partial_cmp(&db)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.y.cmp(&b.y))
                    .then_with(|| a.x.cmp(&b.x))
            });
            return out;
        }
    }

    vec![TileCoord { z: 0, x: 0, y: 0 }]
}

fn tile_center_dist2(coord: TileCoord, nf: f64, cx: f64, cy: f64) -> f64 {
    let tx_c = (coord.x as f64 + 0.5) / nf;
    let ty_c = (coord.y as f64 + 0.5) / nf;
    let mut dx = (tx_c - cx).rem_euclid(1.0);
    if dx > 0.5 {
        dx -= 1.0;
    }
    let dy = ty_c - cy;
    dx * dx + dy * dy
}

#[derive(Debug, Clone, Copy)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Vec3 {
    const ZERO: Self = Self { x: 0.0, y: 0.0, z: 0.0 };

    fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    fn cross(self, o: Self) -> Self {
        Self {
            x: self.y * o.z - self.z * o.y,
            y: self.z * o.x - self.x * o.z,
            z: self.x * o.y - self.y * o.x,
        }
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    fn scale(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    fn lerp(self, o: Self, t: f64) -> Self {
        Self::new(
            self.x + (o.x - self.x) * t,
            self.y + (o.y - self.y) * t,
            self.z + (o.z - self.z) * t,
        )
    }

    fn normalize(self) -> Self {
        let len = self.dot(self).sqrt();
        if len > 1e-12 {
            self.scale(1.0 / len)
        } else {
            self
        }
    }
}

struct CameraBasis {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    tan_half_x: f64,
    tan_half_y: f64,
    world_px: f64,
    cy: f64,
}

impl CameraBasis {
    fn from_frustum(f: &CameraFrustum) -> Self {
        let w = (f.width.max(1)) as f64;
        let h = (f.height.max(1)) as f64;
        let aspect = (w / h).max(0.01);
        let fov_rad = f.fov_deg.clamp(15.0, 90.0).to_radians();
        let tan_half_y = (fov_rad * 0.5).tan();
        let tan_half_x = tan_half_y * aspect;
        let dist = (h * 0.5) / tan_half_y;

        let pitch_rad = f.pitch_deg.clamp(0.0, 75.0).to_radians();
        let bearing_rad = f.bearing_deg.to_radians();
        let roll_rad = f.roll_deg.to_radians();

        let eye = Vec3::new(
            dist * pitch_rad.sin() * bearing_rad.sin(),
            -dist * pitch_rad.sin() * bearing_rad.cos(),
            dist * pitch_rad.cos(),
        );
        let forward = eye.scale(-1.0).normalize();
        let base_up = Vec3::new(bearing_rad.sin(), bearing_rad.cos(), 0.0);
        let base_right = forward.cross(base_up).normalize();
        let ortho_up = base_right.cross(forward).normalize();
        let rolled_up = if roll_rad.abs() > 1e-5 {
            ortho_up
                .scale(roll_rad.cos())
                .add(base_right.scale(roll_rad.sin()))
                .normalize()
        } else {
            ortho_up
        };
        // Re-orthonormalize identically to `glam::Mat4::look_at_rh`.
        let right = forward.cross(rolled_up).normalize();
        let up = right.cross(forward);

        let world_px = 256.0 * 2.0_f64.powf(f.zoom.max(0.0));
        let (_, cy) = lonlat_to_mercator(f.lon, f.lat);

        Self {
            eye,
            forward,
            right,
            up,
            tan_half_x,
            tan_half_y,
            world_px,
            cy,
        }
    }

    fn ray_dir(&self, ndc_x: f64, ndc_y: f64) -> Vec3 {
        self.forward
            .add(self.right.scale(ndc_x * self.tan_half_x))
            .add(self.up.scale(ndc_y * self.tan_half_y))
    }

    fn ray_to_mercator_offset(&self, ndc_x: f64, ndc_y: f64) -> Option<(f64, f64)> {
        self.intersect_dir(self.ray_dir(ndc_x, ndc_y))
    }

    fn intersect_dir(&self, dir: Vec3) -> Option<(f64, f64)> {
        if dir.z >= -1e-6 {
            return None;
        }
        let t = -self.eye.z / dir.z;
        if t < 0.0 || !t.is_finite() {
            return None;
        }
        let wx = self.eye.x + t * dir.x;
        let wy = self.eye.y + t * dir.y;
        if !wx.is_finite() || !wy.is_finite() {
            return None;
        }
        // Clamp longitudinal span to ±0.5 globe so near-horizon rays never wrap endlessly.
        let dmx = (wx / self.world_px).clamp(-0.5, 0.5);
        let my = (self.cy - wy / self.world_px).clamp(MIN_MERCATOR_Y, MAX_MERCATOR_Y);
        Some((dmx, my))
    }
}
