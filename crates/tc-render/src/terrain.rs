use image::RgbaImage;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tc_anim::anchor::{world_pixels, GlobeCamera, REF_VIEWPORT_HEIGHT};
use tc_anim::camera::CameraState;
use tc_core::project::TerrainSettings;
use tc_geo::projection::{lonlat_to_mercator, mercator_to_lonlat};
use tc_tiles::basemap::{decode_terrarium_meters, dem_zoom_for_visual, TERRARIUM_ELEVATION};
use tc_tiles::fetcher::{TileLookup, TileManager};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, CameraFrustum, TileCoord};

pub const EARTH_CIRCUMFERENCE_M: f64 = 40_075_016.686;
pub const EARTH_RADIUS_M: f64 = 6_371_008.8;
/// Elevation ceiling above Mt. Everest (8,848 m) used as ray-march bounding shell.
pub const MAX_TERRAIN_ELEVATION_M: f64 = 9_000.0;

/// Returns `true` when Tier 2 true 3D heightfield ray-marching & draping should run.
#[inline]
pub fn is_3d_relief_active(terrain: &TerrainSettings, cam: &CameraState, draft_fx: bool) -> bool {
    terrain.enabled
        && terrain.relief_3d
        && !draft_fx
        && terrain.exaggeration > 1e-4
        && cam.pitch >= 3.0
}

/// Map a visual basemap tile coordinate to its corresponding AWS Terrarium DEM tile coordinate.
#[inline]
pub fn dem_coord_for_visual(coord: TileCoord) -> TileCoord {
    let dz = dem_zoom_for_visual(coord.z);
    if coord.z <= dz {
        coord
    } else {
        let shift = coord.z - dz;
        TileCoord {
            z: dz,
            x: coord.x >> shift,
            y: coord.y >> shift,
        }
    }
}

/// Derive deduplicated DEM tile coordinates (sorted low-z first) from visual tile coordinates.
pub fn dem_tiles_for_visual_coords(coords: &[TileCoord]) -> Vec<TileCoord> {
    let mut unique: HashSet<TileCoord> = HashSet::with_capacity(coords.len());
    for &c in coords {
        unique.insert(dem_coord_for_visual(c));
    }
    let mut out: Vec<TileCoord> = unique.into_iter().collect();
    out.sort_by_key(|c| (c.z, c.y, c.x));
    out
}

/// Derive deduplicated DEM tile coordinates covering `frustum`.
pub fn dem_tiles_for_frustum(frustum: &CameraFrustum) -> Vec<TileCoord> {
    let visual = visible_tiles_for_frustum(frustum);
    dem_tiles_for_visual_coords(&visual)
}

/// Convert terrain elevation meters to logical reference pixels at `(zoom, lat_deg)`.
#[inline]
pub fn meters_to_logical_px(meters: f64, zoom: f64, lat_deg: f64) -> f64 {
    let cos_lat = lat_deg.clamp(-85.05, 85.05).to_radians().cos().max(0.15);
    (meters * world_pixels(zoom)) / (EARTH_CIRCUMFERENCE_M * cos_lat)
}

/// Convert terrain elevation meters to unit-sphere radial displacement (`R = 1.0`).
#[inline]
pub fn meters_to_sphere_delta_r(meters: f64) -> f64 {
    meters / EARTH_RADIUS_M
}

/// Single-entry stack cache to avoid hashing into `ElevationField::tiles` on every ray-march step.
pub struct DemTileCache<'a> {
    last_target: Option<(u32, u32)>,
    last_tile: Option<(&'a RgbaImage, f64, u32, u32)>,
}

impl<'a> Default for DemTileCache<'a> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> DemTileCache<'a> {
    #[inline]
    pub fn new() -> Self {
        Self {
            last_target: None,
            last_tile: None,
        }
    }
}

/// Decoded AWS Terrarium elevation field covering the current viewport frustum(s).
#[derive(Clone)]
pub struct ElevationField {
    tiles: HashMap<TileCoord, Arc<RgbaImage>>,
    pub z_max: u8,
    pub exaggeration: f32,
}

impl ElevationField {
    pub fn from_tiles(
        tiles: HashMap<TileCoord, Arc<RgbaImage>>,
        z_max: u8,
        exaggeration: f32,
    ) -> Self {
        Self {
            tiles,
            z_max,
            exaggeration: exaggeration.clamp(0.0, 5.0),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn load_for_frustum(
        frustum: &CameraFrustum,
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        exaggeration: f32,
    ) -> Self {
        Self::load_for_frustums(std::slice::from_ref(frustum), tiles, rt, exaggeration)
    }

    pub fn load_for_frustums(
        frustums: &[CameraFrustum],
        tiles: &TileManager,
        rt: Option<&tokio::runtime::Handle>,
        exaggeration: f32,
    ) -> Self {
        let mut dem_set: HashSet<TileCoord> = HashSet::new();
        for frustum in frustums {
            for c in visible_tiles_for_frustum(frustum) {
                dem_set.insert(dem_coord_for_visual(c));
            }
        }
        let coords: Vec<TileCoord> = dem_set.into_iter().collect();
        let mut loaded: HashMap<TileCoord, Arc<RgbaImage>> = HashMap::new();
        let mut any_missing = false;

        for &coord in &coords {
            let lookup = match rt {
                Some(handle) => tiles.get_or_request(&TERRARIUM_ELEVATION, coord, handle),
                None => tiles.lookup_cached_or_fallback(&TERRARIUM_ELEVATION, coord),
            };
            match lookup {
                TileLookup::Ready(img) => {
                    loaded.insert(coord, img);
                }
                TileLookup::Fallback { image, tile } => {
                    any_missing = true;
                    loaded.entry(tile).or_insert(image);
                }
                TileLookup::Pending => {
                    any_missing = true;
                }
            }
        }
        if any_missing {
            for &coord in &coords {
                for parent in parent_tiles(coord, 2) {
                    if !loaded.contains_key(&parent) {
                        if let Some(img) =
                            tiles.lookup_cached_exact(&TERRARIUM_ELEVATION, parent)
                        {
                            loaded.insert(parent, img);
                        }
                    }
                }
            }
        }

        let z_max = loaded
            .keys()
            .map(|c| c.z)
            .max()
            .or_else(|| coords.iter().map(|c| c.z).max())
            .unwrap_or(0);
        Self::from_tiles(loaded, z_max, exaggeration)
    }

    #[inline]
    pub fn sample_meters_cached<'a>(
        &'a self,
        mx: f64,
        my: f64,
        cache: &mut DemTileCache<'a>,
    ) -> f32 {
        if self.tiles.is_empty() {
            return 0.0;
        }
        let mx_w = mx.rem_euclid(1.0);
        let my_c = my.clamp(0.0, 0.999_999);
        let n_max = (1u32 << self.z_max) as f64;
        let tx_t = (mx_w * n_max).floor().clamp(0.0, n_max - 1.0) as u32;
        let ty_t = (my_c * n_max).floor().clamp(0.0, n_max - 1.0) as u32;
        let target = (tx_t, ty_t);

        if cache.last_target != Some(target) {
            cache.last_target = Some(target);
            cache.last_tile = None;
            for z in (0..=self.z_max).rev() {
                let n = (1u32 << z) as f64;
                let tx = (mx_w * n).floor().clamp(0.0, n - 1.0) as u32;
                let ty = (my_c * n).floor().clamp(0.0, n - 1.0) as u32;
                if let Some(img) = self.tiles.get(&TileCoord { z, x: tx, y: ty }) {
                    cache.last_tile = Some((img.as_ref(), n, tx, ty));
                    break;
                }
            }
        }

        let Some((img, n, tx, ty)) = cache.last_tile else {
            return 0.0;
        };
        sample_dem_tile_bilinear(img, n, tx, ty, mx_w, my_c)
    }

    #[inline]
    pub fn sample_meters(&self, mx: f64, my: f64) -> f32 {
        let mut cache = DemTileCache::new();
        self.sample_meters_cached(mx, my, &mut cache)
    }

    #[inline]
    pub fn sample_meters_lonlat(&self, lon: f64, lat: f64) -> f32 {
        let (mx, my) = lonlat_to_mercator(lon, lat);
        self.sample_meters(mx, my)
    }

    /// Ground elevation at `(lon, lat)` in logical reference pixels for Flat Mercator mode.
    #[inline]
    pub fn ground_height_px_flat(&self, lon: f64, lat: f64, cam: &CameraState) -> f64 {
        let m = self.sample_meters_lonlat(lon, lat) as f64 * self.exaggeration as f64;
        if m <= 0.0 {
            0.0
        } else {
            meters_to_logical_px(m, cam.zoom, lat)
        }
    }

    /// Ground elevation at `(lon, lat)` expressed as logical pixels for `GlobeCamera::height_px_to_sphere`.
    #[inline]
    pub fn ground_height_px_globe(&self, lon: f64, lat: f64, gc: &GlobeCamera) -> f64 {
        let m = self.sample_meters_lonlat(lon, lat) as f64 * self.exaggeration as f64;
        if m <= 0.0 || gc.span_rad <= 1e-12 {
            0.0
        } else {
            meters_to_sphere_delta_r(m) * (REF_VIEWPORT_HEIGHT / gc.span_rad)
        }
    }

    /// Shared ground height helper dispatching between `GlobeCamera` and Flat Mercator.
    #[inline]
    pub fn ground_height_px(
        &self,
        lon: f64,
        lat: f64,
        cam: &CameraState,
        gc: Option<&GlobeCamera>,
    ) -> f64 {
        if let Some(gc) = gc {
            self.ground_height_px_globe(lon, lat, gc)
        } else {
            self.ground_height_px_flat(lon, lat, cam)
        }
    }

    /// Neutral-at-flat directional hillshade multiplier (`1.0` exact on flat ground, clamped `0.35..=1.35`).
    #[inline]
    pub fn hillshade_multiplier_cached<'a>(
        &'a self,
        mx: f64,
        my: f64,
        settings: &TerrainSettings,
        cache: &mut DemTileCache<'a>,
    ) -> f32 {
        let strength = settings.hillshade_strength.clamp(0.0, 1.0) as f64;
        if strength <= 1e-4 || self.tiles.is_empty() {
            return 1.0;
        }
        let exag = settings.exaggeration.clamp(0.0, 5.0) as f64;
        if exag <= 1e-4 {
            return 1.0;
        }

        let denom = 256.0 * (1u32 << self.z_max) as f64;
        let delta = 1.0 / denom;
        let h_e = self.sample_meters_cached((mx + delta).rem_euclid(1.0), my, cache);
        let h_w = self.sample_meters_cached((mx - delta).rem_euclid(1.0), my, cache);
        let h_n = self.sample_meters_cached(mx, (my - delta).max(0.0005), cache);
        let h_s = self.sample_meters_cached(mx, (my + delta).min(0.9995), cache);

        let (_, lat_deg) = mercator_to_lonlat(mx, my);
        let cos_lat = lat_deg.clamp(-85.05, 85.05).to_radians().cos().max(0.15);
        let step_m = (EARTH_CIRCUMFERENCE_M * cos_lat / denom).max(1.0);

        let dz_dx = ((h_e - h_w) as f64 * exag) / (2.0 * step_m);
        let dz_dy = ((h_n - h_s) as f64 * exag) / (2.0 * step_m);

        let nx = -dz_dx;
        let ny = -dz_dy;
        let nz = 1.0_f64;
        let inv_len = 1.0 / (nx * nx + ny * ny + nz * nz).sqrt();

        let az = settings.sun_azimuth_deg.to_radians() as f64;
        let alt = settings.sun_altitude_deg.clamp(5.0, 85.0).to_radians() as f64;
        let sx = alt.cos() * az.sin();
        let sy = alt.cos() * az.cos();
        let sz = alt.sin();

        let ndotl = ((nx * sx + ny * sy + nz * sz) * inv_len).clamp(0.0, 1.0);
        let flat_ndotl = sz.max(0.05);
        let rel = ndotl / flat_ndotl;
        (1.0 + (rel - 1.0) * strength).clamp(0.35, 1.35) as f32
    }

    #[inline]
    pub fn hillshade_multiplier(&self, mx: f64, my: f64, settings: &TerrainSettings) -> f32 {
        let mut cache = DemTileCache::new();
        self.hillshade_multiplier_cached(mx, my, settings, &mut cache)
    }
}

#[inline]
fn sample_dem_tile_bilinear(
    img: &RgbaImage,
    n: f64,
    tx: u32,
    ty: u32,
    mx: f64,
    my: f64,
) -> f32 {
    let iw_u = img.width();
    let ih_u = img.height();
    if iw_u == 0 || ih_u == 0 {
        return 0.0;
    }
    let iw = iw_u as f64;
    let ih = ih_u as f64;
    let u = ((mx * n) - tx as f64).clamp(0.0, 0.99999) * (iw - 1.0);
    let v = ((my * n) - ty as f64).clamp(0.0, 0.99999) * (ih - 1.0);
    let x0 = u.floor() as u32;
    let y0 = v.floor() as u32;
    let x1 = (x0 + 1).min(iw_u - 1);
    let y1 = (y0 + 1).min(ih_u - 1);
    let fx = (u - x0 as f64) as f32;
    let fy = (v - y0 as f64) as f32;

    let raw = img.as_raw();
    let row_stride = iw_u as usize * 4;
    let i00 = y0 as usize * row_stride + x0 as usize * 4;
    let i10 = y0 as usize * row_stride + x1 as usize * 4;
    let i01 = y1 as usize * row_stride + x0 as usize * 4;
    let i11 = y1 as usize * row_stride + x1 as usize * 4;

    let h00 = decode_terrarium_meters(raw[i00], raw[i00 + 1], raw[i00 + 2]);
    let h10 = decode_terrarium_meters(raw[i10], raw[i10 + 1], raw[i10 + 2]);
    let h01 = decode_terrarium_meters(raw[i01], raw[i01 + 1], raw[i01 + 2]);
    let h11 = decode_terrarium_meters(raw[i11], raw[i11 + 1], raw[i11 + 2]);

    let top = h00 + (h10 - h00) * fx;
    let bot = h01 + (h11 - h01) * fx;
    top + (bot - top) * fy
}

/// Encode meters (>= 0) into AWS Terrarium RGB bytes (useful for synthetic DEMs and tests).
pub fn encode_terrarium_rgb(meters: f32) -> [u8; 4] {
    let val = (meters + 32768.0).clamp(0.0, 65535.99);
    let r = (val / 256.0).floor() as u8;
    let rem = val - r as f32 * 256.0;
    let g = rem.floor() as u8;
    let b = ((rem - g as f32) * 256.0).round().clamp(0.0, 255.0) as u8;
    [r, g, b, 255]
}
