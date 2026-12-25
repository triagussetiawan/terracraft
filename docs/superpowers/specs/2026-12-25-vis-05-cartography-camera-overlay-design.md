# TerraCraft Design Spec: VIS-05 Curved Map Labels, Reticle/Shockwave Markers, Graticule Grid, Camera Drift/Shake, & 2D Timeline Overlays

> **Date:** 2026-12-25  
> **Task ID:** `VIS-05`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-anim`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

To finish TerraCraft's documentary motion-graphics toolkit, `VIS-05` adds five high-craft cartographic and cinematic features:
1. **Curved Text Along Path** (names of oceans, straits, rivers, and mountain ranges curving naturally along geographic paths).
2. **Target Reticle & Shockwave Pin Markers** (rotating geopolitical crosshairs and sharp battle/event impact rings).
3. **Graticule Lat/Lon Grid** (delicate cartographic coordinate lines curving smoothly on both 3D Globe and Flat Mercator).
4. **Camera Micro-Drift (*Breathing*) & Impact Shake** (keeps static holds subtly alive and adds kinetic punch to dramatic historical moments).
5. **2D Screen-Space Timeline Overlays (`LayerKind::Overlay2D`)** (chapter titles, framed archival photos/flags, and fact boxes with timeline `in_s..out_s` and entrance animations).

All additions are backward-compatible (`#[serde(default)]`), 100% GPU-free WYSIWYG across Windows preview, MP4/Colab export, and `tc-mcp`.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
1. **Curved Map Labels (`LayerKind::Text` & `TextStyle`):**
   - On `LayerKind::Text`: `#[serde(default)] path_points: Vec<[f64; 2]>` (empty = normal straight label; `>= 2` points = curved text following the projected path!).
   - On `TextStyle`: `#[serde(default)] pub letter_spacing: f32` (default `0.0`, logical px added between glyphs).
2. **Pin Marker Styles (`LayerKind::Pin`):**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
   #[serde(rename_all = "snake_case")]
   pub enum PinMarkerStyle {
       #[default]
       Dot,
       TargetReticle, // Rotating crosshair ticks + corner brackets around anchor
       Shockwave,     // Sharp fast expanding impact ring + inner flash ring
   }
   ```
   Add `#[serde(default)] marker_style: PinMarkerStyle` to `LayerKind::Pin`.
3. **Graticule Grid (`ProjectSettings`):**
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct GraticuleSettings {
       #[serde(default)] pub enabled: bool,
       #[serde(default = "default_graticule_step")] pub step_deg: f32, // Default: 15.0, clamped 5.0..=45.0
       #[serde(default = "default_graticule_color")] pub color: [u8; 4], // Default: [255, 255, 255, 48]
       #[serde(default = "default_graticule_width")] pub width_px: f32, // Default: 1.0, clamped 0.5..=4.0
   }
   ```
   Add `#[serde(default)] pub graticule: GraticuleSettings` to `ProjectSettings`.
4. **Camera Micro-Drift & Impact Shake (`Scene`):**
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct CameraShakeEvent {
       pub t: f64,
       #[serde(default = "default_shake_duration")] pub duration_s: f64, // Default: 0.35
       #[serde(default = "default_shake_intensity")] pub intensity: f32, // Default: 0.5, clamped 0.0..=2.0
   }

   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct CameraMotionFx {
       #[serde(default)] pub drift_amount: f32,         // 0.0 = off, clamped 0.0..=1.0
       #[serde(default = "default_drift_speed")] pub drift_speed: f32, // Default: 0.35 Hz
       #[serde(default)] pub shakes: Vec<CameraShakeEvent>,
   }
   ```
   Add `#[serde(default)] pub camera_fx: CameraMotionFx` to `Scene`.
5. **2D Screen-Space Timeline Overlay (`LayerKind::Overlay2D`):**
   ```rust
   #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
   #[serde(rename_all = "snake_case")]
   pub enum Overlay2DPreset {
       #[default]
       ChapterTitle,  // Large bold headline + subtitle + accent divider bar
       PhotoFrame,    // Archival/polaroid framed image (or flag_code) + optional caption
       FactBox,       // Compact translucent dark card with accent strip + title + body
   }

   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct Overlay2DStyle {
       #[serde(default)] pub preset: Overlay2DPreset,
       #[serde(default = "default_overlay_bg")] pub bg_color: [u8; 4],
       #[serde(default = "default_callout_accent")] pub accent_color: [u8; 4],
       #[serde(default = "default_callout_text")] pub text_color: [u8; 4],
       #[serde(default = "default_overlay_font_size")] pub font_size: f32, // Default: 28.0
       #[serde(default)] pub font_family: FontFamily,
       #[serde(default)] pub image_path: Option<PathBuf>,
       #[serde(default)] pub flag_code: Option<String>,
   }
   ```
   Add variant to `LayerKind`:
   ```rust
   Overlay2D {
       title: String,
       #[serde(default)] subtitle: String,
       #[serde(default = "default_overlay_x")] x_pct: f32,     // 0.0..=1.0 screen center X (default 0.5)
       #[serde(default = "default_overlay_y")] y_pct: f32,     // 0.0..=1.0 screen center Y (default 0.22)
       #[serde(default = "default_overlay_w")] width_pct: f32, // 0.08..=0.95 (default 0.42)
       #[serde(default)] style: Overlay2DStyle,
   }
   ```

### 2.2 Camera Drift & Impact Shake (`crates/tc-anim/src/camera.rs`)
- Apply `scene.camera_fx` deterministically at the end of `evaluate_scene_camera(scene, t)`:
  - **Micro-Drift (`drift_amount > 1e-4`):** Scale subtle low-frequency multi-sine offsets inversely with `2^zoom` so breathing feels equally gentle at `z = 2` and `z = 12`:
    - `lon_scale = 0.6 / 2.0_f64.powf((cam.zoom - 2.0).max(0.0))`
    - `cam.lon = wrap_lon(cam.lon + sin(t * w) * 0.6 * drift_amount * lon_scale)`
    - `cam.lat = (cam.lat + cos(t * w * 0.73) * 0.35 * drift_amount * lon_scale).clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT)`
    - `cam.roll += sin(t * w * 0.51) * 0.35 * drift_amount`
  - **Impact Shakes:** For each `ev` where `t >= ev.t && t <= ev.t + ev.duration_s`:
    - `u = ((t - ev.t) / ev.duration_s.max(1e-4)).clamp(0.0, 1.0)`
    - Exponential decay `env = (1.0 - u).powi(2) * ev.intensity as f64`
    - High-frequency deterministic pseudo-noise (`sin(t*97.0) + 0.5*cos(t*163.0)`) perturbing `lon`, `lat` (zoom-scaled), and `roll` (`+-1.8 deg * env`).
- Because `evaluate_scene_camera` is shared across `tc-app`, `tc-export`, and `tc-mcp`, motion blur (`frame_has_motion` should also treat active shake/drift as motion!) and preview/export stay 100% WYSIWYG.

### 2.3 Rendering (`crates/tc-render`)
1. **Graticule Grid (`vector_pass.rs`):**
   - Draw meridians (`lon` every `step_deg` from `-180..180`) and parallels (`lat` every `step_deg` from `-75..=75`) before user layers when `graticule.enabled == true`.
   - Subdivide segments smoothly in Globe mode (with horizon clipping) and Flat Mercator so lines stay clean at all pitches/zooms.
2. **Curved Text Along Path (`anchor_pass.rs`):**
   - When `LayerKind::Text` has `path_points.len() >= 2`, project the path points (subdivided in Globe mode), compute cumulative arc length along the visible polyline, center the string (respecting `Typewriter` and `letter_spacing + tracking_add_px`), and render each glyph rotated to the local path tangent angle `(dy.atan2(dx))` (auto-reversing path order if right-to-left so text never renders upside down!).
3. **Target Reticle & Shockwave Pin Markers (`anchor_pass.rs`):**
   - `PinMarkerStyle::TargetReticle`: Rotating outer segmented ring + 4 corner/cardinal crosshair ticks (`angle = elapsed_s * 0.75 rad/s`) + crisp center dot.
   - `PinMarkerStyle::Shockwave`: Fast-expanding sharp double ring (`period = pulse_period_s.min(1.2)`, cubic ease-out, bright inner flash at `phase < 0.25`) + center marker.
4. **2D Screen-Space Timeline Overlays (`crates/tc-render/src/overlay_pass.rs`):**
   - New pass `render_overlay2d_layers(&mut pixmap, scene, time_s, assets, cache_dir)` invoked in `CpuFrameRenderer::compose_pixmap` right after `render_vignette_and_grain_pass` and before `render_subtitles_pass`.
   - Supports `in_s..out_s`, `fade_in_s`/`fade_out_s`, `pop_in_s`, `EntranceAnim` (`SlideUp`, `SlideLeft`, `Typewriter`), `FontFamily`, and all 3 presets (`ChapterTitle`, `PhotoFrame`, `FactBox`).

### 2.4 Colab Bundler, UI & MCP Parity (`tc-export`, `tc-app`, `tc-mcp`)
- **`tc-export/src/mp4.rs` & `colab.rs`:** Resolve and bundle `LayerKind::Overlay2D { style.image_path, style.flag_code }` alongside existing assets; update `frame_has_motion` to include active `CameraShakeEvent`.
- **`tc-app`:**
  - Add `+ Overlay` button in the compact tool strip (`ChapterTitle` default, 1 undo) and purple/slate clip bar in `timeline.rs`.
  - Add `Effect Controls` for `Overlay2D` (Preset, Title, Subtitle, X%/Y%/Width%, Font, Image Pick/Clear, Flag Code, Colors) with 1 undo per change/drag.
  - Add `Marker Style` (`Dot`, `Target Reticle`, `Shockwave`) to `Pin` `Appearance`; add `Letter Spacing` and curved-path indicator to `Text` `Appearance`.
  - Add compact `Graticule Grid` controls in `Map & Search` (below `3D Terrain`) and `Camera Motion FX` (`Micro-Drift`, `Drift Speed`, `+ Impact Shake` at playhead + list/remove) inside `Properties: Camera`.
- **`tc-mcp/src/tools.rs`:**
  - Add 19th tool **`add_overlay_layer`** (`title`, `subtitle`, `preset`: `"chapter_title"`|`photo_frame`|`fact_box`, `x_pct`, `y_pct`, `width_pct`, `in_s`, `out_s`, `font_family`, `image_path`, `flag_code`, `bg_color`, `accent_color`, `text_color`, `entrance_anim`, `fade_in_s`, `fade_out_s`, `pop_in_s`).
  - Extend `set_project_settings` with `graticule` and `camera_fx` (`drift_amount`, `drift_speed`, `shakes`).
  - Extend `add_label_layer` with optional `path_points` and `letter_spacing`; extend `add_pin_layer` with optional `marker_style` (`"dot"`|`target_reticle`|`shockwave`); extend `update_or_remove_layer` for all new fields.
  - Wire `render_overlay2d_layers` and `graticule` into `render_frame_png` and update `initialize_and_tools_list` test to expect **19** brand-neutral tools.

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Backward compatibility for legacy JSON without `graticule`, `camera_fx`, `marker_style`, `path_points`, or `Overlay2D`; round-trip with all new types.
  2. `tc-anim`: `evaluate_scene_camera` with `drift_amount > 0` varies smoothly over time and returns exact base camera when `0.0`; `CameraShakeEvent` perturbs camera only within `[ev.t, ev.t + ev.duration_s]`.
  3. `tc-render`: Curved text renders non-empty pixels along diagonal/curved `path_points`; `TargetReticle` & `Shockwave` pins render visibly distinct pixels; `GraticuleSettings { enabled: true }` draws grid lines in Flat & Globe; `Overlay2D` (`ChapterTitle`, `PhotoFrame`, `FactBox`) renders at screen position and respects `in_s..out_s`.
  4. `tc-export`: `resolve_project_assets` & `export_colab_bundle` pack `Overlay2D` `image_path` / `flag_code`.
  5. `tc-mcp`: `tools/list` exposes 19 brand-neutral tools; `add_overlay_layer`, curved `add_label_layer`, `target_reticle` pin, `graticule`, and `camera_fx` round-trip and render via `render_frame_png`.
