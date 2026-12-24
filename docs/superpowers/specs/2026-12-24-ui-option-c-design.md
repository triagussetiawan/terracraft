# TerraCraft Design Spec: UI-01 Option C (After Effects / GEOlayers Dock)

> **Date:** 2026-12-24  
> **Task ID:** `UI-01`  
> **Status:** Approved by Owner (2026-12-24)  
> **Scope:** `crates/tc-app` UI layout & interaction overhaul only (`panels.rs`, `app.rs`, `timeline.rs`, `main.rs` visuals).

---

## 1. Intent & Why
In v1.0, the desktop editor layout in `crates/tc-app/src/panels.rs` slows down daily editing:
- The 240px left panel (`layers_panel`) is mostly empty space now that layer management lives in the timeline.
- The top bar packs File, Undo/Redo, Draft FX, Search, and Export into one crowded row, and search results expand downward from the top bar, pushing and resizing the map viewport.
- The right inspector stacks Basemap, Cache, Camera sliders, and Selected Layer properties in a single ungrouped column.

This overhaul reorganizes the existing v1.0 controls into a clean, After Effects + GEOlayers inspired layout with zero wasted panels, zero viewport shifting during search, and automatic contextual properties.

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- Remove the wasted left side panel and reclaim horizontal viewport space.
- Group all viewport tools and "Add Layer" actions into one clean horizontal tool strip below the top bar.
- Keep **Map & Search** permanently accessible in the top half of the right dock so search results never shift the map viewport.
- Make the bottom half of the right dock a **Contextual Properties** panel (Effect Controls): clicking a layer in the timeline shows that layer's properties; clicking the Camera row (or empty space) shows Camera properties (`Lon`, `Lat`, `Zoom`, `Pitch`, `Bearing`, `Roll`, `FOV`).
- Give the bottom timeline a taller default height (`250px`, resizable) for comfortable multi-layer editing.
- Apply a cohesive dark cartographic workstation theme (`#14181f` / `#181c23` surfaces, `#2b323f` borders, `#e6eaf0` text, single warm amber accent `#e5a04d` for active tool and primary `Export MP4` CTA).

### Non-Goals (Out of Scope)
- No changes to `tc-core` `.terracraft.json` schema or save/load format.
- No changes to `tc-render`, `tc-export`, `tc-geo`, `tc-tiles`, `tc-anim`, or `tc-audio`.
- No v1.5/v2.0 features (no Graph Editor, Auto-Keyframe, Historical Borders, 3D Globe, 3D Terrain, or Colab bundler).
- Do not render dead or placeholder buttons for unbuilt v1.5/v2.0 features inside the shipping app.

### Anti-Goals
- Viewport jumping or resizing when searching locations.
- Hidden or missing v1.0 controls (every button currently in `panels.rs` must remain reachable and working).
- Unscrollable right dock clipping controls on 1080p screens.

## 3. Approaches Considered

| Option | Summary | Trade-off | Verdict |
|---|---|---|---|
| **A. Canvas-First Studio** | 44px left icon rail + floating search overlay on viewport + 3-tab right inspector | Largest map area, but floating search covers map corners and short rail labels need memorizing | Not selected |
| **B. NLE Library Studio** | 215px tabbed left drawer (Search/Add/Media) + clean viewport + contextual right inspector | Familiar to CapCut/Premiere users, but two side panels consume ~470px width | Not selected |
| **C. After Effects / GEOlayers Dock (Refined)** | No left panel + horizontal tool strip under top bar + 2-section right dock (Map & Search top, Contextual Properties bottom) + taller timeline | Matches owner's After Effects + GEOlayers muscle memory, zero manual tab switching, generous timeline | **Selected** |

## 4. Detailed Layout Specification

### 4.1 Top Menu Bar (`top_bar`, ~34px)
- **Left side:**
  - `TerraCraft` brand label.
  - `File` dropdown menu (`ui.menu_button("File", ...)`): `New 9:16 (Short)`, `New 16:9 (Long)`, `Open...`, `Save`, `Save As...`.
  - `Undo` and `Redo` buttons (enabled/disabled by `app.history`).
  - **Scene selector** `ComboBox` listing all scenes in `app.project.scenes` + `+ Scene` small button.
  - Subtle metadata text showing active aspect & fps (e.g., `9:16 · 30 fps`).
- **Right side (`right_to_left` layout):**
  - Primary `Export MP4` button styled with warm amber accent fill (`#e5a04d`) and dark text (`#12151a`).
  - `Draft FX` toggle checkbox.
  - Compact status message (`app.status_msg`), truncated cleanly if long so it never wraps the top bar.

### 4.2 Horizontal Tool Strip (`tool_bar`, ~32px, directly below `top_bar`)
- **Mode tools (left group):** `Pan`, `Move`, `Poly`, `Route` (`selectable_value` bound to `app.tool`).
  - When `DrawPolygon` or `DrawRoute` is active: show inline `N pts`, `Finish`, and `Cancel` buttons immediately beside the mode tools.
  - When `MoveLayer` is active: show a short subtle hint (`Drag selected element on map`).
- **Separator**
- **Add actions (middle/right group):** `+ Pin`, `+ Text`, `+ Image`, `Import Geo`, `+ Audio` (preserving exact v1.0 behavior, undo snapshots, and file dialogs).
- **Left Side Panel (`draw_left_layers`):** Removed completely from `TerraCraftApp::update`.

### 4.3 Right Dock (`right_dock`, resizable, default `280px`, min `250px`, max `420px`)
Divided vertically into two clearly separated regions with no tab switching:

1. **Top Section: Map & Search**
   - Header: `Map & Search`.
   - Basemap row: `ComboBox` (`Esri Satellite`, `OpenStreetMap`, `Editorial Dark`, `Editorial Light`) + compact cache size label (`48.2 MB`) + `Clear` button.
   - Search row: single-line `TextEdit` (with hint `"Search country, city, sea..."`) + `Go` button + `+ Border` quick button (Enter key triggers search).
   - Search Results area (only visible when `search_results` is non-empty, rendered inside the right dock so viewport never shifts):
     - Header row: `Results (N)` + `Close` button.
     - Up to 5 deduplicated/prioritized rows (keeping existing exact-country filter logic), each showing `[Category]` tag, clickable place name (`flyTo` + hover border preview), `+B` (`+ Border`), and `+L` (`+ Label`) buttons with tooltips.

2. **Bottom Section: Properties (Contextual, inside `ScrollArea::vertical()`)**
   - **When a layer is selected (`app.selected_layer_idx == Some(idx)`):**
     - Header row: `Properties: Layer` + `+ Layer KF` button (if `layer.anchor().is_some()`) + `Camera` small button (clears `selected_layer_idx = None` to jump back to Camera properties).
     - Controls: Layer name `TextEdit`, `In` / `Out` drag values, and the exact type-specific controls (`PolygonStyle`, `RouteStyle`, `Text`, `Pin`, `Image`, `Anchor`).
   - **When no layer is selected (`app.selected_layer_idx == None`):**
     - Header row: `Properties: Camera` + `Reset View` small button (resets `pitch = 0.0`, `bearing = 0.0`, `roll = 0.0` via `camera_override`).
     - Controls: `Lon`, `Lat` drag values (side by side), `Zoom`, `Pitch`, `Bearing`, `Roll`, and `FOV` sliders. (Note: `Roll` was missing from the old right panel even though `CameraState` has it; include `Roll` slider `-45.0..=45.0`.)

### 4.4 Bottom Timeline (`timeline_panel`)
- Increase `default_height` from `210.0` to `250.0` (keep `resizable(true)` and `min_height(150.0)`).
- Clicking the **Camera** track header row sets `app.selected_layer_idx = None` (so Camera Properties immediately show in the right dock).
- Clicking any **Layer** row sets `app.selected_layer_idx = Some(idx)` (so that Layer's Properties immediately show in the right dock).
- Highlight the active selection row clearly (Camera row highlighted when `selected_layer_idx.is_none()`, layer row highlighted when selected).
- Keep all existing timeline controls and interactions intact.

### 4.5 Visual Styling (`egui::Visuals`)
Configure once at app startup (in `main.rs` or `TerraCraftApp::new`):
- Panel fill: `Color32::from_rgb(20, 24, 31)` (`#14181f`).
- Extreme / viewport surround fill: `Color32::from_rgb(15, 18, 23)` (`#0f1217`).
- Selection background / accent: warm amber `#e5a04d` (`Color32::from_rgb(229, 160, 77)`) used sparingly for active tool, selection border, and `Export MP4` CTA.
- Consistent `4.0` corner rounding on buttons/inputs, subtle 1px hairline strokes (`#2b323f`), and crisp contrast on all labels.

## 5. Verification Plan
- `cargo test --workspace` passes (including any new state/helper unit tests).
- `cargo build --release` produces fresh `target/release/terracraft.exe`.
- Manual owner verification on Windows (Ryzen 5 5600G):
  1. Confirm left panel is gone and map viewport is wider.
  2. Search a place (e.g. "Kalimantan") and confirm results appear in the right dock without shifting the map viewport, hover preview works, and `+B`/`+L` work.
  3. Click a layer in the timeline -> right dock bottom shows Layer Properties; click Camera row -> right dock bottom shows Camera Properties (including Roll).
  4. Test all toolbar tools (`Pan`, `Move`, `Poly`, `Route`, `+Pin`, `+Text`, `+Image`, `Import Geo`, `+Audio`) and `File` menu (`New 9:16`, `New 16:9`, `Open`, `Save`, `Save As`).
  5. Export a short MP4 via `Export MP4` to confirm zero regressions.
