use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::Path;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GeoError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("CSV error: {0}")]
    Csv(#[from] csv::Error),
    #[error("XML error: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("Unsupported geographic file extension: {0}")]
    UnsupportedFormat(String),
    #[error("HTTP error: {0}")]
    Http(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GeoFeature {
    pub name: Option<String>,
    pub geometry: GeoGeometry,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeoGeometry {
    Point([f64; 2]),
    LineString(Vec<[f64; 2]>),
    Polygon(Vec<Vec<[f64; 2]>>),
}

#[derive(Debug, Clone, Default)]
pub struct ImportResult {
    pub features: Vec<GeoFeature>,
    pub warnings: Vec<String>,
}

pub fn merge_or_longest_linestring(lines: Vec<Vec<[f64; 2]>>) -> Vec<[f64; 2]> {
    const ENDPOINT_EPS: f64 = 1e-4;

    let dist = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
    let line_len = |pts: &[[f64; 2]]| -> f64 {
        pts.windows(2).map(|w| dist(w[0], w[1])).sum()
    };

    let mut remaining: Vec<Vec<[f64; 2]>> =
        lines.into_iter().filter(|l| l.len() >= 2).collect();
    if remaining.is_empty() {
        return Vec::new();
    }
    if remaining.len() == 1 {
        return remaining.pop().unwrap();
    }

    let mut chains: Vec<Vec<[f64; 2]>> = Vec::new();
    while !remaining.is_empty() {
        // Seed each chain with the longest remaining segment for deterministic mainstem growth
        let seed_idx = remaining
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                line_len(a)
                    .partial_cmp(&line_len(b))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap();
        let mut chain = remaining.swap_remove(seed_idx);

        loop {
            let Some(&c_start) = chain.first() else { break };
            let Some(&c_end) = chain.last() else { break };

            // Pick the longest remaining segment that touches either end of `chain`
            let mut best: Option<(usize, u8, f64)> = None;
            for (i, seg) in remaining.iter().enumerate() {
                let s_start = seg[0];
                let s_end = seg[seg.len() - 1];
                let mode = if dist(c_end, s_start) <= ENDPOINT_EPS {
                    Some(0u8) // append as-is
                } else if dist(c_end, s_end) <= ENDPOINT_EPS {
                    Some(1u8) // reverse and append
                } else if dist(c_start, s_end) <= ENDPOINT_EPS {
                    Some(2u8) // prepend as-is
                } else if dist(c_start, s_start) <= ENDPOINT_EPS {
                    Some(3u8) // reverse and prepend
                } else {
                    None
                };
                if let Some(m) = mode {
                    let len = line_len(seg);
                    if best.map(|(_, _, bl)| len > bl).unwrap_or(true) {
                        best = Some((i, m, len));
                    }
                }
            }

            let Some((idx, mode, _)) = best else { break };
            let mut seg = remaining.swap_remove(idx);
            match mode {
                0 => chain.extend_from_slice(&seg[1..]),
                1 => {
                    seg.reverse();
                    chain.extend_from_slice(&seg[1..]);
                }
                2 => {
                    let mut prefix = seg[..seg.len() - 1].to_vec();
                    prefix.extend_from_slice(&chain);
                    chain = prefix;
                }
                _ => {
                    seg.reverse();
                    let mut prefix = seg[..seg.len() - 1].to_vec();
                    prefix.extend_from_slice(&chain);
                    chain = prefix;
                }
            }
        }

        chains.push(chain);
    }

    chains
        .into_iter()
        .max_by(|a, b| {
            line_len(a)
                .partial_cmp(&line_len(b))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.len().cmp(&b.len()))
        })
        .unwrap_or_default()
}

pub fn import_geo_file(path: &Path) -> Result<ImportResult, GeoError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let content = fs::read_to_string(path)?;
    match ext.as_str() {
        "geojson" | "json" => parse_geojson_str(&content),
        "kml" => parse_kml_str(&content),
        "gpx" => parse_gpx_str(&content),
        "csv" => parse_csv_str(&content),
        other => Err(GeoError::UnsupportedFormat(other.to_string())),
    }
}

pub fn parse_geojson_str(content: &str) -> Result<ImportResult, GeoError> {
    let val: Value = serde_json::from_str(content)?;
    let mut out = ImportResult::default();
    match val.get("type").and_then(Value::as_str) {
        Some("FeatureCollection") => {
            if let Some(arr) = val.get("features").and_then(Value::as_array) {
                for (i, feat) in arr.iter().enumerate() {
                    let name = feat
                        .get("properties")
                        .and_then(|p| {
                            p.get("name")
                                .or_else(|| p.get("NAME"))
                                .or_else(|| p.get("ADMIN"))
                        })
                        .and_then(Value::as_str)
                        .map(String::from);
                    if let Some(geom) = feat.get("geometry") {
                        parse_geojson_geometry(geom, name, i, &mut out);
                    } else {
                        out.warnings.push(format!("feature #{i}: missing geometry"));
                    }
                }
            }
        }
        Some("Feature") => {
            let name = val
                .get("properties")
                .and_then(|p| p.get("name"))
                .and_then(Value::as_str)
                .map(String::from);
            if let Some(geom) = val.get("geometry") {
                parse_geojson_geometry(geom, name, 0, &mut out);
            }
        }
        _ => {
            parse_geojson_geometry(&val, None, 0, &mut out);
        }
    }
    Ok(out)
}

pub(crate) fn parse_geojson_geometry(
    geom: &Value,
    name: Option<String>,
    idx: usize,
    out: &mut ImportResult,
) {
    let gtype = geom.get("type").and_then(Value::as_str).unwrap_or("");
    let coords = match geom.get("coordinates") {
        Some(c) => c,
        None => {
            out.warnings.push(format!("feature #{idx}: missing coordinates"));
            return;
        }
    };

    match gtype {
        "Point" => match parse_coord_pair(coords) {
            Some(pt) => out.features.push(GeoFeature {
                name,
                geometry: GeoGeometry::Point(pt),
            }),
            None => out.warnings.push(format!("feature #{idx}: invalid Point")),
        },
        "LineString" => {
            let pts = parse_coord_list(coords);
            if pts.len() >= 2 {
                out.features.push(GeoFeature {
                    name,
                    geometry: GeoGeometry::LineString(pts),
                });
            } else {
                out.warnings.push(format!("feature #{idx}: LineString has < 2 points"));
            }
        }
        "MultiLineString" => {
            if let Some(lines) = coords.as_array() {
                for l in lines {
                    let pts = parse_coord_list(l);
                    if pts.len() >= 2 {
                        out.features.push(GeoFeature {
                            name: name.clone(),
                            geometry: GeoGeometry::LineString(pts),
                        });
                    }
                }
            }
        }
        "Polygon" => {
            let rings = parse_rings(coords);
            if !rings.is_empty() {
                out.features.push(GeoFeature {
                    name,
                    geometry: GeoGeometry::Polygon(rings),
                });
            } else {
                out.warnings.push(format!("feature #{idx}: Polygon has empty rings"));
            }
        }
        "MultiPolygon" => {
            if let Some(polys) = coords.as_array() {
                let mut pushed = false;
                for p in polys {
                    let rings = parse_rings(p);
                    if !rings.is_empty() {
                        out.features.push(GeoFeature {
                            name: name.clone(),
                            geometry: GeoGeometry::Polygon(rings),
                        });
                        pushed = true;
                    }
                }
                if !pushed {
                    out.warnings.push(format!("feature #{idx}: MultiPolygon has empty rings"));
                }
            }
        }
        other => out
            .warnings
            .push(format!("feature #{idx}: unsupported geometry '{other}'")),
    }
}

fn parse_coord_pair(v: &Value) -> Option<[f64; 2]> {
    let arr = v.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    let lon = arr[0].as_f64()?;
    let lat = arr[1].as_f64()?;
    if lon.is_finite() && lat.is_finite() {
        Some([lon, lat])
    } else {
        None
    }
}

fn parse_coord_list(v: &Value) -> Vec<[f64; 2]> {
    v.as_array()
        .map(|arr| arr.iter().filter_map(parse_coord_pair).collect())
        .unwrap_or_default()
}

fn parse_rings(v: &Value) -> Vec<Vec<[f64; 2]>> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .map(parse_coord_list)
                .filter(|r| r.len() >= 3)
                .collect()
        })
        .unwrap_or_default()
}

fn parse_kml_str(content: &str) -> Result<ImportResult, GeoError> {
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);
    let mut out = ImportResult::default();
    let mut buf = Vec::new();
    let mut tag_stack: Vec<String> = Vec::new();
    let mut current_name: Option<String> = None;
    let mut current_geom_type: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if matches!(tag.as_str(), "Point" | "LineString" | "Polygon") {
                    current_geom_type = Some(tag.clone());
                }
                tag_stack.push(tag);
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "Placemark" {
                    current_name = None;
                    current_geom_type = None;
                }
                tag_stack.pop();
            }
            Ok(Event::Text(e)) => {
                let text = e
                    .unescape()
                    .map_err(|err| GeoError::Http(err.to_string()))?;
                let top = tag_stack.last().map(String::as_str).unwrap_or("");
                if top == "name" && tag_stack.iter().any(|t| t == "Placemark") {
                    current_name = Some(text.trim().to_string());
                } else if top == "coordinates" {
                    let pts = parse_kml_coords(text.as_ref());
                    match current_geom_type.as_deref() {
                        Some("Point") => {
                            if let Some(pt) = pts.first().copied() {
                                out.features.push(GeoFeature {
                                    name: current_name.clone(),
                                    geometry: GeoGeometry::Point(pt),
                                });
                            }
                        }
                        Some("LineString") => {
                            if pts.len() >= 2 {
                                out.features.push(GeoFeature {
                                    name: current_name.clone(),
                                    geometry: GeoGeometry::LineString(pts),
                                });
                            }
                        }
                        Some("Polygon") => {
                            if pts.len() >= 3 {
                                out.features.push(GeoFeature {
                                    name: current_name.clone(),
                                    geometry: GeoGeometry::Polygon(vec![pts]),
                                });
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(GeoError::Xml(err)),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn parse_kml_coords(text: &str) -> Vec<[f64; 2]> {
    text.split_whitespace()
        .filter_map(|token| {
            let mut parts = token.split(',');
            let lon = parts.next()?.parse::<f64>().ok()?;
            let lat = parts.next()?.parse::<f64>().ok()?;
            if lon.is_finite() && lat.is_finite() {
                Some([lon, lat])
            } else {
                None
            }
        })
        .collect()
}

fn parse_gpx_str(content: &str) -> Result<ImportResult, GeoError> {
    let mut reader = Reader::from_str(content);
    reader.config_mut().trim_text(true);
    let mut out = ImportResult::default();
    let mut buf = Vec::new();
    let mut current_name: Option<String> = None;
    let mut in_name = false;
    let mut trk_points: Vec<[f64; 2]> = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "name" {
                    in_name = true;
                } else if tag == "trkpt" || tag == "rtept" {
                    if let Some(pt) = parse_gpx_attrs(&e) {
                        trk_points.push(pt);
                    }
                } else if tag == "wpt" {
                    if let Some(pt) = parse_gpx_attrs(&e) {
                        out.features.push(GeoFeature {
                            name: current_name.clone(),
                            geometry: GeoGeometry::Point(pt),
                        });
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "trkpt" || tag == "rtept" {
                    if let Some(pt) = parse_gpx_attrs(&e) {
                        trk_points.push(pt);
                    }
                } else if tag == "wpt" {
                    if let Some(pt) = parse_gpx_attrs(&e) {
                        out.features.push(GeoFeature {
                            name: current_name.clone(),
                            geometry: GeoGeometry::Point(pt),
                        });
                    }
                }
            }
            Ok(Event::Text(e)) if in_name => {
                if let Ok(t) = e.unescape() {
                    current_name = Some(t.trim().to_string());
                }
            }
            Ok(Event::End(e)) => {
                let tag = String::from_utf8_lossy(e.name().as_ref()).to_string();
                if tag == "name" {
                    in_name = false;
                } else if tag == "trkseg" || tag == "rte" {
                    if trk_points.len() >= 2 {
                        out.features.push(GeoFeature {
                            name: current_name.clone(),
                            geometry: GeoGeometry::LineString(std::mem::take(&mut trk_points)),
                        });
                    } else {
                        trk_points.clear();
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => return Err(GeoError::Xml(err)),
            _ => {}
        }
        buf.clear();
    }
    Ok(out)
}

fn parse_gpx_attrs(e: &quick_xml::events::BytesStart<'_>) -> Option<[f64; 2]> {
    let mut lat = None;
    let mut lon = None;
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_ascii_lowercase();
        let val = attr.unescape_value().ok()?;
        match key.as_str() {
            "lat" => lat = val.parse::<f64>().ok(),
            "lon" | "lng" => lon = val.parse::<f64>().ok(),
            _ => {}
        }
    }
    let (lon, lat) = (lon?, lat?);
    if lon.is_finite() && lat.is_finite() {
        Some([lon, lat])
    } else {
        None
    }
}

fn parse_csv_str(content: &str) -> Result<ImportResult, GeoError> {
    let mut rdr = csv::Reader::from_reader(content.as_bytes());
    let headers = rdr.headers()?.clone();
    let find_col = |names: &[&str]| {
        headers.iter().position(|h| {
            let low = h.trim().to_ascii_lowercase();
            names.iter().any(|n| low == *n)
        })
    };

    let lat_idx = find_col(&["lat", "latitude"]);
    let lon_idx = find_col(&["lon", "lng", "longitude"]);
    let name_idx = find_col(&["name", "label", "title"]);

    let (Some(lat_idx), Some(lon_idx)) = (lat_idx, lon_idx) else {
        return Ok(ImportResult {
            features: Vec::new(),
            warnings: vec!["CSV missing required lat/lon columns".into()],
        });
    };

    let mut out = ImportResult::default();
    for (row_idx, record) in rdr.records().enumerate() {
        match record {
            Ok(rec) => {
                let lat = rec.get(lat_idx).and_then(|s| s.trim().parse::<f64>().ok());
                let lon = rec.get(lon_idx).and_then(|s| s.trim().parse::<f64>().ok());
                match (lon, lat) {
                    (Some(lon), Some(lat)) if lon.is_finite() && lat.is_finite() => {
                        let name = name_idx
                            .and_then(|i| rec.get(i))
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        out.features.push(GeoFeature {
                            name,
                            geometry: GeoGeometry::Point([lon, lat]),
                        });
                    }
                    _ => out
                        .warnings
                        .push(format!("csv row {}: invalid lat/lon", row_idx + 1)),
                }
            }
            Err(err) => out.warnings.push(format!("csv row {}: {err}", row_idx + 1)),
        }
    }
    Ok(out)
}
