# TerraCraft Design Spec: ANI-01 Animated Routes/Borders & Motion Presets

> **Date:** 2026-12-25  
> **Task ID:** `ANI-01`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-anim`, `tc-render`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

History and geography animations feel alive when routes flow continuously (trade lines, troop movements, sea lanes) and borders, labels, and pins enter or breathe with expressive motion presets instead of static fades. `ANI-01` adds looping animated dashes (*marching ants*), route casing/glow, marching chevrons, comet pulses, and 1-click entrance/idle animation presets with 100% backward compatibility (`#[serde(default)]`) and full WYSIWYG parity across Windows preview, MP4/Colab export, and `tc-mcp`.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
1. **Route Animation & Casing (`RouteStyle`):**
   ```rust
   #[serde(default)] pub dash_speed_px_s: f32,      // 0.0 = static; + moves start->end, - reverses
   #[serde(default)] pub casing_width: f32,         // 0.0 = off; draws dark/contrasting stroke underneath
   #[serde(default = "default_route_casing_color")]
   pub casing_color: [u8; 4],                       // Default: [12, 16, 24, 220]
   #[serde(default)] pub glow: f32,                 // 0.0 = off; soft outer glow
   #[serde(default)] pub chevron_enabled: bool,     // Marching `> > >` arrows along route
   #[serde(default = "default_chevron_spacing")]
   pub chevron_spacing_px: f32,                     // Default: 32.0, clamped 12.0..=160.0
   #[serde(default = "default_chevron_speed")]
   pub chevron_speed_px_s: f32,                     // Default: 40.0
   #[serde(default)] pub comet_enabled: bool,       // Looping bright light pulse gliding along route
   #[serde(default = "default_comet_period_s")]
   pub comet_period_s: f32,                         // Default: 2.2, clamped 0.3..=12.0
   #[serde(default = "default_comet_color")]
   pub comet_color: [u8; 4],                        // Default: [255, 255, 255, 240]
   ```
2. **Polygon Animated Dashed Border (`PolygonStyle`):**
   ```rust
   #[serde(default)] pub stroke_dashed: bool,       // Default: false
   #[serde(default)] pub stroke_dash_speed_px_s: f32, // Default: 0.0
   ```
3. **Entrance & Idle Motion Presets (`Layer`):**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
   #[serde(rename_all = "snake_case")]
   pub enum EntranceAnim {
       #[default]
       None,
       Typewriter,       // Text & Callout: progressive character reveal over anim_in_s
       SlideUp,          // Text/Callout/Pin/Image: eases upward from +28*rs px into place
       SlideLeft,        // Text/Callout/Pin/Image: eases leftward from +36*rs px into place
       DropIn,           // Anchored layers: drops from +110 height_px with ease-out bounce
       WipeLeftToRight,  // Polygon: clips fill & hatch with left-to-right bbox sweep
       WipeTopToBottom,  // Polygon: clips fill & hatch with top-to-bottom bbox sweep
       TrackingExpand,   // Text: letter spacing eases from +8*rs down to 0
   }

   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
   #[serde(rename_all = "snake_case")]
   pub enum IdleAnim {
       #[default]
       None,
       PulseGlow,        // Smooth sinusoidal opacity/glow pulse (0.72..1.0 or +glow boost)
       Float,            // Anchored layers: gentle sinusoidal vertical height bobbing (+-10 px)
   }
   ```
   Add to `Layer`:
   ```rust
   #[serde(default)] pub entrance_anim: EntranceAnim,
   #[serde(default = "default_anim_in_s")] pub anim_in_s: f64, // Default: 0.6
   #[serde(default)] pub idle_anim: IdleAnim,
   #[serde(default = "default_idle_speed")] pub idle_speed: f32, // Default: 1.0
   ```

### 2.2 Animation Evaluators (`crates/tc-anim/src/anchor.rs`)
Add pure, deterministic helpers:
- `LayerMotionMod { pub offset_px: [f32; 2], pub height_add_px: f64, pub char_frac: f32, pub tracking_add_px: f32, pub wipe_frac: f32, pub pulse_mul: f32, pub glow_boost: f32 }`
- `evaluate_layer_motion(layer: &Layer, time_s: f64, rs: f32) -> LayerMotionMod`:
  - Computes `u = ((time_s - layer.in_s) / layer.anim_in_s.max(1e-4)).clamp(0.0, 1.0)` (ease-out cubic for Slide/Tracking/Wipe, ease-out bounce for `DropIn`, linear for `Typewriter`).
  - Computes `idle_phase = (time_s - layer.in_s).max(0.0) * layer.idle_speed.clamp(0.1, 8.0) as f64 * std::f64::consts::TAU * 0.5`.
  - When `entrance_anim == None && idle_anim == None`, returns exact identity (`offset = [0,0], height_add = 0, char_frac = 1.0, tracking_add = 0, wipe_frac = 1.0, pulse_mul = 1.0, glow_boost = 0.0`).
- Pure helper `slice_typewriter_text(text: &str, frac: f32) -> &str` (UTF-8 char-boundary safe).

### 2.3 Rendering (`crates/tc-render/src/vector_pass.rs`, `anchor_pass.rs`)
- **Routes (`vector_pass.rs`, Flat & 3D Globe):**
  - **Animated Dash:** When `style.dashed`, compute `phase = -(time_s as f32 * style.dash_speed_px_s * rs)` modulo dash cycle `period = (dash + gap)` and pass into `StrokeDash::new(vec![dash, gap], phase)`.
  - **Glow & Casing:** Draw outer glow strokes (when `style.glow + motion.glow_boost > 0.0`), then `casing_width > 0.0` stroke (`width + casing_width * 2.0`) in `casing_color`, then main route stroke on top!
  - **Marching Chevrons:** When `style.chevron_enabled`, walk the projected visible polyline length at intervals of `chevron_spacing_px * rs` offset by `(time_s * chevron_speed_px_s * rs).rem_euclid(spacing)`, drawing crisp `<` / `>` chevrons aligned to the local tangent!
  - **Comet Pulse:** When `style.comet_enabled`, compute `u = ((time_s - layer.in_s).max(0.0) / comet_period_s).fract()`, draw a tapered bright glowing streak (trailing `~10%` of path length) + bright head dot at position `u * progress` along the visible route!
- **Polygons (`vector_pass.rs`, Flat & 3D Globe):**
  - **Wipe Reveal (`WipeLeftToRight` / `WipeTopToBottom`):** When `motion.wipe_frac < 0.999`, intersect/clip the polygon fill & hatch mask with the swept rectangle of the polygon's screen bounding box (`min_x..min_x + w * wipe_frac` or `min_y..min_y + h * wipe_frac`).
  - **Animated Dashed Stroke:** When `style.stroke_dashed`, apply `StrokeDash` with `phase = -(time_s as f32 * style.stroke_dash_speed_px_s * rs)` to the polygon outline.
  - **`PulseGlow`:** Modulate `style.glow` (+4..8 px gentle boost) and fill/stroke alpha subtly via `motion.pulse_mul`.
- **Anchors (`anchor_pass.rs`):**
  - Apply `motion.height_add_px` (`DropIn` / `Float`) to `eff.height`.
  - Apply `motion.offset_px` (`SlideUp` / `SlideLeft`) to projected screen position.
  - Apply `slice_typewriter_text` to `LayerKind::Text` and `Callout` `title`/`subtitle` when `entrance_anim == Typewriter`.
  - Apply `motion.tracking_add_px` to glyph horizontal advance in `draw_text_transformed` when `TrackingExpand` is active.

### 2.4 UI & MCP Parity (`tc-app`, `tc-mcp`)
- **`tc-app/src/panels.rs`:**
  - `Route` `Appearance`: `Dash Speed`, `Casing W` + `Casing Color`, `Glow`, `Marching Chevrons` checkbox + `Spacing`/`Speed`, `Comet Pulse` checkbox + `Period`/`Color` (1 undo per change/drag).
  - `Polygon` `Appearance`: `Dashed Border` checkbox + `Dash Speed` (1 undo).
  - `Animation` controls (on all layers): `Entrance` ComboBox (`None`, `Typewriter`, `Slide Up`, `Slide Left`, `Drop-In`, `Wipe L->R`, `Wipe T->B`, `Tracking Expand`), `Anim In (s)` DragValue, `Idle` ComboBox (`None`, `Pulse Glow`, `Float`), `Idle Speed` DragValue (1 undo per change/drag).
- **`tc-mcp/src/tools.rs`:**
  - Extend `add_route_layer`, `add_border_layer`, `add_label_layer`, `add_pin_layer`, `add_image_layer`, `add_callout_layer`, and `update_or_remove_layer` with optional `entrance_anim`, `anim_in_s`, `idle_anim`, `idle_speed`, plus route (`dash_speed_px_s`, `casing_width`, `casing_color`, `glow`, `chevron_enabled`, `chevron_spacing_px`, `chevron_speed_px_s`, `comet_enabled`, `comet_period_s`, `comet_color`) and border (`stroke_dashed`, `stroke_dash_speed_px_s`) parameters. Keep 18 tools total.

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy JSON deserializes with `EntranceAnim::None`, `IdleAnim::None`, `dash_speed_px_s == 0.0`, `chevron_enabled == false`, `comet_enabled == false`; round-trip with all new fields populated.
  2. `tc-anim`: `evaluate_layer_motion` verifies `DropIn` height decay, `Float` oscillation, `Typewriter` `slice_typewriter_text` UTF-8 safety, `WipeLeftToRight` `0 -> 1`, and identity when `None`.
  3. `tc-render`: Pixel tests verifying animated dashed route shifts pixels between `t = 0.0` and `t = 0.25`, `comet_enabled` draws bright pixels along path, and `WipeLeftToRight` leaves right half of polygon uncolored at `u = 0.4`.
  4. `tc-mcp`: `add_route_layer` (marching ants + chevrons + comet) + `add_label_layer` (`typewriter`) + `update_or_remove_layer` (`pulse_glow`) round-trip and render via `render_frame_png`.
