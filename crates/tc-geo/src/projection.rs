use crate::formats::{GeoFeature, GeoGeometry};
use std::f64::consts::PI;

pub const MAX_MERCATOR_LAT: f64 = 85.05112878;

/// Wrap longitude into `[-180.0, 180.0)`.
pub fn wrap_lon(lon: f64) -> f64 {
    if !lon.is_finite() {
        return 0.0;
    }
    ((lon + 180.0).rem_euclid(360.0)) - 180.0
}

/// Shortest angular delta from `from_lon` to `to_lon` in `[-180.0, 180.0]`.
pub fn shortest_lon_delta(from_lon: f64, to_lon: f64) -> f64 {
    let mut d = wrap_lon(to_lon) - wrap_lon(from_lon);
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    d
}

/// Convert `(lon, lat)` degrees to normalized Web Mercator `(mx, my)` in `[0.0, 1.0]`.
pub fn lonlat_to_mercator(lon: f64, lat: f64) -> (f64, f64) {
    let lon_w = wrap_lon(lon);
    let lat_c = if lat.is_finite() {
        lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)
    } else {
        0.0
    };
    let mx = (lon_w + 180.0) / 360.0;
    let sin_lat = (lat_c * PI / 180.0).sin().clamp(-0.999999999, 0.999999999);
    let my = 0.5 - ((1.0 + sin_lat) / (1.0 - sin_lat)).ln() / (4.0 * PI);
    (mx, my.clamp(0.0, 1.0))
}

/// Convert normalized Web Mercator `(mx, my)` in `[0.0, 1.0]` back to `(lon, lat)` degrees.
pub fn mercator_to_lonlat(mx: f64, my: f64) -> (f64, f64) {
    let lon = wrap_lon(mx * 360.0 - 180.0);
    let y = (0.5 - my.clamp(0.0, 1.0)) * 2.0 * PI;
    let lat = (2.0 * y.exp().atan() - PI / 2.0) * (180.0 / PI);
    (lon, lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT))
}

/// Compute `[min_lon, min_lat, max_lon, max_lat]` across features.
pub fn compute_bbox(features: &[GeoFeature]) -> Option<[f64; 4]> {
    let mut min_lon = f64::INFINITY;
    let mut min_lat = f64::INFINITY;
    let mut max_lon = f64::NEG_INFINITY;
    let mut max_lat = f64::NEG_INFINITY;
    let mut found = false;

    let mut visit = |lon: f64, lat: f64| {
        if lon.is_finite() && lat.is_finite() {
            min_lon = min_lon.min(lon);
            min_lat = min_lat.min(lat);
            max_lon = max_lon.max(lon);
            max_lat = max_lat.max(lat);
            found = true;
        }
    };

    for f in features {
        match &f.geometry {
            GeoGeometry::Point(p) => visit(p[0], p[1]),
            GeoGeometry::LineString(pts) => {
                for p in pts {
                    visit(p[0], p[1]);
                }
            }
            GeoGeometry::Polygon(rings) => {
                for ring in rings {
                    for p in ring {
                        visit(p[0], p[1]);
                    }
                }
            }
        }
    }

    if found {
        Some([min_lon, min_lat, max_lon, max_lat])
    } else {
        None
    }
}
