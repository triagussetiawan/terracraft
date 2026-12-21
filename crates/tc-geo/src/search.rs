use crate::formats::{parse_geojson_geometry, GeoError, GeoFeature, ImportResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const USER_AGENT: &str = "TerraCraft/0.1 (local desktop map studio)";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub display_name: String,
    pub lon: f64,
    pub lat: f64,
    /// `[min_lon, min_lat, max_lon, max_lat]`
    pub bbox: Option<[f64; 4]>,
    pub category: String,
    pub osm_id: Option<String>,
}

/// Simple async rate limiter enforcing a minimum spacing between calls.
#[derive(Clone)]
pub struct RateLimiter {
    min_interval: Duration,
    last: Arc<Mutex<Option<Instant>>>,
}

impl RateLimiter {
    pub fn new(min_interval: Duration) -> Self {
        Self {
            min_interval,
            last: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn acquire(&self) {
        let mut guard = self.last.lock().await;
        if let Some(prev) = *guard {
            let elapsed = prev.elapsed();
            if elapsed < self.min_interval {
                tokio::time::sleep(self.min_interval - elapsed).await;
            }
        }
        *guard = Some(Instant::now());
    }
}

#[derive(Clone)]
pub struct SearchClient {
    cache_dir: PathBuf,
    http: reqwest::Client,
    nominatim_limiter: RateLimiter,
}

impl SearchClient {
    pub fn new(cache_dir: PathBuf) -> Self {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(15))
            .build()
            .unwrap_or_default();
        Self {
            cache_dir,
            http,
            nominatim_limiter: RateLimiter::new(Duration::from_millis(1100)),
        }
    }

    pub fn parse_photon_json(json: &str) -> Result<Vec<SearchResult>, GeoError> {
        let val: Value = serde_json::from_str(json)?;
        let mut results = Vec::new();
        let Some(features) = val.get("features").and_then(Value::as_array) else {
            return Ok(results);
        };

        for feat in features {
            let coords = feat
                .get("geometry")
                .and_then(|g| g.get("coordinates"))
                .and_then(Value::as_array);
            let Some(coords) = coords else { continue };
            if coords.len() < 2 {
                continue;
            }
            let (Some(lon), Some(lat)) = (coords[0].as_f64(), coords[1].as_f64()) else {
                continue;
            };
            if !lon.is_finite() || !lat.is_finite() {
                continue;
            }

            let props = feat.get("properties");
            let name = props
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let state = props
                .and_then(|p| p.get("state"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let country = props
                .and_then(|p| p.get("country"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let mut parts: Vec<&str> = Vec::new();
            if !name.is_empty() {
                parts.push(name);
            }
            if !state.is_empty() && state != name && state != country {
                parts.push(state);
            }
            if !country.is_empty() && country != name {
                parts.push(country);
            }
            let raw_display = parts.join(", ");
            // Drop non-Latin scripts (e.g. Arabic/CJK/Cyrillic) that render as tofu boxes in default egui font
            let display_name = strip_unrenderable_scripts(&raw_display);
            let category = props
                .and_then(|p| p.get("osm_value").or_else(|| p.get("type")))
                .and_then(Value::as_str)
                .unwrap_or("place")
                .to_string();
            let osm_id = props.and_then(|p| p.get("osm_id")).map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_string()
                } else {
                    v.to_string()
                }
            });

            // Photon extent is [min_lon, max_lat, max_lon, min_lat]
            let bbox = props
                .and_then(|p| p.get("extent"))
                .and_then(Value::as_array)
                .and_then(|arr| {
                    if arr.len() == 4 {
                        let w = arr[0].as_f64()?;
                        let n = arr[1].as_f64()?;
                        let e = arr[2].as_f64()?;
                        let s = arr[3].as_f64()?;
                        Some([w.min(e), s.min(n), w.max(e), s.max(n)])
                    } else {
                        None
                    }
                });

            results.push(SearchResult {
                display_name,
                lon,
                lat,
                bbox,
                category,
                osm_id,
            });
        }

        Ok(results)
    }

    pub fn parse_nominatim_json(json: &str) -> Result<Vec<SearchResult>, GeoError> {
        let val: Value = serde_json::from_str(json)?;
        let mut results = Vec::new();
        let Some(items) = val.as_array() else {
            return Ok(results);
        };

        for item in items {
            let lat = item
                .get("lat")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()));
            let lon = item
                .get("lon")
                .and_then(|v| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64()));
            let (Some(lon), Some(lat)) = (lon, lat) else {
                continue;
            };
            if !lon.is_finite() || !lat.is_finite() {
                continue;
            }
            let display_name = item
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let category = item
                .get("type")
                .or_else(|| item.get("class"))
                .and_then(Value::as_str)
                .unwrap_or("place")
                .to_string();
            let osm_id = item.get("osm_id").map(|v| {
                if let Some(s) = v.as_str() {
                    s.to_string()
                } else {
                    v.to_string()
                }
            });

            // Nominatim boundingbox is [south, north, west, east] as strings
            let bbox = item
                .get("boundingbox")
                .and_then(Value::as_array)
                .and_then(|arr| {
                    if arr.len() == 4 {
                        let s = arr[0].as_str()?.parse::<f64>().ok()?;
                        let n = arr[1].as_str()?.parse::<f64>().ok()?;
                        let w = arr[2].as_str()?.parse::<f64>().ok()?;
                        let e = arr[3].as_str()?.parse::<f64>().ok()?;
                        Some([w.min(e), s.min(n), w.max(e), s.max(n)])
                    } else {
                        None
                    }
                });

            results.push(SearchResult {
                display_name,
                lon,
                lat,
                bbox,
                category,
                osm_id,
            });
        }
        Ok(results)
    }

    pub fn read_search_cache(&self, query: &str) -> Option<Vec<SearchResult>> {
        let path = self.cache_file("search", query);
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn write_search_cache(&self, query: &str, results: &[SearchResult]) {
        let path = self.cache_file("search", query);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(results) {
            let _ = fs::write(path, bytes);
        }
    }

    pub async fn search(&self, query: &str) -> Result<Vec<SearchResult>, GeoError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(cached) = self.read_search_cache(trimmed) {
            return Ok(cached);
        }

        // Photon primary (fast autocomplete, always request English labels)
        let photon_resp = self
            .http
            .get("https://photon.komoot.io/api/")
            .query(&[("q", trimmed), ("lang", "en"), ("limit", "8")])
            .send()
            .await;

        if let Ok(resp) = photon_resp {
            if resp.status().is_success() {
                if let Ok(text) = resp.text().await {
                    if let Ok(parsed) = Self::parse_photon_json(&text) {
                        if !parsed.is_empty() {
                            self.write_search_cache(trimmed, &parsed);
                            return Ok(parsed);
                        }
                    }
                }
            }
        }

        // Nominatim fallback
        self.nominatim_limiter.acquire().await;
        let text = self
            .http
            .get("https://nominatim.openstreetmap.org/search")
            .query(&[
                ("q", trimmed),
                ("format", "jsonv2"),
                ("accept-language", "en"),
                ("limit", "6"),
            ])
            .send()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?
            .error_for_status()
            .map_err(|e| GeoError::Http(e.to_string()))?
            .text()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?;

        let parsed = Self::parse_nominatim_json(&text)?;
        self.write_search_cache(trimmed, &parsed);
        Ok(parsed)
    }

    pub async fn fetch_boundary_geojson(&self, query: &str) -> Result<Option<GeoFeature>, GeoError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        // Take the leading name if user clicked a full Photon label like "France, Europe" or "Malaysia"
        let short_name = trimmed.split(',').next().unwrap_or(trimmed).trim();

        let cache_path = self.cache_file("boundary_ne", short_name);
        if let Ok(bytes) = fs::read(&cache_path) {
            if let Ok(feat) = serde_json::from_slice::<GeoFeature>(&bytes) {
                return Ok(Some(feat));
            }
        }

        // 1. Primary source: Natural Earth 10m local GeoJSON (exact physical coastline, zero maritime water padding!)
        if let Some(ne_feat) = find_natural_earth_boundary(short_name, &self.cache_dir) {
            if let Some(parent) = cache_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(bytes) = serde_json::to_vec(&ne_feat) {
                let _ = fs::write(&cache_path, bytes);
            }
            return Ok(Some(ne_feat));
        }

        // 2. Fallback: OpenStreetMap Nominatim (for small cities, islands, seas, straits, etc.)
        self.nominatim_limiter.acquire().await;
        let text = self
            .http
            .get("https://nominatim.openstreetmap.org/search")
            .query(&[
                ("q", trimmed),
                ("format", "jsonv2"),
                ("accept-language", "en"),
                ("polygon_geojson", "1"),
                ("limit", "3"),
            ])
            .send()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?
            .error_for_status()
            .map_err(|e| GeoError::Http(e.to_string()))?
            .text()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?;

        let val: Value = serde_json::from_str(&text)?;
        let Some(items) = val.as_array() else {
            return Ok(None);
        };
        for item in items {
            if let Some(geom) = item.get("geojson") {
                let gtype = geom.get("type").and_then(Value::as_str).unwrap_or("");
                if gtype == "Polygon" || gtype == "MultiPolygon" || gtype == "LineString" {
                    let name = item
                        .get("display_name")
                        .and_then(Value::as_str)
                        .map(|s| s.split(',').next().unwrap_or(s).trim().to_string());
                    let merged = merge_and_simplify_geojson(geom, name, 0.015, 0.04, 6_000);
                    if let Some(feat) = merged {
                        if let Some(parent) = cache_path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        if let Ok(bytes) = serde_json::to_vec(&feat) {
                            let _ = fs::write(&cache_path, bytes);
                        }
                        return Ok(Some(feat));
                    }
                }
            }
        }
        Ok(None)
    }

    fn cache_file(&self, bucket: &str, query: &str) -> PathBuf {
        let key: String = query
            .trim()
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.cache_dir.join(bucket).join(format!("{key}.json"))
    }
}

fn strip_unrenderable_scripts(s: &str) -> String {
    let mut cleaned: String = s
        .chars()
        .filter(|&c| {
            // Keep ASCII + Latin Extended (covers English, Indonesian, European accents)
            c.is_ascii() || ('\u{00C0}'..='\u{024F}').contains(&c)
        })
        .collect();
    while cleaned.contains("  ") {
        cleaned = cleaned.replace("  ", " ");
    }
    cleaned = cleaned
        .split(',')
        .map(|part| part.trim().trim_matches('/').trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    if cleaned.is_empty() {
        s.to_string()
    } else {
        cleaned
    }
}

pub fn lookup_local_boundary_sync(query: &str, cache_dir: &std::path::Path) -> Option<GeoFeature> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    let short_name = trimmed.split(',').next().unwrap_or(trimmed).trim();
    let key: String = short_name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let cache_path = cache_dir.join("boundary_ne").join(format!("{key}.json"));
    if let Ok(bytes) = fs::read(&cache_path) {
        if let Ok(feat) = serde_json::from_slice::<GeoFeature>(&bytes) {
            return Some(feat);
        }
    }
    let feat = find_natural_earth_boundary(short_name, cache_dir)?;
    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(&feat) {
        let _ = fs::write(&cache_path, bytes);
    }
    Some(feat)
}

fn find_natural_earth_boundary(query: &str, cache_dir: &std::path::Path) -> Option<GeoFeature> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    let search_dirs = [
        cache_dir.join("natural_earth"),
        PathBuf::from("cache/natural_earth"),
        PathBuf::from("../map-animation-demo/cache"),
        PathBuf::from("../../../map-animation-demo/cache"),
    ];
    let files = [
        ("ne_10m_admin_0_countries.geojson", &["NAME", "NAME_EN", "ADMIN", "SOVEREIGNT", "NAME_LONG", "FORMAL_EN", "BRK_NAME", "ISO_A3", "ISO_A2"][..]),
        ("ne_10m_admin_1_states_provinces.geojson", &["name", "name_en", "gn_name", "woe_name", "NAME", "NAME_EN"][..]),
    ];

    for (filename, keys) in files {
        let Some(path) = search_dirs
            .iter()
            .map(|d| d.join(filename))
            .find(|p| p.exists())
        else {
            continue;
        };
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&content) else {
            continue;
        };
        let Some(features) = val.get("features").and_then(Value::as_array) else {
            continue;
        };

        // Pass 1: exact match on any recognized name/code key
        let matched = features.iter().find(|feat| {
            let Some(props) = feat.get("properties") else {
                return false;
            };
            keys.iter().any(|k| {
                props
                    .get(*k)
                    .and_then(Value::as_str)
                    .map(|s| s.trim().eq_ignore_ascii_case(&q))
                    .unwrap_or(false)
            })
        });

        // Pass 2: NE name contains query (e.g. "united states" -> "United States of America")
        let matched = matched.or_else(|| {
            if q.len() < 4 {
                return None;
            }
            features.iter().find(|feat| {
                let Some(props) = feat.get("properties") else {
                    return false;
                };
                keys.iter().any(|k| {
                    props
                        .get(*k)
                        .and_then(Value::as_str)
                        .map(|s| s.trim().to_ascii_lowercase().contains(&q))
                        .unwrap_or(false)
                })
            })
        });

        // Pass 3: query contains NE name (e.g. "Brunei Darussalam / بروني" -> "Brunei",
        // "België / Belgique / Belgium" -> "Belgium", "Republik Indonesia" -> "Indonesia")
        let matched = matched.or_else(|| {
            let mut best: Option<(&Value, usize)> = None;
            for feat in features {
                let Some(props) = feat.get("properties") else {
                    continue;
                };
                for k in keys {
                    if let Some(s) = props.get(*k).and_then(Value::as_str) {
                        let low = s.trim().to_ascii_lowercase();
                        if low.len() >= 4 && q.contains(&low) {
                            if best.map(|(_, len)| low.len() > len).unwrap_or(true) {
                                best = Some((feat, low.len()));
                            }
                        }
                    }
                }
            }
            best.map(|(f, _)| f)
        });

        if let Some(feat) = matched {
            let display = feat
                .get("properties")
                .and_then(|p| {
                    p.get("NAME_EN")
                        .or_else(|| p.get("NAME"))
                        .or_else(|| p.get("name_en"))
                        .or_else(|| p.get("name"))
                })
                .and_then(Value::as_str)
                .map(String::from)
                .or_else(|| Some(query.to_string()));
            if let Some(geom) = feat.get("geometry") {
                if let Some(merged) = merge_and_simplify_geojson(geom, display, 0.008, 0.02, 8_000) {
                    return Some(merged);
                }
            }
        }
    }
    None
}

fn merge_and_simplify_geojson(
    geom: &Value,
    name: Option<String>,
    base_tol: f64,
    min_island_deg: f64,
    max_total_pts: usize,
) -> Option<GeoFeature> {
    let mut parsed = ImportResult::default();
    parse_geojson_geometry(geom, name.clone(), 0, &mut parsed);

    let mut all_rings: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut first_line: Option<Vec<[f64; 2]>> = None;
    for feat in parsed.features {
        match feat.geometry {
            crate::formats::GeoGeometry::Polygon(rings) => {
                if let Some(outer) = rings.into_iter().next() {
                    let (mut minx, mut maxx, mut miny, mut maxy) =
                        (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
                    for p in &outer {
                        minx = minx.min(p[0]);
                        maxx = maxx.max(p[0]);
                        miny = miny.min(p[1]);
                        maxy = maxy.max(p[1]);
                    }
                    if (maxx - minx).max(maxy - miny) < min_island_deg {
                        continue;
                    }
                    let simp = crate::simplify::simplify_polyline(&outer, base_tol);
                    if simp.len() >= 4 {
                        all_rings.push(simp);
                    }
                }
            }
            crate::formats::GeoGeometry::LineString(pts) => {
                if first_line.is_none() {
                    first_line = Some(crate::simplify::simplify_polyline(&pts, base_tol));
                }
            }
            _ => {}
        }
    }

    let mut tol = base_tol * 2.0;
    while all_rings.iter().map(|r| r.len()).sum::<usize>() > max_total_pts && tol < 0.25 {
        all_rings = all_rings
            .into_iter()
            .map(|r| crate::simplify::simplify_polyline(&r, tol))
            .filter(|r| r.len() >= 4)
            .collect();
        tol *= 1.8;
    }

    if !all_rings.is_empty() {
        Some(GeoFeature {
            name,
            geometry: crate::formats::GeoGeometry::Polygon(all_rings),
        })
    } else {
        first_line.map(|pts| GeoFeature {
            name,
            geometry: crate::formats::GeoGeometry::LineString(pts),
        })
    }
}
