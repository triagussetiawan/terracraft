use crate::mp4::{collect_project_flag_codes, ExportError};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use tc_core::project::{LayerKind, Project};
use tc_tiles::flags::flag_cache_path;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

#[derive(Debug, Clone)]
pub struct ColabBundleOptions {
    pub output_zip: PathBuf,
    pub include_cached_tiles: bool,
    pub cache_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub struct ColabBundleReport {
    pub output_zip: PathBuf,
    pub assets_bundled: usize,
    pub missing_assets: Vec<String>,
    pub tiles_bundled: usize,
    pub zip_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedProjectBundle {
    pub project_json_path: PathBuf,
    pub base_dir: PathBuf,
    pub flags_copied: usize,
    pub tiles_copied: usize,
}

struct AssetPacker {
    used_names: HashMap<String, HashSet<String>>,
    packed_sources: HashMap<(String, PathBuf), String>,
    missing_assets: Vec<String>,
    missing_seen: HashSet<String>,
    entries: Vec<(String, PathBuf)>,
}

impl AssetPacker {
    fn new() -> Self {
        Self {
            used_names: HashMap::new(),
            packed_sources: HashMap::new(),
            missing_assets: Vec::new(),
            missing_seen: HashSet::new(),
            entries: Vec::new(),
        }
    }

    fn rewrite_path(&mut self, orig: &Path, dir: &str) -> Option<PathBuf> {
        let key = (dir.to_string(), orig.to_path_buf());
        if let Some(rel) = self.packed_sources.get(&key) {
            return Some(PathBuf::from(rel));
        }
        if !orig.is_file() {
            let display = orig.to_string_lossy().to_string();
            if self.missing_seen.insert(display.clone()) {
                self.missing_assets.push(display);
            }
            return None;
        }

        let used = self.used_names.entry(dir.to_string()).or_default();
        let unique = unique_sanitized_filename(orig, used);
        let rel = format!("{dir}/{unique}");
        self.packed_sources.insert(key, rel.clone());
        self.entries.push((rel.clone(), orig.to_path_buf()));
        Some(PathBuf::from(rel))
    }
}

fn sanitize_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_underscore = false;
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            last_underscore = false;
        } else if !last_underscore && !out.is_empty() {
            out.push('_');
            last_underscore = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "asset".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_sanitized_filename(path: &Path, used: &mut HashSet<String>) -> String {
    let stem_raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("asset");
    let ext_raw = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let stem = sanitize_component(stem_raw);
    let candidate = if ext_raw.is_empty() {
        stem.clone()
    } else {
        format!("{stem}.{ext_raw}")
    };
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut idx = 1usize;
    loop {
        let next = if ext_raw.is_empty() {
            format!("{stem}_{idx}")
        } else {
            format!("{stem}_{idx}.{ext_raw}")
        };
        if used.insert(next.clone()) {
            return next;
        }
        idx += 1;
    }
}

/// Package a project into a clean, self-contained `.zip` project bundle.
/// Archive layout: `assets/`, `audio/`, `cache/`, and `project.json` at the root.
pub fn export_colab_bundle(
    project: &Project,
    opts: &ColabBundleOptions,
) -> Result<ColabBundleReport, ExportError> {
    let mut cloned = project.clone();
    let mut packer = AssetPacker::new();

    if let Some(ref mut p) = cloned.settings.default_background.image_path {
        if let Some(rel) = packer.rewrite_path(p, "assets") {
            *p = rel;
        }
    }
    if let Some(ref mut p) = cloned.settings.post_fx.watermark_path {
        if let Some(rel) = packer.rewrite_path(p, "assets") {
            *p = rel;
        }
    }
    for track in &mut cloned.audio_tracks {
        if let Some(rel) = packer.rewrite_path(&track.path, "audio") {
            track.path = rel;
        }
    }
    for scene in &mut cloned.scenes {
        if let Some(ref mut bg) = scene.background {
            if let Some(ref mut p) = bg.image_path {
                if let Some(rel) = packer.rewrite_path(p, "assets") {
                    *p = rel;
                }
            }
        }
        for layer in &mut scene.layers {
            match &mut layer.kind {
                LayerKind::Image { path, .. } => {
                    if let Some(rel) = packer.rewrite_path(path, "assets") {
                        *path = rel;
                    }
                }
                LayerKind::Polygon { style, .. } => {
                    if let Some(ref mut p) = style.fill_image_path {
                        if let Some(rel) = packer.rewrite_path(p, "assets") {
                            *p = rel;
                        }
                    }
                }
                LayerKind::Callout { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        if let Some(rel) = packer.rewrite_path(p, "assets") {
                            *p = rel;
                        }
                    }
                }
                LayerKind::Overlay2D { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        if let Some(rel) = packer.rewrite_path(p, "assets") {
                            *p = rel;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(parent) = opts.output_zip.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let file = File::create(&opts.output_zip)?;
    let mut zip = ZipWriter::new(file);
    let zip_opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // 1. Pretty rewritten project.json at the archive root.
    let project_json = serde_json::to_string_pretty(&cloned)?;
    zip.start_file("project.json", zip_opts)?;
    zip.write_all(project_json.as_bytes())?;

    // 2. External assets packed into assets/<name> and audio/<name>.
    for (zip_path, src_path) in &packer.entries {
        zip.start_file(zip_path, zip_opts)?;
        let mut src = File::open(src_path)?;
        std::io::copy(&mut src, &mut zip)?;
    }

    // 3. Referenced cached ISO flag PNGs packed into cache/flags/<code>.png.
    for code in collect_project_flag_codes(&cloned) {
        if let Some(src_path) = flag_cache_path(&opts.cache_dir, &code) {
            if src_path.is_file() {
                let zip_entry = format!("cache/flags/{code}.png");
                zip.start_file(zip_entry, zip_opts)?;
                let mut src = File::open(&src_path)?;
                std::io::copy(&mut src, &mut zip)?;
            }
        }
    }

    // 4. Optional cached map tiles from cache_dir/tiles/.
    let mut tiles_bundled = 0usize;
    if opts.include_cached_tiles {
        let tiles_root = opts.cache_dir.join("tiles");
        if tiles_root.is_dir() {
            let mut tile_files = Vec::new();
            collect_files_recursive(&tiles_root, &mut tile_files)?;
            for src_path in tile_files {
                if let Ok(rel) = src_path.strip_prefix(&tiles_root) {
                    let zip_entry = format!("cache/tiles/{}", path_to_forward_slashes(rel));
                    zip.start_file(zip_entry, zip_opts)?;
                    let mut src = File::open(&src_path)?;
                    std::io::copy(&mut src, &mut zip)?;
                    tiles_bundled += 1;
                }
            }
        }
    }

    let mut finished = zip.finish()?;
    finished.flush()?;
    drop(finished);

    let zip_bytes = fs::metadata(&opts.output_zip)?.len();
    Ok(ColabBundleReport {
        output_zip: opts.output_zip.clone(),
        assets_bundled: packer.entries.len(),
        missing_assets: packer.missing_assets,
        tiles_bundled,
        zip_bytes,
    })
}

/// Safely extract a TerraCraft `.zip` project bundle into `dest_dir` and optionally
/// merge missing cached flags and tiles into `target_cache_dir`.
pub fn extract_project_bundle_zip(
    zip_path: &Path,
    dest_dir: &Path,
    target_cache_dir: Option<&Path>,
) -> Result<ExtractedProjectBundle, ExportError> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)?;
    fs::create_dir_all(dest_dir)?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Some(rel_path) = entry.enclosed_name() else {
            return Err(ExportError::InvalidBundle(format!(
                "Unsafe path in archive: {}",
                entry.name()
            )));
        };
        let out_path = dest_dir.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out_file = File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
        }
    }

    let (project_json_path, base_dir) = locate_project_json(dest_dir)?;

    let mut flags_copied = 0usize;
    let mut tiles_copied = 0usize;
    if let Some(cache_root) = target_cache_dir {
        let src_flags = base_dir.join("cache").join("flags");
        if src_flags.is_dir() {
            let dst_flags = cache_root.join("flags");
            flags_copied = copy_missing_files_filtered(&src_flags, &dst_flags, true)?;
        }
        let src_tiles = base_dir.join("cache").join("tiles");
        if src_tiles.is_dir() {
            let dst_tiles = cache_root.join("tiles");
            tiles_copied = copy_missing_files_filtered(&src_tiles, &dst_tiles, false)?;
        }
    }

    Ok(ExtractedProjectBundle {
        project_json_path,
        base_dir,
        flags_copied,
        tiles_copied,
    })
}

fn find_project_json_in_dir(dir: &Path) -> Result<Option<PathBuf>, ExportError> {
    let exact = dir.join("project.json");
    if exact.is_file() {
        return Ok(Some(exact));
    }
    let mut tc_json = Vec::new();
    let mut plain_json = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let low = name.to_ascii_lowercase();
        if low.ends_with(".autosave.json") {
            continue;
        }
        if low.ends_with(".terracraft.json") {
            tc_json.push(path);
        } else if low.ends_with(".json") {
            plain_json.push(path);
        }
    }
    if tc_json.len() == 1 {
        return Ok(tc_json.into_iter().next());
    }
    if tc_json.is_empty() && plain_json.len() == 1 {
        return Ok(plain_json.into_iter().next());
    }
    Ok(None)
}

fn locate_project_json(dest_dir: &Path) -> Result<(PathBuf, PathBuf), ExportError> {
    if let Some(found) = find_project_json_in_dir(dest_dir)? {
        return Ok((found, dest_dir.to_path_buf()));
    }

    let mut top_dirs = Vec::new();
    for entry in fs::read_dir(dest_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        if name == "__MACOSX" {
            continue;
        }
        top_dirs.push(path);
    }

    if top_dirs.len() == 1 {
        let wrapper = top_dirs.into_iter().next().unwrap();
        if let Some(found) = find_project_json_in_dir(&wrapper)? {
            return Ok((found, wrapper));
        }
    }

    Err(ExportError::InvalidBundle(
        "No project.json found in archive".into(),
    ))
}

fn copy_missing_files_filtered(
    src_root: &Path,
    dst_root: &Path,
    png_only: bool,
) -> Result<usize, std::io::Error> {
    let mut files = Vec::new();
    collect_files_recursive(src_root, &mut files)?;
    let mut copied = 0usize;
    for src in files {
        if png_only {
            let is_png = src
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"));
            if !is_png {
                continue;
            }
        }
        let Ok(rel) = src.strip_prefix(src_root) else {
            continue;
        };
        let dst = dst_root.join(rel);
        if dst.exists() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&src, &dst)?;
        copied += 1;
    }
    Ok(copied)
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), std::io::Error> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out)?;
        } else if path.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn path_to_forward_slashes(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use tc_core::project::{
        Anchor, AudioRole, AudioTrack, BackgroundMode, Layer, MapBackground, OrientationMode,
    };
    use zip::ZipArchive;

    #[test]
    fn export_colab_bundle_packs_clean_layout_and_rewrites_linux_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let img_a = root.join("dir_a").join("my ship!.png");
        let img_b = root.join("dir_b").join("my ship!.png");
        let audio = root.join("voiceover 01.wav");
        let bg_def = root.join("space bg.png");
        let bg_scene = root.join("scene bg.jpg");
        let wm = root.join("channel logo.png");
        let missing = root.join("does_not_exist.png");
        fs::create_dir_all(img_a.parent().unwrap()).unwrap();
        fs::create_dir_all(img_b.parent().unwrap()).unwrap();
        fs::write(&img_a, b"PNG_A").unwrap();
        fs::write(&img_b, b"PNG_B").unwrap();
        fs::write(&audio, b"WAV_DATA").unwrap();
        fs::write(&bg_def, b"BG_DEF").unwrap();
        fs::write(&bg_scene, b"BG_SCENE").unwrap();
        fs::write(&wm, b"WM_DATA").unwrap();

        let tile_path = root
            .join("cache")
            .join("tiles")
            .join("osm_standard")
            .join("2")
            .join("3")
            .join("1.tile");
        fs::create_dir_all(tile_path.parent().unwrap()).unwrap();
        fs::write(&tile_path, b"TILE_BYTES").unwrap();

        let mut project = Project::default_portrait("Colab Bundle Test");
        project.settings.default_background = MapBackground {
            mode: BackgroundMode::Image,
            image_path: Some(bg_def.clone()),
            ..MapBackground::default()
        };
        project.settings.post_fx.watermark_path = Some(wm.clone());
        project.audio_tracks.push(AudioTrack {
            id: "a1".into(),
            name: "VO".into(),
            role: AudioRole::Voiceover,
            path: audio.clone(),
            start_s: 0.0,
            volume: 1.0,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
        });
        project.scenes[0].background = Some(MapBackground {
            mode: BackgroundMode::Image,
            image_path: Some(bg_scene.clone()),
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
        project.scenes[0].layers.push(Layer::new(
            "Ship A",
            4.0,
            LayerKind::Image {
                path: img_a.clone(),
                anchor,
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Ship B",
            4.0,
            LayerKind::Image {
                path: img_b.clone(),
                anchor,
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Ship A Reuse",
            4.0,
            LayerKind::Image {
                path: img_a.clone(),
                anchor,
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Missing Img",
            4.0,
            LayerKind::Image {
                path: missing.clone(),
                anchor,
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));

        let out_zip = root.join("out").join("bundle.zip");
        let report = export_colab_bundle(
            &project,
            &ColabBundleOptions {
                output_zip: out_zip.clone(),
                include_cached_tiles: true,
                cache_dir: root.join("cache"),
            },
        )
        .unwrap();

        assert_eq!(report.assets_bundled, 6);
        assert_eq!(report.missing_assets.len(), 1);
        assert_eq!(report.tiles_bundled, 1);
        assert!(report.zip_bytes > 0);

        let mut archive = ZipArchive::new(File::open(&out_zip).unwrap()).unwrap();
        let names: HashSet<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(names.contains("project.json"));
        assert!(
            !names.contains("terracraft_colab_render.ipynb"),
            "exported bundle must not include Colab notebook"
        );
        assert!(names.contains("cache/tiles/osm_standard/2/3/1.tile"));
        for name in &names {
            let allowed = name == "project.json"
                || name.starts_with("assets/")
                || name.starts_with("audio/")
                || name.starts_with("cache/");
            assert!(allowed, "unexpected zip entry: {name}");
        }

        let mut json_str = String::new();
        archive
            .by_name("project.json")
            .unwrap()
            .read_to_string(&mut json_str)
            .unwrap();
        let bundled: Project = serde_json::from_str(&json_str).unwrap();

        let assert_asset_rel = |p: &Path| {
            let s = p.to_string_lossy();
            assert!(s.starts_with("assets/"), "expected assets/ prefix, got {s}");
            assert!(!s.contains('\\'), "unexpected backslash in {s}");
            assert!(names.contains(s.as_ref()), "zip missing entry {s}");
        };
        let assert_audio_rel = |p: &Path| {
            let s = p.to_string_lossy();
            assert!(s.starts_with("audio/"), "expected audio/ prefix, got {s}");
            assert!(!s.contains('\\'), "unexpected backslash in {s}");
            assert!(names.contains(s.as_ref()), "zip missing entry {s}");
        };

        assert_asset_rel(
            bundled
                .settings
                .default_background
                .image_path
                .as_deref()
                .unwrap(),
        );
        assert_asset_rel(bundled.settings.post_fx.watermark_path.as_deref().unwrap());
        assert_audio_rel(&bundled.audio_tracks[0].path);
        assert_asset_rel(
            bundled.scenes[0]
                .background
                .as_ref()
                .unwrap()
                .image_path
                .as_deref()
                .unwrap(),
        );
        let img_a_rel = match &bundled.scenes[0].layers[0].kind {
            LayerKind::Image { path, .. } => path.clone(),
            _ => panic!("expected image"),
        };
        let img_b_rel = match &bundled.scenes[0].layers[1].kind {
            LayerKind::Image { path, .. } => path.clone(),
            _ => panic!("expected image"),
        };
        let img_a_reuse_rel = match &bundled.scenes[0].layers[2].kind {
            LayerKind::Image { path, .. } => path.clone(),
            _ => panic!("expected image"),
        };
        assert_asset_rel(&img_a_rel);
        assert_asset_rel(&img_b_rel);
        assert_ne!(img_a_rel, img_b_rel, "colliding basenames must be deduped");
        assert_eq!(img_a_rel, img_a_reuse_rel, "identical source must reuse asset");
        assert!(
            !json_str.contains("assets\\\\") && !json_str.contains("audio\\\\"),
            "bundled project.json must not contain escaped backslashes in relative paths"
        );
    }

    #[test]
    fn export_colab_bundle_rewrites_and_packs_polygon_callout_images_and_cached_flags() {
        use tc_core::project::{CalloutPreset, CalloutStyle, PolygonStyle};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        let poly_img = root.join("poly texture.png");
        let callout_img = root.join("card thumb.png");
        let overlay_img = root.join("overlay archive.png");
        let flag_id = root.join("cache").join("flags").join("id.png");
        fs::create_dir_all(flag_id.parent().unwrap()).unwrap();
        fs::write(&poly_img, b"POLY_IMG").unwrap();
        fs::write(&callout_img, b"CALLOUT_IMG").unwrap();
        fs::write(&overlay_img, b"OVERLAY_IMG").unwrap();
        fs::write(&flag_id, b"\x89PNG\r\n\x1a\nFLAG_ID").unwrap();

        let mut project = Project::default_portrait("VIS-04 Bundle");
        project.scenes[0].layers.push(Layer::new(
            "Poly",
            4.0,
            LayerKind::Polygon {
                rings: vec![vec![[100.0, 0.0], [105.0, 0.0], [105.0, 5.0], [100.0, 0.0]]],
                style: PolygonStyle {
                    fill_image_path: Some(poly_img),
                    flag_code: Some("ID".into()),
                    ..PolygonStyle::default()
                },
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Flag Card",
            4.0,
            LayerKind::Callout {
                title: "Indonesia".into(),
                subtitle: "1945".into(),
                anchor: Anchor {
                    lon: 106.8,
                    lat: -6.2,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                style: CalloutStyle {
                    preset: CalloutPreset::FlagCard,
                    image_path: Some(callout_img),
                    flag_code: Some("id".into()),
                    ..CalloutStyle::default()
                },
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Photo Overlay",
            4.0,
            LayerKind::Overlay2D {
                title: "Archival".into(),
                subtitle: "1945".into(),
                x_pct: 0.5,
                y_pct: 0.3,
                width_pct: 0.4,
                style: tc_core::project::Overlay2DStyle {
                    preset: tc_core::project::Overlay2DPreset::PhotoFrame,
                    image_path: Some(overlay_img),
                    flag_code: Some("id".into()),
                    ..tc_core::project::Overlay2DStyle::default()
                },
            },
        ));

        let out_zip = root.join("out").join("vis04.zip");
        let report = export_colab_bundle(
            &project,
            &ColabBundleOptions {
                output_zip: out_zip.clone(),
                include_cached_tiles: false,
                cache_dir: root.join("cache"),
            },
        )
        .unwrap();
        assert_eq!(report.assets_bundled, 3);
        assert!(report.missing_assets.is_empty());

        let mut archive = ZipArchive::new(File::open(&out_zip).unwrap()).unwrap();
        let names: HashSet<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert!(names.contains("cache/flags/id.png"));

        let mut json_str = String::new();
        archive
            .by_name("project.json")
            .unwrap()
            .read_to_string(&mut json_str)
            .unwrap();
        let bundled: Project = serde_json::from_str(&json_str).unwrap();
        match &bundled.scenes[0].layers[0].kind {
            LayerKind::Polygon { style, .. } => {
                let p = style.fill_image_path.as_deref().unwrap().to_string_lossy();
                assert!(p.starts_with("assets/"), "expected assets/ prefix, got {p}");
                assert!(names.contains(p.as_ref()));
            }
            _ => panic!("expected polygon"),
        }
        match &bundled.scenes[0].layers[1].kind {
            LayerKind::Callout { style, .. } => {
                let p = style.image_path.as_deref().unwrap().to_string_lossy();
                assert!(p.starts_with("assets/"), "expected assets/ prefix, got {p}");
                assert!(names.contains(p.as_ref()));
            }
            _ => panic!("expected callout"),
        }
        match &bundled.scenes[0].layers[2].kind {
            LayerKind::Overlay2D { style, .. } => {
                let p = style.image_path.as_deref().unwrap().to_string_lossy();
                assert!(p.starts_with("assets/"), "expected assets/ prefix, got {p}");
                assert!(names.contains(p.as_ref()));
            }
            _ => panic!("expected overlay2d"),
        }
    }

    #[test]
    fn extract_project_bundle_zip_root_and_cache_merge_without_overwrite() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let zip_path = root.join("sample.zip");
        let dest_dir = root.join("extracted");
        let target_cache = root.join("target_cache");

        // Seed existing cache files to verify they are NOT overwritten.
        let existing_flag = target_cache.join("flags").join("id.png");
        let existing_tile = target_cache
            .join("tiles")
            .join("osm_standard")
            .join("1")
            .join("0")
            .join("0.tile");
        fs::create_dir_all(existing_flag.parent().unwrap()).unwrap();
        fs::create_dir_all(existing_tile.parent().unwrap()).unwrap();
        fs::write(&existing_flag, b"EXISTING_FLAG").unwrap();
        fs::write(&existing_tile, b"EXISTING_TILE").unwrap();

        let project = Project::default_portrait("Root Zip Test");
        let mut zip = ZipWriter::new(File::create(&zip_path).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("project.json", opts).unwrap();
        zip.write_all(serde_json::to_string_pretty(&project).unwrap().as_bytes())
            .unwrap();
        zip.start_file("assets/ship.png", opts).unwrap();
        zip.write_all(b"SHIP").unwrap();
        zip.start_file("audio/vo.wav", opts).unwrap();
        zip.write_all(b"WAV").unwrap();
        zip.start_file("cache/flags/id.png", opts).unwrap();
        zip.write_all(b"OLDER_FLAG").unwrap();
        zip.start_file("cache/flags/jp.png", opts).unwrap();
        zip.write_all(b"JP_FLAG").unwrap();
        zip.start_file("cache/tiles/osm_standard/1/0/0.tile", opts)
            .unwrap();
        zip.write_all(b"OLDER_TILE").unwrap();
        zip.start_file("cache/tiles/osm_standard/1/0/1.tile", opts)
            .unwrap();
        zip.write_all(b"NEW_TILE").unwrap();
        zip.finish().unwrap();

        let extracted = extract_project_bundle_zip(&zip_path, &dest_dir, Some(&target_cache))
            .unwrap();
        assert_eq!(extracted.project_json_path, dest_dir.join("project.json"));
        assert_eq!(extracted.base_dir, dest_dir);
        assert_eq!(extracted.flags_copied, 1);
        assert_eq!(extracted.tiles_copied, 1);
        assert!(dest_dir.join("assets/ship.png").is_file());
        assert!(dest_dir.join("audio/vo.wav").is_file());
        assert_eq!(fs::read(&existing_flag).unwrap(), b"EXISTING_FLAG");
        assert_eq!(fs::read(&existing_tile).unwrap(), b"EXISTING_TILE");
        assert_eq!(
            fs::read(target_cache.join("flags/jp.png")).unwrap(),
            b"JP_FLAG"
        );
        assert_eq!(
            fs::read(target_cache.join("tiles/osm_standard/1/0/1.tile")).unwrap(),
            b"NEW_TILE"
        );
    }

    #[test]
    fn extract_project_bundle_zip_supports_single_wrapper_folder_and_fallback_json() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let zip_path = root.join("wrapped.zip");
        let dest_dir = root.join("extracted");

        let project = Project::default_portrait("Wrapped Zip");
        let mut zip = ZipWriter::new(File::create(&zip_path).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("my_bundle/demo.terracraft.json", opts)
            .unwrap();
        zip.write_all(serde_json::to_string_pretty(&project).unwrap().as_bytes())
            .unwrap();
        zip.start_file("my_bundle/assets/logo.png", opts).unwrap();
        zip.write_all(b"LOGO").unwrap();
        zip.start_file("my_bundle/cache/flags/us.png", opts)
            .unwrap();
        zip.write_all(b"US_FLAG").unwrap();
        zip.finish().unwrap();

        let target_cache = root.join("cache");
        let extracted = extract_project_bundle_zip(&zip_path, &dest_dir, Some(&target_cache))
            .unwrap();
        assert_eq!(extracted.base_dir, dest_dir.join("my_bundle"));
        assert_eq!(
            extracted.project_json_path,
            dest_dir.join("my_bundle").join("demo.terracraft.json")
        );
        assert_eq!(extracted.flags_copied, 1);
        assert!(target_cache.join("flags/us.png").is_file());
    }

    #[test]
    fn extract_project_bundle_zip_rejects_zip_slip_and_invalid_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();

        // Zip-slip entry must fail and never write outside dest_dir.
        let slip_zip = root.join("slip.zip");
        let slip_dest = root.join("slip_dest");
        let mut zip = ZipWriter::new(File::create(&slip_zip).unwrap());
        let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("../escaped.txt", opts).unwrap();
        zip.write_all(b"BAD").unwrap();
        zip.start_file("project.json", opts).unwrap();
        zip.write_all(b"{}").unwrap();
        zip.finish().unwrap();

        assert!(extract_project_bundle_zip(&slip_zip, &slip_dest, None).is_err());
        assert!(!root.join("escaped.txt").exists());

        // Archive without any project JSON must return InvalidBundle error.
        let empty_zip = root.join("no_json.zip");
        let mut zip = ZipWriter::new(File::create(&empty_zip).unwrap());
        zip.start_file("readme.txt", opts).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.finish().unwrap();
        assert!(matches!(
            extract_project_bundle_zip(&empty_zip, &root.join("empty_dest"), None),
            Err(ExportError::InvalidBundle(_))
        ));

        // Corrupt non-zip file must return an error.
        let corrupt = root.join("corrupt.zip");
        fs::write(&corrupt, b"not a zip").unwrap();
        assert!(extract_project_bundle_zip(&corrupt, &root.join("corrupt_dest"), None).is_err());
    }
}
