# Gemini Render Workflow Integration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable an end-to-end TerraCraft + Gemini video workflow by fixing relative asset/audio path resolution in TerraCraft desktop preview, adding a GitHub Actions workflow that publishes the Linux x86_64 `terracraft-render` binary, and generating a verified Gemini reference pack (`sample_project.json`, 19-tool MCP schema dump, and handoff guide).

**Architecture:** TerraCraft desktop (`tc-app`) reuses `tc_export::mp4::resolve_asset_path` to resolve relative `audio/...` and `assets/...` paths against `project_path.parent()` at audio-playback and frame-preview time without mutating the in-memory `Project`. A GitHub Actions workflow on `ubuntu-22.04` compiles the headless `terracraft-render` CLI and publishes it as a workflow artifact and GitHub Release asset. The Gemini reference pack under `docs/gemini-workflow/` is generated directly from the live `tc-mcp` protocol and validated against `tc-core` deserialization.

**Tech Stack:** Rust (`tc-app`, `tc-core`, `tc-export`, `tc-mcp`), GitHub Actions (`ubuntu-22.04`), JSON Schema / JSON-RPC (`tools/list`).

**Spec:** `docs/superpowers/specs/2026-12-25-gemini-render-workflow-design.md`

## Global Constraints

- `self.project` in `tc-app` MUST NOT be mutated to absolute Windows paths on load; relative paths (`audio/...`, `assets/...`) must remain intact when saved or re-exported.
- Supported audio formats in `tc-audio` are `wav`, `mp3`, and `ogg` (no `m4a`/`aac`); Gemini docs and sample JSON must reflect this verbatim.
- `terracraft-render` build in CI MUST compile only `-p tc-export --bin terracraft-render` (GPU-free headless CLI, no `eframe`/`egui`).
- All 19 MCP tools in `docs/gemini-workflow/mcp_tools_schema.json` must come verbatim from `tc-mcp` `tools/list`, never hand-transcribed.

## Review Focus

- **Unsaved project (`project_path == None`) with relative asset paths:** Preview and audio playback must pass `base_dir = None` and leave paths unchanged rather than panicking or prepending an empty root.
- **Mixed absolute and relative paths in the same project:** When a user revises a Gemini bundle in TerraCraft and adds a new local asset from `D:\...` alongside existing `assets/icon.png` and `audio/vo.wav`, absolute paths must stay untouched while relative paths resolve against `project_path.parent()`.
- **Relative paths across all visual asset slots:** Not only `LayerKind::Image`, but also `PolygonStyle::fill_image_path`, `CalloutStyle::image_path`, `Overlay2DStyle::image_path`, `MapBackground::image_path`, and `PostFxSettings::watermark_path` must resolve during GUI preview.
- **Missing or nonexistent audio file in `audio_tracks`:** `PreviewAudio::play_from` must skip missing files gracefully without crashing playback of the remaining tracks.
- **Invalid or drifted `sample_project.json`:** `docs/gemini-workflow/sample_project.json` must deserialize cleanly into `tc_core::project::Project` with non-empty `audio_tracks`, `scenes`, and `subtitles`, and `mcp_tools_schema.json` must contain exactly 19 tools.

---

### Task 1: Resolve Relative Asset & Audio Paths in TerraCraft GUI Preview (`tc-app`)

**Files:**
- Modify: `crates/tc-app/src/audio_play.rs`
- Modify: `crates/tc-app/src/app.rs`
- Modify: `crates/tc-app/src/timeline.rs`

**Interfaces:**
- Consumes: `tc_export::mp4::resolve_asset_path(path: &Path, base_dir: Option<&Path>) -> PathBuf`
- Produces:
  - `PreviewAudio::play_from(&mut self, tracks: &[AudioTrack], global_time_s: f64, asset_base_dir: Option<&Path>)` in `crates/tc-app/src/audio_play.rs`
  - `resolve_preview_assets<'a>(scene: &'a Scene, bg: &'a MapBackground, post_fx: &'a PostFxSettings, base_dir: Option<&Path>) -> (Cow<'a, Scene>, Cow<'a, MapBackground>, Cow<'a, PostFxSettings>)` in `crates/tc-app/src/app.rs`
  - `TerraCraftApp::project_asset_base_dir(&self) -> Option<&Path>` in `crates/tc-app/src/app.rs`

- [ ] **Step 1: Write failing unit tests for relative audio and preview asset resolution**

Add `#[cfg(test)] mod tests` to `crates/tc-app/src/audio_play.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn resolve_track_path_handles_relative_absolute_and_none_base() {
        let base = Path::new("/bundle");
        assert_eq!(
            resolve_track_path(Path::new("audio/vo.wav"), Some(base)),
            PathBuf::from("/bundle").join("audio/vo.wav")
        );
        let abs = std::env::temp_dir().join("existing.wav");
        assert_eq!(resolve_track_path(&abs, Some(base)), abs);
        assert_eq!(
            resolve_track_path(Path::new("audio/vo.wav"), None),
            PathBuf::from("audio/vo.wav")
        );
    }
}
```

Add unit tests in `crates/tc-app/src/app.rs` (in existing `#[cfg(test)]` or a new `#[cfg(test)] mod preview_asset_tests`):

```rust
#[test]
fn resolve_preview_assets_resolves_all_relative_slots_without_mutating_originals() {
    let base = Path::new("/bundle_dir");
    let abs_img = std::env::temp_dir().join("abs_keep.png");
    let mut scene = Scene::default_indonesia("S1");
    scene.background = Some(MapBackground {
        mode: BackgroundMode::Image,
        image_path: Some(PathBuf::from("assets/scene_bg.png")),
        ..MapBackground::default()
    });
    let anchor = Anchor {
        lon: 106.8,
        lat: -6.2,
        height: 0.0,
        orientation: OrientationMode::Billboard,
        ref_zoom: None,
        scale_with_zoom: false,
        show_shadow: false,
        show_stem: false,
    };
    scene.layers.push(Layer::new(
        "RelImg",
        4.0,
        LayerKind::Image {
            path: PathBuf::from("assets/ship.png"),
            anchor,
            width_px: 64.0,
            height_px: 64.0,
            path_layer_id: None,
        },
    ));
    scene.layers.push(Layer::new(
        "AbsImg",
        4.0,
        LayerKind::Image {
            path: abs_img.clone(),
            anchor,
            width_px: 64.0,
            height_px: 64.0,
            path_layer_id: None,
        },
    ));
    scene.layers.push(Layer::new(
        "Poly",
        4.0,
        LayerKind::Polygon {
            rings: vec![],
            style: PolygonStyle {
                fill_image_path: Some(PathBuf::from("assets/tex.png")),
                ..PolygonStyle::default()
            },
            draw_on_s: None,
            bezier_nodes: vec![],
        },
    ));
    scene.layers.push(Layer::new(
        "Callout",
        4.0,
        LayerKind::Callout {
            title: "T".into(),
            subtitle: "".into(),
            anchor,
            style: CalloutStyle {
                image_path: Some(PathBuf::from("assets/card.png")),
                ..CalloutStyle::default()
            },
        },
    ));
    scene.layers.push(Layer::new(
        "Overlay",
        4.0,
        LayerKind::Overlay2D {
            title: "O".into(),
            subtitle: "".into(),
            x_pct: 0.5,
            y_pct: 0.5,
            width_pct: 0.3,
            style: Overlay2DStyle {
                image_path: Some(PathBuf::from("assets/ov.png")),
                ..Overlay2DStyle::default()
            },
        },
    ));
    let bg = MapBackground {
        mode: BackgroundMode::Image,
        image_path: Some(PathBuf::from("assets/default_bg.png")),
        ..MapBackground::default()
    };
    let post_fx = PostFxSettings {
        watermark_path: Some(PathBuf::from("assets/wm.png")),
        ..PostFxSettings::default()
    };

    let (r_scene, r_bg, r_fx) = resolve_preview_assets(&scene, &bg, &post_fx, Some(base));

    assert_eq!(r_bg.image_path.as_deref(), Some(base.join("assets/default_bg.png").as_path()));
    assert_eq!(r_fx.watermark_path.as_deref(), Some(base.join("assets/wm.png").as_path()));
    assert_eq!(
        r_scene.background.as_ref().unwrap().image_path.as_deref(),
        Some(base.join("assets/scene_bg.png").as_path())
    );
    match &r_scene.layers[0].kind {
        LayerKind::Image { path, .. } => assert_eq!(path, &base.join("assets/ship.png")),
        _ => panic!("expected image"),
    }
    match &r_scene.layers[1].kind {
        LayerKind::Image { path, .. } => assert_eq!(path, &abs_img),
        _ => panic!("expected abs image"),
    }
    match &r_scene.layers[2].kind {
        LayerKind::Polygon { style, .. } => {
            assert_eq!(style.fill_image_path.as_deref(), Some(base.join("assets/tex.png").as_path()));
        }
        _ => panic!("expected polygon"),
    }
    match &r_scene.layers[3].kind {
        LayerKind::Callout { style, .. } => {
            assert_eq!(style.image_path.as_deref(), Some(base.join("assets/card.png").as_path()));
        }
        _ => panic!("expected callout"),
    }
    match &r_scene.layers[4].kind {
        LayerKind::Overlay2D { style, .. } => {
            assert_eq!(style.image_path.as_deref(), Some(base.join("assets/ov.png").as_path()));
        }
        _ => panic!("expected overlay2d"),
    }

    // Originals remain portable relative paths.
    assert_eq!(bg.image_path.as_deref(), Some(Path::new("assets/default_bg.png")));
    assert_eq!(post_fx.watermark_path.as_deref(), Some(Path::new("assets/wm.png")));

    // Unsaved project (base_dir = None) returns borrowed originals unchanged.
    let (u_scene, u_bg, u_fx) = resolve_preview_assets(&scene, &bg, &post_fx, None);
    assert!(matches!(u_scene, Cow::Borrowed(_)));
    assert!(matches!(u_bg, Cow::Borrowed(_)));
    assert!(matches!(u_fx, Cow::Borrowed(_)));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p tc-app resolve_track_path` and `cargo test -p tc-app resolve_preview_assets`
Expected: FAIL (functions not found / compilation error).

- [ ] **Step 3: Implement `resolve_track_path` and update `PreviewAudio::play_from` in `crates/tc-app/src/audio_play.rs`**

Add `pub fn resolve_track_path(path: &Path, asset_base_dir: Option<&Path>) -> PathBuf` delegating to `tc_export::mp4::resolve_asset_path`. Update `PreviewAudio::play_from(&mut self, tracks: &[AudioTrack], global_time_s: f64, asset_base_dir: Option<&Path>)` to resolve each `track.path` via `resolve_track_path` before checking `resolved.exists()` and calling `spawn_sink`.

- [ ] **Step 4: Implement `project_asset_base_dir` and `resolve_preview_assets` in `crates/tc-app/src/app.rs` and wire call sites**

- Add `pub fn project_asset_base_dir(&self) -> Option<&Path>` on `TerraCraftApp` returning `self.project_path.as_deref().and_then(Path::parent).filter(|p| !p.as_os_str().is_empty())`.
- Add `pub(crate) fn resolve_preview_assets<'a>(scene: &'a Scene, bg: &'a MapBackground, post_fx: &'a PostFxSettings, base_dir: Option<&Path>) -> (Cow<'a, Scene>, Cow<'a, MapBackground>, Cow<'a, PostFxSettings>)` using `tc_export::mp4::resolve_asset_path`. When `base_dir` is `None` or a struct has no relative paths, return `Cow::Borrowed` to avoid cloning every frame.
- In `crates/tc-app/src/app.rs` right before `self.renderer.compose_pixmap_tile_draft(...)`, call `resolve_preview_assets(scene, bg, post_fx, self.project_asset_base_dir())` and pass the resolved references.
- Update both `audio.play_from` call sites (`crates/tc-app/src/app.rs` Spacebar hotkey and `crates/tc-app/src/timeline.rs` Play button) to pass `self.project_asset_base_dir()` / `app.project_asset_base_dir()`.

- [ ] **Step 5: Run tests to verify they pass**

Run: `cargo test -p tc-app`
Expected: PASS (all existing + new unit tests pass, zero compiler warnings).

- [ ] **Step 6: Commit**

```bash
git add crates/tc-app/src/audio_play.rs crates/tc-app/src/app.rs crates/tc-app/src/timeline.rs
git commit -m "fix(tc-app): resolve relative asset and audio paths for GUI preview"
```

---

### Task 2: GitHub Actions Workflow for Linux x86_64 `terracraft-render` Binary

**Files:**
- Create: `.github/workflows/release-render.yml`

**Interfaces:**
- Produces: GitHub Actions workflow publishing `terracraft-render-linux-x86_64` (built via `cargo build --release -p tc-export --bin terracraft-render` on `ubuntu-22.04`) as both a workflow artifact and a GitHub Release asset on `v*` tag push or `workflow_dispatch`.

- [ ] **Step 1: Create `.github/workflows/release-render.yml`**

Workflow requirements:
- Triggers:
  - `workflow_dispatch` with optional input `release_tag` (string, default `""`; when non-empty, also creates/updates that GitHub Release via `softprops/action-gh-release@v2`).
  - `push` on `tags: ["v*"]` (automatically creates/updates the tag's GitHub Release).
- `permissions: contents: write`
- Single job `build-linux-x86_64` on `runs-on: ubuntu-22.04`:
  - `actions/checkout@v4`
  - `dtolnay/rust-toolchain@stable`
  - `Swatinem/rust-cache@v2`
  - Build: `cargo build --release -p tc-export --bin terracraft-render`
  - Smoke check & diagnostics:
    - `chmod +x target/release/terracraft-render`
    - `./target/release/terracraft-render --version`
    - `ldd target/release/terracraft-render || true`
    - `cp target/release/terracraft-render terracraft-render-linux-x86_64`
    - `sha256sum terracraft-render-linux-x86_64 > terracraft-render-linux-x86_64.sha256`
  - Upload workflow artifact via `actions/upload-artifact@v4` (`name: terracraft-render-linux-x86_64`, files: `terracraft-render-linux-x86_64` and `.sha256`).
  - Publish GitHub Release via `softprops/action-gh-release@v2` when `startsWith(github.ref, 'refs/tags/v') || inputs.release_tag != ''`, using `tag_name: ${{ inputs.release_tag || github.ref_name }}` and uploading both files.

- [ ] **Step 2: Validate workflow YAML syntax**

Run a quick parser check (Python `yaml.safe_load` or PowerShell check) to confirm `.github/workflows/release-render.yml` is valid YAML with the expected triggers, job, and steps.
Expected: Exit code 0, valid YAML object with `on`, `permissions`, and `jobs.build-linux-x86_64`.

- [ ] **Step 3: Commit**

```bash
git add .github/workflows/release-render.yml
git commit -m "ci: add GitHub Actions workflow to build Linux terracraft-render binary"
```

---

### Task 3: Generate & Verify Gemini Workflow Reference Pack (`docs/gemini-workflow/`)

**Files:**
- Create: `docs/gemini-workflow/sample_project.json`
- Create: `docs/gemini-workflow/mcp_tools_schema.json`
- Create: `docs/gemini-workflow/GEMINI_HANDOFF.md`
- Modify: `crates/tc-mcp/src/tools.rs` (or `crates/tc-core/tests/` — add a validation test pinning `sample_project.json` deserialization and `mcp_tools_schema.json` 19-tool parity)

**Interfaces:**
- Consumes: `tc_mcp::protocol::handle_json_line` (via `terracraft-mcp.exe` or unit test) and `tc_core::storage::load_project`
- Produces: Ready-to-send reference files in `docs/gemini-workflow/` that Gemini can ingest directly.

- [ ] **Step 1: Generate `docs/gemini-workflow/mcp_tools_schema.json` directly from `terracraft-mcp`**

Pipe `{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}` into `cargo run --release -p tc-mcp --bin terracraft-mcp` (or `target\release\terracraft-mcp.exe`), extract `.result.tools`, pretty-print with 2-space indent, and save to `docs/gemini-workflow/mcp_tools_schema.json`. Verify the JSON array length is exactly 19.

- [ ] **Step 2: Create `docs/gemini-workflow/sample_project.json`**

Write a complete, realistic 9:16 portrait `project.json` demonstrating:
- `schema_version: 1`, `meta` (`1080x1920`, `30` fps), `settings` (including `default_background`, `post_fx` with `watermark_path: "assets/logo.png"`, `terrain`, `globe_atmosphere`).
- `scenes`: 1 scene with `camera_keyframes`, a `Route` layer (with an explicit `id`), an `Image` layer referencing `path: "assets/icon_ship.png"` and `path_layer_id` linked to the route, a `Callout` layer (`flag_code: "ID"`, `image_path: "assets/card_thumb.png"`), and an `Overlay2D` layer.
- `audio_tracks`: 3 tracks covering all 3 `AudioRole` variants (`voiceover` at `audio/vo_main.wav`, `bgm` at `audio/bgm_loop.mp3` with `fade_in_s`/`fade_out_s`, `sfx` at `audio/sfx_whoosh.wav` at `start_s: 2.5`).
- `subtitles` + `subtitle_style`: 2 timestamped cues synced to the VO.

- [ ] **Step 3: Create `docs/gemini-workflow/GEMINI_HANDOFF.md`**

Concise, copy-paste-ready guide for Gemini in Indonesian/English covering:
- Required `.zip` directory layout (`project.json`, `assets/`, `cache/flags/`, `audio/`).
- `audio_tracks` field reference (`id`, `name`, `role`: `voiceover | bgm | sfx`, `path`, `start_s`, `volume`, `fade_in_s`, `fade_out_s`) and supported formats (`wav`, `mp3`, `ogg` only — no `m4a`/`aac`).
- Exact Linux CLI render command:
  ```bash
  chmod +x ./terracraft-render-linux-x86_64
  ./terracraft-render-linux-x86_64 \
    --project /work/project.json \
    --output /work/final.mp4 \
    --crf 18 \
    --cache-dir /work/cache
  ```
- Note on `ffmpeg` requirement and online tile fetching (plus `--offline` flag if tiles are pre-bundled).
- Pointer to `sample_project.json` and `mcp_tools_schema.json`.

- [ ] **Step 4: Write a verification test pinning `sample_project.json` and `mcp_tools_schema.json`**

Add a test in `crates/tc-mcp/src/protocol.rs` (or `crates/tc-mcp/tests/gemini_docs_parity.rs`) asserting:
1. `docs/gemini-workflow/sample_project.json` deserializes cleanly with `tc_core::storage::load_project`, has `audio_tracks.len() == 3` covering `Voiceover`, `Bgm`, `Sfx`, and all paths use forward-slash relative paths (`audio/...` or `assets/...`).
2. `docs/gemini-workflow/mcp_tools_schema.json` parses as JSON and its tool names exactly equal the live `tools/list` output from `tc_mcp::protocol::handle_json_line` (19 tools).

- [ ] **Step 5: Run verification test**

Run: `cargo test -p tc-mcp gemini_docs_parity`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add docs/gemini-workflow/ crates/tc-mcp/tests/gemini_docs_parity.rs
git commit -m "docs(gemini): add verified sample project, MCP tools schema dump, and handoff guide"
```
