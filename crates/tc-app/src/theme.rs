use eframe::egui::{self, Color32, CornerRadius, Stroke};
use tc_anim::camera::CameraState;
use tc_geo::search::SearchResult;

pub const PANEL_FILL: Color32 = Color32::from_rgb(20, 24, 31); // #14181f
pub const SURROUND_FILL: Color32 = Color32::from_rgb(15, 18, 23); // #0f1217
pub const SURFACE_ELEVATED: Color32 = Color32::from_rgb(26, 31, 40); // #1a1f28
pub const CARD_FILL: Color32 = Color32::from_rgb(25, 30, 39); // #191e27
pub const CARD_HEADER_FILL: Color32 = Color32::from_rgb(30, 36, 47); // #1e242f
pub const SURFACE_INPUT: Color32 = Color32::from_rgb(17, 21, 28); // #11151c
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(43, 50, 63); // #2b323f
pub const BORDER_HOVER: Color32 = Color32::from_rgb(88, 100, 120); // #586478
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(230, 234, 240); // #e6eaf0
pub const TEXT_MUTED: Color32 = Color32::from_rgb(154, 165, 181); // #9aa5b5
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(229, 160, 77); // #e5a04d
pub const ACCENT_DARK_TEXT: Color32 = Color32::from_rgb(18, 21, 26); // #12151a
pub const TAG_CATEGORY: Color32 = Color32::from_rgb(125, 200, 245); // #7dc8f5
pub const ROUNDING: u8 = 4;

pub fn accent_amber_soft() -> Color32 {
    Color32::from_rgba_unmultiplied(229, 160, 77, 36)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropertiesMode {
    Camera,
    Layer(usize),
    Audio(usize),
    Subtitle(usize),
}

pub fn build_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    let radius = CornerRadius::same(ROUNDING);

    visuals.panel_fill = PANEL_FILL;
    visuals.window_fill = SURFACE_ELEVATED;
    visuals.extreme_bg_color = SURROUND_FILL;
    visuals.faint_bg_color = Color32::from_rgb(24, 29, 37);
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.window_corner_radius = radius;
    visuals.menu_corner_radius = radius;

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(229, 160, 77, 52);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_AMBER);

    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_fill = PANEL_FILL;
    widgets.noninteractive.weak_bg_fill = PANEL_FILL;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    widgets.noninteractive.corner_radius = radius;

    widgets.inactive.bg_fill = SURFACE_INPUT;
    widgets.inactive.weak_bg_fill = Color32::from_rgb(28, 33, 43);
    widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    widgets.inactive.corner_radius = radius;

    widgets.hovered.bg_fill = Color32::from_rgb(36, 43, 55);
    widgets.hovered.weak_bg_fill = Color32::from_rgb(36, 43, 55);
    widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_HOVER);
    widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    widgets.hovered.corner_radius = radius;

    widgets.active.bg_fill = Color32::from_rgb(44, 52, 66);
    widgets.active.weak_bg_fill = Color32::from_rgb(44, 52, 66);
    widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_AMBER);
    widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    widgets.active.corner_radius = radius;

    widgets.open.bg_fill = Color32::from_rgb(34, 40, 52);
    widgets.open.weak_bg_fill = Color32::from_rgb(34, 40, 52);
    widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_AMBER);
    widgets.open.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    widgets.open.corner_radius = radius;

    visuals
}

pub fn primary_cta_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(
        egui::RichText::new(label.to_string())
            .color(ACCENT_DARK_TEXT)
            .strong(),
    )
    .fill(ACCENT_AMBER)
    .stroke(Stroke::new(1.0_f32, ACCENT_AMBER))
    .corner_radius(CornerRadius::same(ROUNDING))
}

pub fn camera_with_reset_view(mut cam: CameraState) -> CameraState {
    cam.pitch = 0.0;
    cam.bearing = 0.0;
    cam.roll = 0.0;
    cam
}

pub fn active_properties_mode(
    selected_layer_idx: Option<usize>,
    layer_count: usize,
    selected_audio_idx: Option<usize>,
    audio_count: usize,
    selected_subtitle_idx: Option<usize>,
    subtitle_count: usize,
) -> PropertiesMode {
    if let Some(idx) = selected_layer_idx {
        if idx < layer_count {
            return PropertiesMode::Layer(idx);
        }
    }
    if let Some(idx) = selected_audio_idx {
        if idx < audio_count {
            return PropertiesMode::Audio(idx);
        }
    }
    if let Some(idx) = selected_subtitle_idx {
        if idx < subtitle_count {
            return PropertiesMode::Subtitle(idx);
        }
    }
    PropertiesMode::Camera
}

pub fn aspect_fps_label(width: u32, height: u32, fps: u32) -> String {
    if width == 0 || height == 0 {
        return format!("{fps} fps");
    }
    let g = gcd(width, height);
    format!("{}:{} · {fps} fps", width / g, height / g)
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub fn filter_and_rank_search_results(
    results: &[SearchResult],
    query: &str,
    max_rows: usize,
) -> Vec<SearchResult> {
    let mut ranked = results.to_vec();
    ranked.sort_by_key(|r| match r.category.as_str() {
        "country" => 0,
        "sea" | "ocean" | "strait" | "bay" => 1,
        "island" | "archipelago" | "state" | "region" | "province" => 2,
        "administrative" | "city" => 3,
        "town" | "village" | "county" => 4,
        _ => 5,
    });

    let mut deduped: Vec<SearchResult> = Vec::with_capacity(ranked.len());
    for item in ranked {
        let exists = deduped
            .iter()
            .any(|existing| existing.display_name == item.display_name && existing.category == item.category);
        if !exists {
            deduped.push(item);
        }
    }

    let q_low = query.trim().to_ascii_lowercase();
    let has_exact_country = !q_low.is_empty()
        && deduped.iter().any(|r| {
            r.category == "country" && r.display_name.to_ascii_lowercase().starts_with(&q_low)
        });
    if has_exact_country {
        deduped.retain(|r| {
            matches!(
                r.category.as_str(),
                "country" | "sea" | "ocean" | "strait" | "island" | "state" | "province"
            )
        });
    }

    deduped.truncate(max_rows);
    deduped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_result(name: &str, category: &str) -> SearchResult {
        SearchResult {
            display_name: name.to_string(),
            lon: 115.0,
            lat: -2.0,
            bbox: None,
            category: category.to_string(),
            osm_id: None,
        }
    }

    #[test]
    fn reset_view_zeroes_angles_and_keeps_position() {
        let cam = CameraState {
            lon: 118.5,
            lat: -2.4,
            zoom: 6.2,
            pitch: 42.0,
            bearing: 135.0,
            roll: -18.0,
            fov: 50.0,
        };
        let reset = camera_with_reset_view(cam);
        assert_eq!(reset.pitch, 0.0);
        assert_eq!(reset.bearing, 0.0);
        assert_eq!(reset.roll, 0.0);
        assert_eq!(reset.lon, 118.5);
        assert_eq!(reset.lat, -2.4);
        assert_eq!(reset.zoom, 6.2);
        assert_eq!(reset.fov, 50.0);
    }

    #[test]
    fn properties_mode_falls_back_to_camera_when_none_or_out_of_bounds() {
        assert_eq!(active_properties_mode(None, 3, None, 2, None, 2), PropertiesMode::Camera);
        assert_eq!(active_properties_mode(Some(1), 3, None, 2, None, 2), PropertiesMode::Layer(1));
        assert_eq!(active_properties_mode(Some(3), 3, None, 2, None, 2), PropertiesMode::Camera);
        assert_eq!(active_properties_mode(Some(0), 0, None, 0, None, 0), PropertiesMode::Camera);
        assert_eq!(active_properties_mode(None, 3, Some(1), 2, None, 2), PropertiesMode::Audio(1));
        assert_eq!(active_properties_mode(None, 3, Some(2), 2, None, 2), PropertiesMode::Camera);
        assert_eq!(active_properties_mode(Some(0), 3, Some(1), 2, None, 2), PropertiesMode::Layer(0));
        assert_eq!(active_properties_mode(Some(5), 3, Some(0), 2, None, 2), PropertiesMode::Audio(0));
        assert_eq!(active_properties_mode(None, 3, None, 2, Some(1), 2), PropertiesMode::Subtitle(1));
        assert_eq!(active_properties_mode(None, 3, None, 2, Some(2), 2), PropertiesMode::Camera);
        assert_eq!(active_properties_mode(None, 3, Some(0), 2, Some(0), 2), PropertiesMode::Audio(0));
    }

    #[test]
    fn aspect_fps_label_formats_standard_and_custom_ratios() {
        assert_eq!(aspect_fps_label(1080, 1920, 30), "9:16 · 30 fps");
        assert_eq!(aspect_fps_label(1920, 1080, 30), "16:9 · 30 fps");
        assert_eq!(aspect_fps_label(1080, 1080, 60), "1:1 · 60 fps");
    }

    #[test]
    fn truncate_chars_preserves_short_and_ellipsizes_long_strings() {
        assert_eq!(truncate_chars("Ready", 10), "Ready");
        assert_eq!(truncate_chars("Exporting video file", 9), "Exporting…");
        assert_eq!(truncate_chars("", 5), "");
    }

    #[test]
    fn filter_search_results_dedups_prioritizes_and_hides_towns_on_exact_country() {
        let raw = vec![
            mk_result("Indonesia Village", "village"),
            mk_result("Indonesia", "country"),
            mk_result("Indonesia", "country"),
            mk_result("Java Sea", "sea"),
            mk_result("Jakarta", "city"),
            mk_result("Borneo", "island"),
            mk_result("Sumatra", "island"),
            mk_result("Sulawesi", "island"),
            mk_result("Bali", "island"),
        ];
        let out = filter_and_rank_search_results(&raw, "indonesia", 5);
        assert_eq!(out.len(), 5);
        assert_eq!(out[0].display_name, "Indonesia");
        assert_eq!(out[0].category, "country");
        assert_eq!(out[1].display_name, "Java Sea");
        assert!(out.iter().all(|r| r.category != "village" && r.category != "city"));
    }

    #[test]
    fn visuals_apply_cartographic_palette_and_rounding() {
        let v = build_visuals();
        assert_eq!(v.panel_fill, PANEL_FILL);
        assert_eq!(v.extreme_bg_color, SURROUND_FILL);
        assert_eq!(v.override_text_color, Some(TEXT_PRIMARY));
        assert_eq!(v.selection.stroke.color, ACCENT_AMBER);
        assert_eq!(v.widgets.inactive.corner_radius, CornerRadius::same(ROUNDING));
    }
}
