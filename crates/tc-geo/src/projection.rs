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

/// Convert `(lon, lat)` in degrees to a right-handed ECEF unit-sphere vector `[x, y, z]`.
pub fn lonlat_to_sphere(lon: f64, lat: f64) -> [f64; 3] {
    let lon_r = wrap_lon(lon).to_radians();
    let lat_c = if lat.is_finite() {
        lat.clamp(-90.0, 90.0)
    } else {
        0.0
    };
    let lat_r = lat_c.to_radians();
    let cos_lat = lat_r.cos();
    [cos_lat * lon_r.cos(), cos_lat * lon_r.sin(), lat_r.sin()]
}

/// Convert a right-handed ECEF vector `[x, y, z]` back to `(lon, lat)` in degrees.
pub fn sphere_to_lonlat(p: [f64; 3]) -> (f64, f64) {
    let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
    if len <= 1e-15 || !len.is_finite() {
        return (0.0, 0.0);
    }
    let nx = p[0] / len;
    let ny = p[1] / len;
    let nz = (p[2] / len).clamp(-1.0, 1.0);
    let lon = wrap_lon(ny.atan2(nx).to_degrees());
    let lat = nz.asin().to_degrees();
    (lon, lat)
}

/// Subdivide a segment between `[lon, lat]` endpoints along the great circle (slerp)
/// so segments hug the unit sphere smoothly with angular step at most `max_step_deg`.
pub fn subdivide_geodesic_segment(a: [f64; 2], b: [f64; 2], max_step_deg: f64) -> Vec<[f64; 2]> {
    let pa = lonlat_to_sphere(a[0], a[1]);
    let pb = lonlat_to_sphere(b[0], b[1]);
    let dot = (pa[0] * pb[0] + pa[1] * pb[1] + pa[2] * pb[2]).clamp(-1.0, 1.0);
    let omega = dot.acos();
    let step_deg = max_step_deg.max(0.1);
    let angular_deg = omega.to_degrees();
    if angular_deg <= step_deg || omega < 1e-12 {
        return vec![a, b];
    }

    let steps = (angular_deg / step_deg).ceil() as usize;
    let sin_omega = omega.sin();
    let mut out = Vec::with_capacity(steps + 1);
    out.push(a);

    if sin_omega.abs() < 1e-9 {
        // Near-antipodal fallback: linear lerp through perpendicular offset to avoid NaN.
        let (dlon, dlat) = (shortest_lon_delta(a[0], b[0]), b[1] - a[1]);
        for i in 1..steps {
            let u = i as f64 / steps as f64;
            out.push([wrap_lon(a[0] + dlon * u), (a[1] + dlat * u).clamp(-90.0, 90.0)]);
        }
    } else {
        for i in 1..steps {
            let u = i as f64 / steps as f64;
            let s0 = ((1.0 - u) * omega).sin() / sin_omega;
            let s1 = (u * omega).sin() / sin_omega;
            let p = [
                pa[0] * s0 + pb[0] * s1,
                pa[1] * s0 + pb[1] * s1,
                pa[2] * s0 + pb[2] * s1,
            ];
            let (lon, lat) = sphere_to_lonlat(p);
            out.push([lon, lat]);
        }
    }

    out.push(b);
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lonlat_sphere_roundtrip_and_geodesic_subdivision() {
        let cases = [
            (0.0, 0.0),
            (114.5, -6.2),
            (-179.9, 45.0),
            (179.9, -45.0),
            (12.345, 85.05112878),
            (-120.0, -89.5),
            (0.0, 90.0),
            (0.0, -90.0),
        ];
        for (lon, lat) in cases {
            let p = lonlat_to_sphere(lon, lat);
            let len = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!((len - 1.0).abs() < 1e-12, "unit length for ({lon}, {lat})");
            let (rlon, rlat) = sphere_to_lonlat(p);
            assert!((rlat - lat).abs() < 1e-9, "lat mismatch: {lat} vs {rlat}");
            if lat.abs() < 89.99 {
                let dlon = shortest_lon_delta(lon, rlon).abs();
                assert!(dlon < 1e-9, "lon mismatch: {lon} vs {rlon}");
            }
        }

        // Great circle from (0, 45) to (90, 45) curves north of lat 45.
        let pts = subdivide_geodesic_segment([0.0, 45.0], [90.0, 45.0], 2.0);
        assert!(pts.len() >= 30);
        assert!((pts[0][0] - 0.0).abs() < 1e-9);
        assert!((pts.last().unwrap()[0] - 90.0).abs() < 1e-9);
        let mid = pts[pts.len() / 2];
        assert!(mid[1] > 50.0, "expected geodesic midpoint north of 45°, got {}", mid[1]);

        // Antimeridian crossing stays short (~20°), not going through 0°.
        let anti = subdivide_geodesic_segment([170.0, 0.0], [-170.0, 0.0], 2.0);
        assert!(anti.len() >= 10);
        for p in &anti {
            assert!(p[0].abs() >= 169.9, "expected antimeridian path, got lon {}", p[0]);
        }
    }
}
