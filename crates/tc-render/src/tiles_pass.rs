use glam::{Mat4, Vec4};
use image::RgbaImage;
use std::collections::HashMap;
use std::sync::Arc;
use tc_anim::anchor::{camera_view_proj, viewport_scale, world_pixels};
use tc_anim::camera::CameraState;
use tc_geo::projection::lonlat_to_mercator;
use tc_tiles::basemap::BasemapSpec;
use tc_tiles::fetcher::{TileLookup, TileManager};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, CameraFrustum, TileCoord};
use tiny_skia::Pixmap;

/// Build the exact `CameraFrustum` shared by preview rendering and MP4 export so both
/// agree 100% on which basemap tiles are needed for every camera state and resolution.
pub fn frustum_for_camera(
    cam: &CameraState,
    width: u32,
    height: u32,
    max_zoom: u8,
) -> CameraFrustum {
    let res_scale = viewport_scale(height as f64);
    CameraFrustum {
        lon: cam.lon,
        lat: cam.lat,
        zoom: (cam.zoom + res_scale.log2()).max(0.0),
        pitch_deg: cam.pitch,
        bearing_deg: cam.bearing,
        roll_deg: cam.roll,
        fov_deg: cam.fov,
        width,
        height,
        max_zoom,
    }
}

/// Render basemap tiles into `pixmap` using exact inverse view-projection ray intersection
/// onto the `z = 0` Web Mercator plane so tilted/rotated 2.5D tiles stay locked to anchors.
pub fn render_tiles_pass(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    basemap: &'static BasemapSpec,
    tiles: &TileManager,
    rt: Option<&tokio::runtime::Handle>,
    draft: bool,
) {
    let w = pixmap.width();
    let h = pixmap.height();
    // Deep ocean background so missing/horizon tiles look clean.
    let bg = match basemap.id {
        "carto_dark" => tiny_skia::Color::from_rgba8(18, 22, 28, 255),
        "carto_light" => tiny_skia::Color::from_rgba8(224, 232, 240, 255),
        _ => tiny_skia::Color::from_rgba8(20, 42, 68, 255),
    };
    pixmap.fill(bg);

    let res_scale = viewport_scale(h as f64);
    let frustum = frustum_for_camera(cam, w, h, basemap.max_zoom);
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
    if loaded.is_empty() {
        return;
    }

    let z_target = coords
        .iter()
        .map(|c| c.z)
        .max()
        .unwrap_or_else(|| frustum.zoom.round().clamp(0.0, basemap.max_zoom as f64) as u8);
    let vp = camera_view_proj(cam, w as f32, h as f32);
    let inv_vp = vp.inverse();
    let world_px = world_pixels(cam.zoom) * res_scale;
    let (cam_mx, cam_my) = lonlat_to_mercator(cam.lon, cam.lat);

    let stride = if draft { 2u32 } else { 1u32 };
    let data = pixmap.data_mut();

    for py in (0..h).step_by(stride as usize) {
        let ndc_y = 1.0 - 2.0 * ((py as f32 + 0.5) / h as f32);
        for px in (0..w).step_by(stride as usize) {
            let ndc_x = 2.0 * ((px as f32 + 0.5) / w as f32) - 1.0;
            let Some((wx, wy)) = intersect_plane_z0(inv_vp, ndc_x, ndc_y) else {
                continue;
            };

            let mx = (cam_mx + wx as f64 / world_px).rem_euclid(1.0);
            // Clamp at polar Mercator edge (±85.05°) instead of cutting off sharply into flat background
            let my = (cam_my - wy as f64 / world_px).clamp(0.0005, 0.9995);

            let Some(rgba) = sample_loaded_tile(&loaded, z_target, mx, my) else {
                continue;
            };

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
                    data[idx] = rgba[0];
                    data[idx + 1] = rgba[1];
                    data[idx + 2] = rgba[2];
                    data[idx + 3] = 255;
                }
            }
        }
    }
}

fn intersect_plane_z0(inv_vp: Mat4, ndc_x: f32, ndc_y: f32) -> Option<(f32, f32)> {
    let p_near = inv_vp * Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
    let p_far = inv_vp * Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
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
        Some((hit.x, hit.y))
    } else {
        None
    }
}

fn sample_loaded_tile(
    loaded: &HashMap<TileCoord, Arc<RgbaImage>>,
    z_target: u8,
    mx: f64,
    my: f64,
) -> Option<[u8; 4]> {
    for z in (0..=z_target).rev() {
        let n = (1u32 << z) as f64;
        let tx = (mx * n).floor().clamp(0.0, n - 1.0) as u32;
        let ty = (my * n).floor().clamp(0.0, n - 1.0) as u32;
        if let Some(img) = loaded.get(&TileCoord { z, x: tx, y: ty }) {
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
            let mut out = [0u8; 4];
            for c in 0..3 {
                let top = lerp(p00[c] as f32, p10[c] as f32, fx);
                let bot = lerp(p01[c] as f32, p11[c] as f32, fx);
                out[c] = lerp(top, bot, fy).clamp(0.0, 255.0) as u8;
            }
            out[3] = 255;
            return Some(out);
        }
    }
    None
}
