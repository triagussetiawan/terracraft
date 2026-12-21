use std::time::{Duration, Instant};
use tc_geo::search::{RateLimiter, SearchClient, SearchResult};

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
