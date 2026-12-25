use std::path::PathBuf;
use tc_geo::formats::{import_geo_file, merge_or_longest_linestring, GeoGeometry};
use tc_geo::projection::{
    compute_bbox, lonlat_to_mercator, mercator_to_lonlat, shortest_lon_delta, MAX_MERCATOR_LAT,
};
use tc_geo::simplify::simplify_polyline;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join(name)
}

#[test]
fn mercator_roundtrip_and_pole_clamp() {
    let (mx, my) = lonlat_to_mercator(114.5, 1.4);
    let (lon, lat) = mercator_to_lonlat(mx, my);
    assert!((lon - 114.5).abs() < 1e-9);
    assert!((lat - 1.4).abs() < 1e-9);

    let (_, north_y) = lonlat_to_mercator(0.0, 90.0);
    let (_, south_y) = lonlat_to_mercator(0.0, -90.0);
    assert!(north_y.is_finite() && south_y.is_finite());
    let (_, clamped_n) = mercator_to_lonlat(0.5, north_y);
    let (_, clamped_s) = mercator_to_lonlat(0.5, south_y);
    assert!((clamped_n - MAX_MERCATOR_LAT).abs() < 1e-6);
    assert!((clamped_s + MAX_MERCATOR_LAT).abs() < 1e-6);
}

#[test]
fn shortest_lon_delta_crosses_antimeridian() {
    assert!((shortest_lon_delta(179.0, -179.0) - 2.0).abs() < 1e-9);
    assert!((shortest_lon_delta(-179.0, 179.0) - (-2.0)).abs() < 1e-9);
    assert!((shortest_lon_delta(10.0, 20.0) - 10.0).abs() < 1e-9);
}

#[test]
fn import_geojson_kml_gpx_csv_valid() {
    let gj = import_geo_file(&fixture("sample.geojson")).expect("geojson");
    assert_eq!(gj.features.len(), 2);
    assert!(gj.warnings.is_empty());
    assert!(matches!(gj.features[0].geometry, GeoGeometry::Polygon(_)));
    assert!(matches!(gj.features[1].geometry, GeoGeometry::LineString(_)));

    let bbox = compute_bbox(&gj.features).expect("bbox");
    assert!((bbox[0] - 106.8).abs() < 1e-6);
    assert!((bbox[3] - 4.5).abs() < 1e-6);

    let kml = import_geo_file(&fixture("sample.kml")).expect("kml");
    assert_eq!(kml.features.len(), 2);
    assert!(matches!(kml.features[0].geometry, GeoGeometry::Point(_)));
    assert!(matches!(kml.features[1].geometry, GeoGeometry::LineString(_)));

    let gpx = import_geo_file(&fixture("sample.gpx")).expect("gpx");
    assert_eq!(gpx.features.len(), 1);
    assert!(matches!(gpx.features[0].geometry, GeoGeometry::LineString(ref pts) if pts.len() == 3));
}

#[test]
fn import_malformed_inputs_skip_bad_rows_with_warnings() {
    let bad = import_geo_file(&fixture("bad.geojson")).expect("bad geojson should not panic");
    assert_eq!(bad.features.len(), 1);
    assert!(bad.warnings.len() >= 2);

    let csv = import_geo_file(&fixture("sample.csv")).expect("csv should skip bad row");
    assert_eq!(csv.features.len(), 2);
    assert_eq!(csv.warnings.len(), 1);
}

#[test]
fn simplify_polyline_reduces_collinear_points() {
    let line: Vec<[f64; 2]> = (0..100).map(|i| [i as f64 * 0.1, 1.0]).collect();
    let simplified = simplify_polyline(&line, 0.001);
    assert_eq!(simplified.len(), 2);
    assert_eq!(simplified[0], line[0]);
    assert_eq!(simplified[1], *line.last().unwrap());

    let curved = vec![[0.0, 0.0], [1.0, 2.0], [2.0, 0.0], [3.0, 2.0], [4.0, 0.0]];
    let kept = simplify_polyline(&curved, 0.1);
    assert_eq!(kept.len(), 5);
}

#[test]
fn merge_or_longest_linestring_stitches_contiguous_and_drops_short_tributary() {
    // Mainstem split into 3 segments (one reversed, tiny endpoint gap < 1e-4 deg) + short tributary
    let lines = vec![
        vec![[31.0, 30.0], [31.0, 26.0], [32.0, 22.0]], // north (reversed relative to south->north)
        vec![[32.5, 16.0], [32.5, 18.0]],               // disconnected short tributary
        vec![[32.0, 12.0], [32.0, 17.0]],               // south
        vec![[32.0, 17.00005], [32.0, 22.0]],           // middle (within 1e-4 deg of both)
    ];

    let merged = merge_or_longest_linestring(lines);
    assert!(merged.len() >= 5, "expected stitched mainstem, got {:?}", merged);
    // Spans full latitude from 12.0 to 30.0 (or 30.0 to 12.0)
    let first_lat = merged.first().unwrap()[1];
    let last_lat = merged.last().unwrap()[1];
    assert!(
        (first_lat - last_lat).abs() >= 17.9,
        "expected full stitched span, got {first_lat}..{last_lat}"
    );
    // Must not contain the disconnected tributary vertex
    assert!(
        !merged.iter().any(|p| (p[0] - 32.5).abs() < 1e-6),
        "short disconnected tributary must be discarded"
    );
}
