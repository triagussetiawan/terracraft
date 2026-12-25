# TerraCraft Design Spec: GEO-02 Water & Physical Borders (Seas, Straits, Lakes, Rivers, & Regions)

> **Date:** 2026-12-25  
> **Task ID:** `GEO-02`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-geo`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

Currently `fetch_boundary` prioritizes Natural Earth `admin_0`/`admin_1` (countries/provinces) and falls back to OSM Nominatim (`Polygon`/`MultiPolygon`/`LineString`). Many seas, straits, oceans, and mountain regions are only `Point`s in OSM, and major rivers are often `MultiLineString`s (currently skipped by Nominatim parsing). `GEO-02` adds on-demand offline-cached **Natural Earth 10m Physical** datasets (marine seas/straits, lakes, rivers, and physical regions) plus `MultiLineString` river mainstem support so searching seas, lakes, rivers, or mountain ranges works in 1 click in both the desktop UI and MCP.

---

## 2. Technical Design

### 2.1 Natural Earth 10m Physical Datasets & On-Demand Cache (`crates/tc-geo/src/search.rs`)
Extend Natural Earth lookup with 4 official open-source GeoJSON files from `nvkelso/natural-earth-vector` (`https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/<file>`), cached locally in `<cache_dir>/natural_earth/<file>`:
1. `ne_10m_geography_marine_polys.geojson` — Oceans, seas, straits, gulfs, bays (Polygon/MultiPolygon; name keys: `name`, `name_en`, `name_id`, `namealt`, `NAME`, `NAME_EN`).
2. `ne_10m_lakes.geojson` — Major lakes & inland seas (Polygon/MultiPolygon; name keys: `name`, `name_en`, `name_id`, `name_alt`, `NAME`, `NAME_EN`).
3. `ne_10m_rivers_lake_centerlines.geojson` — Major world rivers (LineString/MultiLineString; name keys: `name`, `name_en`, `name_id`, `name_alt`, `NAME`, `NAME_EN`).
4. `ne_10m_geography_regions_polys.geojson` — Mountain ranges, deserts, plateaus, basins (Polygon/MultiPolygon; name keys: `name`, `name_en`, `name_id`, `NAME`, `NAME_EN`).

**Lookup & lazy download behavior:**
- First check local `admin_0` / `admin_1` (existing instant offline path for countries/provinces).
- Next check local `natural_earth/` physical files; if a query looks like a water/physical feature (contains keywords like `sea`, `ocean`, `strait`, `gulf`, `bay`, `channel`, `lake`, `river`, `laut`, `samudra`, `selat`, `teluk`, `danau`, `sungai`, `desert`, `mountains`, `alps`, `himalaya`, `sahara`) OR if Nominatim returns no polygon/line boundary, lazily download the relevant Natural Earth physical GeoJSON file once into `<cache_dir>/natural_earth/` (atomic temp-write, `USER_AGENT`) and search it!
- Add a clean pure helper `normalize_physical_query(q: &str) -> Vec<String>` generating normalized lookup candidates (e.g. Indonesian/English aliases: `"selat malaka"` -> `"strait of malacca"`, `"laut jawa"` -> `"java sea"`, `"laut cina selatan"` -> `"south china sea"`, `"samudra hindia"` -> `"indian ocean"`, `"samudra pasifik"` -> `"pacific ocean"`, `"sungai X"` / `"X river"` -> `"X"`, `"danau X"` / `"lake X"` -> `"X"`).
- Add `pub enum FeatureCategory { Land, Water, River }` (or lightweight `is_water_query` / `GeoFeature::category` helper) so callers can optionally apply water-blue default colors for seas/lakes/rivers instead of red land borders.

### 2.2 `MultiLineString` Support & River Mainstem Extraction (`crates/tc-geo/src/{formats.rs,search.rs}`)
- In `tc-geo/src/formats.rs` (`parse_geojson`): ensure `"MultiLineString"` extracts all component polylines (and export a pure helper `merge_or_longest_linestring(lines: Vec<Vec<[f64; 2]>>) -> Vec<[f64; 2]>` that stitches contiguous segments sharing endpoints within `1e-4 deg` and returns the longest continuous mainstem!).
- In `tc-geo/src/search.rs` (Nominatim fallback & Natural Earth river parsing): accept `"MultiLineString"` alongside `"Polygon"`, `"MultiPolygon"`, and `"LineString"`, producing a clean simplified `GeoGeometry::LineString(mainstem)`.

### 2.3 Desktop UI & MCP Parity (`tc-app`, `tc-mcp`)
- **`tc-app/src/app.rs`:**
  - When `+ Border` creates a `LayerKind::Route` from a `GeoGeometry::LineString` (river), use clean river styling (`color: [72, 180, 255, 255]`, `width: 4.0`, `arrow_head: false`).
  - When `+ Border` creates a `LayerKind::Polygon` for a water query (sea/strait/lake/gulf/ocean), use clean water-blue defaults (`fill: [56, 152, 236, 95]`, `stroke: [96, 192, 255, 255]`).
- **`tc-mcp/src/tools.rs`:**
  - Fix `add_border_layer`: when `fetch_boundary` returns `GeoGeometry::LineString(points)` (e.g., a river like `"Nile"` or `"Amazon River"`), create a **`LayerKind::Route`** (with `arrow_head: false`, water-blue default if `stroke` omitted, preserving `draw_on_s`, `fade_in_s`, `fade_out_s`, `motion_blur`) instead of wrapping the river in a closed `LayerKind::Polygon`!
  - Surface `"route"` vs `"polygon"` cleanly in the returned JSON from `add_border_layer`. Keep 19 tools unchanged.

---

## 3. Verification Plan
- Unit tests:
  1. `tc-geo`: `normalize_physical_query` maps `"Selat Malaka"` -> `"strait of malacca"`, `"Laut Jawa"` -> `"java sea"`, `"Sungai Nil"` -> `"nil"`/`"nile"`, `"Danau Toba"` -> `"toba"`.
  2. `tc-geo`: `merge_or_longest_linestring` stitches connected `MultiLineString` river segments into one continuous mainstem and discards short disconnected tributaries.
  3. `tc-geo`: Local `find_natural_earth_boundary` test with synthetic temp `ne_10m_geography_marine_polys.geojson` (Strait of Malacca polygon) and `ne_10m_rivers_lake_centerlines.geojson` (MultiLineString river) returns `Polygon` and `LineString` respectively.
  4. `tc-mcp`: `add_border_layer` with a cached `LineString` river boundary creates a `LayerKind::Route` (not a closed `Polygon`) and renders cleanly via `render_frame_png`.
- Run `cargo test --workspace`, `cargo test --release -p tc-geo -p tc-mcp`, and rebuild release binaries.
