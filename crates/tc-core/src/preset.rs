use crate::project::{
    BackgroundMode, MapBackground, MapStyle, PostFxSettings, Project, SubtitleStyle,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StylePreset {
    pub name: String,
    pub basemap_id: String,
    pub default_background: MapBackground,
    pub map_style: MapStyle,
    pub post_fx: PostFxSettings,
    pub subtitle_style: SubtitleStyle,
}

impl StylePreset {
    pub fn from_project(name: impl Into<String>, project: &Project) -> Self {
        Self {
            name: name.into().trim().to_string(),
            basemap_id: project.settings.basemap_id.clone(),
            default_background: project.settings.default_background.clone(),
            map_style: project.settings.map_style.clone(),
            post_fx: project.settings.post_fx.clone(),
            subtitle_style: project.subtitle_style.clone(),
        }
    }

    pub fn apply_to(&self, project: &mut Project) {
        project.settings.basemap_id = self.basemap_id.clone();
        project.settings.default_background = self.default_background.clone();
        project.settings.map_style = self.map_style.clone();
        project.settings.post_fx = self.post_fx.clone();
        project.subtitle_style = self.subtitle_style.clone();
    }
}

pub fn builtin_style_presets() -> Vec<StylePreset> {
    vec![
        StylePreset {
            name: "History Dark Gold".into(),
            basemap_id: "esri_world_imagery".into(),
            default_background: MapBackground {
                mode: BackgroundMode::Gradient,
                color_top: [16, 22, 32, 255],
                color_bottom: [7, 10, 16, 255],
                image_path: None,
                edge_fade: 0.04,
            },
            map_style: MapStyle {
                brightness: -0.06,
                contrast: 1.16,
                saturation: 0.72,
                sepia: 0.0,
                tint_color: [24, 42, 64, 255],
                tint_strength: 0.14,
                paper_grain: 0.0,
            },
            post_fx: PostFxSettings {
                vignette: 0.28,
                ..PostFxSettings::default()
            },
            subtitle_style: SubtitleStyle {
                enabled: true,
                font_family: crate::project::FontFamily::Sans,
                font_size: 28.0,
                color: [248, 244, 234, 255],
                stroke_color: [10, 12, 16, 235],
                stroke_width: 2.5,
                bg_color: [16, 20, 28, 200],
                bg_pill: true,
                bottom_margin_pct: 0.14,
            },
        },
        StylePreset {
            name: "Vintage Parchment".into(),
            basemap_id: "carto_light".into(),
            default_background: MapBackground {
                mode: BackgroundMode::Gradient,
                color_top: [232, 219, 190, 255],
                color_bottom: [198, 178, 140, 255],
                image_path: None,
                edge_fade: 0.04,
            },
            map_style: MapStyle {
                brightness: 0.05,
                contrast: 1.08,
                saturation: 0.35,
                sepia: 0.72,
                tint_color: [224, 196, 146, 255],
                tint_strength: 0.22,
                paper_grain: 0.10,
            },
            post_fx: PostFxSettings {
                vignette: 0.35,
                film_grain: 0.04,
                ..PostFxSettings::default()
            },
            subtitle_style: SubtitleStyle {
                enabled: true,
                font_family: crate::project::FontFamily::Sans,
                font_size: 28.0,
                color: [250, 240, 215, 255],
                stroke_color: [44, 30, 18, 235],
                stroke_width: 2.5,
                bg_color: [48, 34, 20, 200],
                bg_pill: true,
                bottom_margin_pct: 0.14,
            },
        },
        StylePreset {
            name: "Editorial High-Contrast".into(),
            basemap_id: "carto_dark".into(),
            default_background: MapBackground {
                mode: BackgroundMode::Solid,
                color_top: [10, 16, 28, 255],
                color_bottom: [10, 16, 28, 255],
                image_path: None,
                edge_fade: 0.035,
            },
            map_style: MapStyle {
                brightness: -0.04,
                contrast: 1.25,
                saturation: 0.0,
                sepia: 0.0,
                tint_color: [229, 160, 77, 255],
                tint_strength: 0.0,
                paper_grain: 0.04,
            },
            post_fx: PostFxSettings::default(),
            subtitle_style: SubtitleStyle {
                enabled: true,
                font_family: crate::project::FontFamily::Sans,
                font_size: 28.0,
                color: [255, 255, 255, 255],
                stroke_color: [0, 0, 0, 245],
                stroke_width: 3.0,
                bg_color: [8, 12, 20, 215],
                bg_pill: true,
                bottom_margin_pct: 0.14,
            },
        },
    ]
}

pub fn sanitize_preset_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut last_sep = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if ch == '_' {
            if !out.is_empty() && !last_sep {
                out.push('_');
                last_sep = true;
            }
        } else if !out.is_empty() && !last_sep {
            out.push('-');
            last_sep = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        "preset".into()
    } else {
        trimmed.to_string()
    }
}

pub fn save_preset_to_dir(dir: &Path, preset: &StylePreset) -> io::Result<PathBuf> {
    let trimmed_name = preset.name.trim();
    if trimmed_name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Preset name cannot be empty",
        ));
    }
    fs::create_dir_all(dir)?;
    let normalized = StylePreset {
        name: trimmed_name.to_string(),
        ..preset.clone()
    };
    let path = dir.join(format!(
        "{}.preset.json",
        sanitize_preset_filename(trimmed_name)
    ));
    let tmp_path = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&normalized)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    {
        let mut file = File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    if path.exists() {
        let _ = fs::remove_file(&path);
    }
    fs::rename(&tmp_path, &path)?;
    Ok(path)
}

pub fn load_presets_from_dir(dir: &Path) -> Vec<StylePreset> {
    let mut presets = builtin_style_presets();
    let Ok(entries) = fs::read_dir(dir) else {
        return presets;
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".preset.json"))
        })
        .collect();
    files.sort();

    for path in files {
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(preset) = serde_json::from_slice::<StylePreset>(&bytes) else {
            continue;
        };
        let name = preset.name.trim();
        if name.is_empty() {
            continue;
        }
        let normalized = StylePreset {
            name: name.to_string(),
            ..preset
        };
        if let Some(existing) = presets.iter_mut().find(|p| p.name == normalized.name) {
            *existing = normalized;
        } else {
            presets.push(normalized);
        }
    }
    presets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{
        Anchor, AudioRole, AudioTrack, CameraKeyframe, EasingKind, Layer, LayerKind,
        OrientationMode,
    };

    #[test]
    fn builtin_style_presets_returns_three_curated_non_empty_presets() {
        let presets = builtin_style_presets();
        assert_eq!(presets.len(), 3);
        assert_eq!(presets[0].name, "History Dark Gold");
        assert_eq!(presets[0].basemap_id, "esri_world_imagery");
        assert_eq!(presets[0].default_background.mode, BackgroundMode::Gradient);
        assert!((presets[0].post_fx.vignette - 0.28).abs() < 1e-6);
        assert!(presets[0].subtitle_style.bg_pill);

        assert_eq!(presets[1].name, "Vintage Parchment");
        assert_eq!(presets[1].basemap_id, "carto_light");
        assert!(presets[1].map_style.sepia > 0.5);
        assert!(presets[1].map_style.paper_grain > 0.0);
        assert!((presets[1].post_fx.vignette - 0.35).abs() < 1e-6);

        assert_eq!(presets[2].name, "Editorial High-Contrast");
        assert_eq!(presets[2].basemap_id, "carto_dark");
        assert_eq!(presets[2].default_background.mode, BackgroundMode::Solid);
        assert!((presets[2].map_style.saturation).abs() < 1e-6);
        assert_eq!(presets[2].subtitle_style.color, [255, 255, 255, 255]);
    }

    #[test]
    fn style_preset_round_trips_through_disk_and_overrides_or_extends_builtins() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("presets");

        let mut proj = Project::default_portrait("Channel Look");
        proj.settings.basemap_id = "osm_standard".into();
        proj.settings.default_background = MapBackground {
            mode: BackgroundMode::Gradient,
            color_top: [12, 24, 36, 255],
            color_bottom: [4, 8, 14, 255],
            image_path: None,
            edge_fade: 0.06,
        };
        proj.settings.map_style = MapStyle {
            brightness: -0.05,
            contrast: 1.2,
            saturation: 0.8,
            sepia: 0.15,
            tint_color: [200, 160, 100, 255],
            tint_strength: 0.12,
            paper_grain: 0.03,
        };
        proj.settings.post_fx.vignette = 0.42;
        proj.settings.post_fx.film_grain = 0.07;
        proj.subtitle_style.font_size = 34.0;
        proj.subtitle_style.bg_pill = false;

        let custom = StylePreset::from_project("My Channel / Gold!", &proj);
        let saved_path = save_preset_to_dir(&dir, &custom).unwrap();
        assert!(saved_path.exists());
        assert!(saved_path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(".preset.json"));

        // Override an existing built-in preset by name.
        let mut override_builtin = builtin_style_presets()[0].clone();
        override_builtin.post_fx.vignette = 0.55;
        save_preset_to_dir(&dir, &override_builtin).unwrap();

        let loaded = load_presets_from_dir(&dir);
        assert_eq!(loaded.len(), 4);
        assert_eq!(loaded[0].name, "History Dark Gold");
        assert!((loaded[0].post_fx.vignette - 0.55).abs() < 1e-6);
        let loaded_custom = loaded
            .iter()
            .find(|p| p.name == "My Channel / Gold!")
            .expect("custom preset loaded");
        assert_eq!(loaded_custom, &custom);
    }

    #[test]
    fn style_preset_apply_to_updates_only_visual_settings() {
        let mut project = Project::default_landscape("Content Guard");
        project.scenes[0].layers.push(Layer::new(
            "Jakarta Pin",
            8.0,
            LayerKind::Pin {
                label: "Jakarta".into(),
                anchor: Anchor {
                    lon: 106.8456,
                    lat: -6.2088,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: Some(6.0),
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                color: [255, 118, 128, 255],
                radius_px: 10.0,
                marker_style: crate::project::PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: crate::project::default_pulse_period_s(),
                pulse_max_radius_px: crate::project::default_pulse_max_radius(),
                pulse_rings: crate::project::default_pulse_rings(),
            },
        ));
        project.scenes[0].camera_keyframes.push(CameraKeyframe {
            t: 9.0,
            lon: 110.0,
            lat: -7.0,
            zoom: 7.0,
            pitch: 20.0,
            bearing: 10.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        });
        project.audio_tracks.push(AudioTrack {
            id: "a1".into(),
            name: "VO".into(),
            role: AudioRole::Voiceover,
            path: PathBuf::from("vo.wav"),
            start_s: 0.5,
            volume: 0.9,
            fade_in_s: 0.1,
            fade_out_s: 0.2,
        });
        project
            .subtitles
            .push(crate::project::SubtitleCue::new(0.0, 2.0, "Hello map"));

        let orig_scenes = project.scenes.clone();
        let orig_audio = project.audio_tracks.clone();
        let orig_subs = project.subtitles.clone();

        let preset = builtin_style_presets()[1].clone(); // Vintage Parchment
        preset.apply_to(&mut project);

        assert_eq!(project.settings.basemap_id, preset.basemap_id);
        assert_eq!(project.settings.default_background, preset.default_background);
        assert_eq!(project.settings.map_style, preset.map_style);
        assert_eq!(project.settings.post_fx, preset.post_fx);
        assert_eq!(project.subtitle_style, preset.subtitle_style);

        // Non-visual project content must be completely untouched.
        assert_eq!(project.scenes, orig_scenes);
        assert_eq!(project.audio_tracks, orig_audio);
        assert_eq!(project.subtitles, orig_subs);
    }

    #[test]
    fn sanitize_preset_filename_strips_special_chars_and_rejects_empty() {
        assert_eq!(
            sanitize_preset_filename("My Channel / Gold! #1"),
            "my-channel-gold-1"
        );
        assert_eq!(sanitize_preset_filename("   ___   "), "preset");
        let tmp = tempfile::tempdir().unwrap();
        let p = StylePreset::from_project("   ", &Project::default_portrait("Empty"));
        assert!(save_preset_to_dir(tmp.path(), &p).is_err());
    }
}
