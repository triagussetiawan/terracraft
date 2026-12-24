use crate::terrain::{
    meters_to_logical_px, meters_to_sphere_delta_r, DemTileCache, ElevationField,
    MAX_TERRAIN_ELEVATION_M,
};
use glam::{Vec3, Vec4};
use image::RgbaImage;
use rayon::prelude::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tc_anim::anchor::{camera_view_proj, viewport_scale, world_pixels, GlobeCamera};
use tc_anim::camera::CameraState;
use tc_core::project::{
    BackgroundMode, GlobeAtmosphere, MapBackground, MapStyle, PostFxSettings, ProjectionMode,
    TerrainSettings,
};
use tc_geo::projection::{lonlat_to_mercator, sphere_to_lonlat};
use tc_tiles::basemap::BasemapSpec;
use tc_tiles::fetcher::{TileLookup, TileManager};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, CameraFrustum, TileCoord};
use tiny_skia::Pixmap;

/// Single-entry cache for the decoded custom background image, keyed by `(path, modified_time)`
/// so preview stays responsive without re-reading disk every frame.
#[derive(Default)]
pub struct BackgroundCache {
    entry: Option<(PathBuf, Option<SystemTime>, Arc<RgbaImage>)>,
}

impl BackgroundCache {
    pub fn load(&mut self, path: &Path) -> Option<Arc<RgbaImage>> {
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(_) => {
                if self.entry.as_ref().is_some_and(|(p, _, _)| p == path) {
                    self.entry = None;
                }
                return None;
            }
        };
        let modified = meta.modified().ok();
        if let Some((cached_path, cached_mtime, img)) = &self.entry {
            if cached_path == path && cached_mtime.is_some() && *cached_mtime == modified {
                return Some(img.clone());
            }
        }
        let decoded = image::open(path).ok()?.to_rgba8();
        let arc = Arc::new(decoded);
        self.entry = Some((path.to_path_buf(), modified, arc.clone()));
        Some(arc)
    }
}

/// Smoothstep alpha factor for Mercator Y inside `[0.0, 1.0]`, fading smoothly to `0.0` at
/// the polar edges over the normalized band width `edge_fade` (`0.0..=0.15`).
pub fn polar_edge_alpha(raw_my: f64, edge_fade: f32) -> f64 {
    if !(0.0..=1.0).contains(&raw_my) {
        return 0.0;
    }
    let fade = (edge_fade as f64).clamp(0.0, 0.15);
    if fade <= 0.0 {
        return 1.0;
    }
    let dist_edge = raw_my.min(1.0 - raw_my);
    let t = (dist_edge / fade).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fill_solid(data: &mut [u8], color: [u8; 4]) {
    for px in data.chunks_exact_mut(4) {
        px[0] = color[0];
        px[1] = color[1];
        px[2] = color[2];
        px[3] = 255;
    }
}

fn fill_background(pixmap: &mut Pixmap, bg: &MapBackground, bg_cache: &mut BackgroundCache) {
    let w = pixmap.width();
    let h = pixmap.height();
    let data = pixmap.data_mut();

    match bg.mode {
        BackgroundMode::Solid => {
            fill_solid(data, bg.color_top);
        }
        BackgroundMode::Gradient => {
            let denom = h.saturating_sub(1).max(1) as f32;
            let top = bg.color_top;
            let bot = bg.color_bottom;
            for py in 0..h {
                let t = if h <= 1 { 0.0 } else { py as f32 / denom };
                let r = (top[0] as f32 + (bot[0] as f32 - top[0] as f32) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let g = (top[1] as f32 + (bot[1] as f32 - top[1] as f32) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let b = (top[2] as f32 + (bot[2] as f32 - top[2] as f32) * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                let row_start = (py * w * 4) as usize;
                let row_end = row_start + (w * 4) as usize;
                for px in data[row_start..row_end].chunks_exact_mut(4) {
                    px[0] = r;
                    px[1] = g;
                    px[2] = b;
                    px[3] = 255;
                }
            }
        }
        BackgroundMode::Image => {
            let img = bg.image_path.as_deref().and_then(|p| bg_cache.load(p));
            let Some(img) = img else {
                fill_solid(data, bg.color_top);
                return;
            };
            if img.width() == 0 || img.height() == 0 || w == 0 || h == 0 {
                fill_solid(data, bg.color_top);
                return;
            }
            let iw = img.width() as f64;
            let ih = img.height() as f64;
            let dst_w = w as f64;
            let dst_h = h as f64;
            let src_aspect = iw / ih;
            let dst_aspect = dst_w / dst_h;
            let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > dst_aspect {
                let cw = ih * dst_aspect;
                ((iw - cw) * 0.5, 0.0, cw, ih)
            } else {
                let ch = iw / dst_aspect;
                (0.0, (ih - ch) * 0.5, iw, ch)
            };
            let max_x = img.width() - 1;
            let max_y = img.height() - 1;
            let fallback = bg.color_top;

            for py in 0..h {
                let sy = (crop_y + ((py as f64 + 0.5) / dst_h) * crop_h - 0.5)
                    .clamp(0.0, max_y as f64);
                let y0 = sy.floor() as u32;
                let y1 = (y0 + 1).min(max_y);
                let fy = (sy - y0 as f64) as f32;

                for px in 0..w {
                    let sx = (crop_x + ((px as f64 + 0.5) / dst_w) * crop_w - 0.5)
                        .clamp(0.0, max_x as f64);
                    let x0 = sx.floor() as u32;
                    let x1 = (x0 + 1).min(max_x);
                    let fx = (sx - x0 as f64) as f32;

                    let p00 = img.get_pixel(x0, y0).0;
                    let p10 = img.get_pixel(x1, y0).0;
                    let p01 = img.get_pixel(x0, y1).0;
                    let p11 = img.get_pixel(x1, y1).0;

                    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    let mut s = [0.0f32; 4];
                    for c in 0..4 {
                        let top = lerp(p00[c] as f32, p10[c] as f32, fx);
                        let bot = lerp(p01[c] as f32, p11[c] as f32, fx);
                        s[c] = lerp(top, bot, fy);
                    }
                    let a = (s[3] / 255.0).clamp(0.0, 1.0);
                    let inv = 1.0 - a;
                    let idx = ((py * w + px) * 4) as usize;
                    data[idx] = (fallback[0] as f32 * inv + s[0] * a).round().clamp(0.0, 255.0) as u8;
                    data[idx + 1] =
                        (fallback[1] as f32 * inv + s[1] * a).round().clamp(0.0, 255.0) as u8;
                    data[idx + 2] =
                        (fallback[2] as f32 * inv + s[2] * a).round().clamp(0.0, 255.0) as u8;
                    data[idx + 3] = 255;
                }
            }
        }
    }
}

/// Build the exact `CameraFrustum` shared by preview rendering and MP4 export so both
/// agree 100% on which basemap tiles are needed for every camera state and resolution.
pub fn frustum_for_camera(
    cam: &CameraState,
    width: u32,
    height: u32,
    max_zoom: u8,
    projection: ProjectionMode,
) -> CameraFrustum {
    let res_scale = viewport_scale(height as f64);
    let is_globe = projection == ProjectionMode::Globe;
    let zoom = if is_globe {
        cam.zoom + res_scale.log2()
    } else {
        (cam.zoom + res_scale.log2()).max(0.0)
    };
    CameraFrustum {
        lon: cam.lon,
        lat: cam.lat,
        zoom,
        pitch_deg: cam.pitch,
        bearing_deg: cam.bearing,
        roll_deg: cam.roll,
        fov_deg: cam.fov,
        width,
        height,
        max_zoom,
        is_globe,
    }
}

/// Apply brightness, contrast, saturation, sepia, tint, and deterministic screen-space
/// paper grain to a basemap tile pixel. Static across frames so grain never flickers.
pub fn apply_map_style_rgb(rgb: [u8; 3], style: &MapStyle, px: u32, py: u32) -> [u8; 3] {
    let mut r = rgb[0] as f32 / 255.0 + style.brightness;
    let mut g = rgb[1] as f32 / 255.0 + style.brightness;
    let mut b = rgb[2] as f32 / 255.0 + style.brightness;

    if (style.contrast - 1.0).abs() >= 1e-4 {
        r = (r - 0.5) * style.contrast + 0.5;
        g = (g - 0.5) * style.contrast + 0.5;
        b = (b - 0.5) * style.contrast + 0.5;
    }

    if (style.saturation - 1.0).abs() >= 1e-4 {
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = luma + (r - luma) * style.saturation;
        g = luma + (g - luma) * style.saturation;
        b = luma + (b - luma) * style.saturation;
    }

    if style.sepia > 0.0 {
        let s = style.sepia.clamp(0.0, 1.0);
        let sr = 0.393 * r + 0.769 * g + 0.189 * b;
        let sg = 0.349 * r + 0.686 * g + 0.168 * b;
        let sb = 0.272 * r + 0.534 * g + 0.131 * b;
        r += (sr - r) * s;
        g += (sg - g) * s;
        b += (sb - b) * s;
    }

    if style.tint_strength > 0.0 {
        let k = style.tint_strength.clamp(0.0, 1.0);
        let tr = style.tint_color[0] as f32 / 255.0;
        let tg = style.tint_color[1] as f32 / 255.0;
        let tb = style.tint_color[2] as f32 / 255.0;
        r += (tr - r) * k;
        g += (tg - g) * k;
        b += (tb - b) * k;
    }

    if style.paper_grain > 0.0 {
        let mut h = px.wrapping_mul(0x9E37_79B1) ^ py.wrapping_mul(0x85EB_CA77);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        h = h.wrapping_mul(0x297A_2D39);
        h ^= h >> 15;
        let noise = (h as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let delta = noise * style.paper_grain * 0.35;
        r += delta;
        g += delta;
        b += delta;
    }

    [
        (r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (b.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

/// Compute atmospheric depth haze blend factor in `0.0..=0.92`.
///
/// - Returns `0.0` when `strength <= 1e-4` or `pitch_deg <= 10.0`.
/// - `pitch_factor` ramps smoothly from `0.0` at `10°` to `1.0` at `45°+`.
/// - Flat Mercator (`is_globe == false`): `depth_metric` is `hit_dist / center_dist`.
/// - 3D Globe (`is_globe == true`): `depth_metric` is grazing factor `1.0 - ndotv`.
pub fn compute_depth_haze_factor(
    pitch_deg: f64,
    depth_metric: f32,
    strength: f32,
    is_globe: bool,
) -> f32 {
    if !pitch_deg.is_finite() || !depth_metric.is_finite() || !strength.is_finite() {
        return 0.0;
    }
    let s = strength.clamp(0.0, 1.0);
    if s <= 1e-4 || pitch_deg <= 10.0 {
        return 0.0;
    }
    let pitch_factor = ((pitch_deg as f32 - 10.0) / 35.0).clamp(0.0, 1.0);
    let dist_curve = if is_globe {
        depth_metric.clamp(0.0, 1.0).powf(2.2)
    } else {
        ((depth_metric - 1.05) / 2.2).clamp(0.0, 1.0).powi(2)
    };
    (dist_curve * pitch_factor * s).clamp(0.0, 0.92)
}

/// Render basemap tiles into `pixmap` using exact inverse view-projection ray intersection
/// onto the `z = 0` Web Mercator plane (or analytic `f64` ray-sphere intersection in `Globe` mode)
/// so tilted/rotated 2.5D tiles stay locked to anchors.
#[allow(clippy::too_many_arguments)]
pub fn render_tiles_pass(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    basemap: &'static BasemapSpec,
    tiles: &TileManager,
    rt: Option<&tokio::runtime::Handle>,
    draft: bool,
    background: &MapBackground,
    map_style: &MapStyle,
    post_fx: &PostFxSettings,
    draft_fx: bool,
    projection: ProjectionMode,
    atmosphere: &GlobeAtmosphere,
    terrain: &TerrainSettings,
    elevation: Option<&ElevationField>,
    relief_3d_active: bool,
    bg_cache: &mut BackgroundCache,
) {
    let w = pixmap.width();
    let h = pixmap.height();
    fill_background(pixmap, background, bg_cache);

    let frustum = frustum_for_camera(cam, w, h, basemap.max_zoom, projection);
    let coords = visible_tiles_for_frustum(&frustum);
    let mut loaded: HashMap<TileCoord, Arc<RgbaImage>> = HashMap::new();
    let mut any_missing = false;
    for &coord in &coords {
        let lookup = match rt {
            Some(handle) => tiles.get_or_request(basemap, coord, handle),
            None => tiles.lookup_cached_or_fallback(basemap, coord),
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
                    if let Some(img) = tiles.lookup_cached_exact(basemap, parent) {
                        loaded.insert(parent, img);
                    }
                }
            }
        }
    }

    let z_target = coords
        .iter()
        .map(|c| c.z)
        .max()
        .unwrap_or_else(|| frustum.zoom.round().clamp(0.0, basemap.max_zoom as f64) as u8);

    if projection == ProjectionMode::Globe {
        render_globe_tiles_pass(
            pixmap,
            cam,
            &loaded,
            z_target,
            draft,
            map_style,
            post_fx,
            draft_fx,
            atmosphere,
            terrain,
            elevation,
            relief_3d_active,
        );
        return;
    }

    if loaded.is_empty() {
        return;
    }

    let res_scale = viewport_scale(h as f64);
    let vp = camera_view_proj(cam, w as f32, h as f32);
    let inv_vp = vp.inverse();
    let world_px = world_pixels(cam.zoom) * res_scale;
    let (cam_mx, cam_my) = lonlat_to_mercator(cam.lon, cam.lat);

    let stride = if draft { 2u32 } else { 1u32 };
    let apply_style = !map_style.is_identity();
    let haze_strength = post_fx.depth_haze.clamp(0.0, 1.0);
    let haze_alpha = post_fx.depth_haze_color[3] as f32 / 255.0;
    let haze_enabled = !draft_fx && haze_strength > 1e-4 && haze_alpha > 1e-4 && cam.pitch > 10.0;
    let haze_rgb = [
        post_fx.depth_haze_color[0] as f32,
        post_fx.depth_haze_color[1] as f32,
        post_fx.depth_haze_color[2] as f32,
    ];
    let fov_rad = (cam.fov as f32).clamp(15.0, 90.0).to_radians();
    let center_dist = ((h as f32 * 0.5) / (fov_rad * 0.5).tan()).max(1e-3);
    let pitch_rad = (cam.pitch as f32).clamp(0.0, 75.0).to_radians();
    let bearing_rad = (cam.bearing as f32).to_radians();
    let eye_local = Vec3::new(
        center_dist * pitch_rad.sin() * bearing_rad.sin(),
        -center_dist * pitch_rad.sin() * bearing_rad.cos(),
        center_dist * pitch_rad.cos(),
    );
    let terrain_elev = (terrain.enabled)
        .then_some(elevation)
        .flatten()
        .filter(|e| !e.is_empty());
    let do_relief = relief_3d_active && terrain_elev.is_some();
    let exag = terrain.exaggeration.clamp(0.0, 5.0) as f64;
    let z_max_px = if do_relief {
        (meters_to_logical_px(MAX_TERRAIN_ELEVATION_M * exag, cam.zoom, cam.lat) * res_scale) as f32
    } else {
        0.0
    };
    if w == 0 || h == 0 {
        return;
    }

    let col0 = inv_vp.col(0);
    let col1 = inv_vp.col(1);
    let col2 = inv_vp.col(2);
    let col3 = inv_vp.col(3);
    let n_target = (1u32 << z_target) as f64;
    let w_f32 = w as f32;
    let h_f32 = h as f32;
    let edge_fade = background.edge_fade;
    let row_bytes = (w * 4) as usize;
    let strip_bytes = row_bytes * stride as usize;
    let data = pixmap.data_mut();

    data.par_chunks_mut(strip_bytes)
        .enumerate()
        .for_each(|(strip_idx, strip)| {
            let py = strip_idx as u32 * stride;
            let strip_h = (strip.len() / row_bytes) as u32;
            let ndc_y = 1.0 - 2.0 * ((py as f32 + 0.5) / h_f32);
            let near_row = col1 * ndc_y + col3;
            let far_row = near_row + col2;

            let mut last_key: Option<(u8, u32, u32)> = None;
            let mut last_img: Option<&RgbaImage> = None;
            let mut last_n: f64 = 1.0;
            let mut last_tx: u32 = 0;
            let mut last_ty: u32 = 0;
            let mut dem_cache = DemTileCache::new();

            for px in (0..w).step_by(stride as usize) {
                let ndc_x = 2.0 * ((px as f32 + 0.5) / w_f32) - 1.0;
                let hit_xyz = if let (true, Some(elev)) = (do_relief && z_max_px > 0.25, terrain_elev) {
                    intersect_terrain_flat_row(
                        col0,
                        near_row,
                        far_row,
                        ndc_x,
                        cam_mx,
                        cam_my,
                        world_px,
                        cam.zoom,
                        cam.lat,
                        res_scale,
                        exag,
                        z_max_px,
                        elev,
                        &mut dem_cache,
                    )
                } else {
                    intersect_plane_z0_row(col0, near_row, far_row, ndc_x)
                };
                let Some((wx, wy, wz)) = hit_xyz else {
                    continue;
                };

                let mx = (cam_mx + wx as f64 / world_px).rem_euclid(1.0);
                let raw_my = cam_my - wy as f64 / world_px;
                if !(0.0..=1.0).contains(&raw_my) {
                    continue;
                }
                let alpha = polar_edge_alpha(raw_my, edge_fade);
                if alpha <= 0.0 {
                    continue;
                }
                let my = raw_my.clamp(0.0, 0.999_999);

                let tx_t = (mx * n_target).floor().clamp(0.0, n_target - 1.0) as u32;
                let ty_t = (my * n_target).floor().clamp(0.0, n_target - 1.0) as u32;
                let target_key = (z_target, tx_t, ty_t);
                if last_key != Some(target_key) {
                    last_key = Some(target_key);
                    last_img = None;
                    for z in (0..=z_target).rev() {
                        let n = (1u32 << z) as f64;
                        let tx = (mx * n).floor().clamp(0.0, n - 1.0) as u32;
                        let ty = (my * n).floor().clamp(0.0, n - 1.0) as u32;
                        if let Some(img) = loaded.get(&TileCoord { z, x: tx, y: ty }) {
                            last_img = Some(img.as_ref());
                            last_n = n;
                            last_tx = tx;
                            last_ty = ty;
                            break;
                        }
                    }
                }
                let Some(img) = last_img else {
                    continue;
                };
                let rgba = sample_tile_bilinear(img, last_n, last_tx, last_ty, mx, my);
                let mut rgb = [rgba[0], rgba[1], rgba[2]];
                if let Some(elev) = terrain_elev {
                    let shade = elev.hillshade_multiplier_cached(mx, my, terrain, &mut dem_cache);
                    if (shade - 1.0).abs() > 1e-4 {
                        rgb[0] = (rgb[0] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                        rgb[1] = (rgb[1] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                        rgb[2] = (rgb[2] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                    }
                }
                let mut rgb = if apply_style {
                    apply_map_style_rgb(rgb, map_style, px, py)
                } else {
                    rgb
                };
                if haze_enabled {
                    let depth_metric = Vec3::new(wx, wy, wz).distance(eye_local) / center_dist;
                    let hf = compute_depth_haze_factor(cam.pitch, depth_metric, haze_strength, false)
                        * haze_alpha;
                    if hf > 0.001 {
                        let inv_h = 1.0 - hf;
                        rgb[0] = (rgb[0] as f32 * inv_h + haze_rgb[0] * hf)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        rgb[1] = (rgb[1] as f32 * inv_h + haze_rgb[1] * hf)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        rgb[2] = (rgb[2] as f32 * inv_h + haze_rgb[2] * hf)
                            .round()
                            .clamp(0.0, 255.0) as u8;
                    }
                }

                let inv_alpha = 1.0 - alpha;
                let max_dx = (w - px).min(stride);
                for dy in 0..strip_h {
                    let row_offset = dy as usize * row_bytes;
                    for dx in 0..max_dx {
                        let idx = row_offset + ((px + dx) * 4) as usize;
                        if alpha >= 0.999 {
                            strip[idx] = rgb[0];
                            strip[idx + 1] = rgb[1];
                            strip[idx + 2] = rgb[2];
                        } else {
                            strip[idx] = (strip[idx] as f64 * inv_alpha + rgb[0] as f64 * alpha)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            strip[idx + 1] = (strip[idx + 1] as f64 * inv_alpha + rgb[1] as f64 * alpha)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            strip[idx + 2] = (strip[idx + 2] as f64 * inv_alpha + rgb[2] as f64 * alpha)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                        strip[idx + 3] = 255;
                    }
                }
            }
        });
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn intersect_terrain_flat_row<'a>(
    col0: Vec4,
    near_row: Vec4,
    far_row: Vec4,
    ndc_x: f32,
    cam_mx: f64,
    cam_my: f64,
    world_px: f64,
    cam_zoom: f64,
    cam_lat: f64,
    res_scale: f64,
    exag: f64,
    z_max_px: f32,
    elev: &'a ElevationField,
    dem_cache: &mut DemTileCache<'a>,
) -> Option<(f32, f32, f32)> {
    let dx = col0 * ndc_x;
    let p_near = dx + near_row;
    let p_far = dx + far_row;
    if p_near.w.abs() < 1e-6 || p_far.w.abs() < 1e-6 {
        return None;
    }
    let a = p_near.truncate() / p_near.w;
    let b = p_far.truncate() / p_far.w;
    let dir = b - a;
    if dir.z >= -1e-6 {
        return None;
    }
    let t_bot = -a.z / dir.z;
    if t_bot <= 0.0 || !t_bot.is_finite() {
        return None;
    }
    let t_top = (z_max_px - a.z) / dir.z;
    let dir_len = dir.length();
    let max_march_span = (z_max_px * 10.0).max(500.0 * res_scale as f32) / dir_len.max(1e-5);
    let t_start = t_top.max(0.0);
    let t_end = t_bot.min(t_start + max_march_span);

    let sample_h_at = |p: Vec3, cache: &mut DemTileCache<'a>| -> f32 {
        let mx = (cam_mx + p.x as f64 / world_px).rem_euclid(1.0);
        let my = (cam_my - p.y as f64 / world_px).clamp(0.0005, 0.9995);
        let m = elev.sample_meters_cached(mx, my, cache) as f64 * exag;
        if m <= 0.0 {
            0.0
        } else {
            (meters_to_logical_px(m, cam_zoom, cam_lat) * res_scale) as f32
        }
    };

    if t_end > t_start {
        const COARSE_STEPS: usize = 16;
        let p0 = a + dir * t_start;
        if p0.z <= sample_h_at(p0, dem_cache) {
            return (p0.x.is_finite() && p0.y.is_finite() && p0.z.is_finite())
                .then_some((p0.x, p0.y, p0.z));
        }
        let mut t_prev = t_start;
        let span = t_end - t_start;
        for i in 1..=COARSE_STEPS {
            let t_cur = t_start + span * (i as f32 / COARSE_STEPS as f32);
            let p_cur = a + dir * t_cur;
            if p_cur.z <= sample_h_at(p_cur, dem_cache) {
                let mut lo = t_prev;
                let mut hi = t_cur;
                for _ in 0..4 {
                    let mid = (lo + hi) * 0.5;
                    let pm = a + dir * mid;
                    if pm.z <= sample_h_at(pm, dem_cache) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let hit = a + dir * hi;
                return (hit.x.is_finite() && hit.y.is_finite() && hit.z.is_finite())
                    .then_some((hit.x, hit.y, hit.z));
            }
            t_prev = t_cur;
        }
    }

    let hit = a + dir * t_bot;
    (hit.x.is_finite() && hit.y.is_finite() && hit.z.is_finite())
        .then_some((hit.x, hit.y, hit.z))
}

#[inline]
fn intersect_plane_z0_row(
    col0: Vec4,
    near_row: Vec4,
    far_row: Vec4,
    ndc_x: f32,
) -> Option<(f32, f32, f32)> {
    let dx = col0 * ndc_x;
    let p_near = dx + near_row;
    let p_far = dx + far_row;
    if p_near.w.abs() < 1e-6 || p_far.w.abs() < 1e-6 {
        return None;
    }
    let a = p_near.truncate() / p_near.w;
    let b = p_far.truncate() / p_far.w;
    let dz = b.z - a.z;
    if dz.abs() < 1e-6 {
        return None;
    }
    let t = -a.z / dz;
    if t < 0.0 {
        return None;
    }
    let hit = a + (b - a) * t;
    if hit.x.is_finite() && hit.y.is_finite() {
        Some((hit.x, hit.y, 0.0))
    } else {
        None
    }
}

#[inline]
fn sample_tile_bilinear(img: &RgbaImage, n: f64, tx: u32, ty: u32, mx: f64, my: f64) -> [u8; 4] {
    let iw_u = img.width();
    let ih_u = img.height();
    if iw_u == 0 || ih_u == 0 {
        return [0, 0, 0, 255];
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

    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let mut out = [0u8; 4];
    for c in 0..3 {
        let top = lerp(raw[i00 + c] as f32, raw[i10 + c] as f32, fx);
        let bot = lerp(raw[i01 + c] as f32, raw[i11 + c] as f32, fx);
        out[c] = lerp(top, bot, fy).clamp(0.0, 255.0) as u8;
    }
    out[3] = 255;
    out
}

#[inline]
fn intersect_sphere_range(eye: glam::DVec3, dir: glam::DVec3, radius: f64) -> Option<(f64, f64)> {
    let b = eye.dot(dir);
    let c = eye.length_squared() - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sq = disc.sqrt();
    let t0 = -b - sq;
    let t1 = -b + sq;
    if t1 <= 0.0 || !t1.is_finite() {
        return None;
    }
    Some((t0, t1))
}

#[inline]
fn intersect_terrain_globe<'a>(
    globe_cam: &GlobeCamera,
    dir: glam::DVec3,
    r_max: f64,
    exag: f64,
    elev: &'a ElevationField,
    dem_cache: &mut DemTileCache<'a>,
) -> Option<glam::DVec3> {
    let (t_outer_near, t_outer_far) = intersect_sphere_range(globe_cam.eye, dir, r_max)?;
    let t_inner_near = intersect_sphere_range(globe_cam.eye, dir, 1.0)
        .and_then(|(t0, _)| if t0 > 0.0 { Some(t0) } else { None });
    let t_start = t_outer_near.max(0.0);
    let t_end = t_inner_near.unwrap_or(t_outer_far);

    let sample_r_at = |p: glam::DVec3, cache: &mut DemTileCache<'a>| -> (f64, f64) {
        let r = p.length();
        if r <= 1e-9 {
            return (0.0, 1.0);
        }
        let pn = p / r;
        let (lon, lat) = sphere_to_lonlat([pn.x, pn.y, pn.z]);
        let (mx, raw_my) = lonlat_to_mercator(lon, lat);
        let my = raw_my.clamp(0.0005, 0.9995);
        let m = elev.sample_meters_cached(mx, my, cache) as f64 * exag;
        (r, 1.0 + meters_to_sphere_delta_r(m))
    };

    if t_end > t_start {
        const COARSE_STEPS: usize = 16;
        let p0 = globe_cam.eye + dir * t_start;
        let (r0, hr0) = sample_r_at(p0, dem_cache);
        if r0 <= hr0 {
            return Some(p0);
        }
        let mut t_prev = t_start;
        let span = t_end - t_start;
        for i in 1..=COARSE_STEPS {
            let t_cur = t_start + span * (i as f64 / COARSE_STEPS as f64);
            let p_cur = globe_cam.eye + dir * t_cur;
            let (rc, hrc) = sample_r_at(p_cur, dem_cache);
            if rc <= hrc {
                let mut lo = t_prev;
                let mut hi = t_cur;
                for _ in 0..4 {
                    let mid = (lo + hi) * 0.5;
                    let pm = globe_cam.eye + dir * mid;
                    let (rm, hrm) = sample_r_at(pm, dem_cache);
                    if rm <= hrm {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                return Some(globe_cam.eye + dir * hi);
            }
            t_prev = t_cur;
        }
    }

    t_inner_near.map(|t| globe_cam.eye + dir * t)
}

#[allow(clippy::too_many_arguments)]
fn render_globe_tiles_pass(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    loaded: &HashMap<TileCoord, Arc<RgbaImage>>,
    z_target: u8,
    draft: bool,
    map_style: &MapStyle,
    post_fx: &PostFxSettings,
    draft_fx: bool,
    atmosphere: &GlobeAtmosphere,
    terrain: &TerrainSettings,
    elevation: Option<&ElevationField>,
    relief_3d_active: bool,
) {
    let w = pixmap.width();
    let h = pixmap.height();
    if w == 0 || h == 0 {
        return;
    }
    let atmo_intensity = (atmosphere.intensity as f64).clamp(0.0, 1.0);
    let atmo_enabled = atmosphere.enabled && atmo_intensity > 1e-4;
    if loaded.is_empty() && !atmo_enabled {
        return;
    }
    let atmo_rgb = [
        atmosphere.color[0] as f64,
        atmosphere.color[1] as f64,
        atmosphere.color[2] as f64,
    ];
    let haze_strength = post_fx.depth_haze.clamp(0.0, 1.0);
    let haze_alpha = post_fx.depth_haze_color[3] as f32 / 255.0;
    let haze_enabled = !draft_fx && haze_strength > 1e-4 && haze_alpha > 1e-4 && cam.pitch > 10.0;
    let haze_rgb = [
        post_fx.depth_haze_color[0] as f32,
        post_fx.depth_haze_color[1] as f32,
        post_fx.depth_haze_color[2] as f32,
    ];
    let stride = if draft { 2u32 } else { 1u32 };
    let apply_style = !map_style.is_identity();
    let terrain_elev = (terrain.enabled)
        .then_some(elevation)
        .flatten()
        .filter(|e| !e.is_empty());
    let do_relief = relief_3d_active && terrain_elev.is_some();
    let exag = terrain.exaggeration.clamp(0.0, 5.0) as f64;
    let r_max = 1.0 + meters_to_sphere_delta_r(MAX_TERRAIN_ELEVATION_M * exag);
    let globe_cam = GlobeCamera::from_camera(cam, w as f64, h as f64);
    let n_target = (1u32 << z_target) as f64;
    let w_f64 = w as f64;
    let h_f64 = h as f64;
    let row_bytes = (w * 4) as usize;
    let strip_bytes = row_bytes * stride as usize;
    let data = pixmap.data_mut();

    const HALO_THICKNESS: f64 = 0.075;

    data.par_chunks_mut(strip_bytes)
        .enumerate()
        .for_each(|(strip_idx, strip)| {
            let py = strip_idx as u32 * stride;
            let strip_h = (strip.len() / row_bytes) as u32;
            let ndc_y = 1.0 - 2.0 * ((py as f64 + 0.5) / h_f64);

            let mut last_key: Option<(u8, u32, u32)> = None;
            let mut last_img: Option<&RgbaImage> = None;
            let mut last_n: f64 = 1.0;
            let mut last_tx: u32 = 0;
            let mut last_ty: u32 = 0;
            let mut dem_cache = DemTileCache::new();

            for px in (0..w).step_by(stride as usize) {
                let ndc_x = 2.0 * ((px as f64 + 0.5) / w_f64) - 1.0;
                let dir = globe_cam.ray_dir(ndc_x, ndc_y);
                let max_dx = (w - px).min(stride);

                let hit_opt = if let (true, Some(elev)) = (do_relief && exag > 1e-4, terrain_elev) {
                    intersect_terrain_globe(&globe_cam, dir, r_max, exag, elev, &mut dem_cache)
                } else {
                    globe_cam.intersect_dir(dir)
                };

                if let Some(hit_p) = hit_opt {
                    let normal = hit_p.normalize_or_zero();
                    let (lon, lat) = sphere_to_lonlat([normal.x, normal.y, normal.z]);
                    let (mx, raw_my) = lonlat_to_mercator(lon, lat);
                    let my = raw_my.clamp(0.0005, 0.9995);

                    let tx_t = (mx * n_target).floor().clamp(0.0, n_target - 1.0) as u32;
                    let ty_t = (my * n_target).floor().clamp(0.0, n_target - 1.0) as u32;
                    let target_key = (z_target, tx_t, ty_t);
                    if last_key != Some(target_key) {
                        last_key = Some(target_key);
                        last_img = None;
                        for z in (0..=z_target).rev() {
                            let n = (1u32 << z) as f64;
                            let tx = (mx * n).floor().clamp(0.0, n - 1.0) as u32;
                            let ty = (my * n).floor().clamp(0.0, n - 1.0) as u32;
                            if let Some(img) = loaded.get(&TileCoord { z, x: tx, y: ty }) {
                                last_img = Some(img.as_ref());
                                last_n = n;
                                last_tx = tx;
                                last_ty = ty;
                                break;
                            }
                        }
                    }

                    let mut rgb = if let Some(img) = last_img {
                        let rgba = sample_tile_bilinear(img, last_n, last_tx, last_ty, mx, my);
                        let mut base = [rgba[0], rgba[1], rgba[2]];
                        if let Some(elev) = terrain_elev {
                            let shade =
                                elev.hillshade_multiplier_cached(mx, my, terrain, &mut dem_cache);
                            if (shade - 1.0).abs() > 1e-4 {
                                base[0] = (base[0] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                                base[1] = (base[1] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                                base[2] = (base[2] as f32 * shade).round().clamp(0.0, 255.0) as u8;
                            }
                        }
                        if apply_style {
                            apply_map_style_rgb(base, map_style, px, py)
                        } else {
                            base
                        }
                    } else if atmo_enabled {
                        [strip[(px * 4) as usize], strip[(px * 4 + 1) as usize], strip[(px * 4 + 2) as usize]]
                    } else {
                        continue;
                    };

                    let ndotv = (-dir.dot(normal)).clamp(0.0, 1.0);
                    if haze_enabled {
                        let hf = compute_depth_haze_factor(
                            cam.pitch,
                            (1.0 - ndotv) as f32,
                            haze_strength,
                            true,
                        ) * haze_alpha;
                        if hf > 0.001 {
                            let inv_h = 1.0 - hf;
                            rgb[0] = (rgb[0] as f32 * inv_h + haze_rgb[0] * hf)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            rgb[1] = (rgb[1] as f32 * inv_h + haze_rgb[1] * hf)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            rgb[2] = (rgb[2] as f32 * inv_h + haze_rgb[2] * hf)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    }

                    if atmo_enabled {
                        let fresnel = (1.0 - ndotv).powi(3);
                        let rim = (fresnel * atmo_intensity * 0.55).clamp(0.0, 0.85);
                        if rim > 0.001 {
                            let inv_rim = 1.0 - rim;
                            rgb[0] = (rgb[0] as f64 * inv_rim + atmo_rgb[0] * rim)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            rgb[1] = (rgb[1] as f64 * inv_rim + atmo_rgb[1] * rim)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                            rgb[2] = (rgb[2] as f64 * inv_rim + atmo_rgb[2] * rim)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    }

                    for dy in 0..strip_h {
                        let row_offset = dy as usize * row_bytes;
                        for dx in 0..max_dx {
                            let idx = row_offset + ((px + dx) * 4) as usize;
                            strip[idx] = rgb[0];
                            strip[idx + 1] = rgb[1];
                            strip[idx + 2] = rgb[2];
                            strip[idx + 3] = 255;
                        }
                    }
                } else if atmo_enabled {
                    if let Some(b_dist) = globe_cam.ray_miss_closest_dist_dir(dir) {
                        if b_dist >= 1.0 && b_dist < 1.0 + HALO_THICKNESS {
                            let u = 1.0 - (b_dist - 1.0) / HALO_THICKNESS;
                            let glow_alpha = (u * u * u * atmo_intensity * 0.85).clamp(0.0, 1.0);
                            if glow_alpha > 0.001 {
                                let inv_a = 1.0 - glow_alpha;
                                for dy in 0..strip_h {
                                    let row_offset = dy as usize * row_bytes;
                                    for dx in 0..max_dx {
                                        let idx = row_offset + ((px + dx) * 4) as usize;
                                        strip[idx] = (strip[idx] as f64 * inv_a
                                            + atmo_rgb[0] * glow_alpha)
                                            .round()
                                            .clamp(0.0, 255.0) as u8;
                                        strip[idx + 1] = (strip[idx + 1] as f64 * inv_a
                                            + atmo_rgb[1] * glow_alpha)
                                            .round()
                                            .clamp(0.0, 255.0) as u8;
                                        strip[idx + 2] = (strip[idx + 2] as f64 * inv_a
                                            + atmo_rgb[2] * glow_alpha)
                                            .round()
                                            .clamp(0.0, 255.0) as u8;
                                        strip[idx + 3] = 255;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
}
