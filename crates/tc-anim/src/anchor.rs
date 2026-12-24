use crate::camera::CameraState;
use glam::{Mat4, Vec2, Vec3, Vec4};
use tc_core::project::{Anchor, Layer, LayerKeyframe, LayerKind, OrientationMode};
use tc_geo::projection::{lonlat_to_mercator, shortest_lon_delta, wrap_lon};

/// Interpolate a layer's keyframed transform `(lon, lat, height, scale, opacity)` at time `t`.
pub fn evaluate_layer_keyframe(keyframes: &[LayerKeyframe], t: f64) -> Option<LayerKeyframe> {
    if keyframes.is_empty() {
        return None;
    }
    let mut sorted: Vec<&LayerKeyframe> = keyframes.iter().collect();
    sorted.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    if t <= sorted[0].t || sorted.len() == 1 {
        return Some(sorted[0].clone());
    }
    let last = sorted[sorted.len() - 1];
    if t >= last.t {
        return Some(last.clone());
    }
    for w in sorted.windows(2) {
        let (a, b) = (w[0], w[1]);
        if t >= a.t && t <= b.t {
            let span = (b.t - a.t).max(1e-9);
            let u = ((t - a.t) / span).clamp(0.0, 1.0);
            let uf = u as f32;
            return Some(LayerKeyframe {
                t,
                lon: wrap_lon(a.lon + shortest_lon_delta(a.lon, b.lon) * u),
                lat: a.lat + (b.lat - a.lat) * u,
                height: a.height + (b.height - a.height) * u,
                scale: a.scale + (b.scale - a.scale) * uf,
                opacity: a.opacity + (b.opacity - a.opacity) * uf,
            });
        }
    }
    Some(last.clone())
}

/// Evaluate automatic per-layer entrance/exit multipliers `(opacity_mul, scale_mul)` at `time_s`.
///
/// - `opacity_mul`: linear ramp `0.0 -> 1.0` over `[in_s, in_s + fade_in_s]` and `1.0 -> 0.0`
///   over `[out_s - fade_out_s, out_s]` (multiplied when overlapping, clamped `0.0..=1.0`).
/// - `scale_mul`: when `pop_in_s > 0.0` and `time_s < in_s + pop_in_s`, evaluates cubic
///   ease-out-back overshoot (`c1 = 1.70158`, `c3 = c1 + 1.0`) mapping `u ∈ [0, 1]` from
///   `0.0 -> ~1.10 -> 1.0`; else `1.0`.
pub fn evaluate_layer_entrance(
    in_s: f64,
    out_s: f64,
    fade_in_s: f64,
    fade_out_s: f64,
    pop_in_s: f64,
    time_s: f64,
) -> (f32, f32) {
    let fade_in = if fade_in_s > 1e-6 {
        ((time_s - in_s) / fade_in_s).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let fade_out = if fade_out_s > 1e-6 {
        ((out_s - time_s) / fade_out_s).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let opacity_mul = (fade_in * fade_out).clamp(0.0, 1.0) as f32;

    let scale_mul = if pop_in_s > 1e-6 && time_s < in_s + pop_in_s {
        let u = ((time_s - in_s) / pop_in_s).clamp(0.0, 1.0);
        let c1 = 1.70158_f64;
        let c3 = c1 + 1.0;
        let t = u - 1.0;
        let v = 1.0 + c3 * t * t * t + c1 * t * t;
        v.max(0.0) as f32
    } else {
        1.0
    };

    (opacity_mul, scale_mul)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnchorScreenTransform {
    pub screen_pos: Vec2,
    pub scale: f32,
    pub rotation_rad: f32,
    pub model_matrix: Mat4,
    pub depth: f32,
}

/// Logical reference viewport height used so framing, text, borders, and zoom look
/// 100% identical between the preview window (~640px tall) and 1080x1920 / 4K exports.
pub const REF_VIEWPORT_HEIGHT: f64 = 640.0;

/// Scale multiplier mapping logical reference pixels to actual render target pixels.
pub fn viewport_scale(height_px: f64) -> f64 {
    (height_px.max(1.0)) / REF_VIEWPORT_HEIGHT
}

/// World pixels per full Mercator globe at given zoom (logical reference resolution).
pub fn world_pixels(zoom: f64) -> f64 {
    256.0 * 2.0_f64.powf(zoom.max(0.0))
}

/// Convert `(lon, lat, height)` into right-handed local world coordinates centered at camera `(cam.lon, cam.lat)`.
/// Axes: `+X` east (screen right), `+Y` north (screen up when pitch=0, bearing=0), `+Z` up toward sky.
/// Note: callers that know the actual render height should multiply coordinates by `viewport_scale(height)`
/// via `lonlat_to_local_world_scaled` so preview and export match pixel-for-pixel.
pub fn lonlat_to_local_world(cam: &CameraState, lon: f64, lat: f64, height_px: f64) -> Vec3 {
    lonlat_to_local_world_scaled(cam, lon, lat, height_px, 1.0)
}

pub fn lonlat_to_local_world_scaled(
    cam: &CameraState,
    lon: f64,
    lat: f64,
    height_px: f64,
    res_scale: f64,
) -> Vec3 {
    let scale = world_pixels(cam.zoom) * res_scale;
    let (_, cy) = lonlat_to_mercator(cam.lon, cam.lat);
    let (_, py) = lonlat_to_mercator(lon, lat);
    let dx = (shortest_lon_delta(cam.lon, lon) / 360.0) * scale;
    let dy = (cy - py) * scale;
    Vec3::new(dx as f32, dy as f32, (height_px * res_scale) as f32)
}

/// Build view-projection matrix mapping right-handed local map world space `(east, north, up)` to clip space.
pub fn camera_view_proj(cam: &CameraState, width: f32, height: f32) -> Mat4 {
    let aspect = (width / height.max(1.0)).max(0.01);
    let fov_rad = (cam.fov as f32).clamp(15.0, 90.0).to_radians();
    let dist = (height * 0.5) / (fov_rad * 0.5).tan();

    let pitch_rad = (cam.pitch as f32).clamp(0.0, 75.0).to_radians();
    let bearing_rad = (cam.bearing as f32).to_radians();
    let roll_rad = (cam.roll as f32).to_radians();

    // Rotate camera around target origin `(0, 0, 0)`:
    // When pitch > 0, bearing = 0, camera tilts back toward south (-Y) looking north (+Y).
    let eye_local = Vec3::new(
        dist * pitch_rad.sin() * bearing_rad.sin(),
        -dist * pitch_rad.sin() * bearing_rad.cos(),
        dist * pitch_rad.cos(),
    );

    let forward = (-eye_local).normalize();
    // Base screen-up vector when pitch=0, bearing=0 is north `(0, 1, 0)`.
    let base_up = Vec3::new(bearing_rad.sin(), bearing_rad.cos(), 0.0);
    let right = forward.cross(base_up).normalize();
    let ortho_up = right.cross(forward).normalize();
    let up = if roll_rad.abs() > 1e-5 {
        (ortho_up * roll_rad.cos() + right * roll_rad.sin()).normalize()
    } else {
        ortho_up
    };

    let view = Mat4::look_at_rh(eye_local, Vec3::ZERO, up);
    let near = (dist * 0.05).max(1.0);
    let far = dist * 20.0;
    let proj = Mat4::perspective_rh(fov_rad, aspect, near, far);
    proj * view
}

/// Project a local world point to screen pixels `(0..width, 0..height)`. Returns `None` if clipped behind camera.
pub fn project_world_point(vp: Mat4, p: Vec3, width: f32, height: f32) -> Option<(Vec2, f32)> {
    let clip: Vec4 = vp * p.extend(1.0);
    if clip.w <= 0.001 || !clip.w.is_finite() {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    let sx = (ndc.x * 0.5 + 0.5) * width;
    let sy = (0.5 - ndc.y * 0.5) * height;
    Some((Vec2::new(sx, sy), ndc.z))
}

/// Project an anchored element onto screen space with its orientation mode.
pub fn project_anchor(
    cam: &CameraState,
    anchor: &Anchor,
    path_heading_rad: Option<f64>,
    width: f32,
    height: f32,
) -> Option<AnchorScreenTransform> {
    let vp = camera_view_proj(cam, width, height);
    let res_scale = viewport_scale(height as f64);
    let p = lonlat_to_local_world_scaled(cam, anchor.lon, anchor.lat, anchor.height, res_scale);
    let (screen_pos, depth) = project_world_point(vp, p, width, height)?;

    // Estimate perspective scale factor using 10-unit east offset (includes res_scale automatically).
    let scale = if let Some((px, _)) = project_world_point(vp, p + Vec3::X * 10.0, width, height) {
        (px.distance(screen_pos) / 10.0).clamp(0.15, 5.0)
    } else {
        1.0
    };

    let rotation_rad = match anchor.orientation {
        OrientationMode::Billboard => 0.0,
        OrientationMode::FlatOnMap => -(cam.bearing as f32).to_radians(),
        OrientationMode::FollowPath => {
            path_heading_rad.unwrap_or(0.0) as f32 - (cam.bearing as f32).to_radians()
        }
        OrientationMode::Standing3D => {
            let p_top = p + Vec3::Z * (64.0 * res_scale as f32);
            if let Some((p_top_screen, _)) = project_world_point(vp, p_top, width, height) {
                let v = p_top_screen - screen_pos;
                if v.length_squared() > 1e-4 && v.is_finite() {
                    // Measure angle relative to straight screen-up `(0, -1)` so standing layers
                    // lean naturally with 3D perspective and camera roll.
                    let angle = v.x.atan2(-v.y);
                    if angle.is_finite() {
                        angle
                    } else {
                        0.0
                    }
                } else {
                    0.0
                }
            } else {
                0.0
            }
        }
    };

    let model_matrix = Mat4::from_translation(p) * Mat4::from_rotation_z(rotation_rad);
    Some(AnchorScreenTransform {
        screen_pos,
        scale,
        rotation_rad,
        model_matrix,
        depth,
    })
}

/// Sample `[lon, lat]` and screen-plane heading (`atan2(dy, dx)`) along a polyline at `progress ∈ [0, 1]`.
pub fn sample_path_at(points: &[[f64; 2]], progress: f64) -> ([f64; 2], f64) {
    if points.is_empty() {
        return ([0.0, 0.0], 0.0);
    }
    if points.len() == 1 {
        return (points[0], 0.0);
    }

    let merc: Vec<(f64, f64)> = points
        .iter()
        .map(|p| lonlat_to_mercator(p[0], p[1]))
        .collect();
    let mut seg_lens = Vec::with_capacity(merc.len() - 1);
    let mut total = 0.0;
    for w in merc.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        seg_lens.push(d);
        total += d;
    }
    if total <= 1e-12 {
        return (points[0], 0.0);
    }

    let target = progress.clamp(0.0, 1.0) * total;
    let mut accum = 0.0;
    for (i, &len) in seg_lens.iter().enumerate() {
        if target <= accum + len || i == seg_lens.len() - 1 {
            let local_u = if len > 1e-12 {
                ((target - accum) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let a = points[i];
            let b = points[i + 1];
            let lon = a[0] + shortest_lon_delta(a[0], b[0]) * local_u;
            let lat = a[1] + (b[1] - a[1]) * local_u;
            let heading = (merc[i + 1].1 - merc[i].1).atan2(merc[i + 1].0 - merc[i].0);
            return ([lon, lat], heading);
        }
        accum += len;
    }
    (*points.last().unwrap(), 0.0)
}

fn resolve_path_anchor_pos(
    anchor: &Anchor,
    path_layer_id: Option<&str>,
    layers: &[Layer],
    t: f64,
) -> Anchor {
    let Some(pid) = path_layer_id else {
        return *anchor;
    };
    let Some(route_layer) = layers.iter().find(|l| l.id == pid) else {
        return *anchor;
    };
    if let LayerKind::Route { points, .. } = &route_layer.kind {
        let span = (route_layer.out_s - route_layer.in_s).max(1e-6);
        let prog = ((t - route_layer.in_s) / span).clamp(0.0, 1.0);
        let (pos, _) = sample_path_at(points, prog);
        return Anchor {
            lon: pos[0],
            lat: pos[1],
            ..*anchor
        };
    }
    *anchor
}

fn resolve_layer_local_anchor(layer: &Layer, layers: &[Layer], t: f64) -> Option<(Anchor, Anchor)> {
    let base = *layer.anchor()?;
    let mut eff = if let Some(k) = evaluate_layer_keyframe(&layer.keyframes, t) {
        Anchor {
            lon: k.lon,
            lat: k.lat,
            height: k.height,
            ..base
        }
    } else {
        base
    };
    if let LayerKind::Image { path_layer_id, .. } = &layer.kind {
        eff = resolve_path_anchor_pos(&eff, path_layer_id.as_deref(), layers, t);
    }
    Some((base, eff))
}

/// Resolve an anchored layer's animated world-space `Anchor` `(lon, lat, height)` at time `t`,
/// incorporating `LayerKeyframe`, `FollowPath` `path_layer_id` route sampling (for `Image` layers),
/// and cycle-safe recursive `parent_id` displacement (max depth 8).
pub fn resolve_layer_world_anchor(layer: &Layer, layers: &[Layer], t: f64) -> Option<Anchor> {
    let (_, mut eff) = resolve_layer_local_anchor(layer, layers, t)?;

    const MAX_DEPTH: usize = 8;
    let mut visited: Vec<&str> = Vec::with_capacity(MAX_DEPTH + 1);
    visited.push(layer.id.as_str());

    let mut total_dlon = 0.0_f64;
    let mut total_dlat = 0.0_f64;
    let mut total_dheight = 0.0_f64;
    let mut cur_parent_id = layer.parent_id.as_deref();

    for _ in 0..MAX_DEPTH {
        let Some(pid) = cur_parent_id else {
            break;
        };
        if visited.contains(&pid) {
            break;
        }
        let Some(parent) = layers.iter().find(|l| l.id == pid) else {
            break;
        };
        visited.push(parent.id.as_str());

        if let Some((base, parent_eff)) = resolve_layer_local_anchor(parent, layers, t) {
            total_dlon += shortest_lon_delta(base.lon, parent_eff.lon);
            total_dlat += parent_eff.lat - base.lat;
            total_dheight += parent_eff.height - base.height;
        }

        cur_parent_id = parent.parent_id.as_deref();
    }

    eff.lon = wrap_lon(eff.lon + total_dlon);
    eff.lat += total_dlat;
    eff.height += total_dheight;
    Some(eff)
}
