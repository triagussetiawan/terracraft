# TerraCraft Design Spec: LYR-01 Pro Layering (Eye/Lock Icons, Duplicate, Drag Reorder, Groups, Parenting) & Timeline Zoom/Scroll

> **Date:** 2026-12-24  
> **Task ID:** `LYR-01`  
> **Status:** Approved by Owner (2026-12-24)  
> **Scope:** `tc-core` (backward-compatible `LayerGroup`, `group_id`, `parent_id`), `tc-render` (group visibility + parent delta resolution), and `tc-app` (vector Eye/Lock icons, `Ctrl+D` duplicate, drag-and-drop reorder, Group rows, Parent dropdown, and horizontal Timeline Zoom & Scroll).

---

## 1. Intent & Why
With `TL-01` keyframe UX done, scaling up to multi-layer Shorts and 10-13 minute Long videos requires pro-grade layer organization and timeline navigation:
- Text `"V"`/`"L"` visibility/lock buttons look raw compared to vector Eye and Lock icons.
- Reordering layers via repeated `^`/`v` clicks is slow compared to direct drag-and-drop.
- Complex videos need **Groups/Folders** (collapse & hide/show together), **Duplicate (`Ctrl+D`)**, and **Parenting** (e.g., attaching a text label to a moving ship icon along a curved route).
- Editing a 10-minute (600s+) single timeline requires **horizontal timeline zoom & scroll** so keyframes and short clips are never squished together.

## 2. Data Model (`crates/tc-core/src/project.rs`, strictly backward-compatible)
All new fields use `#[serde(default)]` so legacy `.terracraft.json` files load with zero breakage:
- Add `LayerGroup`:
  ```rust
  #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
  pub struct LayerGroup {
      pub id: String,
      pub name: String,
      #[serde(default = "default_true")]
      pub visible: bool,
      #[serde(default)]
      pub locked: bool,
      #[serde(default)]
      pub collapsed: bool,
  }
  ```
- On `Scene`: add `#[serde(default)] pub groups: Vec<LayerGroup>`.
- On `Layer`: add `#[serde(default)] pub group_id: Option<String>` and `#[serde(default)] pub parent_id: Option<String>`.
- Pure helpers on `Scene`:
  - `is_layer_effectively_visible(&self, layer: &Layer) -> bool`: `layer.visible` AND its group (if `group_id` matches) is `visible`.
  - `is_layer_effectively_locked(&self, layer: &Layer) -> bool`: `layer.locked` OR its group (if `group_id` matches) is `locked`.
  - `would_create_parent_cycle(&self, child_id: &str, candidate_parent_id: &str) -> bool`: returns `true` if `child_id == candidate_parent_id` or walking `parent_id` from `candidate_parent_id` (max depth 16) reaches `child_id`.

## 3. Rendering (`crates/tc-render/src/vector_pass.rs` & `anchor_pass.rs`)
- **Group visibility:** Both `vector_pass` and `anchor_pass` check `scene.is_layer_effectively_visible(layer)` (instead of only `layer.visible`) so hiding a Group hides all its layers consistently in preview, `render_frame_png`, and MP4 export.
- **Parenting (`anchor_pass.rs`):**
  - Add pure helper `resolve_parent_delta(layer: &Layer, layers: &[Layer], time_s: f64) -> (f64, f64, f64)` (cycle-safe, max depth 8):
    - For a layer's `parent_id`, compute the parent's animated anchor at `time_s` (incorporating parent's `LayerKeyframe` AND `FollowPath` `path_layer_id` if parent is an `Image`), subtract the parent's base anchor `(lon, lat, height)`, and accumulate recursively up the parent chain.
  - Add that `(dlon, dlat, dheight)` delta to the child's effective anchor (`Pin`, `Text`, `Image`) so the child keeps its exact visual offset and automatically rides along with the parent's keyframe or route animation!

## 4. Timeline & UI (`crates/tc-app`)

### 4.1 Vector Eye & Lock Icons (`timeline.rs`)
- Draw clean vector **Eye** (open eye vs crossed-out dim eye) and **Lock** (padlock body + shackle, amber when locked) icons via `egui::Painter` on every Layer row and Group header row (no emoji, no raw `"V"`/`"L"` letters).

### 4.2 Duplicate Layer (`Ctrl+D`) & Drag-and-Drop Reorder
- **`Ctrl+D`** (when `!ctx.wants_keyboard_input()` and a layer is selected) + **`Duplicate`** button in Layer Properties: clones the selected layer with a fresh UUID and `" (copy)"` name, inserts it adjacent to the original, selects the clone, and records 1 undo snapshot.
- **Drag-and-drop reorder:** Dragging a layer row's header area vertically draws an amber insertion bar between rows and moves the layer to the drop index on release (recording 1 undo snapshot).

### 4.3 Groups / Folders (`timeline.rs`, `panels.rs`)
- Add `+ Group` button in the timeline transport bar (creates a new `LayerGroup` named `"Group N"`, assigning the currently selected layer to it if one is selected, with 1 undo snapshot).
- In the timeline list, render each `LayerGroup` as a distinct collapsible header row (`>` / `v` triangle, group name, Eye icon, Lock icon, `X` ungroup/delete button that clears `group_id = None` on its member layers without deleting the layers).
- Grouped layers render indented slightly beneath their Group header (hidden from timeline rows when the group is `collapsed`).
- In `Properties: Layer`, add a `Group` ComboBox (`None` + all groups in the scene, with undo snapshot).

### 4.4 Parenting UI (`panels.rs`)
- In `Properties: Layer` (for anchored layers: `Pin`, `Text`, `Image`), add a `Parent` ComboBox listing `None` + all other anchored layers in the scene where `!scene.would_create_parent_cycle(&layer.id, &cand.id)` (recording 1 undo snapshot on change).
- Show a subtle parent indicator (e.g. `-> ParentName`) in the layer's timeline tooltip.

### 4.5 Timeline Horizontal Zoom & Scroll (`app.rs`, `timeline.rs`)
- Add `pub timeline_zoom: f32` (default `1.0`, clamped `1.0..=20.0`) and `pub timeline_scroll_s: f64` (default `0.0`, clamped `0.0..=max_scroll_s`) on `TerraCraftApp`.
- Visible window width is `visible_dur = dur / timeline_zoom as f64`, spanning `[timeline_scroll_s, timeline_scroll_s + visible_dur]`.
- `Ctrl + Mouse Wheel` over the timeline zooms smoothly anchored at the cursor time.
- `Shift + Mouse Wheel` (or horizontal scroll delta) scrolls left/right along the timeline.
- Add compact zoom controls (`-`, zoom `%` / slider, `+`, `Fit` resetting `1.0x` & `0.0s`) and a clean horizontal scrollbar track at the bottom of the timeline when `timeline_zoom > 1.0`.
- All timeline rendering & interactions (ruler ticks, playhead, camera keyframes, marquee box select, layer bars/trim handles, audio bars) use the zoomed `time_to_x` / `x_to_time` mapping and clip cleanly to the track lane rect.

## 5. Out of Scope
- No 3D `Standing3D` orientation, elevation shadow, or layer Fade In/Out / Pop animations yet (those are `3D-01`).
- No Graph Editor Bezier UI yet.
- No changes to `tc-mcp` tool surface in this task (existing `tc-mcp` compiles cleanly via `#[serde(default)]`).

## 6. Verification Plan
- Unit tests in `tc-core` & `tc-render`:
  - Legacy `.terracraft.json` without `groups`, `group_id`, `parent_id` deserializes cleanly.
  - `is_layer_effectively_visible` / `is_layer_effectively_locked` respect Group toggles.
  - `would_create_parent_cycle` catches self-parenting and indirect `A -> B -> A` cycles.
  - `resolve_parent_delta` moves a child Text anchor accurately when its parent Image follows a Route or LayerKeyframe.
  - Timeline zoom/scroll mapping math (`time_to_x` / `x_to_time` round-trip and scroll clamping).
- `cargo test --workspace` and `cargo build --release -p tc-app` pass cleanly.
