# TerraCraft v1.0 MVP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build `TerraCraft` v1.0 MVP — a lightweight, native Rust Windows desktop app for creating map animation videos (9:16 / 16:9 @ 30 fps) with free pan/zoom/pitch/bearing camera keyframes, location search, GeoJSON/KML/GPX/CSV import, 3D-anchored elements, audio tracks, and crisp H.264 MP4 export without After Effects.

**Architecture:** Standalone Cargo workspace in `terracraft/` split into 8 focused crates (`tc-core`, `tc-geo`, `tc-tiles`, `tc-anim`, `tc-audio`, `tc-render`, `tc-export`, `tc-app`). A single GPU renderer (`wgpu` over DX12/Vulkan for Radeon Vega 7 iGPU) drives both the live `eframe`/`egui` preview viewport and the headless offscreen exporter that pipes raw RGBA frames straight into `ffmpeg` (`libx264`). All project state serializes to human-readable `.terracraft.json` with atomic writes and command-based undo/redo.

**Tech Stack:** Rust 1.99 (`cargo`), `eframe` + `egui`, `wgpu`, `lyon`, `cosmic-text`, `resvg`, `image`, `tokio`, `reqwest`, `serde` + `serde_json`, `symphonia`, `hound`, `rodio`, `chrono`/`uuid`, FFmpeg 9.1 CLI (already installed on PATH).

**Spec:** [docs/PRD.md](../../PRD.md) (Fase 1 — `v1.0 MVP`)

## Global Constraints

- Standalone git repository at `terracraft/` (do NOT `git init` in the workspace root, which contains unrelated sibling directories including `GEOlayers3 1_5_3_build813` and `Add Keys.reg`).
- Target platform & hardware: Windows 10/11 x64, AMD Ryzen 5 5600G, 16 GB RAM, Radeon Vega 7 iGPU (`AMD Radeon(TM) Graphics`).
- Language: Full Rust desktop native; external dependency limited to `ffmpeg` CLI for H.264 encoding.
- Output specs: `9:16` (`1080×1920`) and `16:9` (`1920×1080`), fixed `30 fps`, MP4 H.264 (`libx264`, `yuv420p`).
- Data sources: 100% free/open-source, zero required API keys (Esri `World_Imagery`, OpenFreeMap/OSM vector/raster, Natural Earth 10m, Photon, Nominatim, Overpass). All HTTP clients send `User-Agent: TerraCraft/0.1 (local desktop map studio)` and respect rate limits.
- Performance budgets: idle RAM `< 250 MB`, editing RAM `< 3.5 GB`, preview target `30 fps` (`≤ 33.3 ms/frame` in Draft mode), release binary `< 50 MB` (excluding FFmpeg and tile cache).
- UI theme: Dark mode only in v1.0.
- Non-goals (do not add): NLE multicam/ripple editing, VFX node graph, chroma key, full color grading wheels, 3D modeling, AE plugin compatibility (`.aex`/`.jsxbin`/CEP), audio DAW effects, accounts/cloud sync, local headless CLI mode, 3D Globe/Terrain/Colab Bundle (deferred to v1.5 / v2.0).

## Review Focus

1. **Antimeridian & pole clamping:** longitude wrapping across `±180°` (e.g. `179° → -179°`) and latitude outside `±85.05112878°` must take the shortest angular path and never produce `NaN` or panic. *(Pinned in Task 2 & Task 5.)*
2. **Corrupt HTTP responses & offline tile fallbacks:** 429/500/HTML bodies or timeouts must never be cached as valid PNG/JPG tiles or panic the renderer; missing zoom tiles fall back cleanly to lower-zoom parent tiles. *(Pinned in Task 4.)*
3. **Malformed geographic inputs:** GeoJSON with missing/invalid coordinates, empty rings, KML/GPX missing optional tags, or CSV rows with non-numeric `lat`/`lon` must skip bad entries and return structured warnings without panicking. *(Pinned in Task 2.)*
4. **Atomic project save & crash recovery:** saving `.terracraft.json` writes to a sibling `.tmp` file, flushes, and renames atomically so an interrupted write never truncates or corrupts the user's project. *(Pinned in Task 1.)*
5. **FFmpeg pipe backpressure, cancellation & zero-audio projects:** exporting multi-scene timelines (including 7–13 min length) streams one frame at a time with zero full-video RAM buffering, kills the child `ffmpeg` process cleanly on cancel, and exports valid MP4 even when `audio_tracks` is empty. *(Pinned in Task 8.)*

---

## File Structure (`terracraft/`)

```text
terracraft/
├── Cargo.toml                         # Workspace root (8 crates, release LTO/strip)
├── .gitignore
├── crates/
│   ├── tc-core/src/
│   │   ├── lib.rs
│   │   ├── project.rs                 # Project, Scene, Camera, Layer, AudioTrack, Anchor types
│   │   ├── history.rs                 # Command-based Undo/Redo stack
│   │   └── storage.rs                 # Atomic JSON save/load + auto-save backup
│   ├── tc-geo/src/
│   │   ├── lib.rs
│   │   ├── projection.rs              # Web Mercator math, clamping, bbox helpers
│   │   ├── formats.rs                 # .geojson, .kml, .gpx, .csv parsers + warnings
│   │   ├── simplify.rs                # Douglas-Peucker simplifier
│   │   └── search.rs                  # Photon + Nominatim (+polygon_geojson) + rate limiter
│   ├── tc-tiles/src/
│   │   ├── lib.rs
│   │   ├── basemap.rs                 # Basemap definitions (Esri Sat, Dark, Light, OSM)
│   │   ├── frustum.rs                 # Visible tile coordinate & LOD selector
│   │   ├── cache.rs                   # Disk LRU tile cache with byte cap
│   │   └── fetcher.rs                 # Async HTTP tile fetcher + parent fallback + wait helper
│   ├── tc-anim/src/
│   │   ├── lib.rs
│   │   ├── easing.rs                  # Linear, ease in/out, smooth_fly_to, cubic Bezier eval
│   │   ├── camera.rs                  # Keyframe interpolation (shortest lon/bearing wrap)
│   │   └── anchor.rs                  # 3D camera matrix + flat/billboard/follow_path projection
│   ├── tc-audio/src/
│   │   ├── lib.rs
│   │   ├── decode.rs                  # Symphonia decoder + peak waveform bin generator
│   │   └── mix.rs                     # Offline multi-track mixdown to 48 kHz stereo WAV
│   ├── tc-render/src/
│   │   ├── lib.rs
│   │   ├── gpu.rs                     # wgpu device/queue/surface + offscreen RGBA target
│   │   ├── tiles_pass.rs              # Textured 2.5D tile quad rendering
│   │   ├── vector_pass.rs             # lyon polygon fill/stroke/dim-outside/route draw-on
│   │   ├── anchor_pass.rs             # PNG/SVG images + cosmic-text labels/pins
│   │   └── scene.rs                   # Frame compositor shared by preview & export
│   ├── tc-export/src/
│   │   ├── lib.rs
│   │   └── mp4.rs                     # Multi-scene frame stepper, cancel flag, FFmpeg pipe
│   └── tc-app/src/
│       ├── main.rs                    # eframe dark-mode entry point
│       ├── app.rs                     # App state, frame loop, undo/redo, auto-save timer
│       ├── audio_play.rs              # rodio real-time preview playback controller
│       ├── viewport.rs                # Pan/zoom/pitch/bearing + manual draw tool
│       └── panels.rs                  # Top bar, search, layers, inspector, timeline, export dialog
└── tests/
    └── fixtures/                      # Small synthetic GeoJSON/KML/GPX/CSV/PNG/WAV fixtures
```

---

### Task 1: Workspace Scaffold & `tc-core` (Project Schema, Undo/Redo, Atomic Storage)

**Files:**
- Create: `terracraft/Cargo.toml`
- Create: `terracraft/.gitignore`
- Create: `terracraft/crates/tc-core/Cargo.toml`
- Create: `terracraft/crates/tc-core/src/lib.rs`
- Create: `terracraft/crates/tc-core/src/project.rs`
- Create: `terracraft/crates/tc-core/src/history.rs`
- Create: `terracraft/crates/tc-core/src/storage.rs`
- Test: `terracraft/crates/tc-core/tests/core_tests.rs`

**Interfaces:**
- Produces:
  - `Project { schema_version: u32, meta: ProjectMeta, settings: ProjectSettings, scenes: Vec<Scene>, audio_tracks: Vec<AudioTrack> }`
  - `ProjectMeta { title: String, aspect: AspectRatio, width: u32, height: u32, fps: u32 }` (`AspectRatio::Portrait9x16` → `1080×1920`, `Landscape16x9` → `1920×1080`, default `fps: 30`)
  - `ProjectSettings { basemap_id: String, cache_limit_mb: u64, draft_preview: bool }`
  - `Scene { id: String, name: String, duration_s: f64, transition_out: SceneTransition, camera_keyframes: Vec<CameraKeyframe>, layers: Vec<Layer> }`
  - `CameraKeyframe { t: f64, lon: f64, lat: f64, zoom: f64, pitch: f64, bearing: f64, roll: f64, fov: f64, ease: EasingKind }`
  - `Anchor { lon: f64, lat: f64, height: f64, orientation: OrientationMode }` (`FlatOnMap`, `Billboard`, `FollowPath`)
  - `Layer { id: String, name: String, visible: bool, locked: bool, in_s: f64, out_s: f64, kind: LayerKind }` (`Polygon`, `Route`, `Text`, `Pin`, `Image`)
  - `AudioTrack { id: String, name: String, role: AudioRole, path: PathBuf, start_s: f64, volume: f32, fade_in_s: f64, fade_out_s: f64 }`
  - `HistoryStack::new(max_steps: usize)`, `push(&mut self, prev: Project, next: Project)`, `undo(&mut self, current: Project) -> Option<Project>`, `redo(&mut self, current: Project) -> Option<Project>`
  - `save_project_atomic(path: &Path, project: &Project) -> Result<(), StorageError>`
  - `load_project(path: &Path) -> Result<Project, StorageError>`
  - `write_autosave(project_path: &Path, project: &Project) -> Result<PathBuf, StorageError>`
  - `detect_newer_autosave(project_path: &Path) -> Option<PathBuf>`

- [ ] **Step 1: Initialize standalone git repo and write failing tests in `terracraft/crates/tc-core/tests/core_tests.rs`**

```rust
// Assert:
// 1. project_roundtrip_json: Project::default_portrait() serializes to .terracraft.json matching schema_version == 1, 1080x1920, 30 fps, and deserializes identically.
// 2. history_undo_redo_respects_order_and_clears_redo_on_new_push.
// 3. atomic_save_leaves_no_tmp_file_and_preserves_previous_on_load_error.
// 4. autosave_recovery_detects_newer_backup_file.
```

- [ ] **Step 2: Create minimal Cargo workspace + empty `tc-core` crate stub, run test to confirm failure**

Run: `git -C terracraft init; cargo test --manifest-path terracraft/Cargo.toml -p tc-core`
Expected: FAIL (types/functions missing).

- [ ] **Step 3: Implement `project.rs`, `history.rs`, and `storage.rs`**

Use `serde`/`serde_json` pretty JSON (`2`-space indent). `save_project_atomic` writes to `<name>.tmp`, calls `file.sync_all()`, then `std::fs::rename()` (removing existing target on Windows if needed via `persist` or `tempfile::NamedTempFile::persist`). Ignore invalid `schema_version > 1` with `StorageError::UnsupportedSchema(v)`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-core`
Expected: PASS (all 4 tests green).

- [ ] **Step 5: Commit**

```bash
git -C terracraft add .
git -C terracraft commit -m "feat(tc-core): add project schema, undo/redo stack, and atomic storage"
```

---

### Task 2: `tc-geo` Core Math, Format Parsers & Simplifier

**Files:**
- Create: `terracraft/crates/tc-geo/Cargo.toml`
- Create: `terracraft/crates/tc-geo/src/lib.rs`
- Create: `terracraft/crates/tc-geo/src/projection.rs`
- Create: `terracraft/crates/tc-geo/src/formats.rs`
- Create: `terracraft/crates/tc-geo/src/simplify.rs`
- Create: `terracraft/tests/fixtures/{sample.geojson,bad.geojson,sample.kml,sample.gpx,sample.csv}`
- Test: `terracraft/crates/tc-geo/tests/geo_tests.rs`

**Interfaces:**
- Produces:
  - `pub const MAX_MERCATOR_LAT: f64 = 85.05112878;`
  - `lonlat_to_mercator(lon: f64, lat: f64) -> (f64, f64)` (normalized `[0.0, 1.0]`, clamps `lat` to `±MAX_MERCATOR_LAT`, wraps `lon` into `[-180.0, 180.0)`)
  - `mercator_to_lonlat(mx: f64, my: f64) -> (f64, f64)`
  - `shortest_lon_delta(from_lon: f64, to_lon: f64) -> f64` (returns delta in `[-180.0, 180.0]`)
  - `GeoFeature { name: Option<String>, geometry: GeoGeometry }` (`Point([f64; 2])`, `LineString(Vec<[f64; 2]>)`, `Polygon(Vec<Vec<[f64; 2]>>)`)
  - `ImportResult { features: Vec<GeoFeature>, warnings: Vec<String> }`
  - `import_geo_file(path: &Path) -> Result<ImportResult, GeoError>` (dispatches `.geojson`/`.json`, `.kml`, `.gpx`, `.csv`)
  - `simplify_polyline(points: &[[f64; 2]], tolerance: f64) -> Vec<[f64; 2]>` (Douglas-Peucker)
  - `compute_bbox(features: &[GeoFeature]) -> Option<[f64; 4]>` (`[min_lon, min_lat, max_lon, max_lat]`)

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-geo/tests/geo_tests.rs`**

Tests must assert:
- `mercator_roundtrip_and_pole_clamp`: `(114.5, 1.4)` round-trips within `1e-9`; `lat = 90.0` and `lat = -90.0` clamp to `±MAX_MERCATOR_LAT` with finite output (no `NaN`/`Inf`).
- `shortest_lon_delta_crosses_antimeridian`: `shortest_lon_delta(179.0, -179.0) == 2.0`, `shortest_lon_delta(-179.0, 179.0) == -2.0`.
- `import_geojson_kml_gpx_csv_valid`: each fixture returns expected feature count and geometry types.
- `import_malformed_inputs_skip_bad_rows_with_warnings`: `bad.geojson` (missing coords, empty ring) and CSV with non-numeric row return valid items + `warnings.len() >= 1` without panicking.
- `simplify_polyline_reduces_collinear_points`: straight 100-point line simplifies to 2 endpoints; curved polyline preserves endpoints and stays within tolerance.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-geo`
Expected: FAIL.

- [ ] **Step 3: Implement `projection.rs`, `formats.rs` (`geojson` crate + `quick-xml` for KML/GPX + `csv` crate), and `simplify.rs`**

Keep CSV detection case-insensitive for `lat`/`latitude`, `lon`/`lng`/`longitude`, and optional `name`/`label`. Always guard every parsed coordinate with `is_finite()`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-geo`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-geo tests/fixtures
git -C terracraft commit -m "feat(tc-geo): add Mercator projection, geo format importers, and simplifier"
```

---

### Task 3: `tc-geo` Search Client (Photon + Nominatim + Rate Limiter + Cache)

**Files:**
- Modify: `terracraft/crates/tc-geo/Cargo.toml` (add `reqwest`, `tokio`)
- Create: `terracraft/crates/tc-geo/src/search.rs`
- Modify: `terracraft/crates/tc-geo/src/lib.rs`
- Test: `terracraft/crates/tc-geo/tests/search_tests.rs`

**Interfaces:**
- Produces:
  - `SearchResult { display_name: String, lon: f64, lat: f64, bbox: Option<[f64; 4]>, category: String, osm_id: Option<String> }`
  - `SearchClient::new(cache_dir: PathBuf) -> Self`
  - `SearchClient::parse_photon_json(json: &str) -> Result<Vec<SearchResult>, GeoError>`
  - `SearchClient::parse_nominatim_json(json: &str) -> Result<Vec<SearchResult>, GeoError>`
  - `async fn search(&self, query: &str) -> Result<Vec<SearchResult>, GeoError>` (Photon primary, Nominatim fallback, cached to disk by normalized query)
  - `async fn fetch_boundary_geojson(&self, query: &str) -> Result<Option<GeoFeature>, GeoError>` (Nominatim `polygon_geojson=1`, enforces `≥ 1000 ms` minimum spacing between live Nominatim requests, disk cached)

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-geo/tests/search_tests.rs`**

Assert:
- `parse_photon_sample_extracts_lon_lat_bbox_name`
- `parse_nominatim_sample_parses_string_coords_and_bbox` (Nominatim returns `lat`/`lon` as JSON strings and `boundingbox` as `[south, north, west, east]`).
- `search_cache_hit_avoids_network_for_identical_query`
- `rate_limiter_spaces_consecutive_calls` (two live acquire calls take `>= 1000 ms` with configurable duration in unit test).

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-geo --test search_tests`
Expected: FAIL.

- [ ] **Step 3: Implement `search.rs`**

Use `User-Agent: TerraCraft/0.1 (local desktop map studio)`. Store cached JSON under `<cache_dir>/search/<sha256_or_sanitized_key>.json`. Expose `RateLimiter::new(Duration::from_millis(1100))` for Nominatim calls.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-geo`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add crates/tc-geo
git -C terracraft commit -m "feat(tc-geo): add Photon/Nominatim search client with cache and rate limiter"
```

---

### Task 4: `tc-tiles` (LOD Frustum, Disk LRU Cache, Async Fetcher & Fallback)

**Files:**
- Create: `terracraft/crates/tc-tiles/Cargo.toml`
- Create: `terracraft/crates/tc-tiles/src/lib.rs`
- Create: `terracraft/crates/tc-tiles/src/basemap.rs`
- Create: `terracraft/crates/tc-tiles/src/frustum.rs`
- Create: `terracraft/crates/tc-tiles/src/cache.rs`
- Create: `terracraft/crates/tc-tiles/src/fetcher.rs`
- Test: `terracraft/crates/tc-tiles/tests/tiles_tests.rs`

**Interfaces:**
- Consumes: `tc_geo::projection::lonlat_to_mercator`
- Produces:
  - `TileCoord { z: u8, x: u32, y: u32 }`
  - `BasemapSpec { id: &'static str, name: &'static str, url_template: &'static str, max_zoom: u8, attribution: &'static str }` (`esri_world_imagery`, `osm_standard`, `carto_dark`, `carto_light`)
  - `visible_tiles(lon: f64, lat: f64, zoom: f64, width: u32, height: u32, max_zoom: u8) -> Vec<TileCoord>`
  - `parent_tile(coord: TileCoord) -> Option<TileCoord>`
  - `DiskTileCache::new(root: PathBuf, max_bytes: u64) -> Self`, `get(&self, basemap: &str, coord: TileCoord) -> Option<Vec<u8>>`, `put(&self, basemap: &str, coord: TileCoord, bytes: &[u8]) -> Result<(), TileError>`, `evict_over_limit(&self) -> Result<u64, TileError>`
  - `is_valid_image_bytes(bytes: &[u8]) -> bool` (checks PNG/JPEG/WebP magic header)
  - `TileManager::new(cache: DiskTileCache, max_concurrency: usize) -> Self`
  - `TileManager::get_or_request(&self, basemap: &BasemapSpec, coord: TileCoord) -> TileLookup` (`Ready(Arc<RgbaImage>)`, `Fallback { image: Arc<RgbaImage>, tile: TileCoord }`, `Pending`)
  - `async fn ensure_tiles_for_view(&self, basemap: &BasemapSpec, tiles: &[TileCoord], timeout: Duration) -> Vec<TileCoord>` (blocks exporter until target-zoom tiles are decoded or timed out)

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-tiles/tests/tiles_tests.rs`**

Assert:
- `visible_tiles_wraps_x_across_antimeridian_and_clamps_y`
- `parent_tile_divides_xy_by_2_and_none_at_z0`
- `invalid_html_error_body_is_rejected_by_image_validation_and_never_cached`
- `disk_cache_evicts_oldest_tiles_when_exceeding_max_bytes`
- `lookup_falls_back_to_parent_tile_when_child_missing`

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-tiles`
Expected: FAIL.

- [ ] **Step 3: Implement `basemap.rs`, `frustum.rs`, `cache.rs`, and `fetcher.rs`**

Use `tokio::sync::Semaphore::new(4)` for polite concurrency, write tiles atomically via `.tmp` + rename, validate magic headers (`\x89PNG`, `\xFF\xD8\xFF`, `RIFF....WEBP`) before writing cache, and keep a small in-memory `lru` cache of decoded `Arc<RgbaImage>` (capped at e.g. 256 tiles ≈ 67 MB for 256×256 RGBA) to stay well under the 3.5 GB RAM budget.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-tiles`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-tiles
git -C terracraft commit -m "feat(tc-tiles): add frustum LOD, validated disk LRU cache, and async fetcher"
```

---

### Task 5: `tc-anim` (Easing, Camera Interpolation, Path Progress & 3D Anchor Projection)

**Files:**
- Create: `terracraft/crates/tc-anim/Cargo.toml`
- Create: `terracraft/crates/tc-anim/src/lib.rs`
- Create: `terracraft/crates/tc-anim/src/easing.rs`
- Create: `terracraft/crates/tc-anim/src/camera.rs`
- Create: `terracraft/crates/tc-anim/src/anchor.rs`
- Test: `terracraft/crates/tc-anim/tests/anim_tests.rs`

**Interfaces:**
- Consumes: `tc_core::project::{CameraKeyframe, EasingKind, Anchor, OrientationMode}`, `tc_geo::projection::{lonlat_to_mercator, shortest_lon_delta}`
- Produces:
  - `CameraState { lon: f64, lat: f64, zoom: f64, pitch: f64, bearing: f64, roll: f64, fov: f64 }`
  - `eval_easing(kind: EasingKind, u: f64) -> f64` (handles `Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `SmoothFlyTo`, `CubicBezier([f64; 4])`)
  - `evaluate_camera(keyframes: &[CameraKeyframe], t: f64) -> CameraState` (uses `shortest_lon_delta` for both `lon` and `bearing`, dips `zoom` smoothly on long `SmoothFlyTo` spans)
  - `camera_view_proj(state: &CameraState, width: f32, height: f32) -> glam::Mat4`
  - `sample_path_at(points: &[[f64; 2]], progress: f64) -> ([f64; 2], f64)` (returns `(lonlat, heading_rad)` for `FollowPath`)
  - `project_anchor(cam: &CameraState, anchor: &Anchor, path_heading_rad: Option<f64>, width: f32, height: f32) -> Option<AnchorScreenTransform>` (`screen_pos: glam::Vec2`, `scale: f32`, `rotation_rad: f32`, `model_matrix: glam::Mat4`, `depth: f32`)

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-anim/tests/anim_tests.rs`**

Assert:
- `easing_endpoints_and_monotonic_presets` (`eval_easing(_, 0.0) == 0.0`, `eval_easing(_, 1.0) == 1.0`).
- `camera_interp_wraps_across_antimeridian_and_bearing_350_to_10` (`t = 0.5` lands at `lon = 180.0 / -180.0` and `bearing = 0.0`).
- `smooth_fly_to_zooms_out_at_midpoint_for_distant_targets` (`mid.zoom < start.zoom.min(end.zoom)`).
- `anchor_stays_locked_at_screen_center_when_camera_tilts_and_rotates` (anchor matching camera `(lon, lat)` at `height = 0` projects to `(width/2, height/2)` across `pitch = 0, 30, 50` and `bearing = 0, 45, 180`).
- `follow_path_heading_tracks_east_and_north_segments`.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-anim`
Expected: FAIL.

- [ ] **Step 3: Implement `easing.rs`, `camera.rs`, and `anchor.rs` using `glam`**

Match `map-animation-demo`'s Web Mercator projection intuition: map plane at `z = 0` scaled by `512.0 * 2.0_f64.powf(zoom)` pixels, camera tilted by `pitch` and rotated by `bearing` / `roll`, anchor `height` offsets along `+z` (toward camera normal). Return `None` for points clipped behind the near plane (`w <= 0.001`).

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-anim`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-anim
git -C terracraft commit -m "feat(tc-anim): add camera easing, antimeridian interpolation, and 3D anchor math"
```

---

### Task 6: `tc-audio` (Decode, Waveform Peaks & Offline WAV Mixdown)

**Files:**
- Create: `terracraft/crates/tc-audio/Cargo.toml`
- Create: `terracraft/crates/tc-audio/src/lib.rs`
- Create: `terracraft/crates/tc-audio/src/decode.rs`
- Create: `terracraft/crates/tc-audio/src/mix.rs`
- Test: `terracraft/crates/tc-audio/tests/audio_tests.rs`

**Interfaces:**
- Consumes: `tc_core::project::AudioTrack`
- Produces:
  - `DecodedAudio { sample_rate: u32, channels: u16, samples: Vec<f32> }` (interleaved stereo normalized `[-1.0, 1.0]`)
  - `decode_audio_file(path: &Path) -> Result<DecodedAudio, AudioError>` (via `symphonia`)
  - `waveform_peaks(audio: &DecodedAudio, bins: usize) -> Vec<f32>`
  - `mix_tracks_to_wav(tracks: &[AudioTrack], total_duration_s: f64, out_wav: &Path) -> Result<(), AudioError>` (48 kHz stereo PCM 16-bit via `hound`, linear fade-in/out, soft clip clamp to `[-1.0, 1.0]`, writes silent track if `tracks` empty)

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-audio/tests/audio_tests.rs`**

Generate temporary sine-wave WAVs in the test using `hound`, then assert:
- `decode_wav_returns_expected_sample_count_and_peaks`
- `mix_tracks_applies_start_offset_volume_and_fade_envelope`
- `mix_empty_tracks_writes_valid_silent_wav_matching_duration`

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-audio`
Expected: FAIL.

- [ ] **Step 3: Implement `decode.rs` and `mix.rs`**

Resample non-48 kHz tracks with simple linear interpolation for v1.0 so offline mixdown stays fast and dependency-light.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-audio`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-audio
git -C terracraft commit -m "feat(tc-audio): add Symphonia decode, waveform peaks, and offline WAV mixdown"
```

---

### Task 7: `tc-render` (`wgpu` 2.5D Map, Vector, Anchor & Text Compositor)

**Files:**
- Create: `terracraft/crates/tc-render/Cargo.toml`
- Create: `terracraft/crates/tc-render/src/lib.rs`
- Create: `terracraft/crates/tc-render/src/gpu.rs`
- Create: `terracraft/crates/tc-render/src/tiles_pass.rs`
- Create: `terracraft/crates/tc-render/src/vector_pass.rs`
- Create: `terracraft/crates/tc-render/src/anchor_pass.rs`
- Create: `terracraft/crates/tc-render/src/scene.rs`
- Test: `terracraft/crates/tc-render/tests/render_tests.rs`

**Interfaces:**
- Consumes: `tc_core::project::{Scene, Layer, LayerKind}`, `tc_anim::camera::{CameraState, camera_view_proj}`, `tc_anim::anchor::project_anchor`, `tc_tiles::fetcher::TileManager`
- Produces:
  - `GpuContext::new_headless() -> Result<Self, RenderError>` (also supports sharing existing `egui_wgpu` `Device`/`Queue`)
  - `RenderConfig { width: u32, height: u32, draft: bool }`
  - `SceneRenderer::new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self`
  - `SceneRenderer::render_to_view(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView, scene: &Scene, time_s: f64, cam: &CameraState, basemap: &BasemapSpec, tiles: &TileManager, cfg: RenderConfig)`
  - `SceneRenderer::render_rgba_bytes(&mut self, ctx: &GpuContext, scene: &Scene, time_s: f64, cam: &CameraState, basemap: &BasemapSpec, tiles: &TileManager, cfg: RenderConfig) -> Result<Vec<u8>, RenderError>` (length `width * height * 4`, handles `wgpu` row padding alignment)

- [ ] **Step 1: Write failing test in `terracraft/crates/tc-render/tests/render_tests.rs`**

Assert:
- `headless_render_produces_expected_rgba_size_and_paints_polygon_color` (renders a `256×256` scene with a solid red polygon covering camera center and asserts center pixel has `R > 200, G < 50, B < 50`).
- `dim_outside_darkens_background_outside_polygon` (renders with `dim_outside: 0.6` and verifies outside pixel luminance is lower than baseline).

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-render`
Expected: FAIL.

- [ ] **Step 3: Implement `gpu.rs`, `tiles_pass.rs`, `vector_pass.rs`, `anchor_pass.rs`, and `scene.rs`**

Key details:
- Tile pass renders Mercator quads projected by `camera_view_proj` (with depth disabled for flat base pass, alpha blending for overlays).
- Vector pass uses `lyon::tessellation` for polygon fill, stroke outline, route draw-on trim (`0..=progress`), and optional inverse-mask rectangle dimming everything outside the highlighted polygon.
- Anchor pass uses `image` + `resvg` (rasterized SVG) for PNG/SVG sprites and `cosmic-text` / `glyphon` for crisp labels/pins in `FlatOnMap`, `Billboard`, or `FollowPath` orientation.
- Properly strip `wgpu::COPY_BYTES_PER_ROW_ALIGNMENT` (256-byte row alignment) when copying buffer → `Vec<u8>`.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-render`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-render
git -C terracraft commit -m "feat(tc-render): add wgpu 2.5D tile, vector, anchor, and text renderer"
```

---

### Task 8: `tc-export` (Multi-Scene Deterministic MP4 H.264 Exporter)

**Files:**
- Create: `terracraft/crates/tc-export/Cargo.toml`
- Create: `terracraft/crates/tc-export/src/lib.rs`
- Create: `terracraft/crates/tc-export/src/mp4.rs`
- Test: `terracraft/crates/tc-export/tests/export_tests.rs`

**Interfaces:**
- Consumes: `tc_core::project::Project`, `tc_anim::camera::evaluate_camera`, `tc_tiles::fetcher::TileManager`, `tc_audio::mix::mix_tracks_to_wav`, `tc_render::scene::SceneRenderer`
- Produces:
  - `ExportSettings { output_path: PathBuf, crf: u8, preset: String, wait_for_tiles_timeout: Duration }` (defaults: `crf: 18`, `preset: "medium"`)
  - `ExportProgress { current_frame: u64, total_frames: u64, scene_name: String }`
  - `async fn export_project_mp4(project: &Project, tiles: &TileManager, settings: &ExportSettings, cancel: Arc<AtomicBool>, on_progress: impl Fn(ExportProgress) + Send) -> Result<(), ExportError>`

- [ ] **Step 1: Write failing tests in `terracraft/crates/tc-export/tests/export_tests.rs`**

Assert:
- `export_2s_portrait_no_audio_creates_playable_mp4` (spawns real `ffmpeg`, checks file exists, size > 1 KB, and `ffprobe` confirms `width=1080, height=1920, r_frame_rate=30/1, codec_name=h264`).
- `export_respects_cancel_flag_and_cleans_up_ffmpeg` (sets `cancel` after frame 3, returns `Err(ExportError::Cancelled)`, leaves no hanging process).
- `export_two_scenes_matches_combined_duration`.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-export`
Expected: FAIL.

- [ ] **Step 3: Implement `mp4.rs`**

Stream one RGBA frame at a time into `ffmpeg -y -f rawvideo -pix_fmt rgba -s {W}x{H} -r {fps} -i pipe:0 [-i temp_mix.wav -c:a aac -b:a 192k] -c:v libx264 -pix_fmt yuv420p -crf {crf} -preset {preset} -movflags +faststart {out}`. Always call `tiles.ensure_tiles_for_view(...)` before rendering each frame so exports are crisp and pop-in free. Drop stdin and `child.kill()` immediately on cancel, and remove temp WAV file afterwards.

- [ ] **Step 4: Run tests to verify pass**

Run: `cargo test --manifest-path terracraft/Cargo.toml -p tc-export`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-export
git -C terracraft commit -m "feat(tc-export): add deterministic multi-scene FFmpeg MP4 exporter"
```

---

### Task 9: `tc-app` (Native Dark-Mode Desktop GUI)

**Files:**
- Create: `terracraft/crates/tc-app/Cargo.toml`
- Create: `terracraft/crates/tc-app/src/main.rs`
- Create: `terracraft/crates/tc-app/src/app.rs`
- Create: `terracraft/crates/tc-app/src/audio_play.rs`
- Create: `terracraft/crates/tc-app/src/viewport.rs`
- Create: `terracraft/crates/tc-app/src/panels.rs`

**Interfaces:**
- Consumes: All 7 library crates (`tc-core`, `tc-geo`, `tc-tiles`, `tc-anim`, `tc-audio`, `tc-render`, `tc-export`).
- Delivers:
  - Dark-mode `eframe` window titled `TerraCraft` using `wgpu` renderer (`DX12` / `Vulkan` auto-selected on Windows).
  - **Top bar:** `New / Open / Save / Save As`, Scene tabs (`+ Scene`, rename, delete, reorder), Search bar (Photon autocomplete → click to `flyTo` + 1-click `Highlight Border`), Undo/Redo, Draft/Full toggle, `Export MP4` modal.
  - **Viewport:** Live `egui_wgpu` render of active scene; left-drag pan, scroll zoom, right/middle-drag tilt (`pitch`) & rotate (`bearing`), hotkeys (`Space` play/pause, `Ctrl+Z/Y` undo/redo, `Ctrl+S` save, `N` reset north, `K` add keyframe), manual polygon & route click-to-draw tool.
  - **Left panel (Layers):** Add Text/Pin/Image/Polygon/Route, import `.geojson/.kml/.gpx/.csv` (`rfd` file dialog), visibility/lock/delete/reorder, `in_s`/`out_s`.
  - **Right panel (Inspector):** Basemap switcher, camera numeric fields (`lon`, `lat`, `zoom`, `pitch`, `bearing`, `roll`, `fov`, easing), anchor `(lon, lat, height, orientation)`, polygon/route colors, stroke width, glow, `dim_outside`, draw-on progress.
  - **Bottom panel (Timeline):** Playhead scrub, `+ Keyframe` button, camera keyframe diamonds (click to jump, delete), layer `in/out` bars, audio track bars with waveform peaks (`rodio` preview playback synced with playhead).
  - **Background auto-save** every 60 s + crash-recovery prompt on open.

- [ ] **Step 1: Scaffold `tc-app` and wire `eframe`/`egui_wgpu` dark mode + shared `SceneRenderer`**
- [ ] **Step 2: Implement `viewport.rs` (pan/zoom/pitch/bearing + draw tool) and `audio_play.rs` (`rodio` seek/pause/volume)**
- [ ] **Step 3: Implement `panels.rs` (top bar, search dropdown, layers, inspector, timeline, export dialog with progress bar + Cancel)**
- [ ] **Step 4: Compile and launch smoke check**

Run: `cargo build --manifest-path terracraft/Cargo.toml -p tc-app`
Expected: PASS with zero errors.

- [ ] **Step 5: Commit**

```bash
git -C terracraft add Cargo.toml crates/tc-app
git -C terracraft commit -m "feat(tc-app): add native dark-mode desktop editor shell"
```

---

### Task 10: Release Build, Performance Budget & End-to-End Smoke Verification

**Files:**
- Modify: `terracraft/Cargo.toml` (confirm `[profile.release]` uses `lto = "thin"`, `strip = true`, `opt-level = 3`)
- Create: `terracraft/crates/tc-app/README.md` (run instructions, hotkeys, cache location)

- [ ] **Step 1: Build release binary**

Run: `cargo build --release --manifest-path terracraft/Cargo.toml`
Expected: PASS. Check binary size of `terracraft/target/release/tc-app.exe` is `< 50 MB`.

- [ ] **Step 2: Run full workspace test suite**

Run: `cargo test --manifest-path terracraft/Cargo.toml --workspace`
Expected: All unit & integration tests PASS.

- [ ] **Step 3: Manual GUI + real Short video verification**

Launch `terracraft/target/release/tc-app.exe` on Windows (Ryzen 5 5600G):
1. Search `"Kalimantan"` → verify camera `flyTo` works.
2. Click `Highlight Border` → verify polygon snaps accurately during pan/tilt/bearing.
3. Add 1 anchored PNG icon + 1 text label + 2 camera keyframes + 1 WAV voiceover track.
4. Check Task Manager RAM usage (`< 250 MB` idle, comfortably `< 3.5 GB` editing) and preview smoothness (`~30 fps` Draft mode).
5. Export 5–10 s `9:16` `30 fps` MP4 → play output in Windows Media Player / VLC and verify sharp tiles, zero flicker, accurate anchors, and synced audio.

- [ ] **Step 4: Commit**

```bash
git -C terracraft add .
git -C terracraft commit -m "chore: configure release profile and document v1.0 usage"
```

---

## Subsequent Plans (Out of Scope for This Plan)
- **Fase 2 (`v1.5`):** Bezier Graph Editor, Auto-Keyframe, Camera Orbit & Auto-Follow, Historical Borders Browser, Custom Map Styling, Callout Templates, Subtitle `.srt` editor, Overlay 2D, Motion Blur/Depth Haze, Style Presets, Smart Corridor Tile Prefetch, `.kmz`/`.shp`.
- **Fase 3 (`v2.0`):** 3D Globe Mode, 3D Terrain (Terrarium), `.glb`/`.gltf` `Standing3D` models, PMTiles offline world basemap, Google Colab Render Bundle (`.zip` + `.ipynb`).
