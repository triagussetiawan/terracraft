# TerraCraft Design Spec: GLB-01 3D Globe Mode (CPU Parallel Ray-Sphere)

> **Date:** 2026-12-25  
> **Task ID:** `GLB-01`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-geo`, `tc-tiles`, `tc-anim`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

History and geography videos frequently open with a space/continental establishing shot ("zooming in from the whole Earth to Indonesia / Europe") or trace intercontinental routes across oceans. In Flat Web Mercator, zooming out shows polar distortion, flat top/bottom edges, and straight-line distance distortion.

`GLB-01` adds a true **3D Globe projection mode** while preserving TerraCraft's core architectural advantage: a single GPU-free, Rayon-parallel CPU renderer (`CpuFrameRenderer`) that produces **100% WYSIWYG** results across the Windows desktop preview (`tc-app`), local MP4 export (`tc-export`), headless Linux Google Colab (`terracraft-render`), and AI visual inspection (`tc-mcp` `render_frame_png`).

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Seamless 3D Globe rendering driven by the exact same `(lon, lat, zoom, pitch, bearing, roll, fov)` camera parameters and keyframes as Flat Mercator, so zooming from `z = 0.8..2.8` (whole Earth in space, from distant marble to full orbital frame) to `z = 12+` (city level) smoothly transitions from a curved sphere to a naturally flat regional view.
- Pixel-accurate spherical tile rendering with smooth polar cap closure (`|lat| > 85.05°`) and configurable **Atmosphere Rim Glow** over the existing `MapBackground` (`Solid` / `Gradient` / `Image` starfield).
- All existing layers — Polygon borders (with `draw_on`, `glow`, `dim_outside`, island filter), Routes (with `draw_on`, `curved_arc`, arrowheads), Pins, Labels, Images, Callouts, Shadows, Elevation Stems, `Standing3D`, `FlatOnMap`, `Billboard`, `FollowPath`, `Auto-Follow`, `Camera Orbit`, `Map Style`, `Post-FX`, and `Subtitles` — work coherently on the 3D sphere with proper horizon/backface culling.
- Exact spherical tile frustum selection so preview, `Pre-Cache Path`, and MP4 Finalize fetch all visible globe tiles (including horizon limbs) without wasting budget on the hidden hemisphere.
- Full viewport interactivity in Globe mode (`Drag pan`, `Scroll zoom`, `Right/Middle drag orbit`, `Select` click/drag on anchors/vertices, `Pen` drawing on the globe surface).
- Full schema backward compatibility (`#[serde(default)]`, existing projects default to `Mercator`) and `tc-mcp` parity.

### Non-Goals (Out of Scope for `GLB-01`)
- 3D Terrain height displacement / Terrarium elevation mesh (planned as `TRN-01`).
- `.glb` / `.gltf` 3D model import (planned as `GLB-02`).
- Day/night terminator sun shading, clouds layer, or lat/lon graticule grid (can be added later as optional globe overlays).
- Explicit Globe-to-Mercator mathematical morphing (pure `f64` sphere already flattens naturally at regional zoom).
- Local PMTiles reader (separate Phase 3 task).

### Anti-Goals
- Breaking GPU-free headless rendering on Google Colab (`terracraft-render` must remain `wgpu`-free).
- `f32` precision jitter or tile cracking when zoomed into city level (`z = 12..18`) in Globe mode.
- Visible seams, black holes at the North/South poles, or borders/pins from the far side of the Earth bleeding through the front hemisphere.
- Regressing Flat Mercator visual output, performance, or existing project compatibility.

---

## 3. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **A: CPU Parallel Ray-Sphere (`f64`) in `CpuFrameRenderer`** | Reuse `tiles_pass.rs`'s Rayon row-strip loop & scanline tile cache with pure-`f64` analytic ray-sphere intersection, Fresnel atmosphere rim glow, and shared spherical projection for vectors/anchors/frustum. | Slightly more math per pixel than flat ray-plane (well within Rayon multi-core budget on Ryzen 5600G + Draft mode); Terrain (`TRN-01`) will be a separate step. **100% WYSIWYG across Windows, MCP, and GPU-free Colab; zero polygon faceting.** | **Chosen by Owner** |
| **B: Full GPU `wgpu` 3D Globe Mesh Pipeline** | Build tessellated sphere mesh, GPU tile texture atlas, and `lyon` vector shaders in `wgpu`. | Fast 60 fps preview on Vega 7, but breaks/duplicates the GPU-free `CpuFrameRenderer` used by Colab (`CLB-01`) and `tc-mcp`, risking WYSIWYG drift and multiplying implementation scope. | Rejected |
| **C: CPU Hybrid Morph (Globe-to-Mercator Blend)** | Raycast sphere at low zoom, flat plane at high zoom, morph in between (`z = 4..6`). | No closed-form ray intersection during morph (requires slow CPU ray-marching and risks anchor drift in transition zone). Unnecessary because Approach A's `f64` sphere already looks flat at `z >= 6`. | Rejected |

---

## 4. Detailed Technical Design

### 4.1 Schema & Data Model (`crates/tc-core/src/project.rs`)
Add backward-compatible projection & atmosphere settings to `ProjectSettings`:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionMode {
    #[default]
    Mercator,
    Globe,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlobeAtmosphere {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_atmosphere_color")]
    pub color: [u8; 4],        // Default: [95, 165, 255, 255]
    #[serde(default = "default_atmosphere_intensity")]
    pub intensity: f32,        // Clamped 0.0..=1.0, default: 0.65
}
```

On `ProjectSettings`:
```rust
#[serde(default)]
pub projection: ProjectionMode,
#[serde(default)]
pub globe_atmosphere: GlobeAtmosphere,
```

- `CURRENT_SCHEMA_VERSION` stays `1`. All older `.terracraft.json` files deserialize cleanly with `projection = ProjectionMode::Mercator` and default `GlobeAtmosphere`.
- `StylePreset` (`crates/tc-core/src/preset.rs`): keep unchanged (or leave projection as a project-level geometry setting so applying a color preset does not unexpectedly flip a Flat project into a Globe). **Decision:** Do not include `projection` in `StylePreset`.

### 4.2 Spherical Math (`crates/tc-geo/src/projection.rs`)
Add pure `f64` unit-sphere (`R = 1.0`, right-handed ECEF) helpers:
- `lonlat_to_sphere(lon: f64, lat: f64) -> [f64; 3]`:
  - `x = cos(lat) * cos(lon)`, `y = cos(lat) * sin(lon)`, `z = sin(lat)` (degrees converted to radians, `lon` wrapped, `lat` clamped to `[-90.0, 90.0]`).
- `sphere_to_lonlat(p: [f64; 3]) -> (f64, f64)`:
  - Normalize `p`, return `(wrap_lon(atan2(y, x).to_degrees()), z.clamp(-1.0, 1.0).asin().to_degrees())`.
- `subdivide_geodesic_segment(a: [f64; 2], b: [f64; 2], max_step_deg: f64) -> Vec<[f64; 2]>`:
  - Spherical linear interpolation (slerp) on the unit sphere so long polygon edges and route segments hug the globe curvature smoothly (default `max_step_deg = 2.0`).

### 4.3 Unified 3D Globe Camera & Projection (`crates/tc-anim/src/anchor.rs`)
Add a pure `f64` `GlobeCamera` struct built directly from `(cam: &CameraState, width: f64, height: f64)`:
- **Target point on unit sphere:** `T = lonlat_to_sphere(cam.lon, cam.lat.clamp(-85.05112878, 85.05112878))` (clamped just shy of exact poles so local East/North tangent frame is always well-defined).
- **Local tangent frame at `T`:**
  - `normal = T`
  - `east = DVec3::Z.cross(normal).normalize()`
  - `north = normal.cross(east).normalize()`
- **Scale-matched, balloon-free camera distance `dist` from `T` (architectural call):**
  - `cos_lat = cam.lat.clamp(-85.05112878, 85.05112878).to_radians().cos().max(0.15)`
  - `lat_blend = smoothstep(3.0, 6.0, cam.zoom)` (`0.0` at `z <= 3.0`, smoothly rising to `1.0` at `z >= 6.0`)
  - `effective_cos_lat = 1.0 + (cos_lat - 1.0) * lat_blend`
  - `span_rad = 2.0 * PI * effective_cos_lat * (REF_VIEWPORT_HEIGHT / world_pixels(cam.zoom))`
  - `fov_rad = cam.fov.clamp(15.0, 90.0).to_radians()`
  - `dist = (span_rad * 0.5) / (fov_rad * 0.5).tan()`
  - Why: at space/globe zoom (`z <= 3.0`), `effective_cos_lat = 1.0` so spinning the globe from the equator to high latitudes (`lat = ±80°`) keeps the Earth's apparent size rock-steady with zero polar ballooning (`z ≈ 2.5` frames the whole Earth at ~60% viewport height; `z ≈ 0.8..1.5` gives distant space establishing shots). At regional/city zoom (`z >= 6.0`), `effective_cos_lat = cos_lat` matches Flat Mercator's ground scale at screen center 1:1. Framing remains 100% resolution-independent (WYSIWYG between 640px preview and 1080x1920/4K export).
- **Camera position & orthonormal basis `(eye, right, up, forward)`:**
  - `eye_local = (dist * sin(pitch) * sin(bearing)) * east + (-dist * sin(pitch) * cos(bearing)) * north + (dist * cos(pitch)) * normal`
  - `eye = T + eye_local`
  - `forward = (T - eye).normalize()`
  - `base_up = sin(bearing) * east + cos(bearing) * north`
  - `right = forward.cross(base_up).normalize()`
  - `ortho_up = right.cross(forward).normalize()`
  - `up = (ortho_up * cos(roll) + right * sin(roll)).normalize()`
- **Core methods on `GlobeCamera`:**
  - `ray_dir(ndc_x: f64, ndc_y: f64) -> DVec3`: exact `f64` unit ray direction for any NDC coordinate `[-1, 1]^2`.
  - `intersect_sphere(ndc_x: f64, ndc_y: f64) -> Option<DVec3>`: analytic ray-sphere hit (`|eye + t * dir|^2 = 1.0`, smallest `t > 0`).
  - `ray_miss_closest_dist(ndc_x: f64, ndc_y: f64) -> Option<f64>`: closest distance from ray to origin when the ray misses the sphere and points toward the front hemisphere (`eye.dot(dir) < 0.0`), used for outer atmosphere halo.
  - `height_px_to_sphere(height_px: f64) -> f64`: `height_px * (span_rad / REF_VIEWPORT_HEIGHT)` so `Anchor.height` scales consistently with Flat Mercator.
  - `is_point_visible(p: DVec3) -> bool`: exact horizon/occluder test — checks that the point is in front of the camera (`(p - eye).dot(forward) > 0`) AND the closest point on segment `eye -> p` to the origin has radius `>= 1.0 - 1e-5` (so surface points on the back hemisphere are culled, while elevated points like flying icons remain visible until they dip behind the limb).
  - `project_lonlat(lon: f64, lat: f64, height_px: f64) -> Option<(Vec2, f32)>`: projects `(lon, lat, height_px)` to screen pixels `(sx, sy)` + normalized depth if visible and in front of camera.
  - `project_anchor_globe(cam, anchor, path_heading_rad, width, height) -> Option<AnchorScreenTransform>`: mirrors `project_anchor` for Globe mode, including:
    - Perspective scale estimation via small tangent offset at the anchor.
    - `Billboard` (`rotation_rad = 0.0`), `FlatOnMap` (aligned to local north projected on screen), `FollowPath` (aligned to local geodesic heading projected on screen), `Standing3D` (aligned to radial outward normal `P_surface` projected on screen).

### 4.4 Spherical Tile Frustum (`crates/tc-tiles/src/frustum.rs`)
- Add `pub is_globe: bool` (default `false`) to `CameraFrustum` (or pass `ProjectionMode` into `frustum_for_camera` which sets `is_globe = projection == ProjectionMode::Globe`).
- When `frustum.is_globe == true`:
  - Build the exact same pure-`f64` globe camera basis (`eye`, `right`, `up`, `forward`, including `effective_cos_lat` smoothstep over `z = 3.0..6.0`) in `tc-tiles/src/frustum.rs` (keeping `tc-tiles` dependency-free from `tc-anim`, mirroring how Flat `CameraBasis` already works).
  - Sample a dense NDC grid (e.g. `17 x 17` points across `[-1, 1]^2` plus perimeter/limb samples) via ray-sphere intersection -> `(lon, lat)` -> `(mx, my)`.
  - Compute target tile zoom `z_target` from the center pixel's angular footprint (same effective zoom logic, capped to `max_zoom` and stepping down gracefully if tile count exceeds `DEFAULT_MAX_VISIBLE_TILES = 256`).
  - Include a 1-tile safety pad around hit tiles, sort center-out from `(cam.lon, cam.lat)`, and deduplicate.
  - When zoomed out (`z <= 3`), ensure low-zoom fallback tiles (`z = 0..2`) are covered so no tile gap ever appears near the limb or poles.

### 4.5 Tile Rendering, Polar Caps & Atmosphere (`crates/tc-render/src/tiles_pass.rs`)
- Thread `projection: ProjectionMode` and `atmosphere: &GlobeAtmosphere` into `render_tiles_pass` and `CpuFrameRenderer::compose_pixmap` / `SceneRenderer`.
- When `projection == ProjectionMode::Mercator`: execute the **exact existing code path** untouched.
- When `projection == ProjectionMode::Globe`:
  1. Fill background via existing `fill_background` (Solid / Gradient / Image starfield).
  2. Fetch visible tiles via `frustum_for_camera(cam, w, h, basemap.max_zoom, projection)` (same `TileLookup` + parent fallback logic).
  3. Run the exact same Rayon `par_chunks_mut(strip_bytes)` + per-row scanline tile cache (`last_key: Option<(u8, u32, u32)>`) loop:
     - Compute `dir = globe_cam.ray_dir(ndc_x, ndc_y)` in `f64`.
     - **If ray hits sphere (`hit_p`):**
       - Convert `hit_p` -> `(lon, lat)` -> Mercator `(mx, my)`.
       - **Polar cap handling:** For `|lat| > MAX_MERCATOR_LAT`, clamp `my` to `[0.0005, 0.9995]` so the polar tile edge extends smoothly to the pole without black holes or harsh cutoff.
       - Sample tile bilinearly via scanline cache & apply `apply_map_style_rgb` if `!map_style.is_identity()`.
       - **Inner atmospheric rim glow (if `atmosphere.enabled && atmosphere.intensity > 0.0`):**
         - `ndotv = (-dir.dot(hit_p)).clamp(0.0, 1.0)`
         - `fresnel = (1.0 - ndotv).powi(3)`
         - Blend `atmosphere.color` into `rgb` by `(fresnel * atmosphere.intensity * 0.55).clamp(0.0, 0.85)`.
       - Write pixel (or `stride x stride` block in `draft` mode).
     - **If ray misses sphere (space pixel) and `atmosphere.enabled && atmosphere.intensity > 0.0`:**
       - Compute closest distance `b_dist` from ray to origin (only when `eye.dot(dir) < 0.0`).
       - Let `halo_thickness = 0.075` (in unit-sphere radii). If `1.0 <= b_dist < 1.0 + halo_thickness`:
         - `u = 1.0 - (b_dist - 1.0) / halo_thickness`
         - `glow_alpha = (u * u * u * atmosphere.intensity * 0.85).clamp(0.0, 1.0)`
         - Alpha-blend `atmosphere.color` over the existing background pixel in `strip` (preserving space gradient/starfield behind the halo).

### 4.6 Vectors & Anchors on the Globe (`crates/tc-render/src/vector_pass.rs` & `anchor_pass.rs`)
- Pass `projection: ProjectionMode` into `render_vector_layers` and `render_anchor_layers`.
- **Vectors (`vector_pass.rs`):**
  - When `projection == ProjectionMode::Globe`:
    - Subdivide polygon rings and route polylines via `subdivide_geodesic_segment(..., 2.0)` (for routes with `curved_arc`, compute arc height radially off the sphere surface `height_sphere` along the geodesic!).
    - Project each vertex through `GlobeCamera`. For segments where one endpoint is visible and the other is behind the horizon, clip/split the polyline cleanly at the horizon rather than drawing stray lines across the globe!
    - For filled polygons partially crossing the horizon: collect visible arc segments (builder may clamp horizon crossings onto the projected limb edge so country fills like Russia/Antarctica never fold inward).
    - For `dim_outside` inverse mask: in Globe mode, use the projected globe silhouette circle (or full viewport — builder's call, preferring silhouette-aware or standard `EvenOdd` so space isn't awkwardly brightened).
- **Anchors (`anchor_pass.rs`):**
  - When `projection == ProjectionMode::Globe`:
    - Project anchor, ground shadow (`z = 0`), and elevation stem (`z = 0 -> height`) using `GlobeCamera` (`project_anchor_globe` + `project_lonlat`).
    - If `project_anchor_globe` returns `None` (anchor is on the hidden hemisphere behind the horizon), skip rendering the anchor, its shadow, its stem, and its callout completely.
    - `Standing3D` foreshortening uses the local surface normal angle to camera ray (`ndotv`) instead of only global `cam.pitch`, so standing labels near the horizon naturally tilt with the Earth's curvature!

### 4.7 Viewport Interaction & UI (`crates/tc-app`)
- **Viewport (`crates/tc-app/src/viewport.rs` & `app.rs`):**
  - Thread `projection: ProjectionMode` into `screen_to_lonlat`, `project_lonlat_with_vp` (or `project_lonlat`), and `pan_camera`:
    - `screen_to_lonlat` in Globe mode uses `GlobeCamera::intersect_sphere` -> `sphere_to_lonlat` (returns `None` when clicking empty space off the globe).
    - `project_lonlat` in Globe mode uses `GlobeCamera::project_lonlat` so vertex handles, Pen rubber-band previews, and hover border previews sit accurately on the sphere and hide when behind the horizon.
    - `pan_camera` in Globe mode computes natural drag rotation (either ray-anchored drag delta or latitude-aware angular pan matching `zoom` and `bearing`, keeping `cam.lat` within `[-85.0, 85.0]`).
    - Zoom clamp in `handle_camera_orbit_and_zoom` allows zooming out to `0.5` in Globe mode (still `0.8` or `0.5` — allowing `0.5..=19.0` lets the whole Earth sit comfortably in both `9:16` portrait and `16:9` landscape!).
- **Map & Search UI (`crates/tc-app/src/panels.rs`):**
  - Directly under the **Basemap** ComboBox in `Map & Search`, add a compact single-row segmented toggle:
    - `Projection: [ Flat ] [ 3D Globe ]` (amber highlight on active mode, pushes 1 undo snapshot on change).
  - When `ProjectionMode::Globe` is active, show a compact inline/collapsible **Globe Atmosphere** row right below it:
    - `Atmosphere` checkbox, RGBA color button, and `Intensity` slider (`0.0..=1.0`), each with clean 1-undo-per-change/drag handling.
  - All other panels (`Background`, `Map Style`, `Historical Era`, `Post-FX`, `Pre-Cache Path`) remain in place and work seamlessly with `projection`.

### 4.8 Export & MCP Parity (`crates/tc-export` & `crates/tc-mcp`)
- **`tc-export/src/mp4.rs`:**
  - Pass `project.settings.projection` to `frustum_for_camera` (both in Finalize scan and frame loop) and pass `project.settings.projection` + `&project.settings.globe_atmosphere` into `CpuFrameRenderer::compose_pixmap`.
  - `terracraft-render` CLI and Google Colab notebook automatically gain full 3D Globe support with zero extra CLI flags!
- **`crates/tc-mcp/src/tools.rs`:**
  - Extend `set_project_settings` schema & handler with optional:
    - `projection`: `"mercator"` | `"globe"`
    - `globe_atmosphere`: `{ enabled?: bool, color?: "#rrggbb" | [r,g,b,a], intensity?: number }`
  - Surface `projection` and `globe_atmosphere` in `get_project_summary`.
  - Pass `project.settings.projection` and `&project.settings.globe_atmosphere` into `frustum_for_camera`, `render_tiles_pass`, `render_vector_layers`, and `render_anchor_layers` inside `tool_render_frame_png`.

---

## 5. What Is Left to the Builder
- Exact helper function signatures / module split between `tc-geo` and `tc-anim` (as long as crate dependency direction `tc-core <- tc-geo <- tc-tiles / tc-anim <- tc-render <- tc-export / tc-app / tc-mcp` stays acyclic).
- Exact NDC grid density and limb-padding heuristic in `tc-tiles/src/frustum.rs` (as long as no visible globe tile is missing at any zoom/pitch/aspect ratio and budget stays `<= 256` tiles).
- Exact horizon-clipping polygon/polyline strategy in `vector_pass.rs` (as long as partially visible countries/routes never draw stray chords across the globe).
- Exact pan feel tuning in `viewport.rs` so dragging the globe feels smooth and predictable at both `z = 1.0` and `z = 10.0`.

---

## 6. Verification Plan
- **Unit tests:**
  1. `tc-core`: Backward compatibility test — legacy v1.0/v1.5 JSON without `projection` or `globe_atmosphere` deserializes to `ProjectionMode::Mercator` and default `GlobeAtmosphere`; round-trip serialization with `ProjectionMode::Globe`.
  2. `tc-geo`: `lonlat_to_sphere` <-> `sphere_to_lonlat` round-trip accuracy (`< 1e-9` deg across equator, antimeridian, poles) and `subdivide_geodesic_segment` midpoint curvature test.
  3. `tc-anim`: `GlobeCamera` center-point projection lands at `(w/2, h/2)`, antipodal point `(lon + 180, -lat)` is culled (`None`), elevated point slightly over the horizon remains visible, and high-zoom (`z = 16`) projection stays finite and accurate.
  4. `tc-tiles`: `visible_tiles_for_frustum` with `is_globe = true` returns non-empty tiles centered on `(cam.lon, cam.lat)`, stays `<= 256` tiles, and excludes tiles on the far hemisphere at `z >= 3`.
  5. `tc-render`: Render a small Globe frame (`128x128`) at `z = 1.5` — verify center pixel hits globe tile, far-corner space pixel preserves background, limb pixel shows atmosphere glow tint, and a Pin/Label on the antipode is NOT drawn while a Pin at `(cam.lon, cam.lat)` IS drawn. Verify Mercator mode remains pixel-identical to prior behavior.
  6. `tc-mcp`: `set_project_settings` sets `projection: "globe"` + `globe_atmosphere`, reflected in `get_project_summary`, and `render_frame_png` renders cleanly without error.
- **Commands:**
  - `cargo test --workspace` (and `cargo test --release --workspace` or non-MCP release tests if `terracraft-mcp.exe` is locked, plus `cargo test --release -p tc-render -p tc-tiles -p tc-anim -p tc-geo`).
  - `cargo build --release -p tc-app -p tc-export` (and `-p tc-mcp` when unlocked).
