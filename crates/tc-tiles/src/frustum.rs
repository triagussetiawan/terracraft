use std::collections::HashSet;
use std::f64::consts::PI;
use tc_geo::projection::{lonlat_to_mercator, lonlat_to_sphere, sphere_to_lonlat, MAX_MERCATOR_LAT};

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
    pub is_globe: bool,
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
        is_globe: false,
    })
}

/// Project a normalized device coordinate `(ndc_x, ndc_y) in [-1, 1]^2` onto normalized
/// Web Mercator `(mx, my)` with `mx in [0, 1)` and `my` clamped to polar bounds.
/// Returns `None` if the ray points at or above the horizon.
pub fn frustum_ray_mercator(frustum: &CameraFrustum, ndc_x: f64, ndc_y: f64) -> Option<(f64, f64)> {
    if frustum.is_globe {
        let basis = GlobeBasis::from_frustum(frustum);
        let p = basis.intersect_dir(basis.ray_dir(ndc_x, ndc_y))?;
        let (lon, lat) = sphere_to_lonlat([p.x, p.y, p.z]);
        let (mx, my) = lonlat_to_mercator(lon, lat);
        return Some((mx, my.clamp(MIN_MERCATOR_Y, MAX_MERCATOR_Y)));
    }
    let basis = CameraBasis::from_frustum(frustum);
    let (dmx, my) = basis.ray_to_mercator_offset(ndc_x, ndc_y)?;
    let (cx, _) = lonlat_to_mercator(frustum.lon, frustum.lat);
    Some(((cx + dmx).rem_euclid(1.0), my))
}

/// Exact camera-frustum tile selector shared by preview rendering and MP4 export.
/// - Projects viewport rays onto the `z = 0` Mercator plane (or unit sphere when `is_globe`).
/// - Dilates covered tiles by a 1-tile safety pad so rotated/tilted corners never clip.
/// - If the visible set exceeds `DEFAULT_MAX_VISIBLE_TILES`, steps `z` down by 1 until
///   the full visible frustum fits cleanly inside the budget (never drops columns).
/// - Orders returned tiles center-out (closest to camera center first).
pub fn visible_tiles_for_frustum(frustum: &CameraFrustum) -> Vec<TileCoord> {
    if frustum.is_globe {
        return visible_tiles_for_globe(frustum);
    }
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

#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Pure-`f64` spherical camera basis mirroring `tc_anim::anchor::GlobeCamera` so `tc-tiles`
/// stays dependency-free from `tc-anim`.
struct GlobeBasis {
    eye: Vec3,
    forward: Vec3,
    right: Vec3,
    up: Vec3,
    tan_half_x: f64,
    tan_half_y: f64,
}

impl GlobeBasis {
    fn from_frustum(f: &CameraFrustum) -> Self {
        const REF_VIEWPORT_HEIGHT: f64 = 640.0;
        let w = (f.width.max(1)) as f64;
        let h = (f.height.max(1)) as f64;
        let aspect = (w / h).max(0.01);
        let lat_c = f.lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
        let t_arr = lonlat_to_sphere(f.lon, lat_c);
        let target = Vec3::new(t_arr[0], t_arr[1], t_arr[2]);
        let normal = target;
        let z_axis = Vec3::new(0.0, 0.0, 1.0);
        let east = z_axis.cross(normal).normalize();
        let north = normal.cross(east).normalize();

        // Recover logical camera zoom so the balloon-free smoothstep matches `GlobeCamera` at every height.
        let raw_zoom = (f.zoom - (h / REF_VIEWPORT_HEIGHT).log2()).max(0.0);
        let cos_lat = lat_c.to_radians().cos().max(0.15);
        let lat_blend = smoothstep(3.0, 6.0, raw_zoom);
        let effective_cos_lat = 1.0 + (cos_lat - 1.0) * lat_blend;
        let world_px = 256.0 * 2.0_f64.powf(f.zoom);
        let span_rad = 2.0 * PI * effective_cos_lat * (h / world_px);
        let fov_rad = f.fov_deg.clamp(15.0, 90.0).to_radians();
        let tan_half_y = (fov_rad * 0.5).tan();
        let tan_half_x = tan_half_y * aspect;
        let dist = (span_rad * 0.5) / tan_half_y;

        let pitch_rad = f.pitch_deg.clamp(0.0, 75.0).to_radians();
        let bearing_rad = f.bearing_deg.to_radians();
        let roll_rad = f.roll_deg.to_radians();

        let eye_local = east
            .scale(dist * pitch_rad.sin() * bearing_rad.sin())
            .add(north.scale(-dist * pitch_rad.sin() * bearing_rad.cos()))
            .add(normal.scale(dist * pitch_rad.cos()));
        let eye = target.add(eye_local);
        let forward = target.add(eye.scale(-1.0)).normalize();
        let base_up = east
            .scale(bearing_rad.sin())
            .add(north.scale(bearing_rad.cos()));
        let base_right = forward.cross(base_up).normalize();
        let ortho_up = base_right.cross(forward).normalize();
        let rolled_up = if roll_rad.abs() > 1e-6 {
            ortho_up
                .scale(roll_rad.cos())
                .add(base_right.scale(roll_rad.sin()))
                .normalize()
        } else {
            ortho_up
        };
        let right = forward.cross(rolled_up).normalize();
        let up = right.cross(forward).normalize();

        Self {
            eye,
            forward,
            right,
            up,
            tan_half_x,
            tan_half_y,
        }
    }

    fn ray_dir(&self, ndc_x: f64, ndc_y: f64) -> Vec3 {
        self.forward
            .add(self.right.scale(ndc_x * self.tan_half_x))
            .add(self.up.scale(ndc_y * self.tan_half_y))
            .normalize()
    }

    fn intersect_dir(&self, dir: Vec3) -> Option<Vec3> {
        let b = self.eye.dot(dir);
        let c = self.eye.dot(self.eye) - 1.0;
        let disc = b * b - c;
        if disc < 0.0 {
            return None;
        }
        let t = -b - disc.sqrt();
        if t > 0.0 && t.is_finite() {
            Some(self.eye.add(dir.scale(t)))
        } else {
            None
        }
    }

    fn is_point_visible(&self, p: Vec3) -> bool {
        let d = p.add(self.eye.scale(-1.0));
        if d.dot(self.forward) <= 0.0 {
            return false;
        }
        let dd = d.dot(d);
        if dd <= 1e-18 {
            return false;
        }
        let t = (-self.eye.dot(d) / dd).clamp(0.0, 1.0);
        let closest = self.eye.add(d.scale(t));
        const R2: f64 = (1.0 - 1e-5) * (1.0 - 1e-5);
        closest.dot(closest) >= R2
    }
}

fn visible_tiles_for_globe(frustum: &CameraFrustum) -> Vec<TileCoord> {
    let basis = GlobeBasis::from_frustum(frustum);
    let (cx, cy) = lonlat_to_mercator(frustum.lon, frustum.lat);
    let z_start = frustum.zoom.round().clamp(0.0, frustum.max_zoom as f64) as u8;
    let max_tiles = DEFAULT_MAX_VISIBLE_TILES;

    const GRID: usize = 16;
    let mut grid: [[Option<Vec3>; GRID + 1]; GRID + 1] = [[None; GRID + 1]; GRID + 1];
    let mut dirs: [[Vec3; GRID + 1]; GRID + 1] = [[Vec3::ZERO; GRID + 1]; GRID + 1];
    let mut hits: Vec<(f64, f64)> = Vec::with_capacity((GRID + 1) * (GRID + 1));

    for j in 0..=GRID {
        let ndc_y = -1.0 + 2.0 * (j as f64 / GRID as f64);
        for i in 0..=GRID {
            let ndc_x = -1.0 + 2.0 * (i as f64 / GRID as f64);
            let dir = basis.ray_dir(ndc_x, ndc_y);
            dirs[j][i] = dir;
            let hit = basis.intersect_dir(dir);
            grid[j][i] = hit;
            if let Some(p) = hit {
                let (lon, lat) = sphere_to_lonlat([p.x, p.y, p.z]);
                hits.push(lonlat_to_mercator(lon, lat));
            }
        }
    }

    // Refine limb crossings along grid edges straddling the globe horizon.
    let refine_edge = |da: Vec3, db: Vec3, hit_is_a: bool| -> Option<(f64, f64)> {
        let (mut lo, mut hi) = if hit_is_a { (0.0, 1.0) } else { (1.0, 0.0) };
        let mut best: Option<Vec3> = None;
        for _ in 0..6 {
            let mid = (lo + hi) * 0.5;
            let d = da.lerp(db, mid).normalize();
            if let Some(p) = basis.intersect_dir(d) {
                best = Some(p);
                lo = mid;
            } else {
                hi = mid;
            }
        }
        best.map(|p| {
            let (lon, lat) = sphere_to_lonlat([p.x, p.y, p.z]);
            lonlat_to_mercator(lon, lat)
        })
    };

    let mut cell_boxes: Vec<(f64, f64, f64, f64)> = Vec::with_capacity(GRID * GRID);
    for j in 0..GRID {
        for i in 0..GRID {
            let cs = [
                (dirs[j][i], grid[j][i]),
                (dirs[j][i + 1], grid[j][i + 1]),
                (dirs[j + 1][i], grid[j + 1][i]),
                (dirs[j + 1][i + 1], grid[j + 1][i + 1]),
            ];
            let mut pts = Vec::with_capacity(6);
            for &(_, h) in &cs {
                if let Some(p) = h {
                    let (lon, lat) = sphere_to_lonlat([p.x, p.y, p.z]);
                    pts.push(lonlat_to_mercator(lon, lat));
                }
            }
            for &(a, b) in &[(0, 1), (2, 3), (0, 2), (1, 3)] {
                match (cs[a].1.is_some(), cs[b].1.is_some()) {
                    (true, false) => {
                        if let Some(m) = refine_edge(cs[a].0, cs[b].0, true) {
                            pts.push(m);
                            hits.push(m);
                        }
                    }
                    (false, true) => {
                        if let Some(m) = refine_edge(cs[a].0, cs[b].0, false) {
                            pts.push(m);
                            hits.push(m);
                        }
                    }
                    _ => {}
                }
            }
            if pts.len() >= 2 {
                // Unwrap cell longitudes relative to the first sample so antimeridian cells stay compact.
                let base_x = pts[0].0;
                let (mut min_mx, mut max_mx) = (base_x, base_x);
                let (mut min_my, mut max_my) = (pts[0].1, pts[0].1);
                for &(mx, my) in &pts[1..] {
                    let mut dx = mx - base_x;
                    if dx > 0.5 {
                        dx -= 1.0;
                    } else if dx < -0.5 {
                        dx += 1.0;
                    }
                    let u_mx = base_x + dx;
                    min_mx = min_mx.min(u_mx);
                    max_mx = max_mx.max(u_mx);
                    min_my = min_my.min(my);
                    max_my = max_my.max(my);
                }
                // Only add tight cell boxes; huge polar/wrap cells are covered by hits + polar cap rows.
                if (max_mx - min_mx) <= 0.4 {
                    cell_boxes.push((min_mx, max_mx, min_my, max_my));
                }
            }
        }
    }

    if hits.is_empty() {
        hits.push((cx, cy.clamp(MIN_MERCATOR_Y, MAX_MERCATOR_Y)));
    }
    let north_pole_visible = basis.is_point_visible(Vec3::new(0.0, 0.0, 1.0));
    let south_pole_visible = basis.is_point_visible(Vec3::new(0.0, 0.0, -1.0));

    for z in (0..=z_start).rev() {
        let n = 1i64 << z;
        let nf = n as f64;
        let mut unique: HashSet<(u32, u32)> = HashSet::new();
        let mut overflow = false;

        'build: {
            for &(mx, my) in &hits {
                let tx0 = (mx * nf).floor() as i64 - 1;
                let tx1 = (mx * nf).floor() as i64 + 1;
                let ty0 = (((my * nf).floor() as i64) - 1).clamp(0, n - 1);
                let ty1 = (((my * nf).floor() as i64) + 1).clamp(0, n - 1);
                let span_x = (tx1 - tx0 + 1).min(n);
                for dx in 0..span_x {
                    let tx = (tx0 + dx).rem_euclid(n) as u32;
                    for ty in ty0..=ty1 {
                        unique.insert((tx, ty as u32));
                        if unique.len() > max_tiles {
                            overflow = true;
                            break 'build;
                        }
                    }
                }
            }
            for &(min_mx, max_mx, min_my, max_my) in &cell_boxes {
                let tx0 = (min_mx * nf).floor() as i64;
                let tx1 = (max_mx * nf).floor() as i64;
                let ty0 = ((min_my * nf).floor() as i64).clamp(0, n - 1);
                let ty1 = ((max_my * nf).floor() as i64).clamp(0, n - 1);
                let span_x = (tx1 - tx0 + 1).min(n);
                for dx in 0..span_x {
                    let tx = (tx0 + dx).rem_euclid(n) as u32;
                    for ty in ty0..=ty1 {
                        unique.insert((tx, ty as u32));
                        if unique.len() > max_tiles {
                            overflow = true;
                            break 'build;
                        }
                    }
                }
            }
            if north_pole_visible {
                for tx in 0..n {
                    unique.insert((tx as u32, 0));
                    if unique.len() > max_tiles {
                        overflow = true;
                        break 'build;
                    }
                }
            }
            if south_pole_visible {
                for tx in 0..n {
                    unique.insert((tx as u32, (n - 1) as u32));
                    if unique.len() > max_tiles {
                        overflow = true;
                        break 'build;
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

#[cfg(test)]
mod globe_tests {
    use super::*;

    #[test]
    fn globe_frustum_returns_center_tiles_respects_budget_and_culls_far_hemisphere() {
        let f_space = CameraFrustum {
            lon: 114.5,
            lat: 0.0,
            zoom: 1.5,
            pitch_deg: 0.0,
            bearing_deg: 0.0,
            roll_deg: 0.0,
            fov_deg: 45.0,
            width: 800,
            height: 600,
            max_zoom: 18,
            is_globe: true,
        };
        let space_tiles = visible_tiles_for_frustum(&f_space);
        assert!(!space_tiles.is_empty());
        assert!(space_tiles.len() <= DEFAULT_MAX_VISIBLE_TILES);

        let f_mid = CameraFrustum {
            lon: 114.5,
            lat: -2.0,
            zoom: 4.5,
            pitch_deg: 0.0,
            bearing_deg: 0.0,
            roll_deg: 0.0,
            fov_deg: 45.0,
            width: 800,
            height: 600,
            max_zoom: 18,
            is_globe: true,
        };
        let tiles = visible_tiles_for_frustum(&f_mid);
        assert!(!tiles.is_empty());
        assert!(tiles.len() <= DEFAULT_MAX_VISIBLE_TILES);

        let (cx, cy) = lonlat_to_mercator(f_mid.lon, f_mid.lat);
        let z = tiles[0].z;
        let nf = (1u64 << z) as f64;
        let center_tx = (cx * nf).floor().clamp(0.0, nf - 1.0) as u32;
        let center_ty = (cy * nf).floor().clamp(0.0, nf - 1.0) as u32;
        assert_eq!(tiles[0], TileCoord { z, x: center_tx, y: center_ty });

        let (ax, ay) = lonlat_to_mercator(f_mid.lon + 180.0, -f_mid.lat);
        let anti_tx = (ax * nf).floor().clamp(0.0, nf - 1.0) as u32;
        let anti_ty = (ay * nf).floor().clamp(0.0, nf - 1.0) as u32;
        assert!(
            !tiles.contains(&TileCoord { z, x: anti_tx, y: anti_ty }),
            "antipode tile should not be in z={z} visible globe frustum"
        );
    }
}
