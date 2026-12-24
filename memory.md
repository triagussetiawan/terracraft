# TerraCraft Memory

> **Last updated:** 2026-12-24  
> **Repo root:** `d:\awan\download from brave\SM-Motion\terracraft`  
> **Workflow rules:** See `RULES.md` (fresh-session execution, English prompts, compact single-hub memory).

---

## 0. Project Identity & Hardware Target
- **Product:** TerraCraft, standalone native Rust desktop studio for history & geography map animation videos (GEOlayers alternative without After Effects).
- **Target OS & Hardware:** Windows 10/11 x64, AMD Ryzen 5 5600G, 16 GB RAM, Radeon Vega 7 iGPU.
- **Primary Outputs:** `9:16` (`1080x1920`) Shorts (40-70s) and `16:9` (`1920x1080`) Long videos (7-13 min) at `30 fps`, sharp MP4 (H.264).
- **Source of Truth PRD:** `docs/PRD.md`.

## 1. Architecture (9 Rust Crates)
- `tc-core`: `.terracraft.json` schema (`CURRENT_SCHEMA_VERSION = 1`), multi-scene model, undo/redo history, atomic save + autosave.
- `tc-geo`: Right-handed Mercator projection, `.geojson`/`.kml`/`.gpx`/`.csv` importers, Douglas-Peucker simplifier, Photon/Nominatim search & boundary fetcher, Natural Earth 10m local coastline priority.
- `tc-tiles`: Frustum LOD, validated disk LRU cache, async tile fetcher, 4 basemaps (`esri_world_imagery`, `osm_standard`, `carto_dark`, `carto_light`).
- `tc-anim`: Camera easing (`Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `SmoothFlyTo`, `CubicBezier`), antimeridian interpolation, 3D anchor math (`FlatOnMap`, `Billboard`, `FollowPath`).
- `tc-render`: `wgpu` 2.5D tile, vector polygon/route, anchor, and text renderer; polar Mercator edge clamping; `REF_VIEWPORT_HEIGHT` scale normalization for WYSIWYG export.
- `tc-audio`: Symphonia audio decode, waveform peaks, offline WAV mixdown.
- `tc-export`: Deterministic multi-scene FFmpeg pipe MP4 exporter, Finalize pre-cache phase, hidden FFmpeg console (`CREATE_NO_WINDOW`).
- `tc-app`: Native dark-mode desktop editor shell (`eframe` / `egui`), live audio playback, interactive multi-track timeline, viewport tools, external file auto-reload (~1s poll).
- `tc-mcp`: Standalone headless stdio JSON-RPC 2.0 MCP server (`terracraft-mcp.exe`) exposing 14 brand-neutral authoring, visual PNG inspection, and MP4 export tools over `.terracraft.json` (zero dependency on `tc-app`).

## 2. Core Data Format & Invariants
- Project format: `.terracraft.json` (pretty JSON, `schema_version: 1`).
- **Invariant:** Every new struct field in `tc-core` must use `#[serde(default)]` to preserve backward compatibility and future Google Colab bundle portability.
- **Invariant:** Preview and MP4 export must remain WYSIWYG (normalized to `REF_VIEWPORT_HEIGHT`).
- **Invariant:** External assets (`Image.path`, `AudioTrack.path`) currently store local paths; Colab bundler (v2.0) will package them into relative `assets/` paths.

## 3. UI & Design Direction
- **Theme:** Dark cartographic workstation (`#14181f` / `#181c23` charcoal surfaces, crisp 1px borders `#2b323f`, warm amber accent `#e5a04d`, WCAG AA text contrast).
- **Approved Layout Direction (2026-12-24):** **Option C Refined (After Effects / GEOlayers Dock)**
  - Spec: `docs/superpowers/specs/2026-12-24-ui-option-c-design.md`.
  - No left side panel (eliminates wasted 240px empty column).
  - Compact top menu bar (`File` dropdown, Undo/Redo, Scene selector + `+ Scene`, Draft FX, primary `Export MP4`).
  - **Compact Tool Strip:** Dedicated horizontal tool strip directly under top bar (`Select (V)`, `Pen (P)` with inline `Route`/`Polygon`, `N pts`, `Finish`, `Cancel` | `+Pin`, `+Text`, `+Image`, `Import Geo`, `+Audio`).
  - Right 2-section dock with **no manual tabs**: Top = `Map & Search` (basemap, cache, search + results inside panel so viewport never shifts), Bottom = `Properties` (contextual Effect Controls: shows Layer properties when a layer is selected, or Camera properties including `Roll` when Camera row / nothing is selected).
  - Taller bottom timeline (`250px` default) where clicking Camera row selects Camera properties and clicking a layer selects Layer properties.

## 4. Build, Test & Run Commands
- Test workspace: `cargo test --workspace`
- Build release: `cargo build --release` -> binaries at `target/release/terracraft.exe` and `target/release/terracraft-mcp.exe`
- Performance/render release test (when needed): `cargo test --release --workspace`

## 5. Completed Tasks (Compact Log)
- `v1.0-base` (`503dfb6`..`b6b4b60`): Built all 8 crates for v1.0 MVP (core schema, geo importers/search, tile cache/fetcher, anim/anchor math, wgpu renderer, audio decode/mix, FFmpeg MP4 export, egui desktop shell).
- `v1.0-polish` (`6e73e6c`..`b356411`): Interactive multi-track timeline, unified layer controls, Natural Earth 10m border priority, hover border preview, RGBA color pickers, zoom-scaled anchors, direct cursor drag, `+ Label` from search, WYSIWYG export scale normalization, Finalize pre-cache + Clear Cache UI, polar Mercator clamp, hidden FFmpeg console on Windows.
- `UI-01` (2026-12-24): Option C After Effects / GEOlayers Dock overhaul in `tc-app` (`theme.rs`, `panels.rs`, `app.rs`, `timeline.rs`, `main.rs`) with dark cartographic visuals, compact top menu bar, horizontal tool strip, removed left panel, 2-section right dock (Map & Search top, Contextual Properties bottom with `Roll` and `Reset View`), and 250px timeline with clickable Camera row header.
- `EXP-01` (2026-12-24): Replaced heuristic `rot_factor`/column-major `128`-tile-capped selector in `tc-tiles/src/frustum.rs` with pure-`f64` exact ray-plane `CameraFrustum` projection (1-tile safety pad, center-out ordering, `256`-tile budget with graceful `z` step-down, `parent_tiles` helper); raised `TileManager` LRU cap to `512` tiles and added bounded-concurrency `ensure_tiles_concurrent` (4 parallel tasks, cancel-safe); unified preview (`tc-render/src/tiles_pass.rs::frustum_for_camera` + parent fallback loading when any tile is missing) and MP4 export (`tc-export/src/mp4.rs` Finalize scans every actual frame `0..scene_frames`, includes `z-1`/`z-2` parents sorted low-`z` first). Added 6 unit tests (44/44 debug & release passed).

- `RND-01` (2026-12-24): Added `BackgroundMode` (`Solid`, `Gradient`, `Image`), `MapBackground` (`color_top`, `color_bottom`, `image_path`, `edge_fade`), `ProjectSettings::default_background`, `Scene::background` (`None` inherits project default), and `Scene::effective_background` in `tc-core` with `#[serde(default)]` backward compatibility. Replaced polar Mercator vertical-streak clamping (`my.clamp(0.0005, 0.9995)`) in `tc-render/src/tiles_pass.rs` with custom background rendering (`BackgroundCache` keyed by `(path, modified_time)` for cover-fit bilinear images with `color_top` fallback) and smoothstep `polar_edge_alpha` fading over `[0.0, 1.0]`. Wired `effective_background` identically in `tc-app` preview and `tc-export` MP4 export, and added a compact collapsible `Background` section inside `Map & Search` with `Override for this scene`, mode selector, RGBA color pickers, image pick/clear, `Edge Fade` slider, and discrete undo/redo snapshots. Added 5 unit tests (49/49 debug & release passed).
- `MCP-01` (2026-12-24): Added `crates/tc-mcp` (`terracraft-mcp.exe`) stdio JSON-RPC 2.0 MCP server (`initialize`, `notifications/initialized`, `tools/list`, `tools/call`) with 14 brand-neutral tools covering project setup, summary, settings/background, location search, camera keyframes, border/label/pin/route/image/audio layers, update/remove layer, offline/online `render_frame_png` (using `tc-render`'s public CPU passes matching `SceneRenderer::compose_pixmap` without requiring a GPU device), and `export_mp4`. Added non-intrusive ~1s external `.terracraft.json` auto-reload in `tc-app` (`last_disk_mtime`/`last_mtime_check`, skipped during playback/drag/export, silent retry on mid-write errors). Added 3 integration tests in `tc-mcp` (52/52 workspace tests passed).
- `GEO-01` (2026-12-24): Added `#[serde(default)] mainland_only: bool` and `min_island_ratio: f32` to `PolygonStyle` in `tc-core` (non-destructive, original `rings` preserved on disk). Added antimeridian-safe, cosine-latitude-corrected `filter_polygon_rings` in `tc-render/src/vector_pass.rs` applied consistently across fill, stroke, glow, `dim_outside` mask, and draw-on animation (WYSIWYG across preview, `render_frame_png`, and MP4 export). Added `Islands: All | Major | Mainland` active-highlight buttons (with undo/redo snapshots) and `Min Island %` slider in `tc-app/src/panels.rs`. Extended `tc-mcp` `add_border_layer` and `update_or_remove_layer` schemas/handlers (clamped `0.0..=1.0`, surfaced in `get_project_summary`). Added 4 unit/integration tests (56/56 debug & release passed; both release exes rebuilt).
- `V1-FIN` (2026-12-24): Closed the final 4 v1.0 UI/UX & MCP parity gaps without changing `.terracraft.json` schema: (1) Camera KF `Easing` picker (`Linear`, `EaseIn`, `EaseOut`, `EaseInOut`, `SmoothFlyTo`) with undo snapshot in `Properties: Camera`, selecting cam KF clears layer/audio selection; (2) Route `Animate Draw-On` (`Draw In` / `Draw Out`) in `edit_route_style`, Image `Follow Route` dropdown (sets `path_layer_id` + `OrientationMode::FollowPath` + undo snapshot), and optional `path_layer_id` on `tc-mcp` `add_image_layer` (defaults orientation to `follow_path`); (3) `PropertiesMode::Audio` / `selected_audio_idx` with clickable/highlighted audio rows in timeline and `Properties: Audio` inspector (Name, Role, Start, Volume, Fade In/Out, Delete Track + undo); (4) `Newer Auto-Save Found` modal on `open_project` via `detect_newer_autosave` (`Restore Auto-Save` keeps original `project_path`, `Keep Saved File` loads saved file). Added 6 unit/integration tests (62/62 workspace tests passed; `terracraft.exe` rebuilt, `terracraft-mcp.exe` blocked by running MCP server PID).
- `UX-02` (2026-12-24): Unified 4 mode buttons (`Pan | Move | Poly | Route`) into 2 After Effects / Illustrator-style tools (`Select (V)` and `Pen (P)` with inline `Route`/`Polygon` toggle, `N pts`, `Undo Pt`, `Finish`, `Cancel`, and hotkeys `V`/`P`/`Backspace`/`Enter`/`Esc`). Added backward-compatible `BezierNode` + `eval_cubic_bezier` + `sample_bezier_path` and `#[serde(default)] bezier_nodes: Vec<BezierNode>` on `LayerKind::Polygon` and `LayerKind::Route` in `tc-core` (compile-only `bezier_nodes: Vec::new()` / `..` additions in `tc-render`/`tc-export`/`tc-mcp` with zero logic or schema changes). Added live Bezier + rubber-band preview + concave-safe fill preview + first-dot close in `Pen` mode, and `Alt+Drag` force-pan, hover/drag anchor move, vertex & Bezier handle editing (`Alt` mid-drag breaks symmetry), right-click vertex delete, and `<= 200`-point border guard in `Select` mode with undo snapshots. Added 5 unit tests (67/67 workspace tests passed; `terracraft.exe` rebuilt).
- `UX-03` (2026-12-24): Unified Pen draft point undo/redo into the single top-bar `Undo`/`Redo` buttons and `Ctrl+Z`/`Ctrl+Y` (`draft_redo_nodes`, `can_undo`/`can_redo`/`perform_undo`/`perform_redo`, `Backspace` in Pen mode calls `perform_undo` only while `!draft_nodes.is_empty()`, clears `draft_redo_nodes` on new node / `finish_draft_shape` / cancel / open/new project) and removed the separate `Undo Pt` button from the Pen toolbar. Added live repositioning of existing draft vertices and Bezier handles while still drawing in `Pen` mode (`10px` hit radius, direct drag or `Ctrl+Drag`, `Ctrl` prevents appending on empty canvas and moves node `0` instead of closing polygon, `Alt` mid-drag breaks handle symmetry without panning, `Grab`/`Grabbing` cursor + hover highlight). Added 4 unit tests (71/71 workspace tests passed; `terracraft.exe` rebuilt).
- `TL-01` (2026-12-24): Replaced `selected_kf_idx` with `selected_cam_kfs: BTreeSet<usize>` + `copied_cam_kfs` in `tc-app`. Added After Effects-style vector easing icons via `egui::Painter`/`Mesh` in `timeline.rs` (`Linear` diamond, `EaseIn`/`EaseOut` concave wedges, `EaseInOut`/`CubicBezier` hourglass, `SmoothFlyTo` circle; amber + bright white stroke when selected; `t = X.XXs · Easing` hover tooltip). Added `Shift+Click` toggle, Camera-lane translucent amber marquee box-select (Shift additive), `Select All KF` + `Ctrl+A`, batch move with clamped `dt` & sort-preserving selection (1 undo), batch `Delete KF`/`Delete` (1 undo), `Ctrl+C`/`Ctrl+V` paste anchored at playhead (`0.03s` replace, clamped, 1 undo), and batch easing ComboBox with `"Mixed"` detection in `Properties: Camera` (1 undo). Added 4 net unit tests (75/75 workspace tests passed; `terracraft.exe` rebuilt).
- `LYR-01` (2026-12-24): Added backward-compatible `LayerGroup`, `Scene::groups`, `Layer::group_id`, `Layer::parent_id`, and pure helpers `is_layer_effectively_visible`, `is_layer_effectively_locked`, and `would_create_parent_cycle` (depth 16) in `tc-core`. Updated `tc-render` (`vector_pass`, `anchor_pass`, `scene`, plus `tc-mcp` call site) to respect group visibility and added cycle-safe `resolve_parent_delta` (max depth 8, follows parent `LayerKeyframe` and `FollowPath` route motion). Upgraded `tc-app` timeline & `Properties: Layer` with `egui::Painter` vector Eye/Lock icons, `Ctrl+D` / `Duplicate` button (fresh UUID + `" (copy)"`, 1 undo), vertical drag-and-drop layer reorder with amber insertion bar (1 undo), collapsible `+ Group` rows with Eye/Lock/`X` ungroup, cycle-safe `Parent` ComboBox + parent tooltip, and horizontal timeline zoom/scroll (`1.0x..=20.0x`, `Ctrl+Wheel` cursor-anchored zoom, `Shift+Wheel` & horizontal scrollbar, `-`/slider/`+`/`Fit`, lane-clipped rendering). Added 7 unit tests (82/82 debug workspace tests passed; 77/77 release non-MCP tests passed, `terracraft-mcp.exe` locked by active server PID; `terracraft.exe` rebuilt).

## 6. Known Issues & Technical Debt
- `terracraft.exe` does not yet have a `--version` CLI flag.
- `terracraft-mcp.exe` release rebuild is blocked while the active MCP server process locks `target/release/terracraft-mcp.exe` (debug tests for `tc-mcp` pass 5/5).
- Pending owner manual verification of `LYR-01` (vector Eye/Lock icons, `Ctrl+D` duplicate & drag reorder, Groups collapse/hide/ungroup, Parenting following moving parent, Timeline `Ctrl+Scroll` zoom & scroll), `TL-01`, and `V1-FIN`.

## 7. External Data Sources & Limits
- Free/open sources only (no paid API keys): Esri World Imagery, OSM Standard, CARTO Dark/Light, Photon (autocomplete, `lang=en`), Nominatim (`polygon_geojson=1`, respect ~1 req/s + local disk cache), Natural Earth 10m offline coastlines.

## 8. Key Decisions & Trade-offs
- **Full Rust (`egui` + `wgpu`)** locked as primary stack for low RAM and fast 5600G performance (Tauri + MapLibre remains fallback only if v2.0 3D Globe/Terrain spikes stall).
- **Single-timeline workflow preferred over multi-scene:** Owner decided multi-scene transitions/management are unnecessary (even for 10-13 min videos, which will be edited locally on 5600G and rendered on Colab). Keep `scenes: Vec<Scene>` (1 scene) in `tc-core` for schema compatibility, and prioritize **timeline horizontal zoom/scroll** instead when editing long videos.
- **File-based MCP (`tc-mcp`) built right after v1.0:** Owner wants AI agents to author `.terracraft.json` via MCP (`terracraft-mcp.exe`) with brand-neutral tool names (future-proof for app rename) + auto-reload in `tc-app` + `render_frame_png` for AI visual self-checks. Keep `.terracraft.json` extension for now until final app name is chosen.
- **Google Colab Render Bundle** deferred to v2.0; `.terracraft.json` schema is already compatible and does not block v1.x UI/feature work.
- **Single `memory.md` hub + fresh-session execution** adopted via `RULES.md`.

## 9. Active / Next Task
- **Next up:** Owner manual check of `LYR-01` (and `TL-01`), then proceed to `3D-01` (`Standing3D` orientation, elevation shadows, layer Fade In/Out / Pop animations).

## 10. Roadmap
- **Phase 1 (v1.0 MVP: 100% feature-complete):** Core editor + export built (`done`), `UI-01` Option C UI/UX Overhaul (`passed`), `EXP-01` Export Stability / frustum tile fix (`passed`), `RND-01` Custom Map Background + Polar Edge Fade (`passed`), `V1-FIN` Final 4 v1.0 UI/UX & MCP parity gaps (`done`, pending owner check).
- **Phase 1.5 (Border Quality & MCP Parity):** `MCP-01` File-Based `tc-mcp` stdio server + `tc-app` auto-reload (`passed`), `GEO-01` Non-Destructive Polygon Island Filter (`passed`).
- **Phase 2 (v1.5 Creative, History & Automation):** `UX-02` Unified Select & Bezier Pen Tool (`passed`), `UX-03` Unified Pen Undo/Redo & Live Draft Dragging (`passed`), `TL-01` Pro Keyframe Selection & Visual Easing Icons (`passed` / owner approved LYR-01), `LYR-01` Pro Layering & Timeline Zoom/Scroll (`done`, pending owner check), `3D-01` (planned next), Graph Editor Bezier, Auto-Keyframe, Camera Orbit/Auto-Follow, Historical Borders Browser, Custom Map Styling, Callout templates + Auto-SFX, `.srt` Subtitles, 2D Overlays & Post-FX, Style Presets, Smart Corridor Prefetch, `.kmz`/`.shp` import.
- **Phase 3 (v2.0 3D & Cloud Render):** 3D Globe Mode, 3D Terrain (Terrarium), `.glb/.gltf` + `standing 3D`, local PMTiles, Google Colab Render Bundle (`.zip` + `.ipynb` + Linux headless runner).

## 11. Owner Check
- `UI-01` Option C layout: **passed** (owner reported missing right-side tiles & flickering in MP4 export -> tracked as `EXP-01`).
- `EXP-01`: missing/flickering tiles resolved per owner check; owner requested custom background to replace polar vertical streak clamping -> tracked as `RND-01`.
- `RND-01`: **passed** (2026-12-24).
- `MCP-01`: **passed** (2026-12-24; registered in Antigravity `mcp_config.json`, owner tested creating and revising a project via MCP + auto-reload successfully).
- `GEO-01`: **passed** (2026-12-24; owner approved closing remaining v1.0 gaps before Phase 2 v1.5).
- `V1-FIN`: implemented on 2026-12-24 (62/62 workspace tests passed; `terracraft.exe` rebuilt, `terracraft-mcp.exe` locked by running process during release build). Pending release rebuild of `terracraft-mcp.exe` and owner check: camera KF easing picker, route draw-on & image follow-route UI/MCP, audio track properties inspector, autosave recovery modal.
- `UX-02`: **passed** (2026-12-24; owner requested unifying `Undo Pt` into main Undo/Redo and dragging draft vertices/handles while drawing -> tracked as `UX-03`).
- `UX-03`: **passed** (2026-12-24; owner approved 3-step sequence `TL-01 -> LYR-01 -> 3D-01`).
- `TL-01`: **passed** (2026-12-24; owner approved moving to `LYR-01`).
- `LYR-01`: implemented on 2026-12-24 (82/82 debug workspace tests passed; 77/77 release non-MCP tests passed, `terracraft-mcp.exe` locked by active server PID; `terracraft.exe` rebuilt). Pending owner manual check: vector Eye/Lock icons, `Ctrl+D` duplicate & drag reorder, Groups collapse/hide/ungroup, Parenting following moving parent, Timeline `Ctrl+Scroll` zoom & scroll.
