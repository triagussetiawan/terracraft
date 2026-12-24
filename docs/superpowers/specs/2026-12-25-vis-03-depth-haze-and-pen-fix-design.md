# TerraCraft Design Spec: VIS-03 Atmospheric Depth Haze & Pen Polygon Fill Fix

> **Date:** 2026-12-25  
> **Task ID:** `VIS-03`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

1. **Atmospheric Depth Haze:** When the camera tilts to low angles (`pitch > 10°`), especially over 3D Terrain or tilted 2.5D/Globe views, distant map edges currently stay harshly crisp. A subtle distance/horizon haze creates natural aerial perspective and cinematic 3D depth.
2. **Pen Polygon Fill Glitch Fix:** In `tc-app/src/viewport.rs` (`paint_pen_overlay`), drawing each ear-clipped triangle individually via `egui::Shape::convex_polygon` triggers `egui`'s AA feather-miter explosion on thin Bezier triangles converging at the cursor — producing long yellow spikes shooting across the viewport and visible internal triangle seams. Replacing that loop with a single `egui::Mesh` eliminates both artifacts completely.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
Add two backward-compatible fields to `PostFxSettings`:
```rust
#[serde(default)]
pub depth_haze: f32,                 // Default: 0.0 (off), clamped 0.0..=1.0
#[serde(default = "default_depth_haze_color")]
pub depth_haze_color: [u8; 4],       // Default: [180, 205, 235, 255]
```
- Legacy `.terracraft.json` files deserialize with `depth_haze: 0.0` (zero visual change).
- `StylePreset` automatically includes `post_fx` so presets save/restore `depth_haze` and `depth_haze_color`.

### 2.2 Depth Haze Rendering (`crates/tc-render/src/tiles_pass.rs`)
- Add pure helper `compute_depth_haze_factor(pitch_deg: f64, depth_metric: f32, strength: f32, is_globe: bool) -> f32`:
  - Returns `0.0` if `strength <= 1e-4` or `pitch_deg <= 10.0`.
  - `pitch_factor = ((pitch_deg as f32 - 10.0) / 35.0).clamp(0.0, 1.0)` (ramps smoothly from `0.0` at `10°` to `1.0` at `45°+`).
  - **Flat Mercator (`is_globe == false`):** `depth_metric` is `hit_dist / center_dist` (distance from camera eye to hit point divided by eye-to-center distance `dist`). Distant points beyond center (`> 1.05`) haze smoothly: `((depth_metric - 1.05) / 2.2).clamp(0.0, 1.0).powi(2) * pitch_factor * strength`, clamped to `0.0..=0.92`.
  - **3D Globe (`is_globe == true`):** `depth_metric` is grazing factor `1.0 - ndotv` (`0.0` facing camera, `1.0` at horizon limb): `depth_metric.clamp(0.0, 1.0).powf(2.2) * pitch_factor * strength`, clamped to `0.0..=0.92`.
- Thread `depth_haze: f32` and `depth_haze_color: [u8; 4]` (from `&PostFxSettings`) into `render_tiles_pass` (both Flat and Globe loops, right after `MapStyle` and before/alongside Globe Fresnel rim glow). Skipped when `draft_fx == true` (matching Vignette/Grain in `Draft FX` mode) or when `depth_haze <= 1e-4`.
- Automatically WYSIWYG across Windows preview, local MP4 export, headless Colab (`terracraft-render`), and `tc-mcp` (`render_frame_png`).

### 2.3 Pen Polygon Preview Fill Fix (`crates/tc-app/src/viewport.rs`)
- In `triangulate_screen_polygon(poly: &[Pos2])`:
  - Pre-filter consecutive points closer than `1.5 px` (including wrap-around closing distance between last and first point) so dense Bezier curves do not create zero-area sliver triangles.
  - Skip degenerate triangles with `cross(a, b, c).abs() <= 0.25`.
- In `paint_pen_overlay`:
  - Replace the `for tri in triangulate_screen_polygon(&fill_poly) { clipped.add(Shape::convex_polygon(...)); }` loop with a single `egui::Mesh::default()` (`colored_vertex` + `add_triangle`) submitted via `clipped.add(Shape::mesh(mesh))`.
  - Zero AA miter spikes, zero internal triangle seam lines, single draw call.

### 2.4 UI & MCP Parity (`tc-app`, `tc-mcp`)
- **`tc-app/src/panels.rs`:** Inside the existing `Post-FX & Overlay` collapsible card in `Map & Search`, add `Depth Haze` slider (`0.0..=1.0`) and `Haze Color` RGBA picker (1 undo per drag/change, matching Vignette & Film Grain).
- **`tc-mcp/src/tools.rs`:** Extend `set_project_settings.post_fx` with optional `depth_haze` (`0.0..=1.0`) and `depth_haze_color` (hex or RGBA), surface in `get_project_summary`, and pass `&project.settings.post_fx` into `render_tiles_pass` in `render_frame_png` (keep 18 tools total).

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy `PostFxSettings` JSON without `depth_haze`/`depth_haze_color` deserializes to `(0.0, [180, 205, 235, 255])`; round-trip with custom values.
  2. `tc-render`: `compute_depth_haze_factor` returns `0.0` at `pitch <= 10°` or `strength == 0.0`, monotonically increases with distance/grazing angle at `pitch = 45°`, and stays `<= 0.92`; pixel test verifies distant upper-horizon pixel shifts toward `depth_haze_color` when `depth_haze = 0.8, pitch = 55°`.
  3. `tc-app`: `triangulate_screen_polygon` handles dense curved/concave polygons with closely spaced points without producing degenerate/NaN triangles.
  4. `tc-mcp`: `set_project_settings` accepts `post_fx.depth_haze` + `depth_haze_color`, surfaced in `get_project_summary`, and `render_frame_png` succeeds.
- Run `cargo test --workspace`, `cargo test --release -p tc-core -p tc-render -p tc-export`, and rebuild release binaries.
