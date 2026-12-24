# TerraCraft Design Spec: TRN-01 3D Terrain (AWS Terrarium Hillshade + True 3D Parallax Ray-Marching)

> **Date:** 2026-12-25  
> **Task ID:** `TRN-01`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-tiles`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

History and geography storytelling frequently relies on physical topography — mountain ranges (Himalayas, Alps, Andes, Barisan/Jayawijaya), passes, valleys, and islands. Flat basemaps hide elevation unless terrain relief is rendered.

`TRN-01` adds **3D Terrain** powered by 100% free **AWS Open Data Terrarium** elevation tiles while keeping TerraCraft's core GPU-free, Rayon-parallel CPU renderer (`CpuFrameRenderer`) **100% WYSIWYG** across Windows preview, local MP4 export, headless Google Colab (`terracraft-render`), and `tc-mcp` (`render_frame_png`).

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Reuse `TileManager`, disk LRU cache, `Pre-Cache Path`, and MP4 Finalize to fetch & cache AWS Terrarium elevation PNG tiles (`max_zoom = 15`, no API key).
- **2-Tier CPU Terrain Engine** that works identically in **Flat Mercator**, **3D Globe (`GLB-01`)**, and **Per-Keyframe Crossfade (`GLB-02`)**:
  - **Tier 1 (Directional Hillshade):** Always active when `terrain.enabled == true` (including `draft` preview). Computes smooth finite-difference terrain normals and neutral-at-flat sun illumination (`sun_azimuth_deg`, `sun_altitude_deg`, `hillshade_strength`, `exaggeration`) with minimal FPS overhead.
  - **Tier 2 (True 3D Relief Ray-Marching):** Active when `terrain.enabled && terrain.relief_3d && !draft && exaggeration > 0.0 && cam.pitch >= 3.0`. Coarse-to-fine heightfield ray-marching displaces peaks geometrically so mountains rise into 3D silhouettes and occlude valleys behind them.
- **Terrain-draped vectors & anchors:** When Tier 2 (`3D Relief`) is active, polygon borders, routes, pins, labels, callouts, ground shadows, and elevation stems sample the loaded Terrarium elevation at their coordinates so they sit on top of mountain surfaces instead of clipping underneath.
- Backward-compatible schema (`#[serde(default)]`, `terrain.enabled = false` by default) and full `tc-mcp` parity.

### Non-Goals (Out of Scope for `TRN-01`)
- Underwater ocean bathymetry carving (elevations `< 0.0 m` are clamped to `0.0 m` sea level so oceans remain clean and flat).
- GPU `wgpu` displaced terrain mesh (must keep `tc-export` 100% `wgpu`-free for Google Colab).
- Hypsometric color ramps / custom elevation contour lines / cast terrain self-shadows (ray-traced long mountain shadows across distant plains).
- Per-pixel software Z-buffer occlusion of vectors/anchors behind foreground peaks (vectors and anchors render in painter's order on top of displaced terrain, keeping labels and borders legible as in GEOlayers).
- `.glb` / `.gltf` 3D models or local PMTiles (separate Phase 3 tasks).

### Anti-Goals
- Flat plains or oceans changing brightness/color when `terrain.enabled` is toggled on (hillshade multiplier must be neutral `1.0` on flat `0°` slope).
- `TERRARIUM_ELEVATION` appearing as a selectable visual basemap in the Basemap ComboBox.
- Preview dropping below usable interactive frame rates on Ryzen 5 5600G (Draft preview stays fast via Tier 1 Hillshade only).
- Regressing Flat Mercator, 3D Globe, or `GLB-02` crossfade when `terrain.enabled == false`.

---

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **A: 2-Tier CPU Rayon (Hillshade + True 3D Parallax Ray-Marching)** | Reuse `TileManager` for AWS Terrarium tiles; always apply neutral-at-flat directional Hillshade; add coarse-to-fine heightfield ray-marching when `relief_3d && !draft && pitch >= 3°`, plus elevation draping for vectors/anchors. | 2–3× CPU cost per pixel during tilted non-draft 3D Relief (mitigated by Draft = Hillshade-only during editing and Rayon/Colab for final export). **100% WYSIWYG across Windows, MCP, and GPU-free Colab; true 3D mountain silhouettes in both Flat & Globe.** | **Chosen by Owner** |
| **B: Hillshade / Shaded Relief Only** | Shade slopes without geometric displacement. | Fastest, but high-pitch (`45°–70°`) camera angles show flat silhouettes instead of rising 3D peaks. | Rejected |
| **C: GPU `wgpu` Displaced Terrain Mesh** | Vertex-displaced terrain mesh in `wgpu`. | Breaks GPU-free Colab renderer (`CLB-01`) and duplicates vector/anchor rendering pipelines. | Rejected |

---

## 4. Detailed Technical Design

### 4.1 Schema (`crates/tc-core/src/project.rs`)
Add backward-compatible `TerrainSettings` to `ProjectSettings`:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub relief_3d: bool,
    #[serde(default = "default_terrain_exaggeration")]
    pub exaggeration: f32,          // Default: 1.8, clamped 0.0..=5.0
    #[serde(default = "default_hillshade_strength")]
    pub hillshade_strength: f32,    // Default: 0.55, clamped 0.0..=1.0
    #[serde(default = "default_sun_azimuth")]
    pub sun_azimuth_deg: f32,       // Default: 315.0 (NW cartographic light), 0.0..=360.0
    #[serde(default = "default_sun_altitude")]
    pub sun_altitude_deg: f32,      // Default: 35.0, clamped 5.0..=85.0
}
```
On `ProjectSettings`:
```rust
#[serde(default)]
pub terrain: TerrainSettings,
```
- `StylePreset` (`tc-core/src/preset.rs`) remains unchanged (`terrain` is a scene/project geometry toggle, not a color preset).

### 4.2 AWS Terrarium Tile Source & Decoder (`crates/tc-tiles/src/basemap.rs`)
- Export a dedicated static spec **outside** `BASEMAPS` (so it never appears in the visual basemap picker):
  ```rust
  pub const TERRARIUM_ELEVATION: BasemapSpec = BasemapSpec {
      id: "aws_terrarium",
      name: "AWS Terrarium Elevation",
      url_template: "https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{z}/{x}/{y}.png",
      max_zoom: 15,
      attribution: "Elevation © Mapzen / AWS Open Data",
  };
  ```
- Export pure decoder:
  ```rust
  /// Decode AWS Terrarium RGB pixel into elevation meters above sea level (clamped >= 0.0 m).
  #[inline]
  pub fn decode_terrarium_meters(r: u8, g: u8, b: u8) -> f32 {
      let m = (r as f32 * 256.0 + g as f32 + b as f32 / 256.0) - 32768.0;
      m.max(0.0)
  }
  ```
- **DEM tile zoom selection helper:**
  - `dem_zoom_for_visual(z_visual: u8) -> u8`: if `z_visual <= 1` return `z_visual`, else `(z_visual - 1).min(14)`.
  - Uses 4× fewer DEM tiles than visual tiles while preserving smooth ~10–30m mountain slopes.
  - DEM tile coords for a visual frustum are simply the deduplicated `parent_tile` (or clamped to `z <= 14`) of the visual frustum's `TileCoord`s — reusing the exact same Flat & Globe frustum math!

### 4.3 Elevation Sampler & Hillshade Math (`crates/tc-render/src/terrain.rs`)
Create a clean, dedicated module `crates/tc-render/src/terrain.rs`:
- Constants:
  - `EARTH_CIRCUMFERENCE_M: f64 = 40_075_016.686`
  - `EARTH_RADIUS_M: f64 = 6_371_008.8`
  - `MAX_TERRAIN_ELEVATION_M: f64 = 9_000.0` (ceiling above Mt. Everest 8,848 m)
- `ElevationField`: holds `tiles: HashMap<TileCoord, Arc<RgbaImage>>`, `z_max: u8`, and `exaggeration: f32`.
  - `load_for_frustum(frustum: &CameraFrustum, tiles: &TileManager, rt: Option<&tokio::runtime::Handle>) -> Self`: derives DEM `TileCoord`s from `visible_tiles_for_frustum(frustum)` mapped via `dem_zoom_for_visual`, looks up / requests tiles from `TileManager` using `&TERRARIUM_ELEVATION` (with `parent_tiles(..., 2)` fallback just like `tiles_pass.rs`).
  - `sample_meters(&self, mx: f64, my: f64) -> f32`: bilinear interpolation of `decode_terrarium_meters` across the highest-zoom available DEM tile covering `(mx, my)` (returns `0.0` if missing).
  - `sample_meters_lonlat(&self, lon: f64, lat: f64) -> f32`: convenience wrapper via `lonlat_to_mercator`.
  - `hillshade_multiplier(&self, mx: f64, my: f64, settings: &TerrainSettings) -> f32`:
    - If `settings.hillshade_strength <= 1e-4` or `self.tiles.is_empty()`, return `1.0`.
    - Compute finite-difference step `delta = 1.0 / (256.0 * (1u32 << self.z_max) as f64)` in Mercator space.
    - Sample `h_e = sample_meters((mx + delta).rem_euclid(1.0), my)`, `h_w = sample_meters((mx - delta).rem_euclid(1.0), my)`, `h_n = sample_meters(mx, (my - delta).max(0.0005))`, `h_s = sample_meters(mx, (my + delta).min(0.9995))`.
    - Compute ground step in meters `step_m = (EARTH_CIRCUMFERENCE_M * cos_lat / (256.0 * (1u32 << self.z_max) as f64)).max(1.0)` (where `cos_lat` is derived from `mercator_to_lonlat(mx, my).1`).
    - Slopes: `dz_dx = ((h_e - h_w) as f64 * exag) / (2.0 * step_m)`, `dz_dy = ((h_n - h_s) as f64 * exag) / (2.0 * step_m)`.
    - Normal `N = (-dz_dx, -dz_dy, 1.0).normalize()`.
    - Sun unit vector from `sun_azimuth_deg` (clockwise from North) and `sun_altitude_deg`:
      `sun = (alt.cos() * az.sin(), alt.cos() * az.cos(), alt.sin())`.
    - Neutral-at-flat multiplier:
      - `ndotl = N.dot(sun).clamp(0.0, 1.0)`
      - `flat_ndotl = alt.sin().max(0.1)`
      - `rel = ndotl / flat_ndotl`
      - `shade = (1.0 + (rel - 1.0) * settings.hillshade_strength as f64).clamp(0.35, 1.35) as f32`.
      - On completely flat terrain (`dz_dx == 0, dz_dy == 0`), `ndotl == flat_ndotl`, so `shade == 1.0` exactly!
  - **Height conversion helpers:**
    - `meters_to_logical_px(meters: f64, zoom: f64, lat_deg: f64) -> f64`:
      `(meters * world_pixels(zoom)) / (EARTH_CIRCUMFERENCE_M * lat_deg.clamp(-85.05, 85.05).to_radians().cos().max(0.15))`
    - `meters_to_sphere_delta_r(meters: f64) -> f64`: `meters / EARTH_RADIUS_M`.

### 4.4 Heightfield Ray-Marching in `tiles_pass.rs`
- Helper `is_3d_relief_active(terrain: &TerrainSettings, cam: &CameraState, draft_fx: bool) -> bool`:
  `terrain.enabled && terrain.relief_3d && !draft_fx && terrain.exaggeration > 1e-4 && cam.pitch >= 3.0`
- **3-level preview/export speed tiering (architectural call):**
  - `draft_fx == true` (`Draft FX` toggle ON): **Tier 1 Hillshade only** (no ray-marching, fastest editing).
  - `draft_fx == false && tile_draft == true` (active playback/orbit/pan in `tc-app`, matching `GLB-02`'s `compose_pixmap_tile_draft`): **Tier 2 3D Relief ray-marching at `stride = 2`** (4× fewer rays, ~3–6 ms on Ryzen 5 5600G so 3D silhouettes stay visible during motion without flattening pop-in).
  - `draft_fx == false && tile_draft == false` (idle preview, local MP4 export, Colab, MCP): **Tier 2 3D Relief ray-marching at full `stride = 1`**.
- Pass `terrain: &TerrainSettings` and a pre-loaded `Option<&ElevationField>` (created once per frame in `CpuFrameRenderer::compose_pixmap` and cached as `Option<Arc<ElevationField>>` on `SceneRenderer` for `tc-app` hit-testing) into `render_tiles_pass`, `render_vector_layers`, and `render_anchor_layers`.
- **When `terrain.enabled == false`:** Zero changes to existing Flat or Globe pixel paths.
- **When `terrain.enabled == true` (Tier 1 Hillshade only, e.g. `draft == true` or `pitch < 3°` or `!relief_3d`):**
  - Intersect flat plane or unit sphere as usual -> `(mx, my)`.
  - Sample basemap `rgb`, multiply by `elev.hillshade_multiplier(mx, my, terrain)` (clamped `0..=255`), then apply `MapStyle` (and Globe inner Fresnel haze if Globe).
- **When `is_3d_relief_active(...) == true` (Tier 2 True 3D Relief):**
  - **Flat Mercator ray-march:**
    - Compute `z_max = meters_to_logical_px(MAX_TERRAIN_ELEVATION_M * exag, cam.zoom, cam.lat) * res_scale`.
    - Intersect ray `a -> b` with `z = z_max` (`t_top`) and `z = 0.0` (`t_bot`). If `t_bot <= 0.0`, skip; `t_start = t_top.max(0.0)`; cap `t_end = t_bot.min(t_start + max_march_span)` where `max_march_span` prevents infinite marches near grazing horizons.
    - Coarse march `16` linear steps from `t_start` to `t_end`; at each step compute `(mx, my)` and `h_world = meters_to_logical_px(elev.sample_meters(mx, my) * exag, cam.zoom, cam.lat) * res_scale`.
    - On first `wz <= h_world`, run `4` binary-search refinement steps between `t_prev` and `t_cur` to obtain exact `(hit_mx, hit_my)`. If no peak crossed, fall back to `z = 0` hit `(mx_bot, my_bot)`.
  - **3D Globe ray-march:**
    - Compute `r_max = 1.0 + meters_to_sphere_delta_r(MAX_TERRAIN_ELEVATION_M * exag)`.
    - Intersect `f64` globe ray with outer sphere `r_max` (`[t_outer_near, t_outer_far]`) and unit sphere `R = 1.0` (`t_inner_near`).
    - If ray misses `r_max`, treat as space pixel (with outer atmosphere halo as usual).
    - Otherwise march `[t_outer_near.max(0.0), t_inner_near.unwrap_or(t_outer_far)]` in `16` coarse steps + `4` binary-search refinements comparing `|p(t)|` against `1.0 + meters_to_sphere_delta_r(elev.sample_meters(mx, my) * exag)`.
    - If a peak is hit even when `t_inner_near.is_none()`, the mountain silhouette naturally projects above the unit-sphere horizon!
  - Apply `hillshade_multiplier` + `MapStyle` + Globe Fresnel haze at the displaced `(hit_mx, hit_my)`.

### 4.5 Terrain-Draped Vectors & Anchors (`vector_pass.rs`, `anchor_pass.rs`)
- Pass `elevation: Option<&ElevationField>` (only `Some` when `is_3d_relief_active(...)` is true!) into `render_vector_layers` and `render_anchor_layers`.
- Vectors and anchors continue rendering in **painter's order** on top of `tiles_pass` (no Z-buffer occlusion, keeping country borders and city labels legible over mountains).
- When `elevation` is `None`: **zero change** to existing vector/anchor projection.
- When `Some(elev)`:
  - **Vectors (`vector_pass.rs`):** In Flat mode, subdivide long polygon/route segments whose projected screen length exceeds `~24 px` (up to `16` sub-steps per segment) so sparse borders and 2-point routes hug mountain ridges instead of cutting straight across valleys (Globe mode already subdivides geodesically). For each vertex `(lon, lat)`, compute `h_px = meters_to_logical_px(elev.sample_meters_lonlat(lon, lat) * exag, cam.zoom, lat)` (or `delta_r` in Globe) and project at elevation `h_px` (+ existing `curved_arc` lift if route).
  - **Anchors (`anchor_pass.rs`):** Compute `ground_h_px` at the anchor's `(lon, lat)`:
    - Ground shadow (`z = 0`) and elevation stem base start at `ground_h_px`.
    - Anchor itself projects at `ground_h_px + anchor.height`.
    - `Standing3D`, `Billboard`, `FlatOnMap`, `FollowPath` all inherit the displaced height cleanly!

### 4.6 UI, Viewport Interaction, Export, Pre-Cache & MCP Parity
- **Viewport interaction (`tc-app/src/viewport.rs` & `app.rs`, architectural call):**
  - Expose the last rendered `Option<Arc<ElevationField>>` from `SceneRenderer` so `hit_test_anchors`, `hit_test_vertices_and_handles`, and egui selection/vertex/Pen overlays project at the draped terrain height when `is_3d_relief_active` (clicking a visible pin or vertex on a mountain always hits it accurately).
  - Keep `pan_camera` and `screen_to_lonlat` on the smooth sea-level reference (`z = 0` / `R = 1.0`) so panning across rugged mountain ranges remains smooth without vertical camera jitter.
- **`tc-app/src/panels.rs` (`Map & Search`):**
  - Directly below `Globe Atmosphere` (or below `Projection` when Flat), add a compact collapsible **`3D Terrain`** card (collapsed by default when `enabled == false`, or compact header with `Enable 3D Terrain` checkbox):
    - `3D Terrain` checkbox (`terrain.enabled`, 1 undo)
    - When enabled: `3D Relief` checkbox (`terrain.relief_3d`, tooltip: `"True 3D mountain silhouettes when tilted (Full/Export); Draft uses fast Hillshade"`), `Exaggeration` slider (`0.0..=5.0`), `Hillshade` slider (`0.0..=1.0`), `Sun Azimuth` (`0°..=360°`), `Sun Altitude` (`5°..=85°`), and `Reset` button — each with clean 1-undo-per-change/drag handling.
- **`tc-app/src/app.rs` (`collect_corridor_tiles` / `Pre-Cache Path`):**
  - When `project.settings.terrain.enabled == true`, also pre-cache the corresponding `TERRARIUM_ELEVATION` DEM tiles (`dem_zoom_for_visual`) alongside visual basemap tiles.
- **`tc-export/src/mp4.rs`:**
  - In Finalize pre-cache, when `project.settings.terrain.enabled == true`, also pre-fetch the deduplicated `TERRARIUM_ELEVATION` DEM tiles for all sampled frames so MP4 / Colab renders have zero missing elevation tiles!
  - Pass `&project.settings.terrain` into `CpuFrameRenderer::compose_pixmap` (stays 100% GPU-free!).
- **`tc-mcp/src/tools.rs`:**
  - Extend `set_project_settings` with optional `terrain`: `{ enabled?: bool, relief_3d?: bool, exaggeration?: number, hillshade_strength?: number, sun_azimuth_deg?: number, sun_altitude_deg?: number }`.
  - Surface `terrain` in `get_project_summary`.
  - Pass `&project.settings.terrain` into `CpuFrameRenderer` / render passes in `tool_render_frame_png` (and fetch DEM tiles when `fetch_online_tiles == true && terrain.enabled`).

---

## 5. What Is Left to the Builder
- Exact ray-march step count / max horizon march distance clamping so grazing angles never produce banding or NaN.
- Exact `ElevationField` ownership & caching pattern across `GLB-02` dual-pass crossfade frames (sharing one `ElevationField` or loading per projection frustum).
- Exact `tc-app` drag-undo state field naming for terrain sliders (matching `map_style_drag_undo_snapshot` / `atmosphere_drag_undo_snapshot`).

---

## 6. Verification Plan
- **Unit tests:**
  1. `tc-core`: Legacy JSON without `terrain` deserializes with `terrain.enabled == false`; round-trip serialization with `terrain.enabled == true` and custom values.
  2. `tc-tiles`: `decode_terrarium_meters` accuracy (`[128, 0, 0] -> 0.0`, `[162, 144, 0] -> ~8848.0`, ocean `[100, 0, 0] -> 0.0` clamped) and `dem_zoom_for_visual` bounds (`<= 14`); verify `TERRARIUM_ELEVATION.id` is NOT in `BASEMAPS`.
  3. `tc-render`: Synthetic `ElevationField` (flat plane -> `hillshade_multiplier == 1.0` exact; sloped cone/mountain -> sun-facing side `> 1.0`, shadowed side `< 1.0`; Flat & Globe ray-march hits peak above `z = 0` / `R = 1.0` when `pitch = 45°`, and matches unmodified output when `terrain.enabled == false`).
  4. `tc-render` vector/anchor draping: Verify an anchor over a synthetic `5000 m` peak projects higher on screen (smaller `sy`) when `3D Relief` is active at `pitch = 45°` than on flat `0 m` terrain.
  5. `tc-mcp`: `set_project_settings` updates `terrain`, surfaced in `get_project_summary`, and `render_frame_png` renders cleanly with `terrain.enabled == true`.
- **Commands:**
  - `cargo test --workspace` and `cargo test --release -p tc-core -p tc-tiles -p tc-render -p tc-export`.
  - `cargo build --release -p tc-app -p tc-export` (and `-p tc-mcp` if unlocked).
