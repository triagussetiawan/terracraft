use crate::formats::{parse_geojson_geometry, GeoGeometry, ImportResult};
use crate::search::USER_AGENT;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const RAW_BASE_URL: &str =
    "https://raw.githubusercontent.com/aourednik/historical-basemaps/master/geojson";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HistoricalEra {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
}

pub const HISTORICAL_ERAS: &[HistoricalEra] = &[
    HistoricalEra {
        id: "bc1000",
        label: "1000 BC",
        filename: "world_bc1000.geojson",
    },
    HistoricalEra {
        id: "bc500",
        label: "500 BC",
        filename: "world_bc500.geojson",
    },
    HistoricalEra {
        id: "bc1",
        label: "1 BC",
        filename: "world_bc1.geojson",
    },
    HistoricalEra {
        id: "500",
        label: "500 AD",
        filename: "world_500.geojson",
    },
    HistoricalEra {
        id: "1000",
        label: "1000 AD",
        filename: "world_1000.geojson",
    },
    HistoricalEra {
        id: "1279",
        label: "1279 AD",
        filename: "world_1279.geojson",
    },
    HistoricalEra {
        id: "1492",
        label: "1492 AD",
        filename: "world_1492.geojson",
    },
    HistoricalEra {
        id: "1600",
        label: "1600 AD",
        filename: "world_1600.geojson",
    },
    HistoricalEra {
        id: "1783",
        label: "1783 AD",
        filename: "world_1783.geojson",
    },
    HistoricalEra {
        id: "1815",
        label: "1815 AD",
        filename: "world_1815.geojson",
    },
    HistoricalEra {
        id: "1880",
        label: "1880 AD",
        filename: "world_1880.geojson",
    },
    HistoricalEra {
        id: "1914",
        label: "1914 AD",
        filename: "world_1914.geojson",
    },
    HistoricalEra {
        id: "1938",
        label: "1938 AD",
        filename: "world_1938.geojson",
    },
    HistoricalEra {
        id: "1945",
        label: "1945 AD",
        filename: "world_1945.geojson",
    },
    HistoricalEra {
        id: "1994",
        label: "1994 AD",
        filename: "world_1994.geojson",
    },
    HistoricalEra {
        id: "2010",
        label: "2010 AD",
        filename: "world_2010.geojson",
    },
];

#[derive(Debug, Clone, PartialEq)]
pub struct HistoricalEntity {
    pub name: String,
    pub rings: Vec<Vec<[f64; 2]>>,
    /// `[min_lon, min_lat, max_lon, max_lat]`
    pub bbox: [f64; 4],
    /// `[lon, lat]`
    pub center: [f64; 2],
}

pub fn parse_historical_geojson(bytes: &[u8]) -> Result<Vec<HistoricalEntity>, String> {
    let val: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid historical GeoJSON: {e}"))?;
    let Some(features) = val.get("features").and_then(Value::as_array) else {
        return Err("Historical GeoJSON missing 'features' array".into());
    };

    let mut grouped: BTreeMap<String, Vec<Vec<[f64; 2]>>> = BTreeMap::new();

    for (idx, feat) in features.iter().enumerate() {
        let Some(name) = extract_entity_name(feat.get("properties")) else {
            continue;
        };
        let Some(geom) = feat.get("geometry") else {
            continue;
        };
        let gtype = geom.get("type").and_then(Value::as_str).unwrap_or("");
        if gtype != "Polygon" && gtype != "MultiPolygon" {
            continue;
        }

        let mut parsed = ImportResult::default();
        parse_geojson_geometry(geom, None, idx, &mut parsed);
        let entry = grouped.entry(name).or_default();
        for item in parsed.features {
            if let GeoGeometry::Polygon(rings) = item.geometry {
                if let Some(outer) = rings.into_iter().next() {
                    if outer.len() >= 3 {
                        entry.push(outer);
                    }
                }
            }
        }
    }

    let mut entities: Vec<HistoricalEntity> = grouped
        .into_iter()
        .filter_map(|(name, rings)| {
            if rings.is_empty() {
                return None;
            }
            let (mut min_lon, mut min_lat) = (f64::INFINITY, f64::INFINITY);
            let (mut max_lon, mut max_lat) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for ring in &rings {
                for p in ring {
                    min_lon = min_lon.min(p[0]);
                    min_lat = min_lat.min(p[1]);
                    max_lon = max_lon.max(p[0]);
                    max_lat = max_lat.max(p[1]);
                }
            }
            if !min_lon.is_finite() || !min_lat.is_finite() {
                return None;
            }
            let bbox = [min_lon, min_lat, max_lon, max_lat];
            let center = [(min_lon + max_lon) * 0.5, (min_lat + max_lat) * 0.5];
            Some(HistoricalEntity {
                name,
                rings,
                bbox,
                center,
            })
        })
        .collect();

    entities.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entities)
}

fn extract_entity_name(props: Option<&Value>) -> Option<String> {
    let props = props?;
    for key in ["NAME", "SUBJECTO", "PART_OF"] {
        if let Some(s) = props.get(key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("unclaimed") {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

#[derive(Clone)]
pub struct HistoricalClient {
    cache_dir: PathBuf,
    http: reqwest::Client,
}

impl HistoricalClient {
    pub fn new(cache_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_default();
        Self { cache_dir, http }
    }

    pub async fn load_era(&self, era: &HistoricalEra) -> Result<Vec<HistoricalEntity>, String> {
        let cache_path = self.cache_dir.join(era.filename);
        if let Ok(bytes) = fs::read(&cache_path) {
            if let Ok(entities) = parse_historical_geojson(&bytes) {
                return Ok(entities);
            }
        }

        let url = format!("{RAW_BASE_URL}/{}", era.filename);
        let bytes = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Download failed for {}: {e}", era.label))?
            .error_for_status()
            .map_err(|e| format!("HTTP error for {}: {e}", era.label))?
            .bytes()
            .await
            .map_err(|e| format!("Read failed for {}: {e}", era.label))?;

        let entities = parse_historical_geojson(&bytes)?;
        if let Some(parent) = cache_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&cache_path, &bytes);
        Ok(entities)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_GEOJSON: &[u8] = br#"{
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "properties": { "NAME": "  Majapahit  " },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[110.0, -8.0], [114.0, -8.0], [114.0, -6.0], [110.0, -6.0], [110.0, -8.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": "Majapahit" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[114.0, -9.0], [116.0, -9.0], [116.0, -7.0], [114.0, -7.0], [114.0, -9.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": null, "SUBJECTO": "Byzantine Empire" },
                "geometry": {
                    "type": "MultiPolygon",
                    "coordinates": [
                        [[[26.0, 38.0], [30.0, 38.0], [30.0, 42.0], [26.0, 42.0], [26.0, 38.0]]],
                        [[[14.0, 36.0], [16.0, 36.0], [16.0, 38.0], [14.0, 38.0], [14.0, 36.0]]]
                    ]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": "", "SUBJECTO": "", "PART_OF": "Aztec Triple Alliance" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[-100.0, 18.0], [-96.0, 18.0], [-96.0, 20.0], [-100.0, 20.0], [-100.0, 18.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": "   " },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": null },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[2.0, 2.0], [3.0, 2.0], [3.0, 3.0], [2.0, 2.0]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": "Unclaimed" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[4.0, 4.0], [5.0, 4.0], [5.0, 5.0], [4.0, 4.0]]]
                }
            }
        ]
    }"#;

    #[test]
    fn parse_historical_geojson_merges_sorts_filters_and_computes_bounds() {
        let entities = parse_historical_geojson(SAMPLE_GEOJSON).expect("parse sample");
        let names: Vec<&str> = entities.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["Aztec Triple Alliance", "Byzantine Empire", "Majapahit"]
        );

        let aztec = &entities[0];
        assert_eq!(aztec.rings.len(), 1);
        assert_eq!(aztec.bbox, [-100.0, 18.0, -96.0, 20.0]);
        assert_eq!(aztec.center, [-98.0, 19.0]);

        let byz = &entities[1];
        assert_eq!(byz.rings.len(), 2);
        assert_eq!(byz.bbox, [14.0, 36.0, 30.0, 42.0]);
        assert_eq!(byz.center, [22.0, 39.0]);

        let maja = &entities[2];
        assert_eq!(maja.rings.len(), 2);
        assert_eq!(maja.bbox, [110.0, -9.0, 116.0, -6.0]);
        assert_eq!(maja.center, [113.0, -7.5]);
    }

    #[tokio::test]
    async fn historical_client_reads_from_disk_cache_without_network() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let era = HistoricalEra {
            id: "test_1492",
            label: "1492 AD",
            filename: "nonexistent_offline_test_1492.geojson",
        };
        let cache_file = tmp.path().join(era.filename);
        fs::write(&cache_file, SAMPLE_GEOJSON).expect("seed cache");

        let client = HistoricalClient::new(tmp.path().to_path_buf());
        let entities = client.load_era(&era).await.expect("cache hit");
        assert_eq!(entities.len(), 3);
        assert_eq!(entities[0].name, "Aztec Triple Alliance");
        assert_eq!(entities[2].name, "Majapahit");
    }

    #[test]
    fn historical_eras_catalog_has_all_16_curated_eras() {
        assert_eq!(HISTORICAL_ERAS.len(), 16);
        assert_eq!(HISTORICAL_ERAS[0].filename, "world_bc1000.geojson");
        assert_eq!(HISTORICAL_ERAS[0].label, "1000 BC");
        assert!(HISTORICAL_ERAS
            .iter()
            .any(|e| e.filename == "world_1492.geojson" && e.label == "1492 AD"));
        assert_eq!(HISTORICAL_ERAS[15].filename, "world_2010.geojson");
        assert_eq!(HISTORICAL_ERAS[15].label, "2010 AD");
    }
}
