# TerraCraft Design Spec: UX-02 Unified Select Tool & Bezier Pen Tool

> **Date:** 2026-12-24  
> **Task ID:** `UX-02`  
> **Status:** Approved by Owner (2026-12-24)  
> **Scope:** `tc-core` (optional `bezier_nodes` + curve sampler), `tc-app` (replace 4 mode buttons with `Select [V]` + `Pen [P]`, live Bezier preview, and interactive vertex/handle re-editing).

---

## 1. Intent & Why
The current 4-button toolbar (`Pan | Move | Poly | Route`) creates unnecessary friction:
- Users must manually switch between `Pan` and `Move` just to reposition a label/pin/image.
- `Poly` and `Route` show no live visual preview while clicking points (the line only appears after clicking `Finish`), and only support straight segments with no way to curve or edit points afterward.

This overhaul streamlines the viewport workflow into 2 industry-standard tools (`Select` and `Pen`) modeled after After Effects and Illustrator.

## 2. Goals & Non-Goals

### Goals
- Replace `Pan`, `Move`, `Poly`, `Route` with **2 mode tools**:
  1. **`Select [V]` (default):** Pan/Zoom/Tilt/Rotate on empty map, direct hover-highlight & drag on Pin/Text/Image elements, `Alt + Drag` to force map Pan even over elements, and interactive vertex + Bezier handle editing on selected manual Route/Polygon layers.
  2. **`Pen [P]`:** Unified drawing tool with inline type toggle (`Route` vs `Polygon`), click for sharp corner, **click-and-drag** for smooth symmetric Cubic Bezier handles, live real-time curve + rubber-band preview on the map, click first point to close Polygon, and keyboard shortcuts (`Backspace` undo last point, `Enter` finish, `Esc` cancel).
- Persist editable Bezier control nodes non-destructively in `.terracraft.json` (`#[serde(default)]`) and auto-sample them into `points` / `rings[0]` so `tc-render`, `tc-export`, `FollowPath`, `Draw-On`, `Glow`, and `Dim Outside` automatically work on curved paths with zero renderer regressions.

### Non-Goals (Out of Scope)
- Do not show thousands of editable vertex dots on imported/fetched Natural Earth or OSM country borders (auto-hide vertex editing UI when a polygon/route has no `bezier_nodes` and `> 200` raw points).
- Do not change `tc-render` rasterization architecture, `tc-export` pipeline, or `tc-mcp` tool schemas.

## 3. Data Model (`tc-core`)

Add to `crates/tc-core/src/project.rs` (100% backward-compatible via `#[serde(default)]`):
```rust
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BezierNode {
    /// Anchor position in `[lon, lat]`.
    pub pos: [f64; 2],
    /// Incoming control handle offset relative to `pos` in `[dlon, dlat]` (`[0.0, 0.0]` = sharp corner).
    #[serde(default)]
    pub handle_in: [f64; 2],
    /// Outgoing control handle offset relative to `pos` in `[dlon, dlat]` (`[0.0, 0.0]` = sharp corner).
    #[serde(default)]
    pub handle_out: [f64; 2],
}
```
- Add `#[serde(default)] pub bezier_nodes: Vec<BezierNode>` to both `LayerKind::Polygon` and `LayerKind::Route`.
- Add pure sampler helper `sample_bezier_path(nodes: &[BezierNode], closed: bool, segments_per_curve: usize) -> Vec<[f64; 2]>`:
  - For each pair `(n0, n1)` (and `(last, first)` when `closed == true`):
    - If both `n0.handle_out` and `n1.handle_in` are zero (`< 1e-9`), emit straight segment endpoints (no unnecessary subdivisions).
    - Otherwise evaluate standard Cubic Bezier `P0 = n0.pos`, `P1 = n0.pos + n0.handle_out`, `P2 = n1.pos + n1.handle_in`, `P3 = n1.pos` across `segments_per_curve` (default `20`) steps.
  - When `closed == true`, close the ring cleanly (`first == last`).
  - Whenever `bezier_nodes` is created or edited, immediately update `points = sample_bezier_path(&nodes, false, 20)` (for `Route`) or `rings = vec![sample_bezier_path(&nodes, true, 20)]` (for `Polygon`).

## 4. UX & Viewport Interactions (`tc-app`)

### 4.1 Toolbar (`panels.rs`)
- Mode group becomes 2 buttons: `Select (V)` and `Pen (P)`.
- When `Pen` is active, show inline beside it:
  - Type selector: `Route` | `Polygon`
  - Draft point count (`N pts`), `Undo Pt`, `Finish`, `Cancel`.
- Keyboard shortcuts (only when no text input has focus):
  - `V`: switch to `Select`
  - `P`: switch to `Pen`
  - While in `Pen` mode: `Backspace` pops last draft node, `Enter` finishes shape, `Esc` cancels draft and returns to `Select`.

### 4.2 `Select` Mode (`app.rs` & `viewport.rs`)
1. **Alt + Left Drag:** Always pans the map camera (never grabs elements or vertices).
2. **Vertex & Handle Editing (when selected layer is `Route` or `Polygon` and editable):**
   - A layer is editable if `!bezier_nodes.is_empty()` OR (for legacy manual shapes with `bezier_nodes.is_empty()`, total points `<= 200`, lazily promoting raw points into straight `BezierNode`s on first drag).
   - Render vertex circles (white fill, amber/cyan stroke) at each node's projected screen position, plus Bezier handle lines and small diamond/circle handle tips for the active/selected node (or any node with non-zero handles).
   - **Drag a handle tip:** updates `handle_out` (or `handle_in`) in `[dlon, dlat]`; holding `Alt` breaks handle symmetry (independent cusp), otherwise mirrors the opposite handle smoothly; re-samples `points`/`rings[0]` live.
   - **Drag a vertex circle:** moves `node.pos` in `[lon, lat]` and re-samples `points`/`rings[0]` live.
   - **Right-click a vertex:** deletes that vertex (if remaining nodes >= 2 for Route or >= 3 for Polygon), recording an undo snapshot.
   - **Record undo snapshot** once on drag start (before mutation) so `Ctrl+Z` cleanly restores the pre-drag curve.
3. **Anchored Element Drag (Pin / Text / Image):**
   - Hovering an element shows a subtle highlight ring/box and `Grab` cursor.
   - Dragging immediately selects that layer and moves its anchor (and active keyframe if within `0.08s`), recording an undo snapshot on drag start.
4. **Empty Map Drag:** Pans camera; Scroll zooms; Right/Middle drag tilts & rotates.

### 4.3 `Pen` Mode (`app.rs` & `viewport.rs`)
- **Left mouse press (pointer down):** appends a new `BezierNode` at cursor `(lon, lat)` with zero handles.
  - Special case for `Polygon`: if `draft_nodes.len() >= 3` and the click lands within `12px` of the **first node's screen position**, close and finish the polygon immediately!
- **Left mouse drag while still holding down after press:** pulls out symmetric Bezier handles on that newly placed node (`handle_out = cursor_lonlat - node.pos`, `handle_in = -handle_out`), giving real-time smooth curving just like After Effects / Illustrator!
- **Live real-time overlay painted over the viewport:**
  - Sampled Bezier path of `draft_nodes` drawn with crisp amber/gold stroke (`#e5a04d`, 2.5px).
  - Semi-transparent fill preview when in `Polygon` mode (`draft_nodes.len() >= 3`).
  - Dashed/subtle rubber-band preview line from the last placed node to the current mouse cursor (curved if last node has `handle_out`).
  - Visible vertex dots on every placed node (with a larger ring on the first node when hovering to close a Polygon) and visible Bezier handle tangents on the active node.
- **Finish:** creates a new `LayerKind::Route` (min 2 nodes) or `LayerKind::Polygon` (min 3 nodes) with both `bezier_nodes` and sampled `points`/`rings`, selects the new layer, switches back to `Select` mode, and records an undo snapshot.

## 5. Verification Plan
- Unit tests in `tc-core`:
  - `sample_bezier_path` straight segments (2 points -> exact 2 points), curved segments (non-zero handles -> smooth midpoint deviation + expected sample count), closed polygon ring closure (`first == last`).
  - Legacy `.terracraft.json` without `bezier_nodes` deserializes cleanly with empty `bezier_nodes`.
- `cargo test --workspace` and `cargo build --release -p tc-app` pass cleanly.
- Manual owner verification on Windows:
  1. `Select` mode: drag empty map to Pan, drag Text/Pin directly without switching tools, `Alt + Drag` over Text forces Pan.
  2. `Pen` mode (`Route` & `Polygon`): click for straight segments, click-and-drag for curved Bezier lines, confirm live curve + rubber-band preview appears in real time while drawing, click first dot to close Polygon.
  3. After finishing a curved Route/Polygon, drag vertices and Bezier handles to reshape it live, right-click a vertex to delete it, and confirm `Undo` restores the previous shape.
  4. Confirm fetched country borders (e.g., Spain) do not spam thousands of vertex dots when selected.
