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
}

impl Project {
    pub fn default_portrait(title: impl Into<String>) -> Self {
        Self::new(title, AspectRatio::Portrait9x16, 30)
    }

    pub fn default_landscape(title: impl Into<String>) -> Self {
        Self::new(title, AspectRatio::Landscape16x9, 30)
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    pub basemap_id: String,
    pub cache_limit_mb: u64,
    pub draft_preview: bool,
}

impl Default for ProjectSettings {
    fn default() -> Self {
        Self {
            basemap_id: "esri_world_imagery".into(),
            cache_limit_mb: 2048,
            draft_preview: false,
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
    pub camera_keyframes: Vec<CameraKeyframe>,
    #[serde(default)]
    pub layers: Vec<Layer>,
}

impl Scene {
    pub fn default_indonesia(name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: name.into(),
            duration_s: 10.0,
            transition_out: SceneTransition::default(),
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
                },
            ],
            layers: Vec::new(),
        }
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: String,
    pub name: String,
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    pub in_s: f64,
    pub out_s: f64,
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
            in_s: 0.0,
            out_s,
            keyframes: Vec::new(),
            kind,
        }
    }

    pub fn anchor(&self) -> Option<&Anchor> {
        match &self.kind {
            LayerKind::Text { anchor, .. }
            | LayerKind::Pin { anchor, .. }
            | LayerKind::Image { anchor, .. } => Some(anchor),
            _ => None,
        }
    }

    pub fn anchor_mut(&mut self) -> Option<&mut Anchor> {
        match &mut self.kind {
            LayerKind::Text { anchor, .. }
            | LayerKind::Pin { anchor, .. }
            | LayerKind::Image { anchor, .. } => Some(anchor),
            _ => None,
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
    },
    Route {
        points: Vec<[f64; 2]>,
        style: RouteStyle,
        #[serde(default)]
        draw_on_s: Option<(f64, f64)>,
        #[serde(default)]
        curved_arc: bool,
    },
    Text {
        text: String,
        anchor: Anchor,
        style: TextStyle,
    },
    Pin {
        label: String,
        anchor: Anchor,
        color: [u8; 4],
        radius_px: f32,
    },
    Image {
        path: PathBuf,
        anchor: Anchor,
        width_px: f32,
        height_px: f32,
        #[serde(default)]
        path_layer_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PolygonStyle {
    pub fill: [u8; 4],
    pub stroke: [u8; 4],
    pub stroke_width: f32,
    #[serde(default)]
    pub glow: f32,
    #[serde(default)]
    pub dim_outside: f32,
}

impl Default for PolygonStyle {
    fn default() -> Self {
        Self {
            fill: [255, 118, 128, 72],
            stroke: [255, 118, 128, 255],
            stroke_width: 4.0,
            glow: 10.0,
            dim_outside: 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteStyle {
    pub color: [u8; 4],
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
    #[serde(default)]
    pub arrow_head: bool,
}

impl Default for RouteStyle {
    fn default() -> Self {
        Self {
            color: [255, 218, 92, 255],
            width: 5.0,
            dashed: false,
            arrow_head: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub color: [u8; 4],
    pub font_size: f32,
    pub stroke_color: [u8; 4],
    pub stroke_width: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: [255, 255, 255, 255],
            font_size: 42.0,
            stroke_color: [0, 0, 0, 220],
            stroke_width: 4.0,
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
