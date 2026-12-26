use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

pub const CURRENT_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub schema_version: u32,
    pub meta: ProjectMeta,
    pub settings: ProjectSettings,
    pub scenes: Vec<Scene>,
    #[serde(default)]
    pub audio_tracks: Vec<AudioTrack>,
    #[serde(default)]
    pub subtitles: Vec<SubtitleCue>,
    #[serde(default)]
    pub subtitle_style: SubtitleStyle,
}

impl Project {
    pub fn default_portrait(title: impl Into<String>) -> Self {
        Self::new(title, AspectRatio::Portrait9x16, 30)
    }

    pub fn default_landscape(title: impl Into<String>) -> Self {
        Self::new(title, AspectRatio::Landscape16x9, 30)
    }

    pub fn blank_portrait(title: impl Into<String>) -> Self {
        let mut p = Self::new(title, AspectRatio::Portrait9x16, 30);
        p.scenes = vec![Scene::blank("Scene 1")];
        p
    }

    pub fn blank_landscape(title: impl Into<String>) -> Self {
        let mut p = Self::new(title, AspectRatio::Landscape16x9, 30);
        p.scenes = vec![Scene::blank("Scene 1")];
        p
    }

    pub fn new(title: impl Into<String>, aspect: AspectRatio, fps: u32) -> Self {
        let (width, height) = aspect.dimensions();
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            meta: ProjectMeta {
                title: title.into(),
                aspect,
                width,
                height,
                fps,
            },
            settings: ProjectSettings::default(),
            scenes: vec![Scene::default_indonesia("Scene 1")],
            audio_tracks: Vec::new(),
            subtitles: Vec::new(),
            subtitle_style: SubtitleStyle::default(),
        }
    }

    pub fn total_duration_s(&self) -> f64 {
        self.scenes.iter().map(|s| s.duration_s.max(0.0)).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AspectRatio {
    #[serde(rename = "9:16")]
    Portrait9x16,
    #[serde(rename = "16:9")]
    Landscape16x9,
}

impl AspectRatio {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            AspectRatio::Portrait9x16 => (1080, 1920),
            AspectRatio::Landscape16x9 => (1920, 1080),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectMeta {
    pub title: String,
    pub aspect: AspectRatio,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundMode {
    #[default]
    Solid,
    Gradient,
    Image,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapBackground {
    #[serde(default)]
    pub mode: BackgroundMode,
    #[serde(default = "default_bg_top")]
    pub color_top: [u8; 4],
    #[serde(default = "default_bg_bottom")]
    pub color_bottom: [u8; 4],
    #[serde(default)]
    pub image_path: Option<PathBuf>,
    #[serde(default = "default_edge_fade")]
    pub edge_fade: f32,
}

fn default_bg_top() -> [u8; 4] {
    [20, 42, 68, 255]
}

fn default_bg_bottom() -> [u8; 4] {
    [9, 16, 28, 255]
}

fn default_edge_fade() -> f32 {
    0.035
}

impl Default for MapBackground {
    fn default() -> Self {
        Self {
            mode: BackgroundMode::Solid,
            color_top: default_bg_top(),
            color_bottom: default_bg_bottom(),
            image_path: None,
            edge_fade: default_edge_fade(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapStyle {
    #[serde(default)]
    pub brightness: f32,
    #[serde(default = "default_one_f32")]
    pub contrast: f32,
    #[serde(default = "default_one_f32")]
    pub saturation: f32,
    #[serde(default)]
    pub sepia: f32,
    #[serde(default = "default_tint_color")]
    pub tint_color: [u8; 4],
    #[serde(default)]
    pub tint_strength: f32,
    #[serde(default)]
    pub paper_grain: f32,
}

fn default_one_f32() -> f32 {
    1.0
}

fn default_tint_color() -> [u8; 4] {
    [229, 160, 77, 255]
}

impl Default for MapStyle {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            sepia: 0.0,
            tint_color: default_tint_color(),
            tint_strength: 0.0,
            paper_grain: 0.0,
        }
    }
}

impl MapStyle {
    pub fn is_identity(&self) -> bool {
        self.brightness.abs() < 1e-4
            && (self.contrast - 1.0).abs() < 1e-4
            && (self.saturation - 1.0).abs() < 1e-4
            && self.sepia.abs() < 1e-4
            && self.tint_strength.abs() < 1e-4
            && self.paper_grain.abs() < 1e-4
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkCorner {
    TopLeft,
    #[default]
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PostFxSettings {
    #[serde(default)]
    pub vignette: f32,
    #[serde(default)]
    pub film_grain: f32,
    #[serde(default)]
    pub motion_blur_enabled: bool,
    #[serde(default = "default_mb_samples")]
    pub motion_blur_samples: u8,
    #[serde(default = "default_shutter_angle")]
    pub shutter_angle_deg: f32,
    #[serde(default)]
    pub watermark_path: Option<PathBuf>,
    #[serde(default)]
    pub watermark_corner: WatermarkCorner,
    #[serde(default = "default_watermark_scale")]
    pub watermark_scale: f32,
    #[serde(default = "default_watermark_opacity")]
    pub watermark_opacity: f32,
    #[serde(default)]
    pub depth_haze: f32,
    #[serde(default = "default_depth_haze_color")]
    pub depth_haze_color: [u8; 4],
}

fn default_mb_samples() -> u8 {
    4
}

fn default_shutter_angle() -> f32 {
    180.0
}

fn default_watermark_scale() -> f32 {
    0.12
}

fn default_watermark_opacity() -> f32 {
    0.85
}

fn default_depth_haze_color() -> [u8; 4] {
    [180, 205, 235, 255]
}

impl Default for PostFxSettings {
    fn default() -> Self {
        Self {
            vignette: 0.0,
            film_grain: 0.0,
            motion_blur_enabled: false,
            motion_blur_samples: default_mb_samples(),
            shutter_angle_deg: default_shutter_angle(),
            watermark_path: None,
            watermark_corner: WatermarkCorner::default(),
            watermark_scale: default_watermark_scale(),
            watermark_opacity: default_watermark_opacity(),
            depth_haze: 0.0,
            depth_haze_color: default_depth_haze_color(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionMode {
    #[default]
    Mercator,
    Globe,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GlobeAtmosphere {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_atmosphere_color")]
    pub color: [u8; 4],
    #[serde(default = "default_atmosphere_intensity")]
    pub intensity: f32,
}

fn default_atmosphere_color() -> [u8; 4] {
    [95, 165, 255, 255]
}

fn default_atmosphere_intensity() -> f32 {
    0.65
}

impl Default for GlobeAtmosphere {
    fn default() -> Self {
        Self {
            enabled: true,
            color: default_atmosphere_color(),
            intensity: default_atmosphere_intensity(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TerrainSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub relief_3d: bool,
    #[serde(default = "default_terrain_exaggeration")]
    pub exaggeration: f32,
    #[serde(default = "default_hillshade_strength")]
    pub hillshade_strength: f32,
    #[serde(default = "default_sun_azimuth")]
    pub sun_azimuth_deg: f32,
    #[serde(default = "default_sun_altitude")]
    pub sun_altitude_deg: f32,
}

fn default_terrain_exaggeration() -> f32 {
    1.8
}

fn default_hillshade_strength() -> f32 {
    0.55
}

fn default_sun_azimuth() -> f32 {
    315.0
}

fn default_sun_altitude() -> f32 {
    35.0
}

impl Default for TerrainSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            relief_3d: true,
            exaggeration: default_terrain_exaggeration(),
            hillshade_strength: default_hillshade_strength(),
            sun_azimuth_deg: default_sun_azimuth(),
            sun_altitude_deg: default_sun_altitude(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GraticuleSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_graticule_step")]
    pub step_deg: f32,
    #[serde(default = "default_graticule_color")]
    pub color: [u8; 4],
    #[serde(default = "default_graticule_width")]
    pub width_px: f32,
}

pub fn default_graticule_step() -> f32 {
    15.0
}

pub fn default_graticule_color() -> [u8; 4] {
    [255, 255, 255, 48]
}

pub fn default_graticule_width() -> f32 {
    1.0
}

impl Default for GraticuleSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            step_deg: default_graticule_step(),
            color: default_graticule_color(),
            width_px: default_graticule_width(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectSettings {
    pub basemap_id: String,
    pub cache_limit_mb: u64,
    pub draft_preview: bool,
    #[serde(default)]
    pub default_background: MapBackground,
    #[serde(default)]
    pub map_style: MapStyle,
    #[serde(default)]
    pub post_fx: PostFxSettings,
    #[serde(default)]
    pub projection: ProjectionMode,
    #[serde(default)]
    pub globe_atmosphere: GlobeAtmosphere,
    #[serde(default)]
    pub terrain: TerrainSettings,
    #[serde(default)]
    pub graticule: GraticuleSettings,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            basemap_id: "esri_world_imagery".into(),
            cache_limit_mb: 2048,
            draft_preview: false,
            default_background: MapBackground::default(),
            map_style: MapStyle::default(),
            post_fx: PostFxSettings::default(),
            projection: ProjectionMode::default(),
            globe_atmosphere: GlobeAtmosphere::default(),
            terrain: TerrainSettings::default(),
            graticule: GraticuleSettings::default(),
        }
    }
}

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

fn default_true() -> bool {
    true
}

impl LayerGroup {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            visible: true,
            locked: false,
            collapsed: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraShakeEvent {
    pub t: f64,
    #[serde(default = "default_shake_duration")]
    pub duration_s: f64,
    #[serde(default = "default_shake_intensity")]
    pub intensity: f32,
}

pub fn default_shake_duration() -> f64 {
    0.35
}

pub fn default_shake_intensity() -> f32 {
    0.5
}

impl CameraShakeEvent {
    pub fn new(t: f64) -> Self {
        Self {
            t,
            duration_s: default_shake_duration(),
            intensity: default_shake_intensity(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraMotionFx {
    #[serde(default)]
    pub drift_amount: f32,
    #[serde(default = "default_drift_speed")]
    pub drift_speed: f32,
    #[serde(default)]
    pub shakes: Vec<CameraShakeEvent>,
}

pub fn default_drift_speed() -> f32 {
    0.35
}

impl Default for CameraMotionFx {
    fn default() -> Self {
        Self {
            drift_amount: 0.0,
            drift_speed: default_drift_speed(),
            shakes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub id: String,
    pub name: String,
    pub duration_s: f64,
    #[serde(default)]
    pub transition_out: SceneTransition,
    #[serde(default)]
    pub background: Option<MapBackground>,
    #[serde(default)]
    pub camera_keyframes: Vec<CameraKeyframe>,
    #[serde(default)]
    pub camera_follow_layer_id: Option<String>,
    #[serde(default)]
    pub camera_fx: CameraMotionFx,
    #[serde(default)]
    pub groups: Vec<LayerGroup>,
    #[serde(default)]
    pub layers: Vec<Layer>,
}

impl Scene {
    pub fn blank(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            duration_s: 10.0,
            transition_out: SceneTransition::default(),
            background: None,
            camera_keyframes: Vec::new(),
            camera_follow_layer_id: None,
            camera_fx: CameraMotionFx::default(),
            groups: Vec::new(),
            layers: Vec::new(),
        }
    }

    pub fn default_indonesia(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            duration_s: 10.0,
            transition_out: SceneTransition::default(),
            background: None,
            camera_keyframes: vec![
                CameraKeyframe {
                    t: 0.0,
                    lon: 114.5,
                    lat: 0.5,
                    zoom: 4.5,
                    pitch: 0.0,
                    bearing: 0.0,
                    roll: 0.0,
                    fov: 45.0,
                    ease: EasingKind::SmoothFlyTo,
                    projection: None,
                    projection_blend_s: default_projection_blend_s(),
                },
                CameraKeyframe {
                    t: 6.0,
                    lon: 114.5,
                    lat: 1.4,
                    zoom: 6.0,
                    pitch: 24.0,
                    bearing: -4.0,
                    roll: 0.0,
                    fov: 45.0,
                    ease: EasingKind::EaseInOut,
                    projection: None,
                    projection_blend_s: default_projection_blend_s(),
                },
            ],
            camera_follow_layer_id: None,
            camera_fx: CameraMotionFx::default(),
            groups: Vec::new(),
            layers: Vec::new(),
        }
    }

    pub fn effective_background<'a>(&'a self, settings: &'a ProjectSettings) -> &'a MapBackground {
        self.background
            .as_ref()
            .unwrap_or(&settings.default_background)
    }

    pub fn is_layer_effectively_visible(&self, layer: &Layer) -> bool {
        if !layer.visible {
            return false;
        }
        if let Some(ref gid) = layer.group_id {
            if let Some(group) = self.groups.iter().find(|g| &g.id == gid) {
                return group.visible;
            }
        }
        true
    }

    pub fn is_layer_effectively_locked(&self, layer: &Layer) -> bool {
        if layer.locked {
            return true;
        }
        if let Some(ref gid) = layer.group_id {
            if let Some(group) = self.groups.iter().find(|g| &g.id == gid) {
                return group.locked;
            }
        }
        false
    }

    pub fn would_create_parent_cycle(&self, child_id: &str, candidate_parent_id: &str) -> bool {
        if child_id == candidate_parent_id {
            return true;
        }
        let mut cursor = Some(candidate_parent_id);
        for _ in 0..16 {
            let Some(cur_id) = cursor else {
                return false;
            };
            if cur_id == child_id {
                return true;
            }
            cursor = self
                .layers
                .iter()
                .find(|l| l.id == cur_id)
                .and_then(|l| l.parent_id.as_deref());
        }
        false
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SceneTransition {
    Cut,
    Fade { duration_s: f64 },
}

impl Default for SceneTransition {
    fn default() -> Self {
        SceneTransition::Cut
    }
}

pub fn default_projection_blend_s() -> f64 {
    0.5
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CameraKeyframe {
    pub t: f64,
    pub lon: f64,
    pub lat: f64,
    pub zoom: f64,
    pub pitch: f64,
    pub bearing: f64,
    pub roll: f64,
    pub fov: f64,
    pub ease: EasingKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<ProjectionMode>,
    #[serde(default = "default_projection_blend_s")]
    pub projection_blend_s: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "params", rename_all = "snake_case")]
pub enum EasingKind {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    SmoothFlyTo,
    CubicBezier([f64; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrientationMode {
    FlatOnMap,
    Billboard,
    FollowPath,
    #[serde(rename = "standing_3d")]
    Standing3D,
}

impl Default for OrientationMode {
    fn default() -> Self {
        OrientationMode::Billboard
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub lon: f64,
    pub lat: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default)]
    pub orientation: OrientationMode,
    /// Camera zoom level at which this element has `1.0x` size when `scale_with_zoom` is enabled.
    #[serde(default)]
    pub ref_zoom: Option<f64>,
    /// When true, element shrinks/grows proportionally as camera zooms out/in (like a layer glued to the map in AE).
    #[serde(default)]
    pub scale_with_zoom: bool,
    /// When true, render a soft ground drop shadow on `z = 0`.
    #[serde(default)]
    pub show_shadow: bool,
    /// When true and `height > 0.5`, render a vertical elevation stem line down to `z = 0`.
    #[serde(default)]
    pub show_stem: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerKeyframe {
    pub t: f64,
    pub lon: f64,
    pub lat: f64,
    #[serde(default)]
    pub height: f64,
    #[serde(default = "default_scale")]
    pub scale: f32,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

fn default_scale() -> f32 {
    1.0
}

fn default_opacity() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EntranceAnim {
    #[default]
    None,
    Typewriter,
    SlideUp,
    SlideLeft,
    DropIn,
    WipeLeftToRight,
    WipeTopToBottom,
    TrackingExpand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum IdleAnim {
    #[default]
    None,
    PulseGlow,
    Float,
}

pub fn default_anim_in_s() -> f64 {
    0.6
}

pub fn default_idle_speed() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub name: String,
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    pub in_s: f64,
    pub out_s: f64,
    #[serde(default)]
    pub fade_in_s: f64,
    #[serde(default)]
    pub fade_out_s: f64,
    #[serde(default)]
    pub pop_in_s: f64,
    #[serde(default)]
    pub entrance_anim: EntranceAnim,
    #[serde(default = "default_anim_in_s")]
    pub anim_in_s: f64,
    #[serde(default)]
    pub idle_anim: IdleAnim,
    #[serde(default = "default_idle_speed")]
    pub idle_speed: f32,
    #[serde(default)]
    pub motion_blur: bool,
    #[serde(default)]
    pub keyframes: Vec<LayerKeyframe>,
    pub kind: LayerKind,
}

impl Layer {
    pub fn new(name: impl Into<String>, out_s: f64, kind: LayerKind) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            visible: true,
            locked: false,
            group_id: None,
            parent_id: None,
            in_s: 0.0,
            out_s,
            fade_in_s: 0.0,
            fade_out_s: 0.0,
            pop_in_s: 0.0,
            entrance_anim: EntranceAnim::default(),
            anim_in_s: default_anim_in_s(),
            idle_anim: IdleAnim::default(),
            idle_speed: default_idle_speed(),
            motion_blur: false,
            keyframes: Vec::new(),
            kind,
        }
    }

    pub fn anchor(&self) -> Option<&Anchor> {
        match &self.kind {
            LayerKind::Text { anchor, .. }
            | LayerKind::Pin { anchor, .. }
            | LayerKind::Image { anchor, .. }
            | LayerKind::Callout { anchor, .. } => Some(anchor),
            _ => None,
        }
    }

    pub fn anchor_mut(&mut self) -> Option<&mut Anchor> {
        match &mut self.kind {
            LayerKind::Text { anchor, .. }
            | LayerKind::Pin { anchor, .. }
            | LayerKind::Image { anchor, .. }
            | LayerKind::Callout { anchor, .. } => Some(anchor),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BezierNode {
    /// Anchor position in `[lon, lat]`.
    pub pos: [f64; 2],
    /// Incoming control handle offset relative to `pos` in `[dlon, dlat]` (`[0.0, 0.0]` = sharp corner).
    #[serde(default)]
    pub handle_in: [f64; 2],
    /// Outgoing control handle offset relative to `pos` in `[dlon, dlat]` (`[0.0, 0.0]` = sharp corner).
    #[serde(default)]
    pub handle_out: [f64; 2],
}

impl BezierNode {
    pub fn sharp(pos: [f64; 2]) -> Self {
        Self {
            pos,
            handle_in: [0.0, 0.0],
            handle_out: [0.0, 0.0],
        }
    }

    pub fn has_handle_in(&self) -> bool {
        self.handle_in[0].abs() >= 1e-9 || self.handle_in[1].abs() >= 1e-9
    }

    pub fn has_handle_out(&self) -> bool {
        self.handle_out[0].abs() >= 1e-9 || self.handle_out[1].abs() >= 1e-9
    }
}

pub fn eval_cubic_bezier(n0: &BezierNode, n1: &BezierNode, t: f64) -> [f64; 2] {
    let p0 = n0.pos;
    let p1 = [n0.pos[0] + n0.handle_out[0], n0.pos[1] + n0.handle_out[1]];
    let p2 = [n1.pos[0] + n1.handle_in[0], n1.pos[1] + n1.handle_in[1]];
    let p3 = n1.pos;
    let u = 1.0 - t;
    let b0 = u * u * u;
    let b1 = 3.0 * u * u * t;
    let b2 = 3.0 * u * t * t;
    let b3 = t * t * t;
    [
        b0 * p0[0] + b1 * p1[0] + b2 * p2[0] + b3 * p3[0],
        b0 * p0[1] + b1 * p1[1] + b2 * p2[1] + b3 * p3[1],
    ]
}

/// Sample a Cubic Bezier path of `BezierNode`s into `[lon, lat]` polyline points.
/// Emits straight segment endpoints when both handles are zero (`< 1e-9`).
/// When `closed == true`, closes the ring cleanly (`first == last`).
pub fn sample_bezier_path(
    nodes: &[BezierNode],
    closed: bool,
    segments_per_curve: usize,
) -> Vec<[f64; 2]> {
    if nodes.is_empty() {
        return Vec::new();
    }
    if nodes.len() == 1 {
        return vec![nodes[0].pos];
    }

    let steps = segments_per_curve.max(1);
    let seg_count = if closed { nodes.len() } else { nodes.len() - 1 };
    let mut out = Vec::with_capacity(seg_count * 2 + 1);
    out.push(nodes[0].pos);

    for i in 0..seg_count {
        let n0 = &nodes[i];
        let n1 = &nodes[(i + 1) % nodes.len()];
        if !n0.has_handle_out() && !n1.has_handle_in() {
            out.push(n1.pos);
        } else {
            for s in 1..=steps {
                let t = s as f64 / steps as f64;
                out.push(eval_cubic_bezier(n0, n1, t));
            }
        }
    }

    if closed {
        let first = out[0];
        if let Some(last) = out.last_mut() {
            *last = first;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinMarkerStyle {
    #[default]
    Dot,
    TargetReticle,
    Shockwave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Overlay2DPreset {
    #[default]
    ChapterTitle,
    PhotoFrame,
    FactBox,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Overlay2DStyle {
    #[serde(default)]
    pub preset: Overlay2DPreset,
    #[serde(default = "default_overlay_bg")]
    pub bg_color: [u8; 4],
    #[serde(default = "default_callout_accent")]
    pub accent_color: [u8; 4],
    #[serde(default = "default_callout_text")]
    pub text_color: [u8; 4],
    #[serde(default = "default_overlay_font_size")]
    pub font_size: f32,
    #[serde(default)]
    pub font_family: FontFamily,
    #[serde(default)]
    pub image_path: Option<PathBuf>,
    #[serde(default)]
    pub flag_code: Option<String>,
}

fn default_overlay_bg() -> [u8; 4] {
    [20, 24, 31, 225]
}

fn default_overlay_font_size() -> f32 {
    28.0
}

pub fn default_overlay_x() -> f32 {
    0.5
}

pub fn default_overlay_y() -> f32 {
    0.22
}

pub fn default_overlay_w() -> f32 {
    0.42
}

impl Default for Overlay2DStyle {
    fn default() -> Self {
        Self {
            preset: Overlay2DPreset::ChapterTitle,
            bg_color: default_overlay_bg(),
            accent_color: default_callout_accent(),
            text_color: default_callout_text(),
            font_size: default_overlay_font_size(),
            font_family: FontFamily::Sans,
            image_path: None,
            flag_code: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LayerKind {
    Polygon {
        rings: Vec<Vec<[f64; 2]>>,
        style: PolygonStyle,
        #[serde(default)]
        draw_on_s: Option<(f64, f64)>,
        #[serde(default)]
        bezier_nodes: Vec<BezierNode>,
    },
    Route {
        points: Vec<[f64; 2]>,
        style: RouteStyle,
        #[serde(default)]
        draw_on_s: Option<(f64, f64)>,
        #[serde(default)]
        curved_arc: bool,
        #[serde(default)]
        bezier_nodes: Vec<BezierNode>,
    },
    Text {
        text: String,
        anchor: Anchor,
        style: TextStyle,
        #[serde(default)]
        path_points: Vec<[f64; 2]>,
    },
    Pin {
        label: String,
        anchor: Anchor,
        color: [u8; 4],
        radius_px: f32,
        #[serde(default)]
        marker_style: PinMarkerStyle,
        #[serde(default)]
        pulse_enabled: bool,
        #[serde(default = "default_pulse_period_s")]
        pulse_period_s: f32,
        #[serde(default = "default_pulse_max_radius")]
        pulse_max_radius_px: f32,
        #[serde(default = "default_pulse_rings")]
        pulse_rings: u8,
    },
    Image {
        path: PathBuf,
        anchor: Anchor,
        width_px: f32,
        height_px: f32,
        #[serde(default)]
        path_layer_id: Option<String>,
    },
    Callout {
        title: String,
        #[serde(default)]
        subtitle: String,
        anchor: Anchor,
        #[serde(default)]
        style: CalloutStyle,
    },
    Overlay2D {
        title: String,
        #[serde(default)]
        subtitle: String,
        #[serde(default = "default_overlay_x")]
        x_pct: f32,
        #[serde(default = "default_overlay_y")]
        y_pct: f32,
        #[serde(default = "default_overlay_w")]
        width_pct: f32,
        #[serde(default)]
        style: Overlay2DStyle,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CalloutPreset {
    #[default]
    Card,
    LeaderLabel,
    EraBadge,
    Counter,
    FlagCard,
    StatBar,
    BracketStamp,
    PillTag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    #[default]
    Sans,
    Serif,
    Condensed,
    Mono,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalloutStyle {
    #[serde(default)]
    pub preset: CalloutPreset,
    #[serde(default)]
    pub font_family: FontFamily,
    #[serde(default = "default_callout_bg")]
    pub bg_color: [u8; 4],
    #[serde(default = "default_callout_accent")]
    pub accent_color: [u8; 4],
    #[serde(default = "default_callout_text")]
    pub text_color: [u8; 4],
    #[serde(default = "default_callout_font_size")]
    pub font_size: f32,
    #[serde(default = "default_callout_offset")]
    pub offset_px: [f32; 2],
    #[serde(default = "default_callout_counter_start")]
    pub counter_start: f64,
    #[serde(default = "default_callout_counter_end")]
    pub counter_end: f64,
    #[serde(default)]
    pub counter_decimals: u8,
    #[serde(default)]
    pub counter_prefix: String,
    #[serde(default)]
    pub counter_suffix: String,
    #[serde(default)]
    pub image_path: Option<PathBuf>,
    #[serde(default)]
    pub flag_code: Option<String>,
    #[serde(default)]
    pub stat_a_label: String,
    #[serde(default = "default_stat_a_val")]
    pub stat_a_value: f64,
    #[serde(default)]
    pub stat_b_label: String,
    #[serde(default = "default_stat_b_val")]
    pub stat_b_value: f64,
    #[serde(default = "default_stat_b_color")]
    pub stat_b_color: [u8; 4],
}

fn default_callout_bg() -> [u8; 4] {
    [20, 24, 31, 225]
}

fn default_callout_accent() -> [u8; 4] {
    [229, 160, 77, 255]
}

fn default_callout_text() -> [u8; 4] {
    [240, 244, 248, 255]
}

fn default_callout_font_size() -> f32 {
    24.0
}

fn default_callout_offset() -> [f32; 2] {
    [90.0, -70.0]
}

fn default_callout_counter_start() -> f64 {
    1492.0
}

fn default_callout_counter_end() -> f64 {
    1815.0
}

pub fn default_stat_a_val() -> f64 {
    70.0
}

pub fn default_stat_b_val() -> f64 {
    30.0
}

pub fn default_stat_b_color() -> [u8; 4] {
    [95, 165, 255, 255]
}

impl Default for CalloutStyle {
    fn default() -> Self {
        Self {
            preset: CalloutPreset::Card,
            font_family: FontFamily::Sans,
            bg_color: default_callout_bg(),
            accent_color: default_callout_accent(),
            text_color: default_callout_text(),
            font_size: default_callout_font_size(),
            offset_px: default_callout_offset(),
            counter_start: default_callout_counter_start(),
            counter_end: default_callout_counter_end(),
            counter_decimals: 0,
            counter_prefix: String::new(),
            counter_suffix: String::new(),
            image_path: None,
            flag_code: None,
            stat_a_label: String::new(),
            stat_a_value: default_stat_a_val(),
            stat_b_label: String::new(),
            stat_b_value: default_stat_b_val(),
            stat_b_color: default_stat_b_color(),
        }
    }
}

pub fn default_pulse_period_s() -> f32 {
    1.6
}

pub fn default_pulse_max_radius() -> f32 {
    34.0
}

pub fn default_pulse_rings() -> u8 {
    2
}

pub fn default_hatch_angle() -> f32 {
    45.0
}

pub fn default_hatch_spacing() -> f32 {
    12.0
}

pub fn default_hatch_width() -> f32 {
    2.0
}

pub fn default_hatch_color() -> [u8; 4] {
    [255, 255, 255, 160]
}

pub fn default_route_casing_color() -> [u8; 4] {
    [12, 16, 24, 220]
}

pub fn default_chevron_spacing() -> f32 {
    32.0
}

pub fn default_chevron_speed() -> f32 {
    40.0
}

pub fn default_comet_period_s() -> f32 {
    2.2
}

pub fn default_comet_color() -> [u8; 4] {
    [255, 255, 255, 240]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeKind {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
    SoftLight,
    HardLight,
    Darken,
    Lighten,
    Color,
}

pub fn default_fill_image_opacity() -> f32 {
    0.85
}

pub fn default_fill_image_scale() -> f32 {
    1.0
}

pub fn default_lift_side_color() -> [u8; 4] {
    [18, 24, 36, 225]
}

pub fn default_lift_shadow() -> f32 {
    0.65
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PolygonStyle {
    pub fill: [u8; 4],
    pub stroke: [u8; 4],
    pub stroke_width: f32,
    #[serde(default)]
    pub stroke_dashed: bool,
    #[serde(default)]
    pub stroke_dash_speed_px_s: f32,
    pub glow: f32,
    #[serde(default)]
    pub dim_outside: f32,
    #[serde(default)]
    pub mainland_only: bool,
    #[serde(default)]
    pub min_island_ratio: f32,
    #[serde(default)]
    pub hatch_enabled: bool,
    #[serde(default = "default_hatch_angle")]
    pub hatch_angle_deg: f32,
    #[serde(default = "default_hatch_spacing")]
    pub hatch_spacing_px: f32,
    #[serde(default = "default_hatch_width")]
    pub hatch_width_px: f32,
    #[serde(default = "default_hatch_color")]
    pub hatch_color: [u8; 4],
    #[serde(default)]
    pub fill_image_path: Option<PathBuf>,
    #[serde(default)]
    pub flag_code: Option<String>,
    #[serde(default = "default_fill_image_opacity")]
    pub fill_image_opacity: f32,
    #[serde(default = "default_fill_image_scale")]
    pub fill_image_scale: f32,
    #[serde(default)]
    pub fill_image_offset_x: f32,
    #[serde(default)]
    pub fill_image_offset_y: f32,
    #[serde(default = "default_true")]
    pub fill_image_edge_extend: bool,
    #[serde(default)]
    pub blend_mode: BlendModeKind,
    #[serde(default)]
    pub lift_px: f32,
    #[serde(default = "default_lift_side_color")]
    pub lift_side_color: [u8; 4],
    #[serde(default = "default_lift_shadow")]
    pub lift_shadow: f32,
}

impl Default for PolygonStyle {
    fn default() -> Self {
        Self {
            fill: [255, 118, 128, 72],
            stroke: [255, 118, 128, 255],
            stroke_width: 4.0,
            stroke_dashed: false,
            stroke_dash_speed_px_s: 0.0,
            glow: 10.0,
            dim_outside: 0.0,
            mainland_only: false,
            min_island_ratio: 0.0,
            hatch_enabled: false,
            hatch_angle_deg: default_hatch_angle(),
            hatch_spacing_px: default_hatch_spacing(),
            hatch_width_px: default_hatch_width(),
            hatch_color: default_hatch_color(),
            fill_image_path: None,
            flag_code: None,
            fill_image_opacity: default_fill_image_opacity(),
            fill_image_scale: default_fill_image_scale(),
            fill_image_offset_x: 0.0,
            fill_image_offset_y: 0.0,
            fill_image_edge_extend: true,
            blend_mode: BlendModeKind::Normal,
            lift_px: 0.0,
            lift_side_color: default_lift_side_color(),
            lift_shadow: default_lift_shadow(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RouteStyle {
    pub color: [u8; 4],
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
    #[serde(default)]
    pub dash_speed_px_s: f32,
    pub arrow_head: bool,
    #[serde(default)]
    pub casing_width: f32,
    #[serde(default = "default_route_casing_color")]
    pub casing_color: [u8; 4],
    #[serde(default)]
    pub glow: f32,
    #[serde(default)]
    pub chevron_enabled: bool,
    #[serde(default = "default_chevron_spacing")]
    pub chevron_spacing_px: f32,
    #[serde(default = "default_chevron_speed")]
    pub chevron_speed_px_s: f32,
    #[serde(default)]
    pub comet_enabled: bool,
    #[serde(default = "default_comet_period_s")]
    pub comet_period_s: f32,
    #[serde(default = "default_comet_color")]
    pub comet_color: [u8; 4],
}

impl Default for RouteStyle {
    fn default() -> Self {
        Self {
            color: [255, 218, 92, 255],
            width: 5.0,
            dashed: false,
            dash_speed_px_s: 0.0,
            arrow_head: true,
            casing_width: 0.0,
            casing_color: default_route_casing_color(),
            glow: 0.0,
            chevron_enabled: false,
            chevron_spacing_px: default_chevron_spacing(),
            chevron_speed_px_s: default_chevron_speed(),
            comet_enabled: false,
            comet_period_s: default_comet_period_s(),
            comet_color: default_comet_color(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    #[serde(default)]
    pub font_family: FontFamily,
    pub color: [u8; 4],
    pub font_size: f32,
    pub stroke_color: [u8; 4],
    pub stroke_width: f32,
    #[serde(default)]
    pub letter_spacing: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font_family: FontFamily::Sans,
            color: [255, 255, 255, 255],
            font_size: 42.0,
            stroke_color: [0, 0, 0, 220],
            stroke_width: 4.0,
            letter_spacing: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRole {
    Voiceover,
    Bgm,
    Sfx,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    pub id: String,
    pub name: String,
    pub role: AudioRole,
    pub path: PathBuf,
    pub start_s: f64,
    pub volume: f32,
    #[serde(default)]
    pub fade_in_s: f64,
    #[serde(default)]
    pub fade_out_s: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleCue {
    pub id: String,
    pub start_s: f64,
    pub end_s: f64,
    pub text: String,
}

impl SubtitleCue {
    pub fn new(start_s: f64, end_s: f64, text: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            start_s,
            end_s,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtitleStyle {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub font_family: FontFamily,
    #[serde(default = "default_subtitle_font_size")]
    pub font_size: f32,
    #[serde(default = "default_subtitle_color")]
    pub color: [u8; 4],
    #[serde(default = "default_subtitle_stroke_color")]
    pub stroke_color: [u8; 4],
    #[serde(default = "default_subtitle_stroke_width")]
    pub stroke_width: f32,
    #[serde(default = "default_subtitle_bg_color")]
    pub bg_color: [u8; 4],
    #[serde(default = "default_true")]
    pub bg_pill: bool,
    #[serde(default = "default_subtitle_bottom_margin_pct")]
    pub bottom_margin_pct: f32,
}

fn default_subtitle_font_size() -> f32 {
    28.0
}

fn default_subtitle_color() -> [u8; 4] {
    [255, 255, 255, 255]
}

fn default_subtitle_stroke_color() -> [u8; 4] {
    [0, 0, 0, 230]
}

fn default_subtitle_stroke_width() -> f32 {
    3.0
}

fn default_subtitle_bg_color() -> [u8; 4] {
    [14, 18, 24, 185]
}

fn default_subtitle_bottom_margin_pct() -> f32 {
    0.14
}

impl Default for SubtitleStyle {
    fn default() -> Self {
        Self {
            enabled: true,
            font_family: FontFamily::Sans,
            font_size: default_subtitle_font_size(),
            color: default_subtitle_color(),
            stroke_color: default_subtitle_stroke_color(),
            stroke_width: default_subtitle_stroke_width(),
            bg_color: default_subtitle_bg_color(),
            bg_pill: true,
            bottom_margin_pct: default_subtitle_bottom_margin_pct(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_project_json_without_subtitles_deserializes_with_defaults() {
        let project = Project::default_portrait("Legacy Test");
        let mut val = serde_json::to_value(&project).unwrap();
        let obj = val.as_object_mut().unwrap();
        obj.remove("subtitles");
        obj.remove("subtitle_style");

        let parsed: Project = serde_json::from_value(val).unwrap();
        assert!(parsed.subtitles.is_empty());
        assert_eq!(parsed.subtitle_style, SubtitleStyle::default());
        assert!(parsed.subtitle_style.enabled);
        assert_eq!(parsed.subtitle_style.font_size, 28.0);
        assert_eq!(parsed.subtitle_style.color, [255, 255, 255, 255]);
        assert_eq!(parsed.subtitle_style.stroke_color, [0, 0, 0, 230]);
        assert_eq!(parsed.subtitle_style.stroke_width, 3.0);
        assert_eq!(parsed.subtitle_style.bg_color, [14, 18, 24, 185]);
        assert!(parsed.subtitle_style.bg_pill);
        assert!((parsed.subtitle_style.bottom_margin_pct - 0.14).abs() < 1e-6);
    }

    #[test]
    fn legacy_project_json_without_post_fx_or_motion_blur_deserializes_with_defaults() {
        let mut project = Project::default_portrait("Legacy FX Test");
        project.scenes[0].layers.push(Layer::new(
            "Pin A",
            5.0,
            LayerKind::Pin {
                label: "A".into(),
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
                color: [255, 100, 100, 255],
                radius_px: 8.0,
                marker_style: PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: default_pulse_period_s(),
                pulse_max_radius_px: default_pulse_max_radius(),
                pulse_rings: default_pulse_rings(),
            },
        ));
        let mut val = serde_json::to_value(&project).unwrap();
        val["settings"].as_object_mut().unwrap().remove("post_fx");
        val["scenes"][0]["layers"][0]
            .as_object_mut()
            .unwrap()
            .remove("motion_blur");

        let parsed: Project = serde_json::from_value(val).unwrap();
        assert_eq!(parsed.settings.post_fx, PostFxSettings::default());
        assert_eq!(parsed.settings.post_fx.vignette, 0.0);
        assert_eq!(parsed.settings.post_fx.film_grain, 0.0);
        assert!(!parsed.settings.post_fx.motion_blur_enabled);
        assert_eq!(parsed.settings.post_fx.motion_blur_samples, 4);
        assert!((parsed.settings.post_fx.shutter_angle_deg - 180.0).abs() < 1e-6);
        assert!(parsed.settings.post_fx.watermark_path.is_none());
        assert_eq!(
            parsed.settings.post_fx.watermark_corner,
            WatermarkCorner::TopRight
        );
        assert!((parsed.settings.post_fx.watermark_scale - 0.12).abs() < 1e-6);
        assert!((parsed.settings.post_fx.watermark_opacity - 0.85).abs() < 1e-6);
        assert!(!parsed.scenes[0].layers[0].motion_blur);
    }

    #[test]
    fn legacy_project_json_without_projection_or_atmosphere_deserializes_as_mercator() {
        let mut project = Project::default_portrait("Legacy Globe Test");
        let mut val = serde_json::to_value(&project).unwrap();
        let settings = val["settings"].as_object_mut().unwrap();
        settings.remove("projection");
        settings.remove("globe_atmosphere");

        let parsed: Project = serde_json::from_value(val).unwrap();
        assert_eq!(parsed.settings.projection, ProjectionMode::Mercator);
        assert!(parsed.settings.globe_atmosphere.enabled);
        assert_eq!(parsed.settings.globe_atmosphere.color, [95, 165, 255, 255]);
        assert!((parsed.settings.globe_atmosphere.intensity - 0.65).abs() < 1e-6);

        project.settings.projection = ProjectionMode::Globe;
        project.settings.globe_atmosphere = GlobeAtmosphere {
            enabled: false,
            color: [120, 180, 255, 255],
            intensity: 0.4,
        };
        let json = serde_json::to_string(&project).unwrap();
        let roundtrip: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip.settings.projection, ProjectionMode::Globe);
        assert!(!roundtrip.settings.globe_atmosphere.enabled);
        assert_eq!(roundtrip.settings.globe_atmosphere.color, [120, 180, 255, 255]);
        assert!((roundtrip.settings.globe_atmosphere.intensity - 0.4).abs() < 1e-6);
    }

    #[test]
    fn legacy_camera_keyframe_projection_defaults_and_roundtrips() {
        let mut project = Project::default_portrait("Legacy Cam Proj");
        let mut val = serde_json::to_value(&project).unwrap();
        let kf = val["scenes"][0]["camera_keyframes"][0]
            .as_object_mut()
            .unwrap();
        kf.remove("projection");
        kf.remove("projection_blend_s");

        let parsed: Project = serde_json::from_value(val).unwrap();
        let parsed_kf = parsed.scenes[0].camera_keyframes[0];
        assert_eq!(parsed_kf.projection, None);
        assert!((parsed_kf.projection_blend_s - 0.5).abs() < 1e-9);
        assert_eq!(parsed.settings.projection, ProjectionMode::Mercator);

        project.scenes[0].camera_keyframes[0].projection = Some(ProjectionMode::Globe);
        project.scenes[0].camera_keyframes[0].projection_blend_s = 0.0;
        let json = serde_json::to_string(&project).unwrap();
        let roundtrip: Project = serde_json::from_str(&json).unwrap();
        let rt_kf = roundtrip.scenes[0].camera_keyframes[0];
        assert_eq!(rt_kf.projection, Some(ProjectionMode::Globe));
        assert!((rt_kf.projection_blend_s - 0.0).abs() < 1e-9);
    }

    #[test]
    fn legacy_project_json_without_terrain_defaults_disabled_and_roundtrips() {
        let mut project = Project::default_portrait("Legacy Terrain Test");
        let mut val = serde_json::to_value(&project).unwrap();
        val["settings"].as_object_mut().unwrap().remove("terrain");

        let parsed: Project = serde_json::from_value(val).unwrap();
        assert!(!parsed.settings.terrain.enabled);
        assert!(parsed.settings.terrain.relief_3d);
        assert!((parsed.settings.terrain.exaggeration - 1.8).abs() < 1e-6);
        assert!((parsed.settings.terrain.hillshade_strength - 0.55).abs() < 1e-6);
        assert!((parsed.settings.terrain.sun_azimuth_deg - 315.0).abs() < 1e-6);
        assert!((parsed.settings.terrain.sun_altitude_deg - 35.0).abs() < 1e-6);

        project.settings.terrain = TerrainSettings {
            enabled: true,
            relief_3d: false,
            exaggeration: 3.25,
            hillshade_strength: 0.8,
            sun_azimuth_deg: 120.0,
            sun_altitude_deg: 50.0,
        };
        let json = serde_json::to_string(&project).unwrap();
        let rt: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(rt.settings.terrain, project.settings.terrain);
    }

    #[test]
    fn legacy_styles_without_font_family_default_to_sans_and_roundtrip() {
        let legacy_text: TextStyle = serde_json::from_value(serde_json::json!({
            "color": [255, 255, 255, 255],
            "font_size": 42.0,
            "stroke_color": [0, 0, 0, 220],
            "stroke_width": 4.0
        }))
        .unwrap();
        assert_eq!(legacy_text.font_family, FontFamily::Sans);

        let legacy_callout: CalloutStyle = serde_json::from_value(serde_json::json!({
            "preset": "card"
        }))
        .unwrap();
        assert_eq!(legacy_callout.font_family, FontFamily::Sans);

        let legacy_sub: SubtitleStyle = serde_json::from_value(serde_json::json!({
            "enabled": true
        }))
        .unwrap();
        assert_eq!(legacy_sub.font_family, FontFamily::Sans);

        for (fam, expected_json) in [
            (FontFamily::Sans, "\"sans\""),
            (FontFamily::Serif, "\"serif\""),
            (FontFamily::Condensed, "\"condensed\""),
            (FontFamily::Mono, "\"mono\""),
        ] {
            assert_eq!(serde_json::to_string(&fam).unwrap(), expected_json);
            let mut ts = TextStyle::default();
            ts.font_family = fam;
            let rt_ts: TextStyle =
                serde_json::from_str(&serde_json::to_string(&ts).unwrap()).unwrap();
            assert_eq!(rt_ts.font_family, fam);

            let mut cs = CalloutStyle::default();
            cs.font_family = fam;
            let rt_cs: CalloutStyle =
                serde_json::from_str(&serde_json::to_string(&cs).unwrap()).unwrap();
            assert_eq!(rt_cs.font_family, fam);

            let mut ss = SubtitleStyle::default();
            ss.font_family = fam;
            let rt_ss: SubtitleStyle =
                serde_json::from_str(&serde_json::to_string(&ss).unwrap()).unwrap();
            assert_eq!(rt_ss.font_family, fam);
        }
    }

    #[test]
    fn legacy_polygon_and_pin_without_hatch_or_pulse_default_disabled_and_roundtrip() {
        let legacy_poly: PolygonStyle = serde_json::from_value(serde_json::json!({
            "fill": [255, 118, 128, 72],
            "stroke": [255, 118, 128, 255],
            "stroke_width": 4.0
        }))
        .unwrap();
        assert!(!legacy_poly.hatch_enabled);
        assert!((legacy_poly.hatch_angle_deg - 45.0).abs() < 1e-6);
        assert!((legacy_poly.hatch_spacing_px - 12.0).abs() < 1e-6);
        assert!((legacy_poly.hatch_width_px - 2.0).abs() < 1e-6);
        assert_eq!(legacy_poly.hatch_color, [255, 255, 255, 160]);

        let legacy_pin: LayerKind = serde_json::from_value(serde_json::json!({
            "type": "pin",
            "label": "Capital",
            "anchor": { "lon": 106.8, "lat": -6.2 },
            "color": [255, 80, 80, 255],
            "radius_px": 10.0
        }))
        .unwrap();
        match legacy_pin {
            LayerKind::Pin {
                pulse_enabled,
                pulse_period_s,
                pulse_max_radius_px,
                pulse_rings,
                ..
            } => {
                assert!(!pulse_enabled);
                assert!((pulse_period_s - 1.6).abs() < 1e-6);
                assert!((pulse_max_radius_px - 34.0).abs() < 1e-6);
                assert_eq!(pulse_rings, 2);
            }
            _ => panic!("expected Pin"),
        }

        let enabled_poly = PolygonStyle {
            hatch_enabled: true,
            hatch_angle_deg: 135.0,
            hatch_spacing_px: 10.0,
            hatch_width_px: 3.5,
            hatch_color: [229, 160, 77, 200],
            ..PolygonStyle::default()
        };
        let rt_poly: PolygonStyle =
            serde_json::from_str(&serde_json::to_string(&enabled_poly).unwrap()).unwrap();
        assert_eq!(rt_poly, enabled_poly);

        let enabled_pin = LayerKind::Pin {
            label: "Capital".into(),
            anchor: Anchor {
                lon: 106.8,
                lat: -6.2,
                height: 0.0,
                orientation: OrientationMode::FlatOnMap,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            color: [255, 80, 80, 255],
            radius_px: 10.0,
            marker_style: PinMarkerStyle::Dot,
            pulse_enabled: true,
            pulse_period_s: 2.2,
            pulse_max_radius_px: 48.0,
            pulse_rings: 3,
        };
        let rt_pin: LayerKind =
            serde_json::from_str(&serde_json::to_string(&enabled_pin).unwrap()).unwrap();
        assert_eq!(rt_pin, enabled_pin);
    }

    #[test]
    fn legacy_post_fx_without_depth_haze_defaults_off_and_roundtrips() {
        let legacy_fx: PostFxSettings = serde_json::from_value(serde_json::json!({
            "vignette": 0.25,
            "film_grain": 0.05
        }))
        .unwrap();
        assert_eq!(legacy_fx.depth_haze, 0.0);
        assert_eq!(legacy_fx.depth_haze_color, [180, 205, 235, 255]);

        let custom = PostFxSettings {
            depth_haze: 0.65,
            depth_haze_color: [210, 195, 175, 255],
            ..PostFxSettings::default()
        };
        let rt: PostFxSettings =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!((rt.depth_haze - 0.65).abs() < 1e-6);
        assert_eq!(rt.depth_haze_color, [210, 195, 175, 255]);
    }

    #[test]
    fn legacy_route_polygon_and_layer_without_ani01_fields_default_and_roundtrip() {
        let legacy_route: RouteStyle = serde_json::from_value(serde_json::json!({
            "color": [255, 218, 92, 255],
            "width": 5.0
        }))
        .unwrap();
        assert!(!legacy_route.dashed);
        assert_eq!(legacy_route.dash_speed_px_s, 0.0);
        assert_eq!(legacy_route.casing_width, 0.0);
        assert_eq!(legacy_route.casing_color, [12, 16, 24, 220]);
        assert_eq!(legacy_route.glow, 0.0);
        assert!(!legacy_route.chevron_enabled);
        assert!((legacy_route.chevron_spacing_px - 32.0).abs() < 1e-6);
        assert!((legacy_route.chevron_speed_px_s - 40.0).abs() < 1e-6);
        assert!(!legacy_route.comet_enabled);
        assert!((legacy_route.comet_period_s - 2.2).abs() < 1e-6);
        assert_eq!(legacy_route.comet_color, [255, 255, 255, 240]);

        let legacy_poly: PolygonStyle = serde_json::from_value(serde_json::json!({
            "fill": [255, 118, 128, 72],
            "stroke": [255, 118, 128, 255],
            "stroke_width": 4.0
        }))
        .unwrap();
        assert!(!legacy_poly.stroke_dashed);
        assert_eq!(legacy_poly.stroke_dash_speed_px_s, 0.0);

        let mut layer = Layer::new(
            "Animated",
            8.0,
            LayerKind::Route {
                points: vec![[100.0, 0.0], [110.0, 2.0]],
                style: RouteStyle::default(),
                draw_on_s: None,
                curved_arc: false,
                bezier_nodes: Vec::new(),
            },
        );
        let mut layer_val = serde_json::to_value(&layer).unwrap();
        let obj = layer_val.as_object_mut().unwrap();
        obj.remove("entrance_anim");
        obj.remove("anim_in_s");
        obj.remove("idle_anim");
        obj.remove("idle_speed");
        let parsed_layer: Layer = serde_json::from_value(layer_val).unwrap();
        assert_eq!(parsed_layer.entrance_anim, EntranceAnim::None);
        assert!((parsed_layer.anim_in_s - 0.6).abs() < 1e-9);
        assert_eq!(parsed_layer.idle_anim, IdleAnim::None);
        assert!((parsed_layer.idle_speed - 1.0).abs() < 1e-6);

        layer.entrance_anim = EntranceAnim::WipeLeftToRight;
        layer.anim_in_s = 1.25;
        layer.idle_anim = IdleAnim::PulseGlow;
        layer.idle_speed = 2.0;
        if let LayerKind::Route { ref mut style, .. } = layer.kind {
            style.dashed = true;
            style.dash_speed_px_s = 48.0;
            style.casing_width = 2.5;
            style.casing_color = [5, 10, 15, 255];
            style.glow = 12.0;
            style.chevron_enabled = true;
            style.chevron_spacing_px = 40.0;
            style.chevron_speed_px_s = -35.0;
            style.comet_enabled = true;
            style.comet_period_s = 1.8;
            style.comet_color = [255, 230, 160, 255];
        }
        let rt_layer: Layer =
            serde_json::from_str(&serde_json::to_string(&layer).unwrap()).unwrap();
        assert_eq!(rt_layer, layer);

        let poly = PolygonStyle {
            stroke_dashed: true,
            stroke_dash_speed_px_s: 30.0,
            ..PolygonStyle::default()
        };
        let rt_poly: PolygonStyle =
            serde_json::from_str(&serde_json::to_string(&poly).unwrap()).unwrap();
        assert_eq!(rt_poly, poly);

        for (anim, expected) in [
            (EntranceAnim::None, "\"none\""),
            (EntranceAnim::Typewriter, "\"typewriter\""),
            (EntranceAnim::SlideUp, "\"slide_up\""),
            (EntranceAnim::SlideLeft, "\"slide_left\""),
            (EntranceAnim::DropIn, "\"drop_in\""),
            (EntranceAnim::WipeLeftToRight, "\"wipe_left_to_right\""),
            (EntranceAnim::WipeTopToBottom, "\"wipe_top_to_bottom\""),
            (EntranceAnim::TrackingExpand, "\"tracking_expand\""),
        ] {
            assert_eq!(serde_json::to_string(&anim).unwrap(), expected);
        }
        for (idle, expected) in [
            (IdleAnim::None, "\"none\""),
            (IdleAnim::PulseGlow, "\"pulse_glow\""),
            (IdleAnim::Float, "\"float\""),
        ] {
            assert_eq!(serde_json::to_string(&idle).unwrap(), expected);
        }
    }

    #[test]
    fn legacy_polygon_and_callout_without_vis04_fields_default_and_roundtrip() {
        let legacy_poly: PolygonStyle = serde_json::from_value(serde_json::json!({
            "fill": [255, 118, 128, 72],
            "stroke": [255, 118, 128, 255],
            "stroke_width": 4.0
        }))
        .unwrap();
        assert!(legacy_poly.fill_image_path.is_none());
        assert!(legacy_poly.flag_code.is_none());
        assert!((legacy_poly.fill_image_opacity - 0.85).abs() < 1e-6);
        assert_eq!(legacy_poly.lift_px, 0.0);
        assert_eq!(legacy_poly.lift_side_color, [18, 24, 36, 225]);
        assert!((legacy_poly.lift_shadow - 0.65).abs() < 1e-6);

        let poly = PolygonStyle {
            fill_image_path: Some(PathBuf::from("assets/texture.png")),
            flag_code: Some("id".into()),
            fill_image_opacity: 0.72,
            lift_px: 16.0,
            lift_side_color: [30, 40, 60, 240],
            lift_shadow: 0.8,
            ..PolygonStyle::default()
        };
        let rt_poly: PolygonStyle =
            serde_json::from_str(&serde_json::to_string(&poly).unwrap()).unwrap();
        assert_eq!(rt_poly, poly);

        let legacy_callout: CalloutStyle = serde_json::from_value(serde_json::json!({
            "preset": "card"
        }))
        .unwrap();
        assert!(legacy_callout.image_path.is_none());
        assert!(legacy_callout.flag_code.is_none());
        assert_eq!(legacy_callout.stat_a_label, "");
        assert!((legacy_callout.stat_a_value - 70.0).abs() < 1e-9);
        assert_eq!(legacy_callout.stat_b_label, "");
        assert!((legacy_callout.stat_b_value - 30.0).abs() < 1e-9);
        assert_eq!(legacy_callout.stat_b_color, [95, 165, 255, 255]);

        for (preset, expected_json) in [
            (CalloutPreset::FlagCard, "\"flag_card\""),
            (CalloutPreset::StatBar, "\"stat_bar\""),
            (CalloutPreset::BracketStamp, "\"bracket_stamp\""),
            (CalloutPreset::PillTag, "\"pill_tag\""),
        ] {
            assert_eq!(serde_json::to_string(&preset).unwrap(), expected_json);
            let cs = CalloutStyle {
                preset,
                image_path: Some(PathBuf::from("assets/thumb.png")),
                flag_code: Some("jp".into()),
                stat_a_label: "Allies".into(),
                stat_a_value: 64.5,
                stat_b_label: "Axis".into(),
                stat_b_value: 35.5,
                stat_b_color: [220, 80, 70, 255],
                ..CalloutStyle::default()
            };
            let rt_cs: CalloutStyle =
                serde_json::from_str(&serde_json::to_string(&cs).unwrap()).unwrap();
            assert_eq!(rt_cs, cs);
        }
    }

    #[test]
    fn legacy_project_and_layers_without_vis05_fields_default_and_roundtrip() {
        let mut project = Project::default_portrait("Legacy VIS-05");
        let mut val = serde_json::to_value(&project).unwrap();
        val["settings"].as_object_mut().unwrap().remove("graticule");
        val["scenes"][0].as_object_mut().unwrap().remove("camera_fx");
        let parsed: Project = serde_json::from_value(val).unwrap();
        assert_eq!(parsed.settings.graticule, GraticuleSettings::default());
        assert!(!parsed.settings.graticule.enabled);
        assert!((parsed.settings.graticule.step_deg - 15.0).abs() < 1e-6);
        assert_eq!(parsed.settings.graticule.color, [255, 255, 255, 48]);
        assert!((parsed.settings.graticule.width_px - 1.0).abs() < 1e-6);
        assert_eq!(parsed.scenes[0].camera_fx, CameraMotionFx::default());
        assert_eq!(parsed.scenes[0].camera_fx.drift_amount, 0.0);
        assert!((parsed.scenes[0].camera_fx.drift_speed - 0.35).abs() < 1e-6);
        assert!(parsed.scenes[0].camera_fx.shakes.is_empty());

        let legacy_text: LayerKind = serde_json::from_value(serde_json::json!({
            "type": "text",
            "text": "Java Sea",
            "anchor": { "lon": 110.0, "lat": -5.0 },
            "style": {
                "color": [255, 255, 255, 255],
                "font_size": 32.0,
                "stroke_color": [0, 0, 0, 220],
                "stroke_width": 3.0
            }
        }))
        .unwrap();
        match legacy_text {
            LayerKind::Text {
                style, path_points, ..
            } => {
                assert!(path_points.is_empty());
                assert_eq!(style.letter_spacing, 0.0);
            }
            other => panic!("expected Text, got {other:?}"),
        }

        let legacy_pin: LayerKind = serde_json::from_value(serde_json::json!({
            "type": "pin",
            "label": "Strait",
            "anchor": { "lon": 103.8, "lat": 1.3 },
            "color": [229, 160, 77, 255],
            "radius_px": 10.0
        }))
        .unwrap();
        match legacy_pin {
            LayerKind::Pin { marker_style, .. } => {
                assert_eq!(marker_style, PinMarkerStyle::Dot);
            }
            other => panic!("expected Pin, got {other:?}"),
        }

        project.settings.graticule = GraticuleSettings {
            enabled: true,
            step_deg: 10.0,
            color: [180, 220, 255, 70],
            width_px: 1.5,
        };
        project.scenes[0].camera_fx = CameraMotionFx {
            drift_amount: 0.45,
            drift_speed: 0.5,
            shakes: vec![CameraShakeEvent {
                t: 2.0,
                duration_s: 0.4,
                intensity: 1.1,
            }],
        };
        project.scenes[0].layers.push(Layer::new(
            "Curved Sea",
            6.0,
            LayerKind::Text {
                text: "JAVA SEA".into(),
                anchor: Anchor {
                    lon: 112.0,
                    lat: -5.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                style: TextStyle {
                    letter_spacing: 4.0,
                    ..TextStyle::default()
                },
                path_points: vec![[106.0, -5.0], [112.0, -4.5], [118.0, -5.2]],
            },
        ));
        project.scenes[0].layers.push(Layer::new(
            "Reticle Pin",
            6.0,
            LayerKind::Pin {
                label: "Target".into(),
                anchor: Anchor {
                    lon: 110.0,
                    lat: -7.0,
                    height: 0.0,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                color: [255, 90, 90, 255],
                radius_px: 12.0,
                marker_style: PinMarkerStyle::TargetReticle,
                pulse_enabled: false,
                pulse_period_s: default_pulse_period_s(),
                pulse_max_radius_px: default_pulse_max_radius(),
                pulse_rings: default_pulse_rings(),
            },
        ));
        for preset in [
            Overlay2DPreset::ChapterTitle,
            Overlay2DPreset::PhotoFrame,
            Overlay2DPreset::FactBox,
        ] {
            project.scenes[0].layers.push(Layer::new(
                "Overlay",
                5.0,
                LayerKind::Overlay2D {
                    title: "Chapter I".into(),
                    subtitle: "The Spice Routes".into(),
                    x_pct: 0.5,
                    y_pct: 0.25,
                    width_pct: 0.45,
                    style: Overlay2DStyle {
                        preset,
                        font_family: FontFamily::Serif,
                        image_path: Some(PathBuf::from("assets/photo.png")),
                        flag_code: Some("id".into()),
                        ..Overlay2DStyle::default()
                    },
                },
            ));
        }

        let json = serde_json::to_string_pretty(&project).unwrap();
        let rt: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(rt, project);
    }

    #[test]
    fn partial_text_style_omitting_stroke_and_other_fields_uses_defaults() {
        let parsed: TextStyle = serde_json::from_value(serde_json::json!({
            "color": [255, 220, 120, 255],
            "font_size": 36.0
        }))
        .unwrap();
        let def = TextStyle::default();
        assert_eq!(parsed.color, [255, 220, 120, 255]);
        assert!((parsed.font_size - 36.0).abs() < 1e-6);
        assert_eq!(parsed.stroke_color, def.stroke_color);
        assert!((parsed.stroke_width - def.stroke_width).abs() < 1e-6);
        assert_eq!(parsed.font_family, def.font_family);
        assert!((parsed.letter_spacing - def.letter_spacing).abs() < 1e-6);

        let empty: TextStyle = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, def);
    }

    #[test]
    fn partial_polygon_style_omitting_fill_stroke_and_width_uses_defaults() {
        let parsed: PolygonStyle = serde_json::from_value(serde_json::json!({
            "glow": 4.0
        }))
        .unwrap();
        let def = PolygonStyle::default();
        assert_eq!(parsed.fill, def.fill);
        assert_eq!(parsed.stroke, def.stroke);
        assert!((parsed.stroke_width - def.stroke_width).abs() < 1e-6);
        assert!((parsed.glow - 4.0).abs() < 1e-6);
        assert!((parsed.hatch_angle_deg - def.hatch_angle_deg).abs() < 1e-6);
        assert!((parsed.fill_image_opacity - def.fill_image_opacity).abs() < 1e-6);

        let empty: PolygonStyle = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, def);
    }

    #[test]
    fn partial_route_style_omitting_color_and_width_uses_defaults() {
        let parsed: RouteStyle = serde_json::from_value(serde_json::json!({
            "dashed": true
        }))
        .unwrap();
        let def = RouteStyle::default();
        assert_eq!(parsed.color, def.color);
        assert!((parsed.width - def.width).abs() < 1e-6);
        assert!(parsed.dashed);
        assert_eq!(parsed.arrow_head, def.arrow_head);
        assert_eq!(parsed.casing_color, def.casing_color);

        let empty: RouteStyle = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, def);
    }

    #[test]
    fn partial_project_settings_omitting_fields_uses_defaults() {
        let parsed: ProjectSettings = serde_json::from_value(serde_json::json!({
            "basemap_id": "carto_dark"
        }))
        .unwrap();
        let def = ProjectSettings::default();
        assert_eq!(parsed.basemap_id, "carto_dark");
        assert_eq!(parsed.cache_limit_mb, def.cache_limit_mb);
        assert_eq!(parsed.draft_preview, def.draft_preview);
        assert_eq!(parsed.default_background, def.default_background);

        let empty: ProjectSettings = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(empty, def);
    }

    #[test]
    fn blank_project_constructors_have_one_scene_and_zero_demo_keyframes() {
        let portrait = Project::blank_portrait("Blank Short");
        assert_eq!(portrait.schema_version, CURRENT_SCHEMA_VERSION);
        assert_eq!(portrait.meta.title, "Blank Short");
        assert_eq!(portrait.meta.aspect, AspectRatio::Portrait9x16);
        assert_eq!((portrait.meta.width, portrait.meta.height, portrait.meta.fps), (1080, 1920, 30));
        assert_eq!(portrait.settings, ProjectSettings::default());
        assert_eq!(portrait.scenes.len(), 1);
        assert_eq!(portrait.scenes[0].name, "Scene 1");
        assert!((portrait.scenes[0].duration_s - 10.0).abs() < 1e-6);
        assert!(portrait.scenes[0].camera_keyframes.is_empty());
        assert!(portrait.scenes[0].groups.is_empty());
        assert!(portrait.scenes[0].layers.is_empty());

        let landscape = Project::blank_landscape("Blank Long");
        assert_eq!(landscape.meta.title, "Blank Long");
        assert_eq!(landscape.meta.aspect, AspectRatio::Landscape16x9);
        assert_eq!((landscape.meta.width, landscape.meta.height, landscape.meta.fps), (1920, 1080, 30));
        assert_eq!(landscape.scenes.len(), 1);
        assert!(landscape.scenes[0].camera_keyframes.is_empty());
        assert!(landscape.scenes[0].groups.is_empty());
        assert!(landscape.scenes[0].layers.is_empty());

        let scene = Scene::blank("Scene 2");
        assert_eq!(scene.name, "Scene 2");
        assert!((scene.duration_s - 10.0).abs() < 1e-6);
        assert!(scene.camera_keyframes.is_empty());
        assert!(scene.groups.is_empty());
        assert!(scene.layers.is_empty());
        assert!(scene.background.is_none());
        assert!(scene.camera_follow_layer_id.is_none());
    }

    #[test]
    fn polygon_style_vis06_backward_compat_defaults_and_roundtrip() {
        let old_json = serde_json::json!({
            "fill": [0, 108, 53, 255],
            "stroke": [255, 255, 255, 255],
            "stroke_width": 2.5,
            "glow": 0.0,
            "flag_code": "sa",
            "fill_image_opacity": 0.9
        });
        let parsed: PolygonStyle = serde_json::from_value(old_json).unwrap();
        assert!((parsed.fill_image_scale - 1.0).abs() < 1e-6);
        assert!((parsed.fill_image_offset_x - 0.0).abs() < 1e-6);
        assert!((parsed.fill_image_offset_y - 0.0).abs() < 1e-6);
        assert!(parsed.fill_image_edge_extend);
        assert_eq!(parsed.blend_mode, BlendModeKind::Normal);

        let all_modes = [
            (BlendModeKind::Normal, "\"normal\""),
            (BlendModeKind::Multiply, "\"multiply\""),
            (BlendModeKind::Screen, "\"screen\""),
            (BlendModeKind::Overlay, "\"overlay\""),
            (BlendModeKind::Add, "\"add\""),
            (BlendModeKind::SoftLight, "\"soft_light\""),
            (BlendModeKind::HardLight, "\"hard_light\""),
            (BlendModeKind::Darken, "\"darken\""),
            (BlendModeKind::Lighten, "\"lighten\""),
            (BlendModeKind::Color, "\"color\""),
        ];
        for (mode, expected_json) in all_modes {
            let s = serde_json::to_string(&mode).unwrap();
            assert_eq!(s, expected_json);
            let back: BlendModeKind = serde_json::from_str(&s).unwrap();
            assert_eq!(back, mode);
        }

        let custom = PolygonStyle {
            fill_image_scale: 0.65,
            fill_image_offset_x: -0.2,
            fill_image_offset_y: 0.15,
            fill_image_edge_extend: false,
            blend_mode: BlendModeKind::SoftLight,
            ..PolygonStyle::default()
        };
        let rt: PolygonStyle =
            serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert!((rt.fill_image_scale - 0.65).abs() < 1e-6);
        assert!((rt.fill_image_offset_x + 0.2).abs() < 1e-6);
        assert!((rt.fill_image_offset_y - 0.15).abs() < 1e-6);
        assert!(!rt.fill_image_edge_extend);
        assert_eq!(rt.blend_mode, BlendModeKind::SoftLight);
    }
}
