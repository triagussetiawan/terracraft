# TerraCraft v1.0 MVP

Lightweight native Rust Windows desktop app for creating map animation videos (`9:16` / `16:9` @ `30 fps`) without After Effects.

## Requirements
- Windows 10/11 x64
- `ffmpeg` and `ffprobe` available on `PATH`

## Run
```powershell
cargo run --release --manifest-path Cargo.toml -p tc-app
```

Or run the built binary directly:
```powershell
.\target\release\terracraft.exe
```

## Controls & Hotkeys
- **Left Drag:** Pan map (or click to add points in `Poly` / `Route` draw mode)
- **Scroll:** Zoom in / out
- **Right / Middle Drag:** Tilt (`pitch`) & rotate (`bearing`)
- **`Space`:** Play / Pause preview (with synced audio)
- **`K`:** Add camera keyframe at playhead
- **`N`:** Reset north & pitch
- **`Ctrl+S`:** Save project (`.terracraft.json`)
- **`Ctrl+Z` / `Ctrl+Y`:** Undo / Redo

## Cache & Outputs
- Tile & geocoding search cache: `./cache/` (relative to working directory)
- Default export path: `./out/terracraft_export.mp4`
