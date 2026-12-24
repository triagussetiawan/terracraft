# TerraCraft Design Spec: 3D-01 After Effects 3D Layer Feel (`Standing3D`, Ground Shadow, Elevation Line) & Layer Fade/Pop Animations

> **Date:** 2026-12-24  
> **Task ID:** `3D-01`  
> **Status:** Approved by Owner (2026-12-24)  
> **Scope:** `tc-core` (backward-compatible `Standing3D`, `show_shadow`, `show_stem`, `fade_in_s`, `fade_out_s`, `pop_in_s`), `tc-anim` (Standing3D projection + entrance/exit animation evaluator), `tc-render` (ground shadow, elevation stem line, Standing3D upright perspective, opacity/pop-in across vector & anchor passes), and `tc-app` (Properties controls).

---

## 1. Intent & Why
To give map animations the signature 3D depth and smooth motion graphics feel of After Effects + GEOlayers without requiring heavy 3D `.glb` models yet:
- Anchored icons, pins, and labels need a **`Standing3D`** mode that stands upright vertically above the map and responds with true 3D perspective when the camera pitches, orbits, or zooms.
- Elevated elements (`height > 0`) and standing elements need a **ground drop shadow** (flat on `z = 0`) and an optional **vertical elevation stem line** connecting the floating element to its geographic coordinate on the ground.
- Every layer needs effortless **Fade In / Fade Out** and **Pop-In (overshoot)** timing controls without manually adding 4+ opacity/scale keyframes.

## 2. Data Model (`crates/tc-core/src/project.rs`, strictly backward-compatible)
- Add `Standing3D` variant to `OrientationMode` (`#[serde(rename = "standing_3d")]`).
- On `Anchor`: add `#[serde(default)] pub show_shadow: bool` and `#[serde(default)] pub show_stem: bool`.
- On `Layer`: add `#[serde(default)] pub fade_in_s: f64`, `#[serde(default)] pub fade_out_s: f64`, and `#[serde(default)] pub pop_in_s: f64`.
- Legacy `.terracraft.json` files without these fields deserialize cleanly to `false` / `0.0`.

## 3. Math & Animation (`crates/tc-anim/src/anchor.rs`)
- Update `project_anchor` for `OrientationMode::Standing3D`:
  - Project base point `p_base` at `(lon, lat, height)` and top point `p_top = p_base + Vec3::Z * (64.0 * res_scale)`.
  - Compute the projected screen up-vector `v = p_top_screen - p_base_screen`, giving exact perspective height scaling and camera-roll/perspective lean (`rotation_rad` derived from screen up-vector relative to `(0, -1)`).
  - Return a vertical perspective squash factor (or handle in `anchor_pass`) that stands full height when tilted (`pitch >= 25°`) and smoothly foreshortens toward top-down (`pitch -> 0°`, clamped to `>= 0.30` so it never disappears).
- Add pure helper `evaluate_layer_entrance(in_s: f64, out_s: f64, fade_in_s: f64, fade_out_s: f64, pop_in_s: f64, time_s: f64) -> (f32, f32)` returning `(opacity_mul, scale_mul)`:
  - `opacity_mul`: linear/smooth ramp `0.0 -> 1.0` over `[in_s, in_s + fade_in_s]`, and `1.0 -> 0.0` over `[out_s - fade_out_s, out_s]` (multiplied if overlapping, clamped `0.0..=1.0`).
  - `scale_mul`: when `pop_in_s > 0.0` and `time_s < in_s + pop_in_s`, evaluate cubic ease-out-back overshoot (`c1 = 1.70158`, `c3 = c1 + 1.0`) mapping `u ∈ [0, 1]` from `0.0 -> ~1.10 -> 1.0`; else `1.0`.

## 4. Rendering (`crates/tc-render/src/anchor_pass.rs` & `vector_pass.rs`)
- **Ground Shadow (`show_shadow == true`):**
  - Project ground coordinate `(lon, lat, 0.0)` via `project_world_point`.
  - Paint a soft dark elliptical shadow (`rgba(0, 0, 0, 105 * opacity)`) flat on the ground (vertical radius squashed by `cos(pitch)`), slightly softer/smaller as `height` increases.
- **Elevation Stem Line (`show_stem == true && height > 0.5`):**
  - Project ground `(lon, lat, 0.0)` and elevated `(lon, lat, height)` points.
  - Paint a crisp thin vertical line (`1.5 * res_scale` px, translucent white/amber tinted by opacity) connecting ground to element, plus a small crisp ground anchor dot at `z = 0`.
- **Standing3D & Opacity/Pop-In (`anchor_pass.rs`):**
  - Multiply each anchored element's opacity by `opacity_mul` (affecting Pin, Text, Image, Shadow, and Stem) and scale by `scale_mul`.
  - For `Standing3D` images/text/pins: anchor the **bottom-center** of the element at `screen_pos` (so it stands *on top* of its coordinate/stem rather than sinking halfway into the ground!) and apply the perspective lean & pitch foreshortening.
- **Vector Opacity (`vector_pass.rs`):**
  - Multiply Polygon fill/stroke/glow/dim-outside alpha and Route stroke/arrow alpha by `opacity_mul` so borders and routes fade in and out smoothly too!
- All effects work identically in preview, `render_frame_png`, and MP4 export (100% WYSIWYG).

## 5. Desktop UI (`crates/tc-app/src/panels.rs`)
- In `edit_anchor`:
  - Add `"Standing 3D"` option to the `Orientation` ComboBox (`OrientationMode::Standing3D`).
  - Add compact checkboxes: `Ground Shadow` (`show_shadow`) and `Elevation Line` (`show_stem`).
- In `Properties: Layer` (common to all layer types):
  - Add a compact `Animation` row with `Fade In:` and `Fade Out:` drag values (`0.0..=10.0s`, speed `0.05`), plus `Pop-In:` drag value (`0.0..=3.0s`, speed `0.05`) for anchored layers (`Pin`, `Text`, `Image`).

## 6. Out of Scope
- No 3D `.glb/.gltf` mesh loading or 3D Globe/Terrain yet (those are Phase 3 v2.0).
- No Graph Editor Bezier UI or Adaptive Motion Blur yet.
- No changes to `tc-mcp` tool schemas in this task (`tc-mcp` compiles cleanly via `#[serde(default)]`).

## 7. Verification Plan
- Unit tests in `tc-core` & `tc-anim`:
  - Legacy `.terracraft.json` without `show_shadow`, `show_stem`, `fade_in_s`, `fade_out_s`, `pop_in_s` deserializes cleanly.
  - `OrientationMode::Standing3D` serializes/deserializes as `"standing_3d"` and `project_anchor` returns valid screen transform at `pitch = 0` and `pitch = 45`.
  - `evaluate_layer_entrance`: verifies fade-in midpoint (`~0.5`), fade-out midpoint (`~0.5`), pop-in overshoot (`> 1.0` near `u = 0.65`, settles to `1.0` at `u = 1.0`), and zero-duration passthrough (`(1.0, 1.0)`).
- `cargo test --workspace` and `cargo build --release -p tc-app` pass cleanly.
