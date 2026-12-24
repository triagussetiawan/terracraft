# TerraCraft Design Spec: VIS-02 Polygon Diagonal Hatch & Pin Radar Pulse Ring

> **Date:** 2026-12-25  
> **Task ID:** `VIS-02`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-render`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

History and geopolitics map videos rely heavily on two classic cartographic cues:
1. **Diagonal hatched polygons** for disputed territories, occupied zones, colonial spheres, or blockade areas.
2. **Animated radar pulse rings** on pins to draw the viewer's eye immediately to capitals, battle sites, or key ports.

`VIS-02` adds both with full backward compatibility (`#[serde(default)]`), resolution-independent WYSIWYG scaling (`REF_VIEWPORT_HEIGHT`), Flat Mercator + 3D Globe + 3D Terrain support, and `tc-mcp` parity.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
On `PolygonStyle`:
```rust
#[serde(default)]
pub hatch_enabled: bool,
#[serde(default = "default_hatch_angle")]
pub hatch_angle_deg: f32,    // Default: 45.0, clamped 0.0..=180.0
#[serde(default = "default_hatch_spacing")]
pub hatch_spacing_px: f32,   // Default: 12.0, clamped 4.0..=64.0
#[serde(default = "default_hatch_width")]
pub hatch_width_px: f32,     // Default: 2.0, clamped 0.5..=12.0
#[serde(default = "default_hatch_color")]
pub hatch_color: [u8; 4],    // Default: [255, 255, 255, 160]
```

On `LayerKind::Pin`:
```rust
#[serde(default)]
pulse_enabled: bool,
#[serde(default = "default_pulse_period_s")]
pulse_period_s: f32,         // Default: 1.6, clamped 0.3..=6.0
#[serde(default = "default_pulse_max_radius")]
pulse_max_radius_px: f32,    // Default: 34.0, clamped 8.0..=160.0
#[serde(default = "default_pulse_rings")]
pulse_rings: u8,             // Default: 2, clamped 1..=4
```
All legacy `.terracraft.json` files deserialize with `hatch_enabled: false` and `pulse_enabled: false`.

### 2.2 Polygon Diagonal Hatch (`crates/tc-render/src/vector_pass.rs`)
- Add pure helper `draw_polygon_hatch(pixmap, fill_path, style, opacity_mul, rs)`:
  - Skips if `!style.hatch_enabled` or effective alpha is `0`.
  - Creates a `tiny_skia::Mask::new(w, h)` and rasterizes `fill_path` with `FillRule::EvenOdd` + anti-aliasing.
  - Computes clamped screen-space bounding box of `fill_path` (`[0..w, 0..h]`).
  - Builds a single `PathBuilder` containing parallel lines oriented at `hatch_angle_deg` spaced by `hatch_spacing_px * rs` across the bounding box, and strokes it once with `width = hatch_width_px * rs` and `Some(&mask)`.
- Called in both Flat Mercator and 3D Globe polygon rendering paths right after polygon fill and **before** stroke/glow so outlines stay crisp on top.

### 2.3 Pin Radar Pulse Ring (`crates/tc-render/src/anchor_pass.rs`)
- Add pure helper `draw_pin_pulse_rings(pixmap, cx, cy, base_r, max_r, period_s, rings, elapsed_s, color, opacity, y_squash, s, rs)`:
  - For each ring `k in 0..rings.clamp(1, 4)`:
    - `phase = ((elapsed_s.max(0.0) / period_s.clamp(0.3, 6.0) as f64) + k as f64 / rings as f64).fract() as f32`
    - `eased = 1.0 - (1.0 - phase).powi(2)`
    - `ring_r = base_r + (max_r - base_r).max(2.0 * rs) * eased`
    - `alpha = ((1.0 - phase).powf(1.6) * 0.85 * opacity * (color[3] as f32 / 255.0)).clamp(0.0, 1.0)`
    - Strokes an antialiased ellipse `(ring_r, ring_r * y_squash)` with `width = (2.2 * s).clamp(1.0 * rs, 5.0 * rs) * (1.0 - phase * 0.4)`.
- Called in `LayerKind::Pin` right after `draw_shadow_and_stem` and before the pin body, using `y_squash = pitch_cos` when `OrientationMode::FlatOnMap` (perspective ground ripple) and `1.0` otherwise.

### 2.4 UI & MCP Parity (`tc-app`, `tc-mcp`)
- **`tc-app/src/panels.rs`:**
  - Inside `Polygon` `Appearance` card: add `Diagonal Hatch` checkbox (`hatch_enabled`, 1 undo); when enabled, show `Hatch Color`, `Angle` (`0..=180°`), `Spacing` (`4..=64`), `Width` (`0.5..=12`) with 1 undo per change/drag.
  - Inside `Pin` `Appearance` card: add `Radar Pulse` checkbox (`pulse_enabled`, 1 undo); when enabled, show `Period (s)` (`0.3..=6.0`), `Max Radius` (`8..=160`), `Rings` (`1..=4`) with 1 undo per change/drag.
- **`tc-mcp/src/tools.rs`:**
  - Extend `add_border_layer` & `update_or_remove_layer` with optional `hatch_enabled`, `hatch_angle_deg`, `hatch_spacing_px`, `hatch_width_px`, `hatch_color`.
  - Extend `add_pin_layer` & `update_or_remove_layer` with optional `pulse_enabled`, `pulse_period_s`, `pulse_max_radius_px`, `pulse_rings`.
  - Keep tool count at 18.

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy `PolygonStyle` & `LayerKind::Pin` JSON deserialize with `hatch_enabled == false` and `pulse_enabled == false`; round-trip with both enabled.
  2. `tc-render`: Polygon with `hatch_enabled: true` modifies pixels strictly inside the polygon mask and leaves pixels outside untouched; Pin with `pulse_enabled: true` draws visible expanding ring pixels beyond `radius_px` at `elapsed_s = 0.4` that differ from `pulse_enabled: false`.
  3. `tc-mcp`: `add_border_layer` (with hatch) + `add_pin_layer` (with pulse) + `update_or_remove_layer` round-trip and render cleanly via `render_frame_png`.
- Run `cargo test --workspace`, `cargo test --release -p tc-core -p tc-render -p tc-export`, and rebuild release binaries.
