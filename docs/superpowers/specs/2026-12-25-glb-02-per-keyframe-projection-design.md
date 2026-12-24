# TerraCraft Design Spec: GLB-02 Per-Keyframe Projection Switching & Crossfade (1 Scene)

> **Date:** 2026-12-25  
> **Task ID:** `GLB-02`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-anim`, `tc-render`, `tc-export`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

TerraCraft uses a single-scene timeline workflow (Section 8 of `memory.md`), so creators want to switch between **3D Globe** and **Flat Mercator** mid-video (e.g., `Globe -> Flat -> Globe`) inside **1 scene** without splitting voiceover, BGM, subtitles, or layers across multiple scenes.

## 2. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1: Per-Keyframe Projection + Optional Crossfade (1 Scene)** | Add optional `projection` & `projection_blend_s` on `CameraKeyframe` with sticky carry-forward semantics and short crossfade (`0.0s` = cut, default `0.5s`). | Keeps single-timeline workflow intact; double-renders map/vector/anchor passes *only* during the brief transition window (~15 frames at 0.5s), zero overhead elsewhere. | **Chosen by Owner** |
| **2: Per-Scene Override (`Scene::projection`)** | Override projection per scene using multi-scene cut/fade transitions. | Forces splitting audio/subtitles/layers into multiple scenes every time projection changes, conflicting with owner's single-scene workflow. | Rejected |

## 3. Technical Design

### 3.1 Schema (`crates/tc-core/src/project.rs`)
Add two backward-compatible fields to `CameraKeyframe`:
```rust
#[serde(default)]
pub projection: Option<ProjectionMode>,
#[serde(default = "default_projection_blend_s")]
pub projection_blend_s: f64, // default 0.5; 0.0 = instant cut
```
- Legacy projects deserialize with `projection: None` and `projection_blend_s: 0.5`, behaving 100% identically to `ProjectSettings::projection`.

### 3.2 Evaluation (`crates/tc-anim/src/camera.rs`)
Add `ProjectionBlend { pub from: ProjectionMode, pub to: ProjectionMode, pub blend: f32 }` and pure helper `evaluate_projection(keyframes: &[CameraKeyframe], default_projection: ProjectionMode, t: f64) -> ProjectionBlend`:
- Sort keyframes by `t` and resolve each keyframe's effective projection using **sticky carry-forward**:
  - Start with `cur = default_projection`.
  - For each keyframe `k`: if `Some(p) = k.projection`, update `cur = p`; `resolved[i] = cur`.
  - (If all keyframes have `projection: None`, every keyframe resolves to `default_projection`.)
- If `keyframes.is_empty()` or `t <= sorted[0].t` or `t >= sorted.last().t`, return single-mode `ProjectionBlend { from: resolved, to: resolved, blend: 0.0 }`.
- For active segment `(a, b)` with resolved `(p_a, p_b)`:
  - If `p_a == p_b`: return `{ from: p_a, to: p_a, blend: 0.0 }`.
  - Let `blend_s = b.projection_blend_s.clamp(0.0, (b.t - a.t).max(0.0))`.
  - If `blend_s <= 1e-6`: instant cut — return `p_a` for `t < b.t`, `p_b` for `t >= b.t` (`blend = 0.0`).
  - Otherwise, transition occurs over `[b.t - blend_s, b.t]`:
    - `t <= b.t - blend_s` -> `{ from: p_a, to: p_a, blend: 0.0 }`.
    - `b.t - blend_s < t < b.t` -> `blend = smoothstep01((t - (b.t - blend_s)) / blend_s) as f32` with `{ from: p_a, to: p_b, blend }`.
    - `t >= b.t` -> `{ from: p_b, to: p_b, blend: 0.0 }`.
- Helper method `ProjectionBlend::dominant(self) -> ProjectionMode`: returns `if self.blend >= 0.5 { self.to } else { self.from }`.

### 3.3 Crossfade Compositing (`crates/tc-render/src/scene.rs`)
- Add a helper (or update `CpuFrameRenderer::compose_pixmap` / `SceneRenderer`) accepting `ProjectionBlend`:
  - Fast path (`pb.from == pb.to || pb.blend <= 1e-4` or `pb.blend >= 1.0 - 1e-4`): render single projection (`tiles -> vectors -> anchors`) with zero extra allocation.
  - Transition path (`pb.from != pb.to && 0.0 < pb.blend < 1.0`): render `pb.from` (`tiles -> vectors -> anchors`) into `pixmap`, render `pb.to` (`tiles -> vectors -> anchors`) into `pixmap_to`, alpha-blend pixel RGBA with Rayon (`out = from * (1 - blend) + to * blend`), then run `vignette_and_grain`, `subtitles`, and `watermark` **once** on top so overlays/subtitles never ghost.
- Export a reusable pure helper `blend_pixmaps_rgba(dst: &mut Pixmap, src: &Pixmap, alpha: f32)` so `tc-mcp`'s `tool_render_frame_png` can reuse the exact same transition logic.

### 3.4 UI & Viewport (`crates/tc-app`)
- **Active projection at playhead:** Evaluate `pb = evaluate_projection(&scene.camera_keyframes, project.settings.projection, playhead_s)`.
  - Viewport rendering uses `pb` (shows live crossfade while scrubbing/playing!).
  - Viewport interaction (`screen_to_lonlat`, `project_lonlat`, `pan_camera`) uses `pb.dominant()`.
  - `collect_corridor_tiles` collects tiles for `pb.from`, and also `pb.to` when `pb.blend > 0.0 && pb.from != pb.to`.
- **`Properties: Camera` (`panels.rs`):** When 1+ camera keyframes are selected, add a compact row below `Easing`:
  - `Projection` ComboBox: `Inherit` (`None`), `Flat` (`Some(Mercator)`), `3D Globe` (`Some(Globe)`), showing `"Mixed"` on multi-select disagreement (1 undo snapshot on change).
  - `Blend (s)` `DragValue` (`0.0..=3.0`, step `0.05`, tooltip `"0.0s = instant cut"`) shown when selected keyframe(s) specify a projection (1 undo snapshot per drag).
- **Timeline tooltip (`timeline.rs`):** Include projection tag (e.g. `· Globe` / `· Flat`) in camera keyframe hover tooltip when `kf.projection.is_some()`.

### 3.5 Export & MCP Parity (`crates/tc-export`, `crates/tc-mcp`)
- **`tc-export/src/mp4.rs`:** Evaluate `pb = evaluate_projection(...)` per frame; in Finalize pre-cache, collect frustum tiles for `pb.from` and (during transition) `pb.to`; pass `pb` into `CpuFrameRenderer::compose_pixmap`.
- **`tc-mcp/src/tools.rs`:**
  - Extend `add_camera_keyframe` with optional `projection`: `"inherit"` | `"mercator"` | `"globe"` and `projection_blend_s`: number (default `0.5`).
  - Surface per-keyframe `projection` (when set) in `get_project_summary`.
  - Use `evaluate_projection` + `blend_pixmaps_rgba` in `tool_render_frame_png` (and fetch tiles for both projections if `pb.blend > 0.0`).

## 4. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy `CameraKeyframe` JSON without `projection`/`projection_blend_s` deserializes to `(None, 0.5)`; round-trip with `Some(ProjectionMode::Globe)` and `0.0`.
  2. `tc-anim`: `evaluate_projection` tests covering sticky carry-forward (`Globe -> None -> Mercator`), instant cut (`blend_s = 0.0`), smoothstep midpoint (`blend = 0.5` at `b.t - blend_s * 0.5`), and single-pass outside window.
  3. `tc-render`: `blend_pixmaps_rgba` accuracy test (`0.0`, `0.5`, `1.0`) and `CpuFrameRenderer::compose_pixmap` crossfade smoke test.
  4. `tc-mcp`: `add_camera_keyframe` with `projection: "globe"` + `projection_blend_s: 0.4` round-trips in `get_project_summary` and renders mid-transition frame via `render_frame_png`.
- Run `cargo test --workspace`, release tests on render/anim/core/export, and `cargo build --release -p tc-app -p tc-export`.
