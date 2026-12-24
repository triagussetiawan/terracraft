# TerraCraft Design Spec: UI-02 After Effects Timeline Columns, Twirl-Down Sub-Rows & 2-Column Effect Controls

> **Date:** 2026-12-24  
> **Task ID:** `UI-02`  
> **Status:** Approved by Owner (2026-12-24)  
> **Scope:** `crates/tc-app` (`timeline.rs`, `panels.rs`, `app.rs`) + 1 small bugfix in `crates/tc-core/src/storage.rs` (`autosave_path_for` idempotency).

---

## 1. Intent & Why
The right-dock `Properties: Layer` panel had grown into a single ungrouped wall of 14 stacked controls with no visual hierarchy or column alignment. Following the owner's After Effects reference workflow, we split layer controls cleanly across **3 dedicated zones**:
- **Zone A (Timeline Switch Columns):** 1-click toggles directly on every layer row (`Eye`, `Lock`, `3D` switch, `Parent & Link` dropdown).
- **Zone B (Timeline Twirl-Down `▸` Sub-Rows):** Time- and transform-related controls directly inside each layer row (`Position`, `Height`, `Fade In/Out/Pop-In`, `Draw-On`).
- **Zone C (Right Dock: Effect Controls):** Clean 2-column (`label | control`) collapsible section cards (`Appearance`, `3D & Anchor`, `Group & Timing`) for visual styling and detailed configuration.

Also fixes a minor bug spotted in owner testing where opening an `.autosave.json` file caused `autosave_path_for` to repeatedly append `.autosave.json.autosave.json`.

## 2. Detailed Specification

### 2.1 Zone A: AE-Style Timeline Columns (`crates/tc-app/src/timeline.rs`)
- Render a clean column header bar aligned above the layer list: `Vis` | `Layer Name` | `3D` | `Parent & Link` | Time Ruler.
- Increase left header column total width appropriately (e.g., `~340px`, leaving ample track width on 1080p) partitioned cleanly:
  - `Vis` (`Eye` + `Lock` vector icons)
  - Twirl-down chevron (`>` / `v`) + `Layer Name` (with drag-to-reorder still working cleanly on the name area)
  - `3D` switch button (for `Pin`, `Text`, `Image`): 1-click toggles `OrientationMode::Standing3D` (amber active highlight) vs `OrientationMode::FlatOnMap`, recording 1 undo snapshot; non-anchored layers show a subtle `-`.
  - `Parent & Link` compact ComboBox (for anchored layers): lists `None` + cycle-safe candidate parents (`!scene.would_create_parent_cycle`), recording 1 undo snapshot.
  - Delete (`X`) button cleanly placed at the right edge of the layer header.

### 2.2 Zone B: Twirl-Down (`▸`) Transform & Timing Sub-Rows (`crates/tc-app/src/timeline.rs`, `app.rs`)
- Track `pub expanded_layers: HashSet<String>` (by `layer.id`) on `TerraCraftApp`.
- Clicking the chevron (`>` / `v`) on a layer toggles its ID in `expanded_layers`.
- When expanded, render clean, slightly darker, indented sub-rows directly beneath the layer row (respecting collapsed Groups):
  - **Anchored layers (`Pin`, `Text`, `Image`):**
    1. `Position (Lon / Lat)`: compact inline `Lon` & `Lat` drag values + `+ KF` small button (layer keyframe diamonds render along this sub-row lane using zoomed `time_to_x`).
    2. `Height`: compact inline `Height` drag value.
    3. `Animation`: compact inline `Fade In`, `Fade Out`, `Pop-In` drag values.
  - **Vector layers (`Polygon`, `Route`):**
    1. `Draw-On`: inline checkbox + `In` / `Out` drag values.
    2. `Fade`: inline `Fade In` / `Fade Out` drag values.

### 2.3 Zone C: Right Dock 2-Column Effect Controls (`crates/tc-app/src/panels.rs`)
- Header: `Effect Controls: <Layer Name>` + `Dup` + `Camera` buttons.
- Replace the flat ungrouped stack with **bordered collapsible section cards** (`#191e27` card fill, `#2b323f` 1px border, `#1e242f` header bar) using aligned **2-column `egui::Grid`** (left column muted label ~90px, right column control):
  1. **`Appearance`** (open by default):
     - `Polygon`: Fill & Border RGBA pickers, Stroke Width, Glow, Dim Outside, `Islands` (`All | Major | Mainland`) + `Min Island %`, `Draw-On`.
     - `Route`: Route Color, Width, Dashed, Arrow Head, Curved Arc, `Draw-On`.
     - `Text`: Text content, Color, Font Size, Stroke Color/Width.
     - `Pin`: Label, Color, Radius.
     - `Image`: Size (`W` / `H`), `Follow Route`.
  2. **`3D & Anchor`** (open by default for `Pin`, `Text`, `Image`):
     - `Orientation` ComboBox (`Billboard`, `Flat on Map`, `Follow Path`, `Standing 3D`), `Depth FX` (`Ground Shadow`, `Elevation Line`), `Scale with Zoom` + `Ref Zoom` + `Use Current`.
  3. **`Group & Timing`** (collapsed by default to keep panel clean):
     - `Name` `TextEdit`, `Group` ComboBox, exact `In` / `Out`, `Fade In` / `Fade Out` / `Pop-In`.
- Make `Map & Search` at the top of the right dock cleanly collapsible too (`default_open(true)`) so users can fold it away when focusing on Effect Controls.
- **No dead/placeholder buttons** for unbuilt v1.5/v2.0 features in the shipping UI.

### 2.4 Autosave Filename Idempotency Bugfix (`crates/tc-core/src/storage.rs`)
- In `autosave_path_for(project_path: &Path) -> PathBuf`: if `project_path`'s filename already ends with `.autosave.json`, return `project_path.to_path_buf()` directly instead of appending `.autosave.json` again.

## 3. Out of Scope
- No changes to `.terracraft.json` schema (`tc-core/src/project.rs`).
- No changes to `tc-render`, `tc-export`, `tc-geo`, `tc-tiles`, `tc-audio`, or `tc-mcp`.
- No v1.5/v2.0 features (`MB` Motion Blur switch, `Solo`, Graph Editor, `.glb` models) yet.

## 4. Verification Plan
- Unit tests:
  - `tc-core`: `autosave_path_for` does not double-append `.autosave.json` when given an `.autosave.json` path.
  - `tc-app`: `toggle_layer_3d_switch` toggles `Standing3D` <-> `FlatOnMap` cleanly and preserves undo; `expanded_layers` toggle helper works cleanly.
- `cargo test --workspace` and `cargo build --release -p tc-app` pass cleanly.
