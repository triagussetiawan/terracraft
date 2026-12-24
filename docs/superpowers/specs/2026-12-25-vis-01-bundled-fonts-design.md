# TerraCraft Design Spec: VIS-01 Bundled Typography & Font Picker

> **Date:** 2026-12-25  
> **Task ID:** `VIS-01`  
> **Status:** Approved by Owner (2026-12-25)  
> **Scope:** `tc-core`, `tc-render`, `tc-app`, `tc-mcp`

---

## 1. Intent & Why

Currently `tc-render` loads OS-dependent system fonts (`C:\Windows\Fonts\segoeuib.ttf` on Windows vs `/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf` on Linux/Colab). As a result, text metrics and letterforms differ between Windows preview and Google Colab MP4 exports, and creators cannot choose editorial typography (e.g. Serif for ancient empires or Condensed for era badges/Shorts).

`VIS-01` embeds **4 curated open-source (SIL OFL) static `.ttf` fonts** directly inside `tc-render` via `include_bytes!`, guaranteeing **100% pixel-identical typography** across Windows preview, local MP4 export, headless Linux Colab (`terracraft-render`), and `terracraft-mcp`.

---

## 2. Technical Design

### 2.1 Schema (`crates/tc-core/src/project.rs`)
Add backward-compatible `FontFamily`:
```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    #[default]
    Sans,
    Serif,
    Condensed,
    Mono,
}
```
Add `#[serde(default)] pub font_family: FontFamily` to:
- `TextStyle`
- `CalloutStyle`
- `SubtitleStyle`

All legacy `.terracraft.json` files deserialize cleanly with `FontFamily::Sans`. `StylePreset` automatically preserves `subtitle_style.font_family` via existing `SubtitleStyle`.

### 2.2 Bundled Font Assets & Registry (`crates/tc-render/src/fonts.rs`)
Download 4 official static Bold `.ttf` fonts (SIL OFL 1.1, from Google Fonts / official open-source repos) into `crates/tc-render/assets/fonts/` plus a `LICENSE.txt` attribution note:
1. `sans_bold.ttf` — **Montserrat Bold** or **Inter Bold** (clean modern sans; default `FontFamily::Sans`).
2. `serif_bold.ttf` — **Cinzel Bold** or **Merriweather Bold** (classic historical cartography serif; `FontFamily::Serif`).
3. `condensed_bold.ttf` — **Oswald Bold** (bold documentary / Shorts headline condensed; `FontFamily::Condensed`).
4. `mono_bold.ttf` — **JetBrains Mono Bold** (tactical / coordinates / numeric counter monospace; `FontFamily::Mono`).

Implement `crates/tc-render/src/fonts.rs`:
- `pub fn bundled_font(family: FontFamily) -> &'static FontArc` backed by 4 `OnceLock<FontArc>` statics loaded via `FontArc::try_from_slice(include_bytes!(...))`.
- Update `crates/tc-render/src/anchor_pass.rs` and `crates/tc-render/src/subtitle_pass.rs` to render `LayerKind::Text`, `LayerKind::Callout`, `LayerKind::Pin` (uses `FontFamily::Sans`), and Subtitles using `bundled_font(...)` instead of OS system font paths.

### 2.3 UI (`crates/tc-app/src/panels.rs`)
Add a compact `Font` ComboBox (`Sans`, `Serif`, `Condensed`, `Mono`, pushing 1 undo snapshot on change) inside:
- `Effect Controls` -> `Appearance` for `LayerKind::Text`
- `Effect Controls` -> `Appearance` for `LayerKind::Callout`
- `Effect Controls: Subtitles` -> `Subtitle Style`

### 2.4 MCP Parity (`crates/tc-mcp/src/tools.rs`)
Accept optional `font_family` (`"sans"` | `"serif"` | `"condensed"` | `"mono"`, invalid values return structured error) in:
- `add_label_layer`
- `add_callout_layer`
- `update_or_remove_layer` (applies to `Text` and `Callout` layers)
- `manage_subtitles` (`set_style`)

Surface `font_family` in `get_project_summary` under `subtitle_style` (and `callout` / `text` layer summaries).

---

## 3. Verification Plan
- Unit tests:
  1. `tc-core`: Legacy `TextStyle`, `CalloutStyle`, and `SubtitleStyle` JSON without `font_family` deserialize to `FontFamily::Sans`; round-trip with `Serif`/`Condensed`/`Mono`.
  2. `tc-render`: All 4 `bundled_font(...)` families load cleanly, produce non-zero glyph widths for `"1815 TerraCraft"`, and yield distinct measured widths (e.g. `Condensed` narrower than `Sans`/`Mono`); rendering a `Text` and `Subtitle` with `Serif` / `Condensed` produces non-empty pixels without touching OS fonts.
  3. `tc-mcp`: `add_label_layer`, `add_callout_layer`, `update_or_remove_layer`, and `manage_subtitles` accept `font_family`, reject invalid names, and `render_frame_png` succeeds.
- Run `cargo test --workspace`, `cargo test --release -p tc-core -p tc-render -p tc-export`, and rebuild `terracraft.exe`, `terracraft-render.exe`, and `terracraft-mcp.exe` (when unlocked).
