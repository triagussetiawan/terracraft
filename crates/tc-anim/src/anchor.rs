use crate::camera::CameraState;
use glam::{DVec3, Mat4, Vec2, Vec3, Vec4};
use std::f64::consts::PI;
use tc_core::project::{
    Anchor, EntranceAnim, IdleAnim, Layer, LayerKeyframe, LayerKind, OrientationMode,
};
use tc_geo::projection::{
    lonlat_to_mercator, lonlat_to_sphere, shortest_lon_delta, wrap_lon, MAX_MERCATOR_LAT,
};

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

/// Pure motion modifier returned by `evaluate_layer_motion` for entrance & idle presets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerMotionMod {
    pub offset_px: [f32; 2],
    pub height_add_px: f64,
    pub char_frac: f32,
    pub tracking_add_px: f32,
    pub wipe_frac: f32,
    pub pulse_mul: f32,
    pub glow_boost: f32,
}

impl LayerMotionMod {
    pub const IDENTITY: Self = Self {
        offset_px: [0.0, 0.0],
        height_add_px: 0.0,
        char_frac: 1.0,
        tracking_add_px: 0.0,
        wipe_frac: 1.0,
        pulse_mul: 1.0,
        glow_boost: 0.0,
    };
}

#[inline]
fn ease_out_bounce(t: f64) -> f64 {
    const N1: f64 = 7.5625;
    const D1: f64 = 2.75;
    if t < 1.0 / D1 {
        N1 * t * t
    } else if t < 2.0 / D1 {
        let u = t - 1.5 / D1;
        N1 * u * u + 0.75
    } else if t < 2.5 / D1 {
        let u = t - 2.25 / D1;
        N1 * u * u + 0.9375
    } else {
        let u = t - 2.625 / D1;
        N1 * u * u + 0.984375
    }
}

/// Evaluates deterministic entrance & idle motion preset modifiers for a layer at `time_s`.
/// Returns exact `LayerMotionMod::IDENTITY` when both `entrance_anim` and `idle_anim` are `None`.
pub fn evaluate_layer_motion(layer: &Layer, time_s: f64, rs: f32) -> LayerMotionMod {
    if layer.entrance_anim == EntranceAnim::None && layer.idle_anim == IdleAnim::None {
        return LayerMotionMod::IDENTITY;
    }

    let mut m = LayerMotionMod::IDENTITY;
    let u = ((time_s - layer.in_s) / layer.anim_in_s.max(1e-4)).clamp(0.0, 1.0);
    let ease_out_cubic = 1.0 - (1.0 - u).powi(3);

    match layer.entrance_anim {
        EntranceAnim::None => {}
        EntranceAnim::Typewriter => {
            m.char_frac = u as f32;
        }
        EntranceAnim::SlideUp => {
            m.offset_px[1] += ((1.0 - ease_out_cubic) * 28.0) as f32 * rs;
        }
        EntranceAnim::SlideLeft => {
            m.offset_px[0] += ((1.0 - ease_out_cubic) * 36.0) as f32 * rs;
        }
        EntranceAnim::DropIn => {
            m.height_add_px += (1.0 - ease_out_bounce(u)) * 110.0;
        }
        EntranceAnim::WipeLeftToRight | EntranceAnim::WipeTopToBottom => {
            m.wipe_frac = ease_out_cubic as f32;
        }
        EntranceAnim::TrackingExpand => {
            m.tracking_add_px = ((1.0 - ease_out_cubic) * 8.0) as f32 * rs;
        }
    }

    let idle_phase = (time_s - layer.in_s).max(0.0)
        * layer.idle_speed.clamp(0.1, 8.0) as f64
        * std::f64::consts::TAU
        * 0.5;
    match layer.idle_anim {
        IdleAnim::None => {}
        IdleAnim::PulseGlow => {
            let wave = (0.5 + 0.5 * idle_phase.sin()) as f32;
            m.pulse_mul = 0.72 + 0.28 * wave;
            m.glow_boost = 4.0 + 4.0 * wave;
        }
        IdleAnim::Float => {
            m.height_add_px += idle_phase.sin() * 10.0;
        }
    }

    m
}

/// Returns a UTF-8 char-boundary-safe prefix of `text` scaled by `frac` in `[0.0, 1.0]`.
pub fn slice_typewriter_text(text: &str, frac: f32) -> &str {
    if frac >= 0.999 {
        return text;
    }
    if frac <= 0.0 || text.is_empty() {
        return "";
    }
    let total = text.chars().count();
    let keep = ((total as f32) * frac.clamp(0.0, 1.0)).round() as usize;
    if keep == 0 {
        return "";
    }
    if keep >= total {
        return text;
    }
    let byte_idx = text
        .char_indices()
        .nth(keep)
        .map(|(idx, _)| idx)
        .unwrap_or(text.len());
    &text[..byte_idx]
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

#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Pure-`f64` camera on a unit sphere (`R = 1.0`, right-handed ECEF) matching `CameraState`
/// semantics across space/globe zoom (`z <= 3.0`, balloon-free) and regional/city zoom
/// (`z >= 6.0`, scale-matched to Flat Mercator).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlobeCamera {
    pub target: DVec3,
    pub eye: DVec3,
    pub forward: DVec3,
    pub right: DVec3,
    pub up: DVec3,
    pub tan_half_x: f64,
    pub tan_half_y: f64,
    pub width: f64,
    pub height: f64,
    pub span_rad: f64,
    pub dist: f64,
    pub effective_cos_lat: f64,
}

impl GlobeCamera {
    pub fn from_camera(cam: &CameraState, width: f64, height: f64) -> Self {
        let w = width.max(1.0);
        let h = height.max(1.0);
        let aspect = (w / h).max(0.01);
        let lat_c = cam.lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
        let target = DVec3::from_array(lonlat_to_sphere(cam.lon, lat_c));
        let normal = target;
        let east = DVec3::Z.cross(normal).normalize();
        let north = normal.cross(east).normalize();

        let cos_lat = lat_c.to_radians().cos().max(0.15);
        let lat_blend = smoothstep(3.0, 6.0, cam.zoom);
        let effective_cos_lat = 1.0 + (cos_lat - 1.0) * lat_blend;
        let span_rad = 2.0 * PI * effective_cos_lat * (REF_VIEWPORT_HEIGHT / world_pixels(cam.zoom));
        let fov_rad = cam.fov.clamp(15.0, 90.0).to_radians();
        let tan_half_y = (fov_rad * 0.5).tan();
        let tan_half_x = tan_half_y * aspect;
        let dist = (span_rad * 0.5) / tan_half_y;

        let pitch_rad = cam.pitch.clamp(0.0, 75.0).to_radians();
        let bearing_rad = cam.bearing.to_radians();
        let roll_rad = cam.roll.to_radians();

        let eye_local = east * (dist * pitch_rad.sin() * bearing_rad.sin())
            + north * (-dist * pitch_rad.sin() * bearing_rad.cos())
            + normal * (dist * pitch_rad.cos());
        let eye = target + eye_local;
        let forward = (target - eye).normalize();
        let base_up = east * bearing_rad.sin() + north * bearing_rad.cos();
        let base_right = forward.cross(base_up).normalize();
        let ortho_up = base_right.cross(forward).normalize();
        let rolled_up = if roll_rad.abs() > 1e-6 {
            (ortho_up * roll_rad.cos() + base_right * roll_rad.sin()).normalize()
        } else {
            ortho_up
        };
        let right = forward.cross(rolled_up).normalize();
        let up = right.cross(forward).normalize();

        Self {
            target,
            eye,
            forward,
            right,
            up,
            tan_half_x,
            tan_half_y,
            width: w,
            height: h,
            span_rad,
            dist,
            effective_cos_lat,
        }
    }

    /// Exact `f64` unit ray direction for NDC `(ndc_x, ndc_y)` in `[-1, 1]^2` (`+Y` up).
    #[inline]
    pub fn ray_dir(&self, ndc_x: f64, ndc_y: f64) -> DVec3 {
        (self.forward
            + self.right * (ndc_x * self.tan_half_x)
            + self.up * (ndc_y * self.tan_half_y))
            .normalize()
    }

    /// Analytic ray-sphere intersection with the unit sphere (`R = 1.0`).
    #[inline]
    pub fn intersect_sphere(&self, ndc_x: f64, ndc_y: f64) -> Option<DVec3> {
        self.intersect_dir(self.ray_dir(ndc_x, ndc_y))
    }

    /// Analytic ray-sphere intersection for a unit ray direction `dir`.
    #[inline]
    pub fn intersect_dir(&self, dir: DVec3) -> Option<DVec3> {
        let b = self.eye.dot(dir);
        let c = self.eye.length_squared() - 1.0;
        let disc = b * b - c;
        if disc < 0.0 {
            return None;
        }
        let t = -b - disc.sqrt();
        if t > 0.0 && t.is_finite() {
            Some(self.eye + dir * t)
        } else {
            None
        }
    }

    /// Closest distance from a ray to the origin when pointing toward the front hemisphere.
    #[inline]
    pub fn ray_miss_closest_dist_dir(&self, dir: DVec3) -> Option<f64> {
        let proj = -self.eye.dot(dir);
        if proj <= 0.0 {
            return None;
        }
        let closest = self.eye + dir * proj;
        Some(closest.length())
    }

    /// Closest distance from NDC ray to origin for outer atmosphere halo calculation.
    #[inline]
    pub fn ray_miss_closest_dist(&self, ndc_x: f64, ndc_y: f64) -> Option<f64> {
        self.ray_miss_closest_dist_dir(self.ray_dir(ndc_x, ndc_y))
    }

    /// Convert logical `Anchor.height` pixels to unit-sphere radial elevation.
    #[inline]
    pub fn height_px_to_sphere(&self, height_px: f64) -> f64 {
        height_px * (self.span_rad / REF_VIEWPORT_HEIGHT)
    }

    /// Exact horizon/occluder visibility check against the unit sphere (`R = 1.0`).
    #[inline]
    pub fn is_point_visible(&self, p: DVec3) -> bool {
        let d = p - self.eye;
        if d.dot(self.forward) <= 0.0 {
            return false;
        }
        let dd = d.length_squared();
        if dd <= 1e-18 {
            return false;
        }
        let t = (-self.eye.dot(d) / dd).clamp(0.0, 1.0);
        let closest = self.eye + d * t;
        const OCCLUDER_R_SQ: f64 = (1.0 - 1e-5) * (1.0 - 1e-5);
        closest.length_squared() >= OCCLUDER_R_SQ
    }

    /// Convert `(lon, lat, height_px)` to ECEF world position.
    #[inline]
    pub fn lonlat_to_world(&self, lon: f64, lat: f64, height_px: f64) -> DVec3 {
        let surface = DVec3::from_array(lonlat_to_sphere(lon, lat));
        let elev = self.height_px_to_sphere(height_px);
        surface * (1.0 + elev)
    }

    /// Cosine of angle between local outward surface normal and camera view vector (`0..=1`).
    #[inline]
    pub fn surface_ndotv(&self, p: DVec3) -> f64 {
        let n = p.normalize_or_zero();
        let v = (self.eye - p).normalize_or_zero();
        n.dot(v).clamp(0.0, 1.0)
    }

    /// Project an ECEF point without horizon culling (used internally for clipping/tangents).
    #[inline]
    pub fn project_world_unchecked(&self, p: DVec3) -> Option<(Vec2, f32)> {
        let v = p - self.eye;
        let vz = v.dot(self.forward);
        if vz <= 1e-7 || !vz.is_finite() {
            return None;
        }
        let vx = v.dot(self.right);
        let vy = v.dot(self.up);
        let ndc_x = vx / (vz * self.tan_half_x);
        let ndc_y = vy / (vz * self.tan_half_y);
        if !ndc_x.is_finite() || !ndc_y.is_finite() {
            return None;
        }
        let sx = (ndc_x * 0.5 + 0.5) * self.width;
        let sy = (0.5 - ndc_y * 0.5) * self.height;
        let depth = (vz / (self.dist * 20.0).max(1.0)).clamp(0.0, 1.0);
        Some((Vec2::new(sx as f32, sy as f32), depth as f32))
    }

    /// Project an ECEF point onto screen pixels `(0..width, 0..height)` if not occluded by the globe.
    #[inline]
    pub fn project_world(&self, p: DVec3) -> Option<(Vec2, f32)> {
        if !self.is_point_visible(p) {
            return None;
        }
        self.project_world_unchecked(p)
    }

    /// Project `(lon, lat, height_px)` onto screen pixels if visible on the front hemisphere.
    #[inline]
    pub fn project_lonlat(&self, lon: f64, lat: f64, height_px: f64) -> Option<(Vec2, f32)> {
        self.project_world(self.lonlat_to_world(lon, lat, height_px))
    }
}

/// Project an anchored element onto screen space using the 3D `GlobeCamera`.
pub fn project_anchor_globe(
    cam: &CameraState,
    anchor: &Anchor,
    path_heading_rad: Option<f64>,
    width: f32,
    height: f32,
) -> Option<AnchorScreenTransform> {
    let gc = GlobeCamera::from_camera(cam, width as f64, height as f64);
    project_anchor_with_globe(&gc, anchor, path_heading_rad)
}

/// Variant taking a prebuilt `GlobeCamera` for batch rendering/hit-testing.
pub fn project_anchor_with_globe(
    gc: &GlobeCamera,
    anchor: &Anchor,
    path_heading_rad: Option<f64>,
) -> Option<AnchorScreenTransform> {
    let surface = DVec3::from_array(lonlat_to_sphere(anchor.lon, anchor.lat));
    let elev = gc.height_px_to_sphere(anchor.height);
    let p = surface * (1.0 + elev);
    let (screen_pos, depth) = gc.project_world(p)?;

    let mut east = DVec3::Z.cross(surface);
    if east.length_squared() < 1e-10 {
        east = DVec3::X;
    } else {
        east = east.normalize();
    }
    let north = surface.cross(east).normalize();

    // Step by 10 actual screen-equivalent sphere units so `scale ≈ 1.0` at center across all resolutions.
    let eps = (gc.span_rad / gc.height) * 10.0;
    let scale = if let Some((px, _)) = gc.project_world_unchecked(p + east * eps) {
        (px.distance(screen_pos) / 10.0).clamp(0.15, 5.0)
    } else {
        1.0
    };

    let rotation_rad = match anchor.orientation {
        OrientationMode::Billboard => 0.0,
        OrientationMode::FlatOnMap => {
            if let Some((pn, _)) = gc.project_world_unchecked(p + north * eps) {
                let v = pn - screen_pos;
                if v.length_squared() > 1e-4 && v.is_finite() {
                    v.x.atan2(-v.y)
                } else {
                    0.0
                }
            } else {
                0.0
            }
        }
        OrientationMode::FollowPath => {
            let h = path_heading_rad.unwrap_or(0.0);
            let dir = east * h.cos() - north * h.sin();
            if let Some((pt, _)) = gc.project_world_unchecked(p + dir * eps) {
                let v = pt - screen_pos;
                if v.length_squared() > 1e-4 && v.is_finite() {
                    v.y.atan2(v.x)
                } else {
                    0.0
                }
            } else {
                0.0
            }
        }
        OrientationMode::Standing3D => {
            if let Some((pt, _)) = gc.project_world_unchecked(p + surface * (eps * 4.0)) {
                let v = pt - screen_pos;
                if v.length_squared() > 1e-4 && v.is_finite() {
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

    let model_matrix = Mat4::from_translation(p.as_vec3()) * Mat4::from_rotation_z(rotation_rad);
    Some(AnchorScreenTransform {
        screen_pos,
        scale,
        rotation_rad,
        model_matrix,
        depth,
    })
}

#[cfg(test)]
mod globe_tests {
    use super::*;

    #[test]
    fn globe_camera_projects_center_culls_antipode_keeps_elevated_horizon_and_handles_high_zoom() {
        let cam = CameraState {
            lon: 114.5,
            lat: -2.0,
            zoom: 2.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
        };
        let gc = GlobeCamera::from_camera(&cam, 800.0, 600.0);

        // Center point lands at (w/2, h/2).
        let (center_sp, _) = gc.project_lonlat(cam.lon, cam.lat, 0.0).expect("center visible");
        assert!((center_sp.x - 400.0).abs() < 0.5, "center x={}", center_sp.x);
        assert!((center_sp.y - 300.0).abs() < 0.5, "center y={}", center_sp.y);

        // Antipodal point is culled.
        let anti = gc.project_lonlat(cam.lon + 180.0, -cam.lat, 0.0);
        assert!(anti.is_none(), "antipode must be culled");

        // Elevated point slightly past the horizon remains visible.
        let cos_horizon = (1.0 / gc.eye.length()).clamp(-1.0, 1.0);
        let horizon_deg = cos_horizon.acos().to_degrees();
        let test_lat_surface = cam.lat + horizon_deg + 1.5;
        assert!(
            gc.project_lonlat(cam.lon, test_lat_surface, 0.0).is_none(),
            "surface point just past horizon should be culled"
        );
        assert!(
            gc.project_lonlat(cam.lon, test_lat_surface, 120.0).is_some(),
            "elevated point just past horizon should remain visible"
        );

        // High zoom (z = 16) stays finite and lands accurately at center.
        let hi_cam = CameraState { zoom: 16.0, ..cam };
        let hi_gc = GlobeCamera::from_camera(&hi_cam, 1080.0, 1920.0);
        let (hi_sp, hi_d) = hi_gc
            .project_lonlat(hi_cam.lon, hi_cam.lat, 0.0)
            .expect("high zoom center visible");
        assert!(hi_sp.x.is_finite() && hi_sp.y.is_finite() && hi_d.is_finite());
        assert!((hi_sp.x - 540.0).abs() < 0.5);
        assert!((hi_sp.y - 960.0).abs() < 0.5);
    }
}
