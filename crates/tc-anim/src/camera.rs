use crate::anchor::resolve_layer_world_anchor;
use crate::easing::eval_easing;
use tc_core::project::{CameraKeyframe, EasingKind, ProjectionMode, Scene};
use tc_geo::projection::{lonlat_to_mercator, shortest_lon_delta, wrap_lon, MAX_MERCATOR_LAT};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraState {
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    pub pitch: f64,
    pub bearing: f64,
    pub roll: f64,
    pub fov: f64,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            lon: 114.5,
            lat: 0.5,
            zoom: 4.5,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
        }
    }
}

pub fn shortest_angle_delta(from_deg: f64, to_deg: f64) -> f64 {
    let mut d = (to_deg - from_deg).rem_euclid(360.0);
    if d > 180.0 {
        d -= 360.0;
    }
    d
}

pub fn evaluate_camera(keyframes: &[CameraKeyframe], t: f64) -> CameraState {
    if keyframes.is_empty() {
        return CameraState::default();
    }
    let mut sorted: Vec<&CameraKeyframe> = keyframes.iter().collect();
    sorted.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));

    if t <= sorted[0].t || sorted.len() == 1 {
        return kf_to_state(sorted[0]);
    }
    let last = sorted[sorted.len() - 1];
    if t >= last.t {
        return kf_to_state(last);
    }

    let mut idx = 0;
    for i in 0..sorted.len() - 1 {
        if t >= sorted[i].t && t <= sorted[i + 1].t {
            idx = i;
            break;
        }
    }

    let a = sorted[idx];
    let b = sorted[idx + 1];
    let span = (b.t - a.t).max(1e-9);
    let raw_u = ((t - a.t) / span).clamp(0.0, 1.0);
    let u = eval_easing(a.ease, raw_u);

    let dlon = shortest_lon_delta(a.lon, b.lon);
    let lon = wrap_lon(a.lon + dlon * u);
    let lat = (a.lat + (b.lat - a.lat) * u).clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);

    let mut zoom = a.zoom + (b.zoom - a.zoom) * u;
    if matches!(a.ease, EasingKind::SmoothFlyTo) {
        let (_, ay) = lonlat_to_mercator(a.lon, a.lat);
        let (_, by) = lonlat_to_mercator(b.lon, b.lat);
        let dx = shortest_lon_delta(a.lon, b.lon).abs() / 360.0;
        let dy = (by - ay).abs();
        let dist = (dx * dx + dy * dy).sqrt();
        // Smooth cinematic pull-back arc on longer transitions
        let dip = (dist * 8.0).clamp(0.0, 3.0) * (std::f64::consts::PI * u).sin();
        zoom = (zoom - dip).max(1.0);
    }

    let pitch = (a.pitch + (b.pitch - a.pitch) * u).clamp(0.0, 75.0);
    let bearing = (a.bearing + shortest_angle_delta(a.bearing, b.bearing) * u).rem_euclid(360.0);
    let roll = a.roll + shortest_angle_delta(a.roll, b.roll) * u;
    let fov = (a.fov + (b.fov - a.fov) * u).clamp(15.0, 90.0);

    CameraState {
        lon,
        lat,
        zoom,
        pitch,
        bearing,
        roll,
        fov,
    }
}

fn kf_to_state(k: &CameraKeyframe) -> CameraState {
    CameraState {
        lon: wrap_lon(k.lon),
        lat: k.lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT),
        zoom: k.zoom.clamp(0.5, 20.0),
        pitch: k.pitch.clamp(0.0, 75.0),
        bearing: k.bearing.rem_euclid(360.0),
        roll: k.roll,
        fov: k.fov.clamp(15.0, 90.0),
    }
}

fn smoothstep01(x: f64) -> f64 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProjectionBlend {
    pub from: ProjectionMode,
    pub to: ProjectionMode,
    pub blend: f32,
}

impl ProjectionBlend {
    pub fn single(mode: ProjectionMode) -> Self {
        Self {
            from: mode,
            to: mode,
            blend: 0.0,
        }
    }

    pub fn dominant(self) -> ProjectionMode {
        if self.blend >= 0.5 {
            self.to
        } else {
            self.from
        }
    }

    pub fn is_blending(self) -> bool {
        self.from != self.to && self.blend > 1e-4 && self.blend < 1.0 - 1e-4
    }
}

/// Evaluate active projection mode and crossfade blend factor at `t` using sticky
/// carry-forward semantics across `keyframes` sorted by time.
pub fn evaluate_projection(
    keyframes: &[CameraKeyframe],
    default_projection: ProjectionMode,
    t: f64,
) -> ProjectionBlend {
    if keyframes.is_empty() {
        return ProjectionBlend::single(default_projection);
    }

    let mut sorted: Vec<&CameraKeyframe> = keyframes.iter().collect();
    sorted.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));

    let mut resolved = Vec::with_capacity(sorted.len());
    let mut cur = default_projection;
    for k in &sorted {
        if let Some(p) = k.projection {
            cur = p;
        }
        resolved.push(cur);
    }

    if t <= sorted[0].t || sorted.len() == 1 {
        return ProjectionBlend::single(resolved[0]);
    }
    let last_idx = sorted.len() - 1;
    if t >= sorted[last_idx].t {
        return ProjectionBlend::single(resolved[last_idx]);
    }

    let mut idx = 0;
    for i in 0..last_idx {
        if t >= sorted[i].t && t <= sorted[i + 1].t {
            idx = i;
            break;
        }
    }

    let a = sorted[idx];
    let b = sorted[idx + 1];
    let p_a = resolved[idx];
    let p_b = resolved[idx + 1];

    if p_a == p_b {
        return ProjectionBlend::single(p_a);
    }

    let blend_s = b.projection_blend_s.clamp(0.0, (b.t - a.t).max(0.0));
    if blend_s <= 1e-6 {
        return if t < b.t {
            ProjectionBlend::single(p_a)
        } else {
            ProjectionBlend::single(p_b)
        };
    }

    let start = b.t - blend_s;
    if t <= start {
        ProjectionBlend::single(p_a)
    } else if t >= b.t {
        ProjectionBlend::single(p_b)
    } else {
        let blend = smoothstep01((t - start) / blend_s) as f32;
        ProjectionBlend {
            from: p_a,
            to: p_b,
            blend,
        }
    }
}

/// Returns `true` if `scene.camera_fx` has active micro-drift or any shake window overlapping `[t0, t1]`.
pub fn camera_fx_active_in(scene: &Scene, t0: f64, t1: f64) -> bool {
    if scene.camera_fx.drift_amount > 1e-4 {
        return true;
    }
    scene.camera_fx.shakes.iter().any(|ev| {
        ev.intensity > 1e-4 && ev.duration_s > 1e-4 && t1 >= ev.t && t0 <= ev.t + ev.duration_s
    })
}

/// Apply deterministic zoom-scaled micro-drift (breathing) and decaying impact shake events.
pub fn apply_camera_motion_fx(mut cam: CameraState, scene: &Scene, t: f64) -> CameraState {
    let fx = &scene.camera_fx;
    let drift = fx.drift_amount.clamp(0.0, 1.0) as f64;
    let has_drift = drift > 1e-4;
    let has_shakes = !fx.shakes.is_empty();
    if !has_drift && !has_shakes {
        return cam;
    }

    let lon_scale = 0.6 / 2.0_f64.powf((cam.zoom - 2.0).max(0.0));
    if has_drift {
        let w = std::f64::consts::TAU * (fx.drift_speed.clamp(0.05, 5.0) as f64);
        cam.lon = wrap_lon(cam.lon + (t * w).sin() * 0.6 * drift * lon_scale);
        cam.lat = (cam.lat + (t * w * 0.73).cos() * 0.35 * drift * lon_scale)
            .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
        cam.roll += (t * w * 0.51).sin() * 0.35 * drift;
    }

    for ev in &fx.shakes {
        let intensity = ev.intensity.clamp(0.0, 2.0) as f64;
        if intensity <= 1e-4 || ev.duration_s <= 1e-4 {
            continue;
        }
        if t >= ev.t && t <= ev.t + ev.duration_s {
            let u = ((t - ev.t) / ev.duration_s.max(1e-4)).clamp(0.0, 1.0);
            let env = (1.0 - u).powi(2) * intensity;
            let nx = (t * 97.0).sin() + 0.5 * (t * 163.0).cos();
            let ny = (t * 113.0).cos() + 0.5 * (t * 179.0).sin();
            let nr = (t * 131.0).sin() + 0.4 * (t * 197.0).cos();
            cam.lon = wrap_lon(cam.lon + nx * 1.4 * env * lon_scale);
            cam.lat = (cam.lat + ny * 0.9 * env * lon_scale)
                .clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
            cam.roll += nr * 1.8 * env;
        }
    }

    cam
}

/// Evaluate the effective camera for `scene` at time `t`, including dynamic `Auto-Follow Target`
/// tracking with smoothstep blend-in and blend-out over the target layer's `[in_s, out_s]` span,
/// plus deterministic `camera_fx` micro-drift and impact shakes.
pub fn evaluate_scene_camera(scene: &Scene, t: f64) -> CameraState {
    let base = evaluate_camera(&scene.camera_keyframes, t);
    let followed = (|| {
        let target_id = scene.camera_follow_layer_id.as_ref()?;
        let layer = scene.layers.iter().find(|l| &l.id == target_id)?;
        if t < layer.in_s || t > layer.out_s {
            return None;
        }
        let target = resolve_layer_world_anchor(layer, &scene.layers, t)?;

        let span = layer.out_s - layer.in_s;
        let blend = span.min(0.4).min(span * 0.25);
        let w = if blend <= 1e-6 {
            1.0
        } else {
            let w_in = smoothstep01((t - layer.in_s) / blend);
            let w_out = smoothstep01((layer.out_s - t) / blend);
            w_in.min(w_out)
        };

        let lon = wrap_lon(base.lon + shortest_lon_delta(base.lon, target.lon) * w);
        let lat = (base.lat + (target.lat - base.lat) * w).clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
        Some(CameraState {
            lon,
            lat,
            ..base
        })
    })()
    .unwrap_or(base);

    apply_camera_motion_fx(followed, scene, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_camera_on_blank_scene_returns_valid_default_state() {
        let scene = Scene::blank("Blank");
        let cam = evaluate_camera(&scene.camera_keyframes, 3.5);
        assert_eq!(cam, CameraState::default());
        assert!(cam.lon.is_finite() && cam.lat.is_finite() && cam.zoom.is_finite());
        assert_eq!(evaluate_scene_camera(&scene, 3.5), CameraState::default());
    }
}
