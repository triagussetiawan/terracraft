# TerraCraft Design Spec: VIS-04 Flag-Fill Polygons, 3D Country Lift, & Documentary Callout Presets

> **Date:** 2026-12-25  
> **Task ID:** `VIS-04`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-tiles`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

Three signature visual devices define modern documentary map storytelling (Vox / RealLifeLore / Johnny Harris):
1. **Flag-Fill / Image-Fill inside country polygons** (a country's national flag or archival texture cleanly masked to its exact geographic border).
2. **3D Country Lift / Pop-Out Extrusion** (a highlighted country subtly rises above the map with an extruded side edge and soft drop shadow underneath).
3. **Rich Documentary Callout Presets** (`FlagCard` with flag/photo thumbnail, `StatBar` animated 2-bar comparison, `BracketStamp` archival/military date stamp, and `PillTag` clean compact badge).

`VIS-04` delivers all three with 100% backward compatibility (`#[serde(default)]`), Flat Mercator + 3D Globe + 3D Terrain support, Colab `.zip` asset bundling, and full `tc-mcp` parity.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
1. **Polygon Flag-Fill & 3D Country Lift (`PolygonStyle`):**
   ```rust
   #[serde(default)] pub fill_image_path: Option<PathBuf>,
   #[serde(default)] pub flag_code: Option<String>,           // ISO 3166-1 alpha-2, e.g. "id", "es", "jp"
   #[serde(default = "default_fill_image_opacity")]
   pub fill_image_opacity: f32,                               // Default: 0.85, clamped 0.0..=1.0
   #[serde(default)] pub lift_px: f32,                        // Default: 0.0, clamped 0.0..=36.0
   #[serde(default = "default_lift_side_color")]
   pub lift_side_color: [u8; 4],                              // Default: [18, 24, 36, 225]
   #[serde(default = "default_lift_shadow")]
   pub lift_shadow: f32,                                      // Default: 0.65, clamped 0.0..=1.0
   ```
2. **New Callout Presets (`CalloutPreset` & `CalloutStyle`):**
   Extend `CalloutPreset`:
   ```rust
   pub enum CalloutPreset {
       #[default]
       Card,
       LeaderLabel,
       EraBadge,
       Counter,
       FlagCard,      // Left flag/photo thumbnail + title + subtitle
       StatBar,       // 2 animated horizontal comparison bars + title
       BracketStamp,  // Archival/military `[ TITLE ]` corner brackets + subtitle
       PillTag,       // Compact rounded capsule with accent dot + title
   }
   ```
   Extend `CalloutStyle` with `#[serde(default)]` fields:
   ```rust
   #[serde(default)] pub image_path: Option<PathBuf>,
   #[serde(default)] pub flag_code: Option<String>,
   #[serde(default)] pub stat_a_label: String,
   #[serde(default = "default_stat_a_val")] pub stat_a_value: f64, // Default: 70.0
   #[serde(default)] pub stat_b_label: String,
   #[serde(default = "default_stat_b_val")] pub stat_b_value: f64, // Default: 30.0
   #[serde(default = "default_stat_b_color")] pub stat_b_color: [u8; 4], // Default: [95, 165, 255, 255]
   ```

### 2.2 Offline-First Flag Cache (`crates/tc-tiles/src/flags.rs` or `tc-render`)
- Add a tiny helper `FlagCache` (in `tc-tiles` or `tc-render`, reusable by `tc-app`, `tc-export`, and `tc-mcp`):
  - Sanitize `code` to lowercase 2 ASCII letters (`[a-z]{2}`).
  - Local cache path: `<cache_dir>/flags/<code>.png`.
  - Lookup order: in-memory cache -> disk `<cache_dir>/flags/<code>.png` -> if online/async handle available, download `https://flagcdn.com/w640/<code>.png` (using `USER_AGENT`), validate PNG bytes, save atomically to disk.
  - Also export a pure helper `flag_cache_path(cache_dir: &Path, code: &str) -> Option<PathBuf>` so `tc-export` Finalize and Colab bundler (`colab.rs`) can pre-fetch and bundle every referenced flag PNG into `assets/` / `cache/flags/`!

### 2.3 Polygon 3D Country Lift & Flag-Fill Rendering (`crates/tc-render/src/vector_pass.rs`)
Pass `&mut AnchorAssets` (or image/flag lookup helper + `cache_dir`) into `render_vector_layers`:
1. **3D Country Lift (`style.lift_px > 0.1`):**
   - Let `lift = style.lift_px.clamp(0.0, 36.0) * rs`.
   - Before drawing the lifted polygon:
     - **Drop Shadow:** Draw darkened base silhouette shifted down-right by `(lift * 0.25, lift * 0.45)` with 2 soft layered alpha passes modulated by `style.lift_shadow * opacity_mul`.
     - **Extruded Side Wall:** Stamp `steps = (lift.ceil() as usize).clamp(2, 24)` intermediate filled copies of the polygon silhouette interpolated from `(0, 0)` up to `(0, -lift)` in `style.lift_side_color` (slightly darker at bottom, slightly lighter near top).
   - Translate the main polygon fill, flag-fill, hatch, glow, and stroke upward by `(0.0, -lift)`!
2. **Flag-Fill / Image-Fill (`fill_image_path` or `flag_code`):**
   - Resolve image (`fill_image_path` takes priority over `flag_code` from `FlagCache`).
   - Rasterize polygon fill path (respecting `WipeLeftToRight`/`WipeTopToBottom` mask from `ANI-01` if active!) into a `tiny_skia::Mask`.
   - Blit the decoded image **cover-fit** across the polygon's screen-space bounding box directly onto `pixmap` masked by `Mask` and blended with `style.fill_image_opacity * opacity_mul`.
   - Drawn right after solid `style.fill` and **before** `draw_polygon_hatch` and `stroke`/`glow`, so diagonal hatch and crisp borders layer cleanly over the flag!

### 2.4 Documentary Callout Presets (`crates/tc-render/src/anchor_pass.rs`)
Implement the 4 new `CalloutPreset` variants inside `draw_callout_layer` (respecting `FontFamily`, `Typewriter` from `ANI-01`, `eff_opacity`, `pop_scale`, `s`, `rs`, and clean elbow leader from `QA-01`):
- **`FlagCard`:** Rounded dark card with elbow leader; left-side thumbnail box (aspect `3:2`, rounded corners, cover-fit from `style.image_path` or `style.flag_code` fallback to accent monogram box if image not yet loaded) + `title` + `subtitle`.
- **`StatBar`:** Rounded dark card with elbow leader; `title` header, followed by 2 labeled horizontal bars (`stat_a_label` in `accent_color`, `stat_b_label` in `stat_b_color`) whose filled widths animate smoothly from `0% -> target%` over ease-out cubic `progress`, with numeric value readout on the right of each bar.
- **`BracketStamp`:** Minimal dark translucent panel framed by crisp L-shaped corner brackets (`accent_color`) + bold uppercase/styled `title` + smaller `subtitle` underneath (no heavy box border, optional leader line when `offset_len > 20.0`).
- **`PillTag`:** Sleek capsule (`radius = card_h * 0.5`) with subtle border, colored leading dot (`accent_color`), and crisp `title` text + optional clean leader line.

### 2.5 Colab Bundler, UI & MCP Parity (`tc-export`, `tc-app`, `tc-mcp`)
- **`tc-export/src/mp4.rs` & `colab.rs`:**
  - `resolve_project_assets` resolves `PolygonStyle::fill_image_path` and `CalloutStyle::image_path` relative to `asset_base_dir`.
  - `export_project_mp4` Finalize phase pre-fetches any referenced `flag_code` PNGs into `cache/flags/` when `fetch_online_tiles == true`.
  - `export_colab_bundle` packs `fill_image_path`, `CalloutStyle::image_path`, and cached `cache/flags/<code>.png` (rewriting `fill_image_path` / `image_path` to `assets/...` and keeping `cache/flags/...` inside the `.zip`).
- **`tc-app/src/panels.rs`:**
  - `Polygon` `Appearance`: `Flag Code` text input (e.g. `id`, `es`, `jp`, with tooltip) + `Fill Image` Pick/Clear + `Image Opacity` slider; `3D Lift` slider (`0..=36`), `Side Color`, `Lift Shadow` slider (1 undo per change/drag).
  - `Callout` `Appearance`: add `FlagCard`, `StatBar`, `BracketStamp`, `PillTag` to Preset ComboBox, plus conditional controls (`Flag Code` + `Thumb Image` for `FlagCard`; `Stat A/B Label`, `Value`, `Bar B Color` for `StatBar`) with 1 undo per change/drag.
- **`tc-mcp/src/tools.rs`:**
  - Extend `add_border_layer`, `add_historical_border`, and `update_or_remove_layer` with `flag_code`, `fill_image_path`, `fill_image_opacity`, `lift_px`, `lift_side_color`, `lift_shadow`.
  - Extend `add_callout_layer` and `update_or_remove_layer` with the 4 new `preset` names (`"flag_card"`, `"stat_bar"`, `"bracket_stamp"`, `"pill_tag"`), `flag_code`, `image_path`, `stat_a_label`, `stat_a_value`, `stat_b_label`, `stat_b_value`, `stat_b_color`.
  - In `render_frame_png`, pre-fetch referenced `flag_code`s when `fetch_online_tiles == true`. Keep 18 tools total.

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy JSON deserializes cleanly; round-trip of `PolygonStyle` (flag/lift) and all 4 new `CalloutPreset` variants.
  2. `tc-render`: Synthetic test image `fill_image_path` paints pixels strictly inside polygon mask; `lift_px = 16.0` shifts polygon upward and paints drop shadow/side wall below base; all 4 new `CalloutPreset` variants render non-empty distinct pixels cleanly.
  3. `tc-export`: `resolve_project_assets` & `export_colab_bundle` rewrite and bundle `PolygonStyle::fill_image_path` and `CalloutStyle::image_path`.
  4. `tc-mcp`: `add_border_layer` (with `flag_code`/`lift_px`) + `add_callout_layer` (`flag_card`, `stat_bar`, `bracket_stamp`, `pill_tag`) round-trip and render via `render_frame_png`.
