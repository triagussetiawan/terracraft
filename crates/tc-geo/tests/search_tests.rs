use std::fs;
use std::time::{Duration, Instant};
use tc_geo::formats::GeoGeometry;
use tc_geo::search::{
    find_natural_earth_boundary, is_water_query, normalize_physical_query, RateLimiter,
    SearchClient, SearchResult,
};

#[test]
fn parse_photon_sample_extracts_lon_lat_bbox_name() {
    let json = r#"{
      "type": "FeatureCollection",
      "features": [{
        "type": "Feature",
        "geometry": { "type": "Point", "coordinates": [114.5, 0.5] },
        "properties": {
          "name": "Kalimantan",
          "country": "Indonesia",
          "osm_value": "island",
          "osm_id": 12345,
          "extent": [108.8, 7.0, 119.0, -4.2]
        }
      }]
    }"#;

    let res = SearchClient::parse_photon_json(json).expect("parse photon");
    assert_eq!(res.len(), 1);
    let r = &res[0];
    assert!(r.display_name.contains("Kalimantan"));
    assert!((r.lon - 114.5).abs() < 1e-9);
    assert!((r.lat - 0.5).abs() < 1e-9);
    assert_eq!(r.bbox, Some([108.8, -4.2, 119.0, 7.0]));
    assert_eq!(r.category, "island");
    assert_eq!(r.osm_id.as_deref(), Some("12345"));
}

#[test]
fn parse_nominatim_sample_parses_string_coords_and_bbox() {
    let json = r#"[{
      "display_name": "Jakarta, Indonesia",
      "lat": "-6.1753942",
      "lon": "106.8271830",
      "boundingbox": ["-6.3744", "-6.0886", "106.6862", "106.9728"],
      "type": "administrative",
      "osm_id": 6362934
    }]"#;

    let res = SearchClient::parse_nominatim_json(json).expect("parse nominatim");
    assert_eq!(res.len(), 1);
    let r = &res[0];
    assert_eq!(r.display_name, "Jakarta, Indonesia");
    assert!((r.lon - 106.827183).abs() < 1e-6);
    assert!((r.lat - (-6.1753942)).abs() < 1e-6);
    assert_eq!(r.bbox, Some([106.6862, -6.3744, 106.9728, -6.0886]));
}

#[test]
fn search_cache_hit_avoids_network_for_identical_query() {
    let dir = tempfile::tempdir().expect("tempdir");
    let client = SearchClient::new(dir.path().to_path_buf());
    let sample = vec![SearchResult {
        display_name: "Selat Gibraltar".into(),
        lon: -5.6,
        lat: 35.98,
        bbox: Some([-5.9, 35.8, -5.2, 36.1]),
        category: "strait".into(),
        osm_id: None,
    }];
    client.write_search_cache("Selat Gibraltar", &sample);
    let loaded = client
        .read_search_cache("  selat gibraltar ")
        .expect("cache hit");
    assert_eq!(loaded, sample);
}

#[tokio::test]
async fn rate_limiter_spaces_consecutive_calls() {
    let limiter = RateLimiter::new(Duration::from_millis(80));
    let start = Instant::now();
    limiter.acquire().await;
    limiter.acquire().await;
    assert!(start.elapsed() >= Duration::from_millis(75));
}

#[test]
fn normalize_physical_query_handles_indonesian_and_english_aliases() {
    let malaka = normalize_physical_query("Selat Malaka");
    assert!(malaka.contains(&"strait of malacca".to_string()), "got {malaka:?}");

    let jawa = normalize_physical_query("Laut Jawa");
    assert!(jawa.contains(&"java sea".to_string()), "got {jawa:?}");

    let lcs = normalize_physical_query("Laut Cina Selatan");
    assert!(lcs.contains(&"south china sea".to_string()), "got {lcs:?}");

    let hindia = normalize_physical_query("Samudra Hindia");
    assert!(hindia.contains(&"indian ocean".to_string()), "got {hindia:?}");

    let pasifik = normalize_physical_query("Samudra Pasifik");
    assert!(pasifik.contains(&"pacific ocean".to_string()), "got {pasifik:?}");

    let nil = normalize_physical_query("Sungai Nil");
    assert!(nil.contains(&"nil".to_string()), "got {nil:?}");
    assert!(nil.contains(&"nile".to_string()), "got {nil:?}");

    let toba = normalize_physical_query("Danau Toba");
    assert!(toba.contains(&"toba".to_string()), "got {toba:?}");

    let nile_en = normalize_physical_query("Nile River");
    assert!(nile_en.contains(&"nile".to_string()), "got {nile_en:?}");

    let lake_en = normalize_physical_query("Lake Toba");
    assert!(lake_en.contains(&"toba".to_string()), "got {lake_en:?}");

    assert!(is_water_query("Strait of Malacca"));
    assert!(is_water_query("Selat Malaka"));
    assert!(is_water_query("Nile River"));
    assert!(is_water_query("Danau Toba"));
    assert!(!is_water_query("Indonesia"));
    assert!(!is_water_query("Seattle"));
    assert!(!is_water_query("Bayern"));
}

#[test]
fn local_natural_earth_physical_marine_and_river_lookup() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ne_dir = dir.path().join("natural_earth");
    fs::create_dir_all(&ne_dir).expect("create natural_earth dir");

    // Seed an admin_1 province "Malacca" to ensure water query does not falsely match province
    let admin1 = r#"{
      "type": "FeatureCollection",
      "features": [{
        "type": "Feature",
        "properties": { "name": "Malacca" },
        "geometry": {
          "type": "Polygon",
          "coordinates": [[[102.0, 2.0], [102.5, 2.0], [102.5, 2.5], [102.0, 2.5], [102.0, 2.0]]]
        }
      }]
    }"#;
    fs::write(ne_dir.join("ne_10m_admin_1_states_provinces.geojson"), admin1).unwrap();

    // Synthetic marine dataset containing Strait of Malacca
    let marine = r#"{
      "type": "FeatureCollection",
      "features": [{
        "type": "Feature",
        "properties": { "name": "Strait of Malacca", "name_en": "Strait of Malacca" },
        "geometry": {
          "type": "Polygon",
          "coordinates": [[[98.0, 5.5], [103.5, 1.2], [103.0, 0.8], [97.5, 5.0], [98.0, 5.5]]]
        }
      }]
    }"#;
    fs::write(ne_dir.join("ne_10m_geography_marine_polys.geojson"), marine).unwrap();

    // Synthetic river dataset with MultiLineString + short disconnected tributary
    let rivers = r#"{
      "type": "FeatureCollection",
      "features": [{
        "type": "Feature",
        "properties": { "name": "Nile", "name_en": "Nile" },
        "geometry": {
          "type": "MultiLineString",
          "coordinates": [
            [[32.5, 15.0], [32.5, 22.0]],
            [[32.5, 22.0], [31.2, 30.0]],
            [[35.0, 12.0], [35.2, 12.5]]
          ]
        }
      }]
    }"#;
    fs::write(ne_dir.join("ne_10m_rivers_lake_centerlines.geojson"), rivers).unwrap();

    let strait = find_natural_earth_boundary("Selat Malaka", dir.path())
        .expect("should resolve Selat Malaka from marine dataset");
    assert_eq!(strait.name.as_deref(), Some("Strait of Malacca"));
    assert!(matches!(strait.geometry, GeoGeometry::Polygon(ref r) if !r.is_empty()));

    let river = find_natural_earth_boundary("Sungai Nil", dir.path())
        .expect("should resolve Sungai Nil from river dataset");
    assert_eq!(river.name.as_deref(), Some("Nile"));
    match river.geometry {
        GeoGeometry::LineString(pts) => {
            assert!(pts.len() >= 3, "expected stitched mainstem, got {pts:?}");
            let lat_span = (pts.first().unwrap()[1] - pts.last().unwrap()[1]).abs();
            assert!(lat_span >= 14.0, "expected full Nile span, got {lat_span}");
            assert!(!pts.iter().any(|p| (p[0] - 35.0).abs() < 0.1));
        }
        other => panic!("expected LineString for river, got {other:?}"),
    }
}
