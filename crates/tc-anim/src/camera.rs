use crate::easing::eval_easing;
use tc_core::project::{CameraKeyframe, EasingKind};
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
