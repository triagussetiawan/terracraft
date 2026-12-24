# TerraCraft Design Spec: CLB-01 Google Colab Render Bundle (`.zip`), Headless CLI (`terracraft-render`), & Batch Queue Notebook

> **Date:** 2026-12-25  
> **Task ID:** `CLB-01`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-render` / `tc-export` (GPU-free headless render path, relative asset resolution, `terracraft-render` CLI binary, `.zip` Colab bundler), `colab/terracraft_colab_render.ipynb`, and `tc-app` (Export Colab Bundle UI inside Export modal).

---

## 1. Intent & Why
Long history/geography videos (7 to 13 minutes, ~18,000-23,400 frames at 30 fps) are comfortable to edit locally on Ryzen 5 5600G + 16 GB RAM, but slow to render locally on CPU. Exporting a self-contained **Colab Render Bundle (`.zip`)** plus a **Google Drive Batch Queue Notebook** lets the owner queue multiple videos on Google Colab (even free tier, with resume/auto-skip if a session disconnects) while keeping their local PC free.

## 2. Architecture & Portability

### 2.1 GPU-Free Headless Render Path (`crates/tc-render` & `crates/tc-export`)
- Free Google Colab CPU/Linux runtimes often have no Vulkan/EGL GPU driver, which would cause `GpuContext::new_headless()` to fail even though TerraCraft's actual rasterization (`render_tiles_pass`, `render_vector_pass`, `render_anchors_pass`, `render_postfx_pass`, `render_subtitles_pass`) is 100% CPU `tiny-skia`!
- Add a pure-CPU headless frame composer in `tc-render` (reusing the exact same passes as `SceneRenderer::compose_pixmap`) and use it in `tc-export::mp4::export_project_mp4` so rendering works identically on Windows and headless Linux without requiring a Vulkan/DX12 GPU adapter.
- Support resolving relative asset paths (`assets/ship.png`, `assets/vo.wav`, `assets/bg.jpg`, `assets/logo.png`) against an optional `asset_base_dir: Option<&Path>` (the directory containing `project.json`), falling back to direct path lookup if absolute.

### 2.2 Headless CLI Binary (`crates/tc-export/src/bin/terracraft-render.rs`)
- Lightweight binary `terracraft-render` inside `tc-export` (compiles fast on Colab Linux via `cargo build --release -p tc-export --bin terracraft-render`, with zero `eframe`/`egui`/`rfd` GUI dependencies!).
- CLI arguments (minimal hand-parsed args, no heavy CLI dependency needed):
  - `--project <path>` (required: `.terracraft.json` / `project.json`)
  - `--output <path>` (required: output `.mp4`)
  - `--crf <u8>` (optional, default `18`)
  - `--cache-dir <path>` (optional, default `<project_dir>/cache`)
  - `--offline` (optional flag: sets `fetch_online_tiles = false`)
  - `--version` (prints `terracraft-render 0.1.0`)
- Prints clean progress lines to `stdout` (`[frame/total] Scene Name`) and exits `0` on success, non-zero with clear stderr message on error.

### 2.3 Colab `.zip` Bundler (`crates/tc-export/src/colab.rs`)
- Use pure-Rust `zip` crate (`default-features = false, features = ["deflate"]`, zero C dependency).
- `ColabBundleOptions { pub output_zip: PathBuf, pub include_cached_tiles: bool, pub cache_dir: PathBuf }`
- `export_colab_bundle(project: &Project, opts: &ColabBundleOptions) -> Result<ColabBundleReport, ExportError>`:
  1. Clone `project` and rewrite every external file path into a Linux-safe forward-slash relative path `assets/<deduped_filename>` while copying the file bytes into the `.zip`:
     - `LayerKind::Image { path, .. }`
     - `AudioTrack { path, .. }`
     - `ProjectSettings::default_background.image_path` and each `Scene::background.image_path`
     - `ProjectSettings::post_fx.watermark_path`
  2. Write rewritten pretty JSON as `project.json` at the root of the `.zip`.
  3. If `include_cached_tiles == true`, also pack existing cached tiles from `cache_dir/tiles/` into `cache/tiles/...` inside the `.zip`.
  4. Include `terracraft_colab_render.ipynb` inside the `.zip` (embedded from `colab/terracraft_colab_render.ipynb` via `include_str!` so it is always up to date).
  5. Return `ColabBundleReport { output_zip, assets_bundled, missing_assets, tiles_bundled, zip_bytes }`.

### 2.4 Google Colab Batch Queue Notebook (`colab/terracraft_colab_render.ipynb`)
- Valid Jupyter `.ipynb` (nbformat 4) with clean, documented cells:
  1. **Setup Cell:** Checks `ffmpeg` (installs via `apt-get` if missing), installs Rust (`rustup`) if missing, clones/pulls the TerraCraft repo (configurable `REPO_URL`), and builds `cargo build --release -p tc-export --bin terracraft-render` once per session.
  2. **Mode A (Google Drive Batch Queue — Recommended for multiple/long videos):**
     - Mounts Google Drive (`/content/drive`).
     - Scans `QUEUE_DIR = "/content/drive/MyDrive/TerraCraft_Queue"` for all `*.zip` bundles sorted alphabetically.
     - For each `.zip`, checks if `OUTPUT_DIR/<stem>.mp4` already exists -> **auto-skips** (resume-safe if free Colab disconnects!).
     - Extracts `.zip` to `/tmp/tc_work/<stem>`, runs `terracraft-render --project project.json --output <tmp_out.mp4> --crf 18`, copies finished `.mp4` atomically to `OUTPUT_DIR/<stem>.mp4`, cleans `/tmp/tc_work/<stem>`.
  3. **Mode B (Single `.zip` Direct Upload):**
     - Lets the user upload 1 `.zip` via `files.upload()`, renders it, and triggers `files.download("output.mp4")`.

### 2.5 Desktop UI (`crates/tc-app/src/panels.rs` & `app.rs`)
- Inside the existing **Export** modal (`Export MP4`), add a clean collapsible or tabbed **`Colab Render Bundle (.zip)`** section:
  - Output `.zip` path `TextEdit` (default `out/<project_title>_colab.zip`).
  - Checkbox `Include cached map tiles` (default `false`, with tooltip explaining Colab downloads tiles fast online unless offline tiles are needed).
  - **`Export Colab Bundle (.zip)`** button -> runs bundler and displays clear summary (`Bundled N assets (X.X MB) -> path`, warning if any referenced asset file was missing).

## 3. Out of Scope
- No 3D Globe or 3D Terrain yet (those are `GLB-01` / `TRN-01`).
- No `tc-mcp` tool schema changes in this task (`terracraft-mcp.exe` stays untouched; build `-p tc-app -p tc-export`).

## 4. Verification Plan
- Unit tests in `tc-export`:
  - `export_colab_bundle` packs a project with a temp Image + Audio + Background Image + Watermark, verifies the resulting `.zip` contains `project.json`, `terracraft_colab_render.ipynb`, and `assets/...` files, and verifies all paths in `project.json` use forward-slash `assets/...` relative paths (zero Windows drive letters or backslashes).
  - `terracraft-render` CLI arg parser test (`--project`, `--output`, `--crf`, `--offline`).
  - Relative asset resolution test loading an image/audio relative to `project.json`'s parent directory.
- `cargo test --workspace` and `cargo build --release -p tc-app -p tc-export` pass cleanly, producing `target/release/terracraft.exe` and `target/release/terracraft-render.exe`.
