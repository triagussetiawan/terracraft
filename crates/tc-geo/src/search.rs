use crate::formats::{
    merge_or_longest_linestring, parse_geojson_geometry, GeoError, GeoFeature, GeoGeometry,
    ImportResult,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

pub const USER_AGENT: &str = "TerraCraft/0.1 (local desktop map studio)";
pub const NATURAL_EARTH_BASE_URL: &str =
    "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson";

const NE_ADMIN_FILES: &[(&str, &[&str])] = &[
    (
        "ne_10m_admin_0_countries.geojson",
        &[
            "NAME",
            "NAME_EN",
            "ADMIN",
            "SOVEREIGNT",
            "NAME_LONG",
            "FORMAL_EN",
            "BRK_NAME",
            "ISO_A3",
            "ISO_A2",
        ],
    ),
    (
        "ne_10m_admin_1_states_provinces.geojson",
        &["name", "name_en", "gn_name", "woe_name", "NAME", "NAME_EN"],
    ),
];

const NE_PHYSICAL_MARINE: (&str, &[&str]) = (
    "ne_10m_geography_marine_polys.geojson",
    &["name", "name_en", "name_id", "namealt", "NAME", "NAME_EN"],
);
const NE_PHYSICAL_LAKES: (&str, &[&str]) = (
    "ne_10m_lakes.geojson",
    &["name", "name_en", "name_id", "name_alt", "NAME", "NAME_EN"],
);
const NE_PHYSICAL_RIVERS: (&str, &[&str]) = (
    "ne_10m_rivers_lake_centerlines.geojson",
    &["name", "name_en", "name_id", "name_alt", "NAME", "NAME_EN"],
);
const NE_PHYSICAL_REGIONS: (&str, &[&str]) = (
    "ne_10m_geography_regions_polys.geojson",
    &["name", "name_en", "name_id", "NAME", "NAME_EN"],
);

const WATER_KEYWORDS: &[&str] = &[
    "sea", "ocean", "strait", "gulf", "bay", "channel", "lake", "river", "lagoon", "fjord",
    "sound", "bight", "estuary", "canal", "laut", "samudra", "samudera", "selat", "teluk",
    "danau", "sungai", "kali", "waduk", "situ", "rawa", "muara", "terusan", "kanal",
];

const RIVER_KEYWORDS: &[&str] = &["river", "sungai", "kali"];
const LAKE_KEYWORDS: &[&str] = &["lake", "danau", "waduk", "situ"];
const MARINE_KEYWORDS: &[&str] = &[
    "sea", "ocean", "strait", "gulf", "bay", "channel", "lagoon", "fjord", "sound", "bight",
    "estuary", "canal", "laut", "samudra", "samudera", "selat", "teluk", "terusan", "kanal",
];
const REGION_KEYWORDS: &[&str] = &[
    "mountain",
    "mountains",
    "range",
    "alps",
    "himalaya",
    "himalayas",
    "andes",
    "rockies",
    "desert",
    "sahara",
    "gobi",
    "kalahari",
    "plateau",
    "basin",
    "plain",
    "plains",
    "steppe",
    "tundra",
    "valley",
    "canyon",
    "peninsula",
    "gunung",
    "pegunungan",
    "gurun",
    "dataran",
    "lembah",
    "semenanjung",
];

fn query_words(q: &str) -> Vec<String> {
    q.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

pub fn is_water_query(q: &str) -> bool {
    let words = query_words(q);
    words.iter().any(|w| WATER_KEYWORDS.contains(&w.as_str()))
}

fn is_physical_region_query(q: &str) -> bool {
    let words = query_words(q);
    words.iter().any(|w| REGION_KEYWORDS.contains(&w.as_str()))
}

fn is_physical_query(q: &str) -> bool {
    is_water_query(q) || is_physical_region_query(q)
}

fn collapse_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn translate_river_token(name: &str) -> Option<&'static str> {
    match name {
        "nil" => Some("nile"),
        "gangga" => Some("ganges"),
        "efrat" => Some("euphrates"),
        "yordan" => Some("jordan"),
        "rhein" => Some("rhine"),
        "donau" => Some("danube"),
        "seine" => Some("seine"),
        "thames" => Some("thames"),
        "kuning" => Some("yellow"),
        _ => None,
    }
}

pub fn normalize_physical_query(q: &str) -> Vec<String> {
    let head = q.split(',').next().unwrap_or(q).trim();
    let norm = collapse_whitespace(&head.to_ascii_lowercase());
    if norm.is_empty() {
        return Vec::new();
    }

    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |s: &str| {
        let cleaned = collapse_whitespace(&s.trim().to_ascii_lowercase());
        if !cleaned.is_empty() && !out.iter().any(|e| e == &cleaned) {
            out.push(cleaned);
        }
    };

    push_unique(&norm);

    let aliases: &[(&str, &[&str])] = &[
        ("selat malaka", &["strait of malacca", "malacca strait"]),
        ("laut jawa", &["java sea"]),
        ("laut cina selatan", &["south china sea"]),
        ("laut tiongkok selatan", &["south china sea"]),
        ("laut cina timur", &["east china sea"]),
        ("laut sulawesi", &["celebes sea"]),
        ("laut banda", &["banda sea"]),
        ("laut flores", &["flores sea"]),
        ("laut maluku", &["molucca sea"]),
        ("laut arafuru", &["arafura sea"]),
        ("laut arafura", &["arafura sea"]),
        ("laut timor", &["timor sea"]),
        ("laut natuna", &["natuna sea"]),
        ("laut bali", &["bali sea"]),
        ("laut sawu", &["savu sea"]),
        ("laut seram", &["ceram sea"]),
        ("laut halmahera", &["halmahera sea"]),
        ("laut merah", &["red sea"]),
        ("laut hitam", &["black sea"]),
        ("laut kaspia", &["caspian sea"]),
        ("laut mediterania", &["mediterranean sea"]),
        ("laut tengah", &["mediterranean sea"]),
        ("laut karibia", &["caribbean sea"]),
        ("laut arab", &["arabian sea"]),
        ("laut kuning", &["yellow sea"]),
        ("laut jepang", &["sea of japan"]),
        ("laut utara", &["north sea"]),
        ("laut baltik", &["baltic sea"]),
        ("samudra hindia", &["indian ocean"]),
        ("samudera hindia", &["indian ocean"]),
        ("samudra pasifik", &["pacific ocean"]),
        ("samudera pasifik", &["pacific ocean"]),
        ("samudra atlantik", &["atlantic ocean"]),
        ("samudera atlantik", &["atlantic ocean"]),
        ("samudra arktik", &["arctic ocean"]),
        ("samudera arktik", &["arctic ocean"]),
        ("samudra selatan", &["southern ocean"]),
        ("samudera selatan", &["southern ocean"]),
        ("selat sunda", &["sunda strait"]),
        ("selat makassar", &["makassar strait"]),
        ("selat lombok", &["lombok strait"]),
        ("selat bali", &["bali strait"]),
        ("selat karimata", &["karimata strait"]),
        ("selat gibraltar", &["strait of gibraltar"]),
        ("selat hormuz", &["strait of hormuz"]),
        ("selat bering", &["bering strait"]),
        ("selat inggris", &["english channel"]),
        ("selat singapura", &["singapore strait"]),
        ("teluk benggala", &["bay of bengal"]),
        ("teluk persia", &["persian gulf"]),
        ("teluk meksiko", &["gulf of mexico"]),
        ("teluk aden", &["gulf of aden"]),
        ("teluk oman", &["gulf of oman"]),
        ("teluk tomini", &["gulf of tomini"]),
        ("teluk bone", &["gulf of bone"]),
        ("teluk thailand", &["gulf of thailand"]),
        ("teluk cenderawasih", &["cenderawasih bay"]),
        ("sungai nil", &["nile", "nile river"]),
        ("sungai amazon", &["amazon", "amazon river"]),
        ("sungai mekong", &["mekong", "mekong river"]),
        ("sungai gangga", &["ganges", "ganges river"]),
        ("sungai efrat", &["euphrates"]),
        ("sungai tigris", &["tigris"]),
        ("sungai yangtze", &["yangtze"]),
        ("sungai kapuas", &["kapuas"]),
        ("sungai mahakam", &["mahakam"]),
        ("sungai musi", &["musi"]),
        ("sungai bengawan solo", &["solo"]),
        ("sungai brantas", &["brantas"]),
        ("danau toba", &["toba", "lake toba"]),
        ("pegunungan himalaya", &["himalayas", "himalaya"]),
        ("pegunungan alpen", &["alps"]),
        ("pegunungan andes", &["andes"]),
        ("gurun sahara", &["sahara"]),
        ("gurun gobi", &["gobi"]),
    ];

    for (k, vals) in aliases {
        if norm == *k {
            for v in *vals {
                push_unique(v);
            }
        }
    }

    if let Some(rest) = norm.strip_prefix("selat ") {
        push_unique(&format!("strait of {rest}"));
        push_unique(&format!("{rest} strait"));
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("laut ") {
        push_unique(&format!("{rest} sea"));
        push_unique(&format!("sea of {rest}"));
        push_unique(rest);
    }
    if let Some(rest) = norm
        .strip_prefix("samudra ")
        .or_else(|| norm.strip_prefix("samudera "))
    {
        push_unique(&format!("{rest} ocean"));
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("teluk ") {
        push_unique(&format!("gulf of {rest}"));
        push_unique(&format!("bay of {rest}"));
        push_unique(&format!("{rest} bay"));
        push_unique(&format!("{rest} gulf"));
    }
    if let Some(rest) = norm.strip_prefix("sungai ") {
        if let Some(en) = translate_river_token(rest) {
            push_unique(en);
            push_unique(&format!("{en} river"));
        }
        push_unique(rest);
        push_unique(&format!("{rest} river"));
    }
    if let Some(rest) = norm.strip_suffix(" river") {
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("river ") {
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("danau ") {
        push_unique(rest);
        push_unique(&format!("lake {rest}"));
    }
    if let Some(rest) = norm.strip_prefix("lake ") {
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_suffix(" lake") {
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("pegunungan ") {
        push_unique(rest);
        push_unique(&format!("{rest} mountains"));
    }
    if let Some(rest) = norm.strip_prefix("gurun ") {
        push_unique(rest);
        push_unique(&format!("{rest} desert"));
    }
    if let Some(rest) = norm.strip_suffix(" strait") {
        push_unique(&format!("strait of {rest}"));
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_prefix("strait of ") {
        push_unique(&format!("{rest} strait"));
        push_unique(rest);
    }
    if let Some(rest) = norm.strip_suffix(" sea") {
        push_unique(&format!("sea of {rest}"));
    }
    if let Some(rest) = norm.strip_prefix("sea of ") {
        push_unique(&format!("{rest} sea"));
    }
    if let Some(rest) = norm.strip_suffix(" gulf") {
        push_unique(&format!("gulf of {rest}"));
    }
    if let Some(rest) = norm.strip_prefix("gulf of ") {
        push_unique(&format!("{rest} gulf"));
    }
    if let Some(rest) = norm.strip_suffix(" bay") {
        push_unique(&format!("bay of {rest}"));
    }
    if let Some(rest) = norm.strip_prefix("bay of ") {
        push_unique(&format!("{rest} bay"));
    }

    out
}

fn physical_files_for_query(q: &str) -> Vec<&'static (&'static str, &'static [&'static str])> {
    let words = query_words(q);
    if words.iter().any(|w| RIVER_KEYWORDS.contains(&w.as_str())) {
        vec![
            &NE_PHYSICAL_RIVERS,
            &NE_PHYSICAL_LAKES,
            &NE_PHYSICAL_MARINE,
            &NE_PHYSICAL_REGIONS,
        ]
    } else if words.iter().any(|w| LAKE_KEYWORDS.contains(&w.as_str())) {
        vec![
            &NE_PHYSICAL_LAKES,
            &NE_PHYSICAL_MARINE,
            &NE_PHYSICAL_RIVERS,
            &NE_PHYSICAL_REGIONS,
        ]
    } else if words.iter().any(|w| MARINE_KEYWORDS.contains(&w.as_str())) {
        vec![
            &NE_PHYSICAL_MARINE,
            &NE_PHYSICAL_LAKES,
            &NE_PHYSICAL_RIVERS,
            &NE_PHYSICAL_REGIONS,
        ]
    } else if words.iter().any(|w| REGION_KEYWORDS.contains(&w.as_str())) {
        vec![
            &NE_PHYSICAL_REGIONS,
            &NE_PHYSICAL_MARINE,
            &NE_PHYSICAL_LAKES,
            &NE_PHYSICAL_RIVERS,
        ]
    } else {
        vec![
            &NE_PHYSICAL_MARINE,
            &NE_PHYSICAL_LAKES,
            &NE_PHYSICAL_RIVERS,
            &NE_PHYSICAL_REGIONS,
        ]
    }
}

fn primary_physical_files_for_query(q: &str) -> Vec<&'static str> {
    let words = query_words(q);
    if words.iter().any(|w| RIVER_KEYWORDS.contains(&w.as_str())) {
        vec![NE_PHYSICAL_RIVERS.0]
    } else if words.iter().any(|w| LAKE_KEYWORDS.contains(&w.as_str())) {
        vec![NE_PHYSICAL_LAKES.0, NE_PHYSICAL_MARINE.0]
    } else if words.iter().any(|w| MARINE_KEYWORDS.contains(&w.as_str())) {
        vec![NE_PHYSICAL_MARINE.0, NE_PHYSICAL_LAKES.0]
    } else if words.iter().any(|w| REGION_KEYWORDS.contains(&w.as_str())) {
        vec![NE_PHYSICAL_REGIONS.0]
    } else {
        Vec::new()
    }
}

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

        // 1. Primary source: Natural Earth 10m local GeoJSON (admin_0/admin_1 + already-cached physical datasets)
        if let Some(ne_feat) = find_natural_earth_boundary(short_name, &self.cache_dir) {
            self.write_boundary_cache(&cache_path, &ne_feat);
            return Ok(Some(ne_feat));
        }

        // 2. For water/physical queries, lazily download the matching Natural Earth physical GeoJSON once
        if is_physical_query(short_name) {
            for filename in primary_physical_files_for_query(short_name) {
                if self.ensure_physical_file(filename).await.is_ok() {
                    if let Some(ne_feat) = find_natural_earth_boundary(short_name, &self.cache_dir) {
                        self.write_boundary_cache(&cache_path, &ne_feat);
                        return Ok(Some(ne_feat));
                    }
                }
            }
        }

        // 3. Fallback: OpenStreetMap Nominatim (for small cities, islands, local rivers, etc.)
        self.nominatim_limiter.acquire().await;
        let nom_resp = self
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
            .await;

        let mut last_err: Option<GeoError> = None;
        match nom_resp.and_then(|r| r.error_for_status()) {
            Ok(resp) => match resp.text().await {
                Ok(text) => {
                    if let Ok(val) = serde_json::from_str::<Value>(&text) {
                        if let Some(items) = val.as_array() {
                            for item in items {
                                if let Some(geom) = item.get("geojson") {
                                    let gtype =
                                        geom.get("type").and_then(Value::as_str).unwrap_or("");
                                    if matches!(
                                        gtype,
                                        "Polygon" | "MultiPolygon" | "LineString" | "MultiLineString"
                                    ) {
                                        let name = item
                                            .get("display_name")
                                            .and_then(Value::as_str)
                                            .map(|s| {
                                                s.split(',').next().unwrap_or(s).trim().to_string()
                                            });
                                        if let Some(feat) = merge_and_simplify_geojson(
                                            geom, name, 0.015, 0.04, 6_000,
                                        ) {
                                            self.write_boundary_cache(&cache_path, &feat);
                                            return Ok(Some(feat));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => last_err = Some(GeoError::Http(e.to_string())),
            },
            Err(e) => last_err = Some(GeoError::Http(e.to_string())),
        }

        // 4. Last fallback: lazily download remaining Natural Earth physical datasets when Nominatim lacks a boundary
        for (filename, _) in physical_files_for_query(short_name) {
            if self.ensure_physical_file(filename).await.is_ok() {
                if let Some(ne_feat) = find_natural_earth_boundary(short_name, &self.cache_dir) {
                    self.write_boundary_cache(&cache_path, &ne_feat);
                    return Ok(Some(ne_feat));
                }
            }
        }

        if let Some(err) = last_err {
            Err(err)
        } else {
            Ok(None)
        }
    }

    async fn ensure_physical_file(&self, filename: &str) -> Result<PathBuf, GeoError> {
        let dir = self.cache_dir.join("natural_earth");
        let dest = dir.join(filename);
        if dest.exists() && fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(dest);
        }
        fs::create_dir_all(&dir)?;

        let url = format!("{NATURAL_EARTH_BASE_URL}/{filename}");
        let bytes = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?
            .error_for_status()
            .map_err(|e| GeoError::Http(e.to_string()))?
            .bytes()
            .await
            .map_err(|e| GeoError::Http(e.to_string()))?;

        let tmp = dir.join(format!("{filename}.{}.tmp", std::process::id()));
        if let Err(e) = fs::write(&tmp, &bytes) {
            let _ = fs::remove_file(&tmp);
            return Err(GeoError::Io(e));
        }
        if let Err(e) = fs::rename(&tmp, &dest) {
            if dest.exists() {
                let _ = fs::remove_file(&tmp);
                return Ok(dest);
            }
            let _ = fs::remove_file(&tmp);
            return Err(GeoError::Io(e));
        }
        Ok(dest)
    }

    fn write_boundary_cache(&self, cache_path: &Path, feat: &GeoFeature) {
        if let Some(parent) = cache_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(feat) {
            let _ = fs::write(cache_path, bytes);
        }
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

fn prop_matches_exact(props: &Value, keys: &[&str], needle: &str) -> bool {
    keys.iter().any(|k| {
        props
            .get(*k)
            .and_then(Value::as_str)
            .map(|s| {
                s.split([';', '|'])
                    .any(|part| part.trim().eq_ignore_ascii_case(needle))
            })
            .unwrap_or(false)
    })
}

fn prop_contains_needle(props: &Value, keys: &[&str], needle: &str) -> bool {
    keys.iter().any(|k| {
        props
            .get(*k)
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase().contains(needle))
            .unwrap_or(false)
    })
}

fn feature_display_name(feat: &Value, fallback: &str) -> Option<String> {
    feat.get("properties")
        .and_then(|p| {
            p.get("NAME_EN")
                .or_else(|| p.get("NAME"))
                .or_else(|| p.get("name_en"))
                .or_else(|| p.get("name"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .or_else(|| Some(fallback.to_string()))
}

fn extract_matching_feature_boundary(
    features: &[Value],
    matched: &Value,
    keys: &[&str],
    is_river_dataset: bool,
    fallback_name: &str,
) -> Option<GeoFeature> {
    let display = feature_display_name(matched, fallback_name);
    if is_river_dataset {
        let target_name = display.as_deref().unwrap_or(fallback_name);
        let mut all_lines: Vec<Vec<[f64; 2]>> = Vec::new();
        let mut used_any = false;
        for feat in features {
            let same = feat
                .get("properties")
                .map(|p| prop_matches_exact(p, keys, target_name))
                .unwrap_or(false);
            if !same {
                continue;
            }
            if let Some(geom) = feat.get("geometry") {
                let mut parsed = ImportResult::default();
                parse_geojson_geometry(geom, None, 0, &mut parsed);
                for item in parsed.features {
                    if let GeoGeometry::LineString(pts) = item.geometry {
                        if pts.len() >= 2 {
                            all_lines.push(pts);
                            used_any = true;
                        }
                    }
                }
            }
        }
        if used_any {
            let mainstem = merge_or_longest_linestring(all_lines);
            if mainstem.len() >= 2 {
                let simp = crate::simplify::simplify_polyline(&mainstem, 0.008);
                if simp.len() >= 2 {
                    return Some(GeoFeature {
                        name: display,
                        geometry: GeoGeometry::LineString(simp),
                    });
                }
            }
        }
    }

    let geom = matched.get("geometry")?;
    merge_and_simplify_geojson(geom, display, 0.008, 0.02, 8_000)
}

fn load_ne_features(path: &Path) -> Option<Vec<Value>> {
    let content = fs::read_to_string(path).ok()?;
    let val: Value = serde_json::from_str(&content).ok()?;
    val.get("features").and_then(Value::as_array).cloned()
}

fn match_ne_features<'a>(
    features: &'a [Value],
    keys: &[&str],
    candidates: &[String],
    allow_fuzzy: bool,
) -> Option<&'a Value> {
    // Pass 1: exact match on any recognized name/code key
    for cand in candidates {
        if let Some(feat) = features.iter().find(|feat| {
            feat.get("properties")
                .map(|p| prop_matches_exact(p, keys, cand))
                .unwrap_or(false)
        }) {
            return Some(feat);
        }
    }

    if !allow_fuzzy {
        return None;
    }

    // Pass 2: NE name contains query (e.g. "united states" -> "United States of America")
    for cand in candidates {
        if cand.len() < 4 {
            continue;
        }
        if let Some(feat) = features.iter().find(|feat| {
            feat.get("properties")
                .map(|p| prop_contains_needle(p, keys, cand))
                .unwrap_or(false)
        }) {
            return Some(feat);
        }
    }

    // Pass 3: query contains NE name (e.g. "Republik Indonesia" -> "Indonesia")
    let mut best: Option<(&Value, usize)> = None;
    for cand in candidates {
        for feat in features {
            let Some(props) = feat.get("properties") else {
                continue;
            };
            for k in keys {
                if let Some(s) = props.get(*k).and_then(Value::as_str) {
                    let low = s.trim().to_ascii_lowercase();
                    if low.len() >= 4 && cand.contains(&low) {
                        if best.map(|(_, len)| low.len() > len).unwrap_or(true) {
                            best = Some((feat, low.len()));
                        }
                    }
                }
            }
        }
    }
    best.map(|(f, _)| f)
}

pub fn find_natural_earth_boundary(query: &str, cache_dir: &Path) -> Option<GeoFeature> {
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
    let resolve_path = |filename: &str| {
        search_dirs
            .iter()
            .map(|d| d.join(filename))
            .find(|p| p.exists())
    };
    let raw_candidates = [q.clone()];
    let phys_query = is_physical_query(&q);

    // 1. Instant offline priority for admin_0/admin_1 countries & provinces
    for (filename, keys) in NE_ADMIN_FILES {
        let Some(path) = resolve_path(filename) else {
            continue;
        };
        let Some(features) = load_ne_features(&path) else {
            continue;
        };
        // Avoid fuzzy admin_1 hits like "Malacca" state for "Strait of Malacca"
        if let Some(matched) = match_ne_features(&features, keys, &raw_candidates, !phys_query) {
            if let Some(feat) = extract_matching_feature_boundary(&features, matched, keys, false, query) {
                return Some(feat);
            }
        }
    }

    // 2. Natural Earth 10m Physical datasets (marine, lakes, rivers, regions)
    let phys_candidates = normalize_physical_query(&q);
    let phys_files = physical_files_for_query(&q);
    let loaded_phys: Vec<(&str, &[&str], Vec<Value>)> = phys_files
        .into_iter()
        .filter_map(|(filename, keys)| {
            let path = resolve_path(filename)?;
            let features = load_ne_features(&path)?;
            Some((*filename, *keys, features))
        })
        .collect();

    // Exact match across all ordered physical files first
    for (filename, keys, features) in &loaded_phys {
        let is_river = *filename == NE_PHYSICAL_RIVERS.0;
        if let Some(matched) = match_ne_features(features, keys, &phys_candidates, false) {
            if let Some(feat) =
                extract_matching_feature_boundary(features, matched, keys, is_river, query)
            {
                return Some(feat);
            }
        }
    }

    // Fuzzy match across ordered physical files
    for (filename, keys, features) in &loaded_phys {
        let is_river = *filename == NE_PHYSICAL_RIVERS.0;
        if let Some(matched) = match_ne_features(features, keys, &phys_candidates, true) {
            if let Some(feat) =
                extract_matching_feature_boundary(features, matched, keys, is_river, query)
            {
                return Some(feat);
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
    let mut all_lines: Vec<Vec<[f64; 2]>> = Vec::new();
    for feat in parsed.features {
        match feat.geometry {
            GeoGeometry::Polygon(rings) => {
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
            GeoGeometry::LineString(pts) => {
                if pts.len() >= 2 {
                    all_lines.push(pts);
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
            geometry: GeoGeometry::Polygon(all_rings),
        })
    } else if !all_lines.is_empty() {
        let mainstem = merge_or_longest_linestring(all_lines);
        let simp = crate::simplify::simplify_polyline(&mainstem, base_tol);
        if simp.len() >= 2 {
            Some(GeoFeature {
                name,
                geometry: GeoGeometry::LineString(simp),
            })
        } else {
            None
        }
    } else {
        None
    }
}
