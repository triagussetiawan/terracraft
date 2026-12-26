use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tc_anim::camera::{evaluate_projection, evaluate_scene_camera};
use tc_core::preset::load_presets_from_dir;
use tc_core::project::{
    Anchor, AspectRatio, AudioRole, AudioTrack, BackgroundMode, BlendModeKind, CalloutPreset,
    CalloutStyle, CameraKeyframe, CameraShakeEvent, EasingKind, EntranceAnim, FontFamily, IdleAnim,
    Layer, LayerKind, OrientationMode, Overlay2DPreset, Overlay2DStyle, PinMarkerStyle,
    PolygonStyle, Project, ProjectionMode, RouteStyle, Scene, SubtitleCue, TextStyle,
    WatermarkCorner,
};
use tc_core::srt::parse_srt;
use tc_core::storage::{load_project, save_project_atomic};
use tc_export::mp4::{collect_project_flag_codes, export_project_mp4, ExportSettings};
use tc_geo::formats::GeoGeometry;
use tc_geo::historical::{HistoricalClient, HistoricalEra, HISTORICAL_ERAS};
use tc_geo::search::SearchClient;
use tc_render::anchor_pass::{render_anchor_layers, AnchorAssets};
use tc_render::overlay_pass::render_overlay2d_layers;
use tc_render::scene::blend_pixmaps_rgba;
use tc_render::terrain::{dem_tiles_for_visual_coords, is_3d_relief_active, ElevationField};
use tc_render::tiles_pass::{frustum_for_camera, render_tiles_pass, BackgroundCache};
use tc_render::vector_pass::{render_graticule, render_vector_layers};
use tc_tiles::basemap::{basemap_by_id, TERRARIUM_ELEVATION};
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::{TileManager, DEFAULT_FETCH_PARALLELISM};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, TileCoord};
use tiny_skia::Pixmap;
use uuid::Uuid;

pub struct McpContext {
    pub rt: tokio::runtime::Runtime,
    pub tiles: TileManager,
    pub search_client: SearchClient,
    pub historical_client: HistoricalClient,
    pub presets_dir: PathBuf,
}

impl McpContext {
    pub fn new(cache_dir: PathBuf) -> Result<Self, String> {
        let rt = tokio::runtime::Runtime::new()
            .map_err(|e| format!("failed to build tokio runtime: {e}"))?;
        let tiles = TileManager::new(
            DiskTileCache::new(cache_dir.join("tiles"), 2048 * 1024 * 1024),
            DEFAULT_FETCH_PARALLELISM,
        );
        let search_client = SearchClient::new(cache_dir.join("geo"));
        let historical_client = HistoricalClient::new(cache_dir.join("historical"));
        let presets_dir = match cache_dir.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.join("presets"),
            _ => PathBuf::from("presets"),
        };
        Ok(Self {
            rt,
            tiles,
            search_client,
            historical_client,
            presets_dir,
        })
    }
}

pub fn tool_definitions() -> Value {
    let rgba_schema = json!({
        "type": "array",
        "items": { "type": "integer", "minimum": 0, "maximum": 255 },
        "minItems": 4,
        "maxItems": 4
    });

    json!([
        {
            "name": "create_project",
            "description": "Create a new .terracraft.json project file with 1 scene and default settings.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Output .terracraft.json file path." },
                    "title": { "type": "string", "description": "Project title (default: 'Untitled Map')." },
                    "aspect": { "type": "string", "enum": ["9:16", "16:9"], "description": "Video aspect ratio (default: '9:16')." },
                    "fps": { "type": "integer", "minimum": 1, "maximum": 120, "description": "Frames per second (default: 30)." },
                    "duration_s": { "type": "number", "exclusiveMinimum": 0, "description": "Initial scene duration in seconds (default: 10.0)." },
                    "basemap_id": { "type": "string", "description": "Basemap identifier (e.g. esri_world_imagery, osm_standard, carto_dark, carto_light)." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "get_project_summary",
            "description": "Read a .terracraft.json project and return a compact summary of meta, settings, background, map style, post-FX, camera follow, subtitles count, camera keyframes, layer metadata (without dumping full polygon coordinates), and audio tracks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to .terracraft.json file." }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "set_project_settings",
            "description": "Update project basemap, projection mode, globe atmosphere, scene duration, default map background, map style, post-FX settings, or camera auto-follow layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to .terracraft.json file." },
                    "basemap_id": { "type": "string", "description": "Basemap identifier." },
                    "projection": { "type": "string", "enum": ["mercator", "globe"], "description": "Map projection mode ('mercator' or 'globe')." },
                    "globe_atmosphere": {
                        "type": "object",
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "color": {
                                "oneOf": [
                                    rgba_schema,
                                    { "type": "string", "description": "Hex color '#rrggbb' or '#rrggbbaa'." }
                                ]
                            },
                            "intensity": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                        },
                        "additionalProperties": false
                    },
                    "terrain": {
                        "type": "object",
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "relief_3d": { "type": "boolean" },
                            "exaggeration": { "type": "number", "minimum": 0.0, "maximum": 5.0 },
                            "hillshade_strength": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "sun_azimuth_deg": { "type": "number", "minimum": 0.0, "maximum": 360.0 },
                            "sun_altitude_deg": { "type": "number", "minimum": 5.0, "maximum": 85.0 }
                        },
                        "additionalProperties": false
                    },
                    "graticule": {
                        "type": "object",
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "step_deg": { "type": "number", "minimum": 5.0, "maximum": 45.0 },
                            "color": {
                                "oneOf": [
                                    rgba_schema,
                                    { "type": "string", "description": "Hex color '#rrggbb' or '#rrggbbaa'." }
                                ]
                            },
                            "width_px": { "type": "number", "minimum": 0.5, "maximum": 4.0 }
                        },
                        "additionalProperties": false
                    },
                    "camera_fx": {
                        "type": "object",
                        "properties": {
                            "drift_amount": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "drift_speed": { "type": "number", "minimum": 0.05, "maximum": 2.5 },
                            "shakes": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "t": { "type": "number", "minimum": 0.0 },
                                        "duration_s": { "type": "number", "minimum": 0.05, "maximum": 3.0 },
                                        "intensity": { "type": "number", "minimum": 0.0, "maximum": 2.0 }
                                    },
                                    "required": ["t"],
                                    "additionalProperties": false
                                }
                            }
                        },
                        "additionalProperties": false
                    },
                    "duration_s": { "type": "number", "exclusiveMinimum": 0, "description": "Duration in seconds for the active/first scene." },
                    "camera_follow_layer_id": { "type": ["string", "null"], "description": "Layer ID for camera auto-follow, or null to disable." },
                    "background": {
                        "type": "object",
                        "properties": {
                            "mode": { "type": "string", "enum": ["solid", "gradient", "image"] },
                            "color_top": rgba_schema,
                            "color_bottom": rgba_schema,
                            "image_path": { "type": ["string", "null"] },
                            "edge_fade": { "type": "number", "minimum": 0.0, "maximum": 0.15 }
                        },
                        "additionalProperties": false
                    },
                    "map_style": {
                        "type": "object",
                        "properties": {
                            "brightness": { "type": "number", "minimum": -1.0, "maximum": 1.0 },
                            "contrast": { "type": "number", "minimum": 0.0, "maximum": 3.0 },
                            "saturation": { "type": "number", "minimum": 0.0, "maximum": 3.0 },
                            "sepia": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "tint_color": rgba_schema,
                            "tint_strength": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "paper_grain": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                        },
                        "additionalProperties": false
                    },
                    "post_fx": {
                        "type": "object",
                        "properties": {
                            "vignette": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "film_grain": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "depth_haze": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                            "depth_haze_color": {
                                "oneOf": [
                                    rgba_schema,
                                    { "type": "string", "description": "Hex color '#rrggbb' or '#rrggbbaa'." }
                                ]
                            },
                            "motion_blur_enabled": { "type": "boolean" },
                            "motion_blur_samples": { "type": "integer", "minimum": 1, "maximum": 16 },
                            "shutter_angle_deg": { "type": "number", "minimum": 0.0, "maximum": 360.0 },
                            "watermark_path": { "type": ["string", "null"] },
                            "watermark_corner": { "type": "string", "enum": ["top_left", "top_right", "bottom_left", "bottom_right"] },
                            "watermark_scale": { "type": "number", "minimum": 0.01, "maximum": 1.0 },
                            "watermark_opacity": { "type": "number", "minimum": 0.0, "maximum": 1.0 }
                        },
                        "additionalProperties": false
                    }
                },
                "required": ["path"],
                "additionalProperties": false
            }
        },
        {
            "name": "search_location",
            "description": "Search for a real-world place using Photon/Nominatim with local caching and return matching coordinates and bounding boxes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Place name or search query." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20, "description": "Maximum number of results (default: 8)." }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_camera_keyframe",
            "description": "Insert or replace a camera keyframe near time t (within 0.03s), keeping keyframes sorted by time.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "t": { "type": "number", "minimum": 0 },
                    "lon": { "type": "number" },
                    "lat": { "type": "number" },
                    "zoom": { "type": "number" },
                    "pitch": { "type": "number" },
                    "bearing": { "type": "number" },
                    "roll": { "type": "number" },
                    "fov": { "type": "number" },
                    "ease": {
                        "type": "string",
                        "enum": ["linear", "ease_in", "ease_out", "ease_in_out", "smooth_fly_to"]
                    },
                    "projection": {
                        "type": "string",
                        "enum": ["inherit", "mercator", "globe"],
                        "description": "Optional per-keyframe projection override (default: inherit)."
                    },
                    "projection_blend_s": {
                        "type": "number",
                        "minimum": 0,
                        "description": "Crossfade duration in seconds into this keyframe's projection (default: 0.5; 0.0 = instant cut)."
                    }
                },
                "required": ["path", "t", "lon", "lat", "zoom"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_border_layer",
            "description": "Fetch a boundary (country, province, sea, strait, lake, physical region, or river) via Natural Earth 10m / Nominatim and append it as a polygon layer (or route layer for rivers).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "query": { "type": "string", "description": "Country, state, island, or region name." },
                    "name": { "type": "string" },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "fill": rgba_schema,
                    "stroke": rgba_schema,
                    "stroke_width": { "type": "number", "minimum": 0 },
                    "stroke_dashed": { "type": "boolean", "description": "Enable dashed polygon border." },
                    "stroke_dash_speed_px_s": { "type": "number", "description": "Animated border dash speed in px/s (0 = static, negative reverses)." },
                    "flag_code": { "type": ["string", "null"], "description": "ISO 3166-1 alpha-2 country code for masked flag fill (e.g. 'id', 'es', 'jp')." },
                    "fill_image_path": { "type": ["string", "null"], "description": "Local image/texture path masked inside the polygon (overrides flag_code)." },
                    "fill_image_opacity": { "type": "number", "minimum": 0, "maximum": 1, "description": "Opacity of masked flag/image fill (default: 0.85)." },
                    "fill_image_scale": { "type": "number", "minimum": 0.15, "maximum": 3.0, "description": "Scale of masked flag/image relative to cover-fit (default: 1.0)." },
                    "fill_image_offset_x": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Horizontal offset of masked flag/image (+ shifts right, default: 0.0)." },
                    "fill_image_offset_y": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Vertical offset of masked flag/image (+ shifts down, default: 0.0)." },
                    "fill_image_edge_extend": { "type": "boolean", "description": "Extend edge pixels when scaled down (true, default) or reveal polygon fill color (false)." },
                    "blend_mode": { "type": "string", "enum": ["normal", "multiply", "screen", "overlay", "add", "soft_light", "hard_light", "darken", "lighten", "color"], "description": "Blend mode applied to polygon fill and masked flag/image (default: 'normal')." },
                    "lift_px": { "type": "number", "minimum": 0, "maximum": 36, "description": "3D country lift extrusion height in px (default: 0.0)." },
                    "lift_side_color": rgba_schema,
                    "lift_shadow": { "type": "number", "minimum": 0, "maximum": 1, "description": "Drop shadow strength under lifted polygon (default: 0.65)." },
                    "glow": { "type": "number", "minimum": 0 },
                    "dim_outside": { "type": "number", "minimum": 0, "maximum": 1 },
                    "mainland_only": { "type": "boolean", "description": "Keep only the single largest polygon ring when rendering (non-destructive)." },
                    "min_island_ratio": { "type": "number", "minimum": 0, "maximum": 1, "description": "Hide rings smaller than this fraction of the largest ring area (0.0..=1.0, non-destructive)." },
                    "hatch_enabled": { "type": "boolean", "description": "Enable clipped diagonal hatch fill inside the polygon." },
                    "hatch_angle_deg": { "type": "number", "minimum": 0, "maximum": 180, "description": "Diagonal hatch line angle in degrees (default: 45.0)." },
                    "hatch_spacing_px": { "type": "number", "minimum": 4, "maximum": 64, "description": "Spacing between diagonal hatch lines in px (default: 12.0)." },
                    "hatch_width_px": { "type": "number", "minimum": 0.5, "maximum": 12, "description": "Width of diagonal hatch lines in px (default: 2.0)." },
                    "hatch_color": rgba_schema,
                    "draw_on_s": {
                        "type": ["array", "null"],
                        "items": { "type": "number" },
                        "minItems": 2,
                        "maxItems": 2
                    },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "motion_blur": { "type": "boolean" }
                },
                "required": ["path", "query"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_label_layer",
            "description": "Append an anchored text label layer to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "text": { "type": "string" },
                    "lon": { "type": "number" },
                    "lat": { "type": "number" },
                    "height": { "type": "number" },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "orientation": { "type": "string", "enum": ["flat_on_map", "billboard", "follow_path", "standing_3d"] },
                    "scale_with_zoom": { "type": "boolean" },
                    "ref_zoom": { "type": "number" },
                    "show_shadow": { "type": "boolean" },
                    "show_stem": { "type": "boolean" },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "parent_id": { "type": ["string", "null"] },
                    "motion_blur": { "type": "boolean" },
                    "color": rgba_schema,
                    "font_family": { "type": "string", "enum": ["sans", "serif", "condensed", "mono"], "description": "Bundled font family (default: 'sans')." },
                    "font_size": { "type": "number", "exclusiveMinimum": 0 },
                    "letter_spacing": { "type": "number", "description": "Extra letter spacing in logical px (default: 0.0)." },
                    "path_points": {
                        "type": "array",
                        "description": "Optional >= 2 [lon, lat] waypoints for curved text following a geographic path.",
                        "items": {
                            "type": "array",
                            "items": { "type": "number" },
                            "minItems": 2,
                            "maxItems": 2
                        }
                    },
                    "stroke_color": rgba_schema,
                    "stroke_width": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "text", "lon", "lat"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_pin_layer",
            "description": "Append an anchored map pin marker layer to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "label": { "type": "string" },
                    "lon": { "type": "number" },
                    "lat": { "type": "number" },
                    "height": { "type": "number" },
                    "orientation": { "type": "string", "enum": ["flat_on_map", "billboard", "follow_path", "standing_3d"] },
                    "show_shadow": { "type": "boolean" },
                    "show_stem": { "type": "boolean" },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "parent_id": { "type": ["string", "null"] },
                    "motion_blur": { "type": "boolean" },
                    "color": rgba_schema,
                    "radius_px": { "type": "number", "exclusiveMinimum": 0 },
                    "marker_style": { "type": "string", "enum": ["dot", "target_reticle", "shockwave"], "description": "Pin marker visual style (default: 'dot')." },
                    "pulse_enabled": { "type": "boolean", "description": "Enable animated radar pulse rings behind this pin." },
                    "pulse_period_s": { "type": "number", "minimum": 0.3, "maximum": 6.0, "description": "Pulse cycle period in seconds (default: 1.6)." },
                    "pulse_max_radius_px": { "type": "number", "minimum": 8, "maximum": 160, "description": "Maximum expanded pulse ring radius in px (default: 34.0)." },
                    "pulse_rings": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Number of staggered pulse rings (default: 2)." },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "label", "lon", "lat"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_route_layer",
            "description": "Append a route polyline layer connecting [lon, lat] waypoints.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "name": { "type": "string" },
                    "points": {
                        "type": "array",
                        "minItems": 2,
                        "items": {
                            "type": "array",
                            "items": { "type": "number" },
                            "minItems": 2,
                            "maxItems": 2
                        }
                    },
                    "color": rgba_schema,
                    "width": { "type": "number", "exclusiveMinimum": 0 },
                    "dashed": { "type": "boolean" },
                    "dash_speed_px_s": { "type": "number", "description": "Animated marching-ants speed in px/s (0 = static, negative reverses)." },
                    "arrow_head": { "type": "boolean" },
                    "casing_width": { "type": "number", "minimum": 0 },
                    "casing_color": rgba_schema,
                    "glow": { "type": "number", "minimum": 0 },
                    "chevron_enabled": { "type": "boolean" },
                    "chevron_spacing_px": { "type": "number", "minimum": 12, "maximum": 160 },
                    "chevron_speed_px_s": { "type": "number" },
                    "comet_enabled": { "type": "boolean" },
                    "comet_period_s": { "type": "number", "minimum": 0.3, "maximum": 12.0 },
                    "comet_color": rgba_schema,
                    "curved_arc": { "type": "boolean" },
                    "draw_on_s": {
                        "type": ["array", "null"],
                        "items": { "type": "number" },
                        "minItems": 2,
                        "maxItems": 2
                    },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "motion_blur": { "type": "boolean" }
                },
                "required": ["path", "points"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_image_layer",
            "description": "Append an anchored image overlay layer to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "image_path": { "type": "string" },
                    "lon": { "type": "number" },
                    "lat": { "type": "number" },
                    "height": { "type": "number" },
                    "width_px": { "type": "number", "exclusiveMinimum": 0 },
                    "height_px": { "type": "number", "exclusiveMinimum": 0 },
                    "orientation": { "type": "string", "enum": ["flat_on_map", "billboard", "follow_path", "standing_3d"] },
                    "path_layer_id": { "type": "string" },
                    "scale_with_zoom": { "type": "boolean" },
                    "ref_zoom": { "type": "number" },
                    "show_shadow": { "type": "boolean" },
                    "show_stem": { "type": "boolean" },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "parent_id": { "type": ["string", "null"] },
                    "motion_blur": { "type": "boolean" },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "image_path", "lon", "lat"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_audio_track",
            "description": "Append an audio track (voiceover, bgm, or sfx) to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "audio_path": { "type": "string" },
                    "role": { "type": "string", "enum": ["voiceover", "bgm", "sfx"] },
                    "start_s": { "type": "number", "minimum": 0 },
                    "volume": { "type": "number", "minimum": 0 },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "audio_path"],
                "additionalProperties": false
            }
        },
        {
            "name": "update_or_remove_layer",
            "description": "Update common metadata (name, visible, in_s, out_s, parent_id, fade_in_s, fade_out_s, pop_in_s, motion_blur), anchor flags (show_shadow, show_stem), polygon island/hatch filters, or pin radar pulse options on a layer by layer_id, or remove it when remove=true.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "layer_id": { "type": "string" },
                    "remove": { "type": "boolean" },
                    "name": { "type": "string" },
                    "visible": { "type": "boolean" },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "parent_id": { "type": ["string", "null"] },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "motion_blur": { "type": "boolean" },
                    "show_shadow": { "type": "boolean" },
                    "show_stem": { "type": "boolean" },
                    "font_family": { "type": "string", "enum": ["sans", "serif", "condensed", "mono"], "description": "Text/Callout only: bundled font family." },
                    "mainland_only": { "type": "boolean", "description": "Polygon only: render only the single largest ring (non-destructive)." },
                    "min_island_ratio": { "type": "number", "minimum": 0, "maximum": 1, "description": "Polygon only: hide rings smaller than this fraction of the largest ring area (0.0..=1.0, non-destructive)." },
                    "stroke_dashed": { "type": "boolean", "description": "Polygon only: enable dashed border." },
                    "stroke_dash_speed_px_s": { "type": "number", "description": "Polygon only: animated dashed border speed in px/s." },
                    "hatch_enabled": { "type": "boolean", "description": "Polygon only: enable clipped diagonal hatch fill." },
                    "hatch_angle_deg": { "type": "number", "minimum": 0, "maximum": 180, "description": "Polygon only: diagonal hatch line angle in degrees." },
                    "hatch_spacing_px": { "type": "number", "minimum": 4, "maximum": 64, "description": "Polygon only: spacing between diagonal hatch lines in px." },
                    "hatch_width_px": { "type": "number", "minimum": 0.5, "maximum": 12, "description": "Polygon only: width of diagonal hatch lines in px." },
                    "hatch_color": rgba_schema,
                    "flag_code": { "type": ["string", "null"], "description": "Polygon/Callout only: ISO 3166-1 alpha-2 country code." },
                    "fill_image_path": { "type": ["string", "null"], "description": "Polygon only: local image/texture path masked inside the polygon." },
                    "fill_image_opacity": { "type": "number", "minimum": 0, "maximum": 1, "description": "Polygon only: opacity of masked flag/image fill." },
                    "fill_image_scale": { "type": "number", "minimum": 0.15, "maximum": 3.0, "description": "Polygon only: scale of masked flag/image relative to cover-fit." },
                    "fill_image_offset_x": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Polygon only: horizontal offset of masked flag/image (+ shifts right)." },
                    "fill_image_offset_y": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Polygon only: vertical offset of masked flag/image (+ shifts down)." },
                    "fill_image_edge_extend": { "type": "boolean", "description": "Polygon only: extend edge pixels when scaled down (true) or reveal fill color (false)." },
                    "blend_mode": { "type": "string", "enum": ["normal", "multiply", "screen", "overlay", "add", "soft_light", "hard_light", "darken", "lighten", "color"], "description": "Polygon only: blend mode for fill and masked flag/image." },
                    "lift_px": { "type": "number", "minimum": 0, "maximum": 36, "description": "Polygon only: 3D lift extrusion height in px." },
                    "lift_side_color": rgba_schema,
                    "lift_shadow": { "type": "number", "minimum": 0, "maximum": 1, "description": "Polygon only: drop shadow strength under lifted polygon." },
                    "preset": { "type": "string", "enum": ["card", "leader_label", "era_badge", "counter", "flag_card", "stat_bar", "bracket_stamp", "pill_tag"], "description": "Callout only: callout preset." },
                    "image_path": { "type": ["string", "null"], "description": "Callout FlagCard only: local thumbnail image path." },
                    "stat_a_label": { "type": "string", "description": "Callout StatBar only: label for bar A." },
                    "stat_a_value": { "type": "number", "description": "Callout StatBar only: numeric value for bar A." },
                    "stat_b_label": { "type": "string", "description": "Callout StatBar only: label for bar B." },
                    "stat_b_value": { "type": "number", "description": "Callout StatBar only: numeric value for bar B." },
                    "stat_b_color": rgba_schema,
                    "dashed": { "type": "boolean", "description": "Route only: enable dashed stroke." },
                    "dash_speed_px_s": { "type": "number", "description": "Route only: animated marching-ants speed in px/s." },
                    "casing_width": { "type": "number", "minimum": 0, "description": "Route only: outer casing width per side." },
                    "casing_color": rgba_schema,
                    "glow": { "type": "number", "minimum": 0, "description": "Route only: outer glow width." },
                    "chevron_enabled": { "type": "boolean", "description": "Route only: enable marching chevrons." },
                    "chevron_spacing_px": { "type": "number", "minimum": 12, "maximum": 160, "description": "Route only: chevron spacing in px." },
                    "chevron_speed_px_s": { "type": "number", "description": "Route only: chevron speed in px/s." },
                    "comet_enabled": { "type": "boolean", "description": "Route only: enable looping comet light pulse." },
                    "comet_period_s": { "type": "number", "minimum": 0.3, "maximum": 12.0, "description": "Route only: comet pulse loop period in seconds." },
                    "comet_color": rgba_schema,
                    "pulse_enabled": { "type": "boolean", "description": "Pin only: enable animated radar pulse rings." },
                    "pulse_period_s": { "type": "number", "minimum": 0.3, "maximum": 6.0, "description": "Pin only: pulse cycle period in seconds." },
                    "pulse_max_radius_px": { "type": "number", "minimum": 8, "maximum": 160, "description": "Pin only: maximum expanded pulse ring radius in px." },
                    "pulse_rings": { "type": "integer", "minimum": 1, "maximum": 4, "description": "Pin only: number of staggered pulse rings." },
                    "marker_style": { "type": "string", "enum": ["dot", "target_reticle", "shockwave"], "description": "Pin only: marker style." },
                    "letter_spacing": { "type": "number", "description": "Text only: extra letter spacing in logical px." },
                    "path_points": {
                        "type": "array",
                        "description": "Text only: [lon, lat] path points for curved text (empty = straight label).",
                        "items": {
                            "type": "array",
                            "items": { "type": "number" },
                            "minItems": 2,
                            "maxItems": 2
                        }
                    },
                    "title": { "type": "string", "description": "Overlay2D only: title text." },
                    "subtitle": { "type": "string", "description": "Overlay2D only: subtitle/body text." },
                    "x_pct": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Overlay2D only: normalized screen X center." },
                    "y_pct": { "type": "number", "minimum": 0.0, "maximum": 1.0, "description": "Overlay2D only: normalized screen Y center." },
                    "width_pct": { "type": "number", "minimum": 0.08, "maximum": 0.95, "description": "Overlay2D only: normalized box width." },
                    "font_size": { "type": "number", "exclusiveMinimum": 0, "description": "Overlay2D only: base font size." },
                    "bg_color": rgba_schema,
                    "accent_color": rgba_schema,
                    "text_color": rgba_schema
                },
                "required": ["path", "layer_id"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_overlay_layer",
            "description": "Append a 2D screen-space timeline overlay (chapter_title, photo_frame, or fact_box) rendered after vignette and before subtitles.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "title": { "type": "string" },
                    "subtitle": { "type": "string" },
                    "preset": { "type": "string", "enum": ["chapter_title", "photo_frame", "fact_box"] },
                    "x_pct": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "y_pct": { "type": "number", "minimum": 0.0, "maximum": 1.0 },
                    "width_pct": { "type": "number", "minimum": 0.08, "maximum": 0.95 },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "font_family": { "type": "string", "enum": ["sans", "serif", "condensed", "mono"] },
                    "font_size": { "type": "number", "exclusiveMinimum": 0 },
                    "image_path": { "type": ["string", "null"] },
                    "flag_code": { "type": ["string", "null"] },
                    "bg_color": rgba_schema,
                    "accent_color": rgba_schema,
                    "text_color": rgba_schema,
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "title"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_callout_layer",
            "description": "Append an anchored callout template layer (card, leader_label, era_badge, counter, flag_card, stat_bar, bracket_stamp, or pill_tag) to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "title": { "type": "string" },
                    "subtitle": { "type": "string" },
                    "lon": { "type": "number" },
                    "lat": { "type": "number" },
                    "height": { "type": "number" },
                    "preset": { "type": "string", "enum": ["card", "leader_label", "era_badge", "counter", "flag_card", "stat_bar", "bracket_stamp", "pill_tag"] },
                    "flag_code": { "type": ["string", "null"], "description": "ISO 3166-1 alpha-2 country code for FlagCard thumbnail." },
                    "image_path": { "type": ["string", "null"], "description": "Local thumbnail image path for FlagCard." },
                    "stat_a_label": { "type": "string", "description": "Label for StatBar bar A." },
                    "stat_a_value": { "type": "number", "description": "Value for StatBar bar A." },
                    "stat_b_label": { "type": "string", "description": "Label for StatBar bar B." },
                    "stat_b_value": { "type": "number", "description": "Value for StatBar bar B." },
                    "stat_b_color": rgba_schema,
                    "offset_px": {
                        "type": "array",
                        "items": { "type": "number" },
                        "minItems": 2,
                        "maxItems": 2
                    },
                    "font_family": { "type": "string", "enum": ["sans", "serif", "condensed", "mono"], "description": "Bundled font family (default: 'sans')." },
                    "font_size": { "type": "number", "exclusiveMinimum": 0 },
                    "bg_color": rgba_schema,
                    "accent_color": rgba_schema,
                    "text_color": rgba_schema,
                    "counter_start": { "type": "number" },
                    "counter_end": { "type": "number" },
                    "counter_decimals": { "type": "integer", "minimum": 0, "maximum": 6 },
                    "counter_prefix": { "type": "string" },
                    "counter_suffix": { "type": "string" },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 },
                    "pop_in_s": { "type": "number", "minimum": 0 },
                    "entrance_anim": { "type": "string", "enum": ["none", "typewriter", "slide_up", "slide_left", "drop_in", "wipe_left_to_right", "wipe_top_to_bottom", "tracking_expand"] },
                    "anim_in_s": { "type": "number", "minimum": 0 },
                    "idle_anim": { "type": "string", "enum": ["none", "pulse_glow", "float"] },
                    "idle_speed": { "type": "number", "minimum": 0.1, "maximum": 8.0 },
                    "parent_id": { "type": ["string", "null"] }
                },
                "required": ["path", "title", "lon", "lat"],
                "additionalProperties": false
            }
        },
        {
            "name": "add_historical_border",
            "description": "Load a historical basemap era (e.g. '1492', '1914', '1945', 'bc500'), match an entity name case-insensitively, and append it as a polygon layer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "era_id": { "type": "string", "description": "Historical era id or year substring (e.g. 'bc500', '1492', '1914', '1945')." },
                    "query": { "type": "string", "description": "Entity or empire name to match case-insensitively." },
                    "name": { "type": "string" },
                    "mainland_only": { "type": "boolean" },
                    "min_island_ratio": { "type": "number", "minimum": 0, "maximum": 1 },
                    "fill": rgba_schema,
                    "stroke": rgba_schema,
                    "stroke_width": { "type": "number", "minimum": 0 },
                    "stroke_dashed": { "type": "boolean", "description": "Enable dashed polygon border." },
                    "stroke_dash_speed_px_s": { "type": "number", "description": "Animated border dash speed in px/s (0 = static, negative reverses)." },
                    "flag_code": { "type": ["string", "null"], "description": "ISO 3166-1 alpha-2 country code for masked flag fill (e.g. 'id', 'es', 'jp')." },
                    "fill_image_path": { "type": ["string", "null"], "description": "Local image/texture path masked inside the polygon (overrides flag_code)." },
                    "fill_image_opacity": { "type": "number", "minimum": 0, "maximum": 1, "description": "Opacity of masked flag/image fill (default: 0.85)." },
                    "fill_image_scale": { "type": "number", "minimum": 0.15, "maximum": 3.0, "description": "Scale of masked flag/image relative to cover-fit (default: 1.0)." },
                    "fill_image_offset_x": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Horizontal offset of masked flag/image (+ shifts right, default: 0.0)." },
                    "fill_image_offset_y": { "type": "number", "minimum": -1.0, "maximum": 1.0, "description": "Vertical offset of masked flag/image (+ shifts down, default: 0.0)." },
                    "fill_image_edge_extend": { "type": "boolean", "description": "Extend edge pixels when scaled down (true, default) or reveal polygon fill color (false)." },
                    "blend_mode": { "type": "string", "enum": ["normal", "multiply", "screen", "overlay", "add", "soft_light", "hard_light", "darken", "lighten", "color"], "description": "Blend mode applied to polygon fill and masked flag/image (default: 'normal')." },
                    "lift_px": { "type": "number", "minimum": 0, "maximum": 36, "description": "3D country lift extrusion height in px (default: 0.0)." },
                    "lift_side_color": rgba_schema,
                    "lift_shadow": { "type": "number", "minimum": 0, "maximum": 1, "description": "Drop shadow strength under lifted polygon (default: 0.65)." },
                    "glow": { "type": "number", "minimum": 0 },
                    "dim_outside": { "type": "number", "minimum": 0, "maximum": 1 },
                    "draw_on_s": {
                        "type": ["array", "null"],
                        "items": { "type": "number" },
                        "minItems": 2,
                        "maxItems": 2
                    },
                    "in_s": { "type": "number", "minimum": 0 },
                    "out_s": { "type": "number", "minimum": 0 },
                    "fade_in_s": { "type": "number", "minimum": 0 },
                    "fade_out_s": { "type": "number", "minimum": 0 }
                },
                "required": ["path", "era_id", "query"],
                "additionalProperties": false
            }
        },
        {
            "name": "manage_subtitles",
            "description": "Add a subtitle cue, import an .srt file, clear cues, or update subtitle styling.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "action": { "type": "string", "enum": ["add_cue", "import_srt", "clear", "set_style"] },
                    "start_s": { "type": "number", "minimum": 0 },
                    "end_s": { "type": "number", "exclusiveMinimum": 0 },
                    "text": { "type": "string" },
                    "srt_path": { "type": "string" },
                    "style": {
                        "type": "object",
                        "properties": {
                            "enabled": { "type": "boolean" },
                            "font_family": { "type": "string", "enum": ["sans", "serif", "condensed", "mono"], "description": "Bundled font family (default: 'sans')." },
                            "font_size": { "type": "number", "exclusiveMinimum": 0 },
                            "bottom_margin_pct": { "type": "number", "minimum": 0.0, "maximum": 0.5 },
                            "color": rgba_schema,
                            "stroke_color": rgba_schema,
                            "stroke_width": { "type": "number", "minimum": 0 },
                            "bg_pill": { "type": "boolean" },
                            "bg_color": rgba_schema
                        },
                        "additionalProperties": false
                    }
                },
                "required": ["path", "action"],
                "additionalProperties": false
            }
        },
        {
            "name": "apply_style_preset",
            "description": "Apply a built-in or disk-saved style preset (basemap, background, map style, post-FX, subtitle style) to the project.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "preset_name": { "type": "string", "description": "Name of the style preset to apply." }
                },
                "required": ["path", "preset_name"],
                "additionalProperties": false
            }
        },
        {
            "name": "render_frame_png",
            "description": "Render a single frame at time t to a PNG file for visual inspection (defaults to max 960px on the long edge).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "t": { "type": "number", "minimum": 0 },
                    "output_png": { "type": "string" },
                    "width": { "type": "integer", "minimum": 16, "maximum": 3840 },
                    "height": { "type": "integer", "minimum": 16, "maximum": 3840 },
                    "fetch_online_tiles": { "type": "boolean", "description": "Fetch visible tiles and parent fallbacks online (default: true)." }
                },
                "required": ["path", "t", "output_png"],
                "additionalProperties": false
            }
        },
        {
            "name": "export_mp4",
            "description": "Export the full project deterministically to an H.264 MP4 video using FFmpeg.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "output_mp4": { "type": "string" },
                    "crf": { "type": "integer", "minimum": 0, "maximum": 51 },
                    "fetch_online_tiles": { "type": "boolean" }
                },
                "required": ["path", "output_mp4"],
                "additionalProperties": false
            }
        }
    ])
}

pub fn execute_tool(name: &str, args: &Value, ctx: &McpContext) -> Result<Value, String> {
    match name {
        "create_project" => tool_create_project(args),
        "get_project_summary" => tool_get_project_summary(args),
        "set_project_settings" => tool_set_project_settings(args),
        "search_location" => tool_search_location(args, ctx),
        "add_camera_keyframe" => tool_add_camera_keyframe(args),
        "add_border_layer" => tool_add_border_layer(args, ctx),
        "add_label_layer" => tool_add_label_layer(args),
        "add_pin_layer" => tool_add_pin_layer(args),
        "add_route_layer" => tool_add_route_layer(args),
        "add_image_layer" => tool_add_image_layer(args),
        "add_audio_track" => tool_add_audio_track(args),
        "update_or_remove_layer" => tool_update_or_remove_layer(args),
        "add_overlay_layer" => tool_add_overlay_layer(args),
        "add_callout_layer" => tool_add_callout_layer(args),
        "add_historical_border" => tool_add_historical_border(args, ctx),
        "manage_subtitles" => tool_manage_subtitles(args),
        "apply_style_preset" => tool_apply_style_preset(args, ctx),
        "render_frame_png" => tool_render_frame_png(args, ctx),
        "export_mp4" => tool_export_mp4(args, ctx),
        other => Err(format!("Unknown tool: '{other}'")),
    }
}

fn tool_create_project(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let title = opt_str(args, "title").unwrap_or("Untitled Map");
    let aspect = match opt_str(args, "aspect").unwrap_or("9:16") {
        "9:16" => AspectRatio::Portrait9x16,
        "16:9" => AspectRatio::Landscape16x9,
        other => return Err(format!("Invalid aspect '{other}': expected '9:16' or '16:9'")),
    };
    let fps = match args.get("fps") {
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| "Parameter 'fps' must be a positive integer".to_string())?;
            if !(1..=120).contains(&n) {
                return Err("Parameter 'fps' must be between 1 and 120".into());
            }
            n as u32
        }
        None => 30,
    };

    let mut project = Project::new(title, aspect, fps);
    if let Some(dur) = opt_f64(args, "duration_s")? {
        if dur <= 0.0 {
            return Err("Parameter 'duration_s' must be greater than 0".into());
        }
        project.scenes[0].duration_s = dur;
    }
    if let Some(bm) = opt_str(args, "basemap_id") {
        project.settings.basemap_id = bm.to_string();
    }
    if let Some(proj_str) = opt_str(args, "projection") {
        project.settings.projection = match proj_str {
            "mercator" => ProjectionMode::Mercator,
            "globe" => ProjectionMode::Globe,
            other => {
                return Err(format!(
                    "Invalid projection '{other}': expected 'mercator' or 'globe'"
                ))
            }
        };
    }
    if let Some(atmo_val) = args.get("globe_atmosphere") {
        let atmo_obj = atmo_val
            .as_object()
            .ok_or_else(|| "Parameter 'globe_atmosphere' must be an object".to_string())?;
        let atmo = &mut project.settings.globe_atmosphere;
        if let Some(v) = atmo_obj.get("enabled") {
            atmo.enabled = v.as_bool().ok_or_else(|| {
                "Parameter 'globe_atmosphere.enabled' must be a boolean".to_string()
            })?;
        }
        if let Some(v) = atmo_obj.get("color") {
            atmo.color = parse_color_hex_or_rgba(v, "globe_atmosphere.color")?;
        }
        if let Some(v) = atmo_obj.get("intensity") {
            atmo.intensity =
                parse_finite_f64_value(v, "globe_atmosphere.intensity")?.clamp(0.0, 1.0) as f32;
        }
    }
    if let Some(t_val) = args.get("terrain") {
        let t_obj = t_val
            .as_object()
            .ok_or_else(|| "Parameter 'terrain' must be an object".to_string())?;
        let terrain = &mut project.settings.terrain;
        if let Some(v) = t_obj.get("enabled") {
            terrain.enabled = v
                .as_bool()
                .ok_or_else(|| "Parameter 'terrain.enabled' must be a boolean".to_string())?;
        }
        if let Some(v) = t_obj.get("relief_3d") {
            terrain.relief_3d = v
                .as_bool()
                .ok_or_else(|| "Parameter 'terrain.relief_3d' must be a boolean".to_string())?;
        }
        if let Some(v) = t_obj.get("exaggeration") {
            terrain.exaggeration =
                parse_finite_f64_value(v, "terrain.exaggeration")?.clamp(0.0, 5.0) as f32;
        }
        if let Some(v) = t_obj.get("hillshade_strength") {
            terrain.hillshade_strength =
                parse_finite_f64_value(v, "terrain.hillshade_strength")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = t_obj.get("sun_azimuth_deg") {
            terrain.sun_azimuth_deg =
                (parse_finite_f64_value(v, "terrain.sun_azimuth_deg")? as f32).rem_euclid(360.0);
        }
        if let Some(v) = t_obj.get("sun_altitude_deg") {
            terrain.sun_altitude_deg =
                parse_finite_f64_value(v, "terrain.sun_altitude_deg")?.clamp(5.0, 85.0) as f32;
        }
    }

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "path": path.to_string_lossy(),
        "title": project.meta.title,
        "aspect": if aspect == AspectRatio::Portrait9x16 { "9:16" } else { "16:9" },
        "width": project.meta.width,
        "height": project.meta.height,
        "fps": project.meta.fps,
        "duration_s": project.scenes[0].duration_s,
        "basemap_id": project.settings.basemap_id,
        "scene_id": project.scenes[0].id
    }))
}

fn tool_get_project_summary(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let project = load_existing(&path)?;

    let scenes: Vec<Value> = project
        .scenes
        .iter()
        .map(|s| {
            let layers: Vec<Value> = s.layers.iter().map(layer_summary).collect();
            json!({
                "id": s.id,
                "name": s.name,
                "duration_s": s.duration_s,
                "camera_follow_layer_id": s.camera_follow_layer_id,
                "camera_fx": s.camera_fx,
                "background": s.background,
                "effective_background": s.effective_background(&project.settings),
                "camera_keyframes": s.camera_keyframes,
                "layers": layers
            })
        })
        .collect();

    Ok(json!({
        "path": path.to_string_lossy(),
        "schema_version": project.schema_version,
        "meta": project.meta,
        "settings": project.settings,
        "projection": project.settings.projection,
        "globe_atmosphere": project.settings.globe_atmosphere,
        "terrain": project.settings.terrain,
        "graticule": project.settings.graticule,
        "camera_fx": project.scenes.first().map(|s| s.camera_fx.clone()),
        "map_style": project.settings.map_style,
        "post_fx": project.settings.post_fx,
        "camera_follow_layer_id": project.scenes.first().and_then(|s| s.camera_follow_layer_id.clone()),
        "subtitle_count": project.subtitles.len(),
        "subtitle_style": project.subtitle_style,
        "total_duration_s": project.total_duration_s(),
        "scenes": scenes,
        "audio_tracks": project.audio_tracks
    }))
}

fn layer_summary(layer: &Layer) -> Value {
    let (layer_type, point_count, ring_count) = match &layer.kind {
        LayerKind::Polygon { rings, .. } => {
            let pts: usize = rings.iter().map(|r| r.len()).sum();
            ("polygon", pts, Some(rings.len()))
        }
        LayerKind::Route { points, .. } => ("route", points.len(), None),
        LayerKind::Text { .. } => ("text", 1, None),
        LayerKind::Pin { .. } => ("pin", 1, None),
        LayerKind::Image { .. } => ("image", 1, None),
        LayerKind::Callout { .. } => ("callout", 1, None),
        LayerKind::Overlay2D { .. } => ("overlay2d", 1, None),
    };
    let mut obj = json!({
        "id": layer.id,
        "name": layer.name,
        "type": layer_type,
        "visible": layer.visible,
        "locked": layer.locked,
        "parent_id": layer.parent_id,
        "in_s": layer.in_s,
        "out_s": layer.out_s,
        "fade_in_s": layer.fade_in_s,
        "fade_out_s": layer.fade_out_s,
        "pop_in_s": layer.pop_in_s,
        "entrance_anim": entrance_anim_to_str(layer.entrance_anim),
        "anim_in_s": layer.anim_in_s,
        "idle_anim": idle_anim_to_str(layer.idle_anim),
        "idle_speed": layer.idle_speed,
        "motion_blur": layer.motion_blur,
        "point_count": point_count,
        "keyframe_count": layer.keyframes.len()
    });
    if let Some(rc) = ring_count {
        obj["ring_count"] = json!(rc);
    }
    if let Some(anchor) = layer.anchor() {
        obj["orientation"] = json!(orientation_to_str(anchor.orientation));
        obj["show_shadow"] = json!(anchor.show_shadow);
        obj["show_stem"] = json!(anchor.show_stem);
    }
    match &layer.kind {
        LayerKind::Polygon { style, .. } => {
            obj["mainland_only"] = json!(style.mainland_only);
            obj["min_island_ratio"] = json!(style.min_island_ratio);
            obj["stroke_dashed"] = json!(style.stroke_dashed);
            obj["stroke_dash_speed_px_s"] = json!(style.stroke_dash_speed_px_s);
            obj["hatch_enabled"] = json!(style.hatch_enabled);
            obj["hatch_angle_deg"] = json!(style.hatch_angle_deg);
            obj["hatch_spacing_px"] = json!(style.hatch_spacing_px);
            obj["hatch_width_px"] = json!(style.hatch_width_px);
            obj["hatch_color"] = json!(style.hatch_color);
            obj["flag_code"] = json!(style.flag_code);
            obj["fill_image_path"] = json!(style.fill_image_path);
            obj["fill_image_opacity"] = json!(style.fill_image_opacity);
            if style.blend_mode != BlendModeKind::Normal {
                obj["blend_mode"] = json!(blend_mode_to_str(style.blend_mode));
            }
            if (style.fill_image_scale - 1.0).abs() > 1e-4 {
                obj["fill_image_scale"] = json!(style.fill_image_scale);
            }
            if style.fill_image_offset_x.abs() > 1e-4 {
                obj["fill_image_offset_x"] = json!(style.fill_image_offset_x);
            }
            if style.fill_image_offset_y.abs() > 1e-4 {
                obj["fill_image_offset_y"] = json!(style.fill_image_offset_y);
            }
            if !style.fill_image_edge_extend {
                obj["fill_image_edge_extend"] = json!(style.fill_image_edge_extend);
            }
            obj["lift_px"] = json!(style.lift_px);
            obj["lift_side_color"] = json!(style.lift_side_color);
            obj["lift_shadow"] = json!(style.lift_shadow);
        }
        LayerKind::Route { style, .. } => {
            obj["dashed"] = json!(style.dashed);
            obj["dash_speed_px_s"] = json!(style.dash_speed_px_s);
            obj["casing_width"] = json!(style.casing_width);
            obj["casing_color"] = json!(style.casing_color);
            obj["glow"] = json!(style.glow);
            obj["chevron_enabled"] = json!(style.chevron_enabled);
            obj["chevron_spacing_px"] = json!(style.chevron_spacing_px);
            obj["chevron_speed_px_s"] = json!(style.chevron_speed_px_s);
            obj["comet_enabled"] = json!(style.comet_enabled);
            obj["comet_period_s"] = json!(style.comet_period_s);
            obj["comet_color"] = json!(style.comet_color);
        }
        LayerKind::Pin {
            marker_style,
            pulse_enabled,
            pulse_period_s,
            pulse_max_radius_px,
            pulse_rings,
            ..
        } => {
            obj["marker_style"] = json!(pin_marker_style_to_str(*marker_style));
            obj["pulse_enabled"] = json!(pulse_enabled);
            obj["pulse_period_s"] = json!(pulse_period_s);
            obj["pulse_max_radius_px"] = json!(pulse_max_radius_px);
            obj["pulse_rings"] = json!(pulse_rings);
        }
        LayerKind::Text {
            style, path_points, ..
        } => {
            obj["font_family"] = json!(font_family_to_str(style.font_family));
            obj["letter_spacing"] = json!(style.letter_spacing);
            obj["path_point_count"] = json!(path_points.len());
        }
        LayerKind::Overlay2D {
            title,
            subtitle,
            x_pct,
            y_pct,
            width_pct,
            style,
        } => {
            obj["preset"] = json!(overlay_preset_to_str(style.preset));
            obj["font_family"] = json!(font_family_to_str(style.font_family));
            obj["title"] = json!(title);
            obj["subtitle"] = json!(subtitle);
            obj["x_pct"] = json!(x_pct);
            obj["y_pct"] = json!(y_pct);
            obj["width_pct"] = json!(width_pct);
            obj["image_path"] = json!(style.image_path);
            obj["flag_code"] = json!(style.flag_code);
        }
        LayerKind::Callout {
            title,
            subtitle,
            style,
            ..
        } => {
            obj["preset"] = json!(callout_preset_to_str(style.preset));
            obj["font_family"] = json!(font_family_to_str(style.font_family));
            obj["title"] = json!(title);
            obj["subtitle"] = json!(subtitle);
            obj["flag_code"] = json!(style.flag_code);
            obj["image_path"] = json!(style.image_path);
            obj["stat_a_label"] = json!(style.stat_a_label);
            obj["stat_a_value"] = json!(style.stat_a_value);
            obj["stat_b_label"] = json!(style.stat_b_label);
            obj["stat_b_value"] = json!(style.stat_b_value);
            obj["stat_b_color"] = json!(style.stat_b_color);
        }
        _ => {}
    }
    obj
}

fn tool_set_project_settings(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let mut project = load_existing(&path)?;

    if let Some(bm) = opt_str(args, "basemap_id") {
        project.settings.basemap_id = bm.to_string();
    }
    if let Some(proj_str) = opt_str(args, "projection") {
        project.settings.projection = match proj_str {
            "mercator" => ProjectionMode::Mercator,
            "globe" => ProjectionMode::Globe,
            other => {
                return Err(format!(
                    "Invalid projection '{other}': expected 'mercator' or 'globe'"
                ))
            }
        };
    }
    if let Some(atmo_val) = args.get("globe_atmosphere") {
        let atmo_obj = atmo_val
            .as_object()
            .ok_or_else(|| "Parameter 'globe_atmosphere' must be an object".to_string())?;
        let atmo = &mut project.settings.globe_atmosphere;
        if let Some(v) = atmo_obj.get("enabled") {
            atmo.enabled = v.as_bool().ok_or_else(|| {
                "Parameter 'globe_atmosphere.enabled' must be a boolean".to_string()
            })?;
        }
        if let Some(v) = atmo_obj.get("color") {
            atmo.color = parse_color_hex_or_rgba(v, "globe_atmosphere.color")?;
        }
        if let Some(v) = atmo_obj.get("intensity") {
            atmo.intensity =
                parse_finite_f64_value(v, "globe_atmosphere.intensity")?.clamp(0.0, 1.0) as f32;
        }
    }
    if let Some(t_val) = args.get("terrain") {
        let t_obj = t_val
            .as_object()
            .ok_or_else(|| "Parameter 'terrain' must be an object".to_string())?;
        let terrain = &mut project.settings.terrain;
        if let Some(v) = t_obj.get("enabled") {
            terrain.enabled = v
                .as_bool()
                .ok_or_else(|| "Parameter 'terrain.enabled' must be a boolean".to_string())?;
        }
        if let Some(v) = t_obj.get("relief_3d") {
            terrain.relief_3d = v
                .as_bool()
                .ok_or_else(|| "Parameter 'terrain.relief_3d' must be a boolean".to_string())?;
        }
        if let Some(v) = t_obj.get("exaggeration") {
            terrain.exaggeration =
                parse_finite_f64_value(v, "terrain.exaggeration")?.clamp(0.0, 5.0) as f32;
        }
        if let Some(v) = t_obj.get("hillshade_strength") {
            terrain.hillshade_strength =
                parse_finite_f64_value(v, "terrain.hillshade_strength")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = t_obj.get("sun_azimuth_deg") {
            terrain.sun_azimuth_deg =
                (parse_finite_f64_value(v, "terrain.sun_azimuth_deg")? as f32).rem_euclid(360.0);
        }
        if let Some(v) = t_obj.get("sun_altitude_deg") {
            terrain.sun_altitude_deg =
                parse_finite_f64_value(v, "terrain.sun_altitude_deg")?.clamp(5.0, 85.0) as f32;
        }
    }
    if let Some(dur) = opt_f64(args, "duration_s")? {
        if dur <= 0.0 {
            return Err("Parameter 'duration_s' must be greater than 0".into());
        }
        let scene = ensure_first_scene_mut(&mut project);
        scene.duration_s = dur;
    }
    if let Some(bg_val) = args.get("background") {
        let bg_obj = bg_val
            .as_object()
            .ok_or_else(|| "Parameter 'background' must be an object".to_string())?;
        let bg = &mut project.settings.default_background;
        if let Some(mode_str) = bg_obj.get("mode").and_then(Value::as_str) {
            bg.mode = match mode_str {
                "solid" => BackgroundMode::Solid,
                "gradient" => BackgroundMode::Gradient,
                "image" => BackgroundMode::Image,
                other => {
                    return Err(format!(
                        "Invalid background mode '{other}': expected 'solid', 'gradient', or 'image'"
                    ))
                }
            };
        }
        if let Some(v) = bg_obj.get("color_top") {
            bg.color_top = parse_rgba_value(v, "background.color_top")?;
        }
        if let Some(v) = bg_obj.get("color_bottom") {
            bg.color_bottom = parse_rgba_value(v, "background.color_bottom")?;
        }
        if let Some(v) = bg_obj.get("image_path") {
            if v.is_null() {
                bg.image_path = None;
            } else if let Some(s) = v.as_str() {
                bg.image_path = Some(PathBuf::from(s));
            } else {
                return Err("Parameter 'background.image_path' must be a string or null".into());
            }
        }
        if let Some(v) = bg_obj.get("edge_fade") {
            let f = v
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| "Parameter 'background.edge_fade' must be a finite number".to_string())?;
            bg.edge_fade = (f as f32).clamp(0.0, 0.15);
        }
    }
    if let Some(ms_val) = args.get("map_style") {
        let ms_obj = ms_val
            .as_object()
            .ok_or_else(|| "Parameter 'map_style' must be an object".to_string())?;
        let ms = &mut project.settings.map_style;
        if let Some(v) = ms_obj.get("brightness") {
            ms.brightness = parse_finite_f64_value(v, "map_style.brightness")?.clamp(-1.0, 1.0) as f32;
        }
        if let Some(v) = ms_obj.get("contrast") {
            ms.contrast = parse_finite_f64_value(v, "map_style.contrast")?.clamp(0.0, 3.0) as f32;
        }
        if let Some(v) = ms_obj.get("saturation") {
            ms.saturation = parse_finite_f64_value(v, "map_style.saturation")?.clamp(0.0, 3.0) as f32;
        }
        if let Some(v) = ms_obj.get("sepia") {
            ms.sepia = parse_finite_f64_value(v, "map_style.sepia")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = ms_obj.get("tint_color") {
            ms.tint_color = parse_rgba_value(v, "map_style.tint_color")?;
        }
        if let Some(v) = ms_obj.get("tint_strength") {
            ms.tint_strength =
                parse_finite_f64_value(v, "map_style.tint_strength")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = ms_obj.get("paper_grain") {
            ms.paper_grain =
                parse_finite_f64_value(v, "map_style.paper_grain")?.clamp(0.0, 1.0) as f32;
        }
    }
    if let Some(fx_val) = args.get("post_fx") {
        let fx_obj = fx_val
            .as_object()
            .ok_or_else(|| "Parameter 'post_fx' must be an object".to_string())?;
        let fx = &mut project.settings.post_fx;
        if let Some(v) = fx_obj.get("vignette") {
            fx.vignette = parse_finite_f64_value(v, "post_fx.vignette")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = fx_obj.get("film_grain") {
            fx.film_grain = parse_finite_f64_value(v, "post_fx.film_grain")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = fx_obj.get("depth_haze") {
            fx.depth_haze = parse_finite_f64_value(v, "post_fx.depth_haze")?.clamp(0.0, 1.0) as f32;
        }
        if let Some(v) = fx_obj.get("depth_haze_color") {
            fx.depth_haze_color = parse_color_hex_or_rgba(v, "post_fx.depth_haze_color")?;
        }
        if let Some(v) = fx_obj.get("motion_blur_enabled") {
            fx.motion_blur_enabled = v
                .as_bool()
                .ok_or_else(|| "Parameter 'post_fx.motion_blur_enabled' must be a boolean".to_string())?;
        }
        if let Some(v) = fx_obj.get("motion_blur_samples") {
            let n = v
                .as_u64()
                .ok_or_else(|| "Parameter 'post_fx.motion_blur_samples' must be an integer".to_string())?;
            fx.motion_blur_samples = n.clamp(1, 16) as u8;
        }
        if let Some(v) = fx_obj.get("shutter_angle_deg") {
            fx.shutter_angle_deg =
                parse_finite_f64_value(v, "post_fx.shutter_angle_deg")?.clamp(0.0, 360.0) as f32;
        }
        if let Some(v) = fx_obj.get("watermark_path") {
            if v.is_null() {
                fx.watermark_path = None;
            } else if let Some(s) = v.as_str() {
                fx.watermark_path = if s.trim().is_empty() {
                    None
                } else {
                    Some(PathBuf::from(s))
                };
            } else {
                return Err("Parameter 'post_fx.watermark_path' must be a string or null".into());
            }
        }
        if let Some(v) = fx_obj.get("watermark_corner") {
            let s = v.as_str().ok_or_else(|| {
                "Parameter 'post_fx.watermark_corner' must be a string".to_string()
            })?;
            fx.watermark_corner = parse_watermark_corner(s)?;
        }
        if let Some(v) = fx_obj.get("watermark_scale") {
            fx.watermark_scale =
                parse_finite_f64_value(v, "post_fx.watermark_scale")?.clamp(0.01, 1.0) as f32;
        }
        if let Some(v) = fx_obj.get("watermark_opacity") {
            fx.watermark_opacity =
                parse_finite_f64_value(v, "post_fx.watermark_opacity")?.clamp(0.0, 1.0) as f32;
        }
    }
    if let Some(grat_val) = args.get("graticule") {
        let obj = grat_val
            .as_object()
            .ok_or_else(|| "Parameter 'graticule' must be an object".to_string())?;
        if let Some(v) = obj.get("enabled") {
            project.settings.graticule.enabled = v
                .as_bool()
                .ok_or_else(|| "graticule.enabled must be a boolean".to_string())?;
        }
        if let Some(v) = obj.get("step_deg") {
            let n = v
                .as_f64()
                .ok_or_else(|| "graticule.step_deg must be a number".to_string())?;
            project.settings.graticule.step_deg = (n as f32).clamp(5.0, 45.0);
        }
        if let Some(v) = obj.get("width_px") {
            let n = v
                .as_f64()
                .ok_or_else(|| "graticule.width_px must be a number".to_string())?;
            project.settings.graticule.width_px = (n as f32).clamp(0.5, 4.0);
        }
        if let Some(v) = obj.get("color") {
            project.settings.graticule.color = parse_color_hex_or_rgba(v, "graticule.color")?;
        }
    }
    if let Some(fx_val) = args.get("camera_fx") {
        let obj = fx_val
            .as_object()
            .ok_or_else(|| "Parameter 'camera_fx' must be an object".to_string())?;
        let scene = ensure_first_scene_mut(&mut project);
        if let Some(v) = obj.get("drift_amount") {
            let n = v
                .as_f64()
                .ok_or_else(|| "camera_fx.drift_amount must be a number".to_string())?;
            scene.camera_fx.drift_amount = (n as f32).clamp(0.0, 1.0);
        }
        if let Some(v) = obj.get("drift_speed") {
            let n = v
                .as_f64()
                .ok_or_else(|| "camera_fx.drift_speed must be a number".to_string())?;
            scene.camera_fx.drift_speed = (n as f32).clamp(0.05, 2.5);
        }
        if let Some(v) = obj.get("shakes") {
            let arr = v
                .as_array()
                .ok_or_else(|| "camera_fx.shakes must be an array".to_string())?;
            let mut shakes = Vec::with_capacity(arr.len());
            for item in arr {
                let s_obj = item
                    .as_object()
                    .ok_or_else(|| "Each shake event must be an object".to_string())?;
                let t = s_obj
                    .get("t")
                    .and_then(Value::as_f64)
                    .ok_or_else(|| "shake.t must be a number".to_string())?;
                let duration_s = s_obj
                    .get("duration_s")
                    .and_then(Value::as_f64)
                    .unwrap_or_else(tc_core::project::default_shake_duration)
                    .clamp(0.05, 3.0);
                let intensity = s_obj
                    .get("intensity")
                    .and_then(Value::as_f64)
                    .unwrap_or_else(|| tc_core::project::default_shake_intensity() as f64)
                    .clamp(0.0, 2.0) as f32;
                shakes.push(CameraShakeEvent {
                    t: t.max(0.0),
                    duration_s,
                    intensity,
                });
            }
            shakes.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            scene.camera_fx.shakes = shakes;
        }
    }
    if let Some(follow_val) = args.get("camera_follow_layer_id") {
        let scene = ensure_first_scene_mut(&mut project);
        if follow_val.is_null() {
            scene.camera_follow_layer_id = None;
        } else if let Some(s) = follow_val.as_str() {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                scene.camera_follow_layer_id = None;
            } else if !scene.layers.iter().any(|l| l.id == trimmed) {
                return Err(format!(
                    "camera_follow_layer_id '{trimmed}' does not match any layer in scene 0"
                ));
            } else {
                scene.camera_follow_layer_id = Some(trimmed.to_string());
            }
        } else {
            return Err("Parameter 'camera_follow_layer_id' must be a string or null".into());
        }
    }

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "path": path.to_string_lossy(),
        "basemap_id": project.settings.basemap_id,
        "projection": project.settings.projection,
        "globe_atmosphere": project.settings.globe_atmosphere,
        "terrain": project.settings.terrain,
        "graticule": project.settings.graticule,
        "camera_fx": project.scenes.first().map(|s| s.camera_fx.clone()),
        "duration_s": project.scenes.first().map(|s| s.duration_s).unwrap_or(0.0),
        "camera_follow_layer_id": project.scenes.first().and_then(|s| s.camera_follow_layer_id.clone()),
        "default_background": project.settings.default_background,
        "map_style": project.settings.map_style,
        "post_fx": project.settings.post_fx
    }))
}

fn tool_search_location(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let query = req_str(args, "query")?.trim();
    if query.is_empty() {
        return Err("Parameter 'query' cannot be empty".into());
    }
    let limit = match args.get("limit") {
        Some(v) => v
            .as_u64()
            .ok_or_else(|| "Parameter 'limit' must be a positive integer".to_string())?
            .clamp(1, 20) as usize,
        None => 8,
    };

    let mut results = ctx
        .rt
        .block_on(ctx.search_client.search(query))
        .map_err(|e| format!("Location search failed: {e}"))?;
    results.truncate(limit);

    let items: Vec<Value> = results
        .into_iter()
        .map(|r| {
            json!({
                "display_name": r.display_name,
                "category": r.category,
                "lon": r.lon,
                "lat": r.lat,
                "bbox": r.bbox
            })
        })
        .collect();

    Ok(json!({
        "query": query,
        "results": items
    }))
}

fn tool_add_camera_keyframe(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let t = req_f64(args, "t")?;
    if t < 0.0 {
        return Err("Parameter 't' must be >= 0".into());
    }
    let lon = req_f64(args, "lon")?;
    let lat = req_f64(args, "lat")?;
    let zoom = req_f64(args, "zoom")?;
    let pitch = opt_f64(args, "pitch")?.unwrap_or(0.0);
    let bearing = opt_f64(args, "bearing")?.unwrap_or(0.0);
    let roll = opt_f64(args, "roll")?.unwrap_or(0.0);
    let fov = opt_f64(args, "fov")?.unwrap_or(45.0);
    let ease = match opt_str(args, "ease").unwrap_or("smooth_fly_to") {
        "linear" => EasingKind::Linear,
        "ease_in" => EasingKind::EaseIn,
        "ease_out" => EasingKind::EaseOut,
        "ease_in_out" => EasingKind::EaseInOut,
        "smooth_fly_to" => EasingKind::SmoothFlyTo,
        other => {
            return Err(format!(
                "Invalid ease '{other}': expected linear, ease_in, ease_out, ease_in_out, or smooth_fly_to"
            ))
        }
    };

    let projection = match opt_str(args, "projection") {
        None | Some("inherit") => None,
        Some("mercator") => Some(ProjectionMode::Mercator),
        Some("globe") => Some(ProjectionMode::Globe),
        Some(other) => {
            return Err(format!(
                "Invalid projection '{other}': expected inherit, mercator, or globe"
            ))
        }
    };
    let projection_blend_s = match opt_f64(args, "projection_blend_s")? {
        Some(v) if v < 0.0 => return Err("Parameter 'projection_blend_s' must be >= 0".into()),
        Some(v) => v,
        None => 0.5,
    };

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    scene.camera_keyframes.retain(|k| (k.t - t).abs() > 0.03);
    scene.camera_keyframes.push(CameraKeyframe {
        t,
        lon,
        lat,
        zoom,
        pitch,
        bearing,
        roll,
        fov,
        ease,
        projection,
        projection_blend_s,
    });
    scene
        .camera_keyframes
        .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    let count = scene.camera_keyframes.len();

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "t": t,
        "lon": lon,
        "lat": lat,
        "zoom": zoom,
        "pitch": pitch,
        "bearing": bearing,
        "roll": roll,
        "fov": fov,
        "projection": projection,
        "projection_blend_s": projection_blend_s,
        "keyframe_count": count
    }))
}

fn tool_add_border_layer(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let query = req_str(args, "query")?.trim();
    if query.is_empty() {
        return Err("Parameter 'query' cannot be empty".into());
    }
    let mut project = load_existing(&path)?;
    let feat = ctx
        .rt
        .block_on(ctx.search_client.fetch_boundary_geojson(query))
        .map_err(|e| format!("Boundary fetch failed: {e}"))?
        .ok_or_else(|| format!("Boundary not found for '{query}'"))?;

    let layer_name = opt_str(args, "name")
        .map(String::from)
        .or_else(|| feat.name.clone())
        .unwrap_or_else(|| query.to_string());
    let draw_on_s = opt_draw_on(args)?;

    match feat.geometry {
        GeoGeometry::LineString(points) => {
            if points.len() < 2 {
                return Err(format!("Boundary for '{query}' returned < 2 river points"));
            }
            let bbox = compute_rings_bbox(std::slice::from_ref(&points));
            let point_count = points.len();
            let mut rstyle = RouteStyle {
                color: [72, 180, 255, 255],
                width: 4.0,
                arrow_head: false,
                ..RouteStyle::default()
            };
            if let Some(v) = args.get("stroke") {
                rstyle.color = parse_rgba_value(v, "stroke")?;
            }
            if let Some(w) = opt_f64(args, "stroke_width")? {
                rstyle.width = (w as f32).max(0.5);
            }
            if let Some(g) = opt_f64(args, "glow")? {
                rstyle.glow = g.max(0.0) as f32;
            }
            if let Some(sd) = opt_bool(args, "stroke_dashed")? {
                rstyle.dashed = sd;
            }
            if let Some(sp) = opt_f64(args, "stroke_dash_speed_px_s")? {
                rstyle.dash_speed_px_s = sp as f32;
            }
            let color = rstyle.color;
            let width = rstyle.width;
            let scene = ensure_first_scene_mut(&mut project);
            let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;
            let mut layer = Layer::new(
                layer_name.clone(),
                out_s,
                LayerKind::Route {
                    points,
                    style: rstyle,
                    draw_on_s,
                    curved_arc: false,
                    bezier_nodes: Vec::new(),
                },
            );
            layer.in_s = in_s;
            apply_layer_fx(&mut layer, args)?;
            let layer_id = layer.id.clone();
            scene.layers.push(layer);

            save_project_atomic(&path, &project)
                .map_err(|e| format!("Failed to save project: {e}"))?;

            Ok(json!({
                "kind": "route",
                "layer_id": layer_id,
                "name": layer_name,
                "point_count": point_count,
                "bbox": bbox,
                "color": color,
                "width": width,
                "arrow_head": false
            }))
        }
        GeoGeometry::Polygon(rings) => {
            if rings.is_empty() {
                return Err(format!("Boundary for '{query}' returned no rings"));
            }

            let bbox = compute_rings_bbox(&rings);
            let ring_count = rings.len();
            let point_count: usize = rings.iter().map(|r| r.len()).sum();

            let is_water = tc_geo::search::is_water_query(query)
                || feat
                    .name
                    .as_deref()
                    .map(tc_geo::search::is_water_query)
                    .unwrap_or(false);
            let mut style = if is_water {
                PolygonStyle {
                    fill: [56, 152, 236, 95],
                    stroke: [96, 192, 255, 255],
                    ..PolygonStyle::default()
                }
            } else {
                PolygonStyle::default()
            };
            if let Some(v) = args.get("fill") {
                style.fill = parse_rgba_value(v, "fill")?;
            }
            if let Some(v) = args.get("stroke") {
                style.stroke = parse_rgba_value(v, "stroke")?;
            }
            if let Some(w) = opt_f64(args, "stroke_width")? {
                style.stroke_width = w.max(0.0) as f32;
            }
            if let Some(g) = opt_f64(args, "glow")? {
                style.glow = g.max(0.0) as f32;
            }
            if let Some(d) = opt_f64(args, "dim_outside")? {
                style.dim_outside = (d as f32).clamp(0.0, 1.0);
            }
            if let Some(m) = opt_bool(args, "mainland_only")? {
                style.mainland_only = m;
            }
            if let Some(r) = opt_f64(args, "min_island_ratio")? {
                style.min_island_ratio = (r as f32).clamp(0.0, 1.0);
            }
            if let Some(he) = opt_bool(args, "hatch_enabled")? {
                style.hatch_enabled = he;
            }
            if let Some(ha) = opt_f64(args, "hatch_angle_deg")? {
                style.hatch_angle_deg = (ha as f32).clamp(0.0, 180.0);
            }
            if let Some(hs) = opt_f64(args, "hatch_spacing_px")? {
                style.hatch_spacing_px = (hs as f32).clamp(4.0, 64.0);
            }
            if let Some(hw) = opt_f64(args, "hatch_width_px")? {
                style.hatch_width_px = (hw as f32).clamp(0.5, 12.0);
            }
            if let Some(v) = args.get("hatch_color") {
                style.hatch_color = parse_rgba_value(v, "hatch_color")?;
            }
            if let Some(sd) = opt_bool(args, "stroke_dashed")? {
                style.stroke_dashed = sd;
            }
            if let Some(sp) = opt_f64(args, "stroke_dash_speed_px_s")? {
                style.stroke_dash_speed_px_s = sp as f32;
            }
            apply_polygon_vis04_args(&mut style, args)?;
            let mainland_only = style.mainland_only;
            let min_island_ratio = style.min_island_ratio;
            let stroke_dashed = style.stroke_dashed;
            let stroke_dash_speed_px_s = style.stroke_dash_speed_px_s;
            let hatch_enabled = style.hatch_enabled;
            let hatch_angle_deg = style.hatch_angle_deg;
            let hatch_spacing_px = style.hatch_spacing_px;
            let hatch_width_px = style.hatch_width_px;
            let hatch_color = style.hatch_color;
            let poly_vis04_out = (
                style.flag_code.clone(),
                style.fill_image_path.clone(),
                style.fill_image_opacity,
                style.lift_px,
                style.lift_side_color,
                style.lift_shadow,
            );
            let poly_vis06_out = (
                style.fill_image_scale,
                style.fill_image_offset_x,
                style.fill_image_offset_y,
                style.fill_image_edge_extend,
                blend_mode_to_str(style.blend_mode),
            );

            let scene = ensure_first_scene_mut(&mut project);
            let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;
            let mut layer = Layer::new(
                layer_name.clone(),
                out_s,
                LayerKind::Polygon {
                    rings,
                    style,
                    draw_on_s,
                    bezier_nodes: Vec::new(),
                },
            );
            layer.in_s = in_s;
            apply_layer_fx(&mut layer, args)?;
            let layer_id = layer.id.clone();
            scene.layers.push(layer);

            save_project_atomic(&path, &project)
                .map_err(|e| format!("Failed to save project: {e}"))?;

            Ok(json!({
                "kind": "polygon",
                "layer_id": layer_id,
                "name": layer_name,
                "ring_count": ring_count,
                "point_count": point_count,
                "bbox": bbox,
                "mainland_only": mainland_only,
                "min_island_ratio": min_island_ratio,
                "stroke_dashed": stroke_dashed,
                "stroke_dash_speed_px_s": stroke_dash_speed_px_s,
                "hatch_enabled": hatch_enabled,
                "hatch_angle_deg": hatch_angle_deg,
                "hatch_spacing_px": hatch_spacing_px,
                "hatch_width_px": hatch_width_px,
                "hatch_color": hatch_color,
                "flag_code": poly_vis04_out.0,
                "fill_image_path": poly_vis04_out.1,
                "fill_image_opacity": poly_vis04_out.2,
                "fill_image_scale": poly_vis06_out.0,
                "fill_image_offset_x": poly_vis06_out.1,
                "fill_image_offset_y": poly_vis06_out.2,
                "fill_image_edge_extend": poly_vis06_out.3,
                "blend_mode": poly_vis06_out.4,
                "lift_px": poly_vis04_out.3,
                "lift_side_color": poly_vis04_out.4,
                "lift_shadow": poly_vis04_out.5
            }))
        }
        GeoGeometry::Point(_) => Err(format!(
            "Boundary for '{query}' is a point, not a polygon or river line"
        )),
    }
}

fn tool_add_label_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let text = req_str(args, "text")?;
    let lon = req_f64(args, "lon")?;
    let lat = req_f64(args, "lat")?;
    let height = opt_f64(args, "height")?.unwrap_or(0.0);
    let orientation = parse_orientation(opt_str(args, "orientation"))?;
    let scale_with_zoom = opt_bool(args, "scale_with_zoom")?.unwrap_or(false);
    let ref_zoom = opt_f64(args, "ref_zoom")?;

    let mut style = TextStyle::default();
    if let Some(v) = args.get("font_family") {
        let s = v
            .as_str()
            .ok_or_else(|| "Parameter 'font_family' must be a string".to_string())?;
        style.font_family = parse_font_family(s)?;
    }
    if let Some(v) = args.get("color") {
        style.color = parse_rgba_value(v, "color")?;
    }
    if let Some(fs) = opt_f64(args, "font_size")? {
        if fs <= 0.0 {
            return Err("Parameter 'font_size' must be > 0".into());
        }
        style.font_size = fs as f32;
    }
    if let Some(v) = args.get("stroke_color") {
        style.stroke_color = parse_rgba_value(v, "stroke_color")?;
    }
    if let Some(sw) = opt_f64(args, "stroke_width")? {
        style.stroke_width = sw.max(0.0) as f32;
    }
    if let Some(ls) = opt_f64(args, "letter_spacing")? {
        style.letter_spacing = ls as f32;
    }
    let path_points = match args.get("path_points") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => parse_optional_path_points(v)?,
    };

    let show_shadow = opt_bool(args, "show_shadow")?.unwrap_or(false);
    let show_stem = opt_bool(args, "show_stem")?.unwrap_or(false);

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;

    let path_point_count = path_points.len();
    let letter_spacing = style.letter_spacing;
    let mut layer = Layer::new(
        text,
        out_s,
        LayerKind::Text {
            text: text.to_string(),
            anchor: Anchor {
                lon,
                lat,
                height,
                orientation,
                ref_zoom,
                scale_with_zoom,
                show_shadow,
                show_stem,
            },
            style,
            path_points,
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    if let Some(Some(pid)) = parse_optional_parent_id(args, &layer.id, scene)? {
        layer.parent_id = Some(pid);
    }
    let layer_id = layer.id.clone();
    let font_family_str = match &layer.kind {
        LayerKind::Text { style, .. } => font_family_to_str(style.font_family),
        _ => "sans",
    };
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "name": text,
        "font_family": font_family_str,
        "letter_spacing": letter_spacing,
        "path_point_count": path_point_count
    }))
}

fn tool_add_pin_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let label = req_str(args, "label")?;
    let lon = req_f64(args, "lon")?;
    let lat = req_f64(args, "lat")?;
    let height = opt_f64(args, "height")?.unwrap_or(0.0);
    let orientation = parse_orientation(opt_str(args, "orientation"))?;
    let show_shadow = opt_bool(args, "show_shadow")?.unwrap_or(false);
    let show_stem = opt_bool(args, "show_stem")?.unwrap_or(false);
    let color = match args.get("color") {
        Some(v) => parse_rgba_value(v, "color")?,
        None => [125, 225, 255, 255],
    };
    let radius_px = match opt_f64(args, "radius_px")? {
        Some(r) if r > 0.0 => r as f32,
        Some(_) => return Err("Parameter 'radius_px' must be > 0".into()),
        None => 10.0,
    };
    let marker_style = match opt_str(args, "marker_style") {
        None => PinMarkerStyle::Dot,
        Some(s) => parse_pin_marker_style(s)?,
    };
    let pulse_enabled = opt_bool(args, "pulse_enabled")?.unwrap_or(false);
    let pulse_period_s = opt_f64(args, "pulse_period_s")?
        .map(|v| (v as f32).clamp(0.3, 6.0))
        .unwrap_or_else(tc_core::project::default_pulse_period_s);
    let pulse_max_radius_px = opt_f64(args, "pulse_max_radius_px")?
        .map(|v| (v as f32).clamp(8.0, 160.0))
        .unwrap_or_else(tc_core::project::default_pulse_max_radius);
    let pulse_rings = opt_f64(args, "pulse_rings")?
        .map(|v| (v.round() as i64).clamp(1, 4) as u8)
        .unwrap_or_else(tc_core::project::default_pulse_rings);

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;

    let mut layer = Layer::new(
        label,
        out_s,
        LayerKind::Pin {
            label: label.to_string(),
            anchor: Anchor {
                lon,
                lat,
                height,
                orientation,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow,
                show_stem,
            },
            color,
            radius_px,
            marker_style,
            pulse_enabled,
            pulse_period_s,
            pulse_max_radius_px,
            pulse_rings,
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    if let Some(Some(pid)) = parse_optional_parent_id(args, &layer.id, scene)? {
        layer.parent_id = Some(pid);
    }
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "name": label,
        "marker_style": pin_marker_style_to_str(marker_style),
        "pulse_enabled": pulse_enabled,
        "pulse_period_s": pulse_period_s,
        "pulse_max_radius_px": pulse_max_radius_px,
        "pulse_rings": pulse_rings
    }))
}

fn tool_add_route_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let raw_pts = args
        .get("points")
        .and_then(Value::as_array)
        .ok_or_else(|| "Parameter 'points' must be an array of [lon, lat] pairs".to_string())?;
    if raw_pts.len() < 2 {
        return Err("Parameter 'points' must contain at least 2 [lon, lat] pairs".into());
    }
    let mut points = Vec::with_capacity(raw_pts.len());
    for (i, item) in raw_pts.iter().enumerate() {
        let pair = item
            .as_array()
            .filter(|a| a.len() == 2)
            .ok_or_else(|| format!("points[{i}] must be a [lon, lat] pair"))?;
        let lon = pair[0]
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("points[{i}][0] must be a finite number"))?;
        let lat = pair[1]
            .as_f64()
            .filter(|x| x.is_finite())
            .ok_or_else(|| format!("points[{i}][1] must be a finite number"))?;
        points.push([lon, lat]);
    }

    let name = opt_str(args, "name").unwrap_or("Route");
    let mut style = RouteStyle::default();
    if let Some(v) = args.get("color") {
        style.color = parse_rgba_value(v, "color")?;
    }
    if let Some(w) = opt_f64(args, "width")? {
        if w <= 0.0 {
            return Err("Parameter 'width' must be > 0".into());
        }
        style.width = w as f32;
    }
    if let Some(d) = opt_bool(args, "dashed")? {
        style.dashed = d;
    }
    if let Some(ds) = opt_f64(args, "dash_speed_px_s")? {
        style.dash_speed_px_s = ds as f32;
    }
    if let Some(a) = opt_bool(args, "arrow_head")? {
        style.arrow_head = a;
    }
    if let Some(cw) = opt_f64(args, "casing_width")? {
        style.casing_width = cw.max(0.0) as f32;
    }
    if let Some(v) = args.get("casing_color") {
        style.casing_color = parse_rgba_value(v, "casing_color")?;
    }
    if let Some(g) = opt_f64(args, "glow")? {
        style.glow = g.max(0.0) as f32;
    }
    if let Some(ce) = opt_bool(args, "chevron_enabled")? {
        style.chevron_enabled = ce;
    }
    if let Some(cs) = opt_f64(args, "chevron_spacing_px")? {
        style.chevron_spacing_px = (cs as f32).clamp(12.0, 160.0);
    }
    if let Some(cv) = opt_f64(args, "chevron_speed_px_s")? {
        style.chevron_speed_px_s = cv as f32;
    }
    if let Some(cm) = opt_bool(args, "comet_enabled")? {
        style.comet_enabled = cm;
    }
    if let Some(cp) = opt_f64(args, "comet_period_s")? {
        style.comet_period_s = (cp as f32).clamp(0.3, 12.0);
    }
    if let Some(v) = args.get("comet_color") {
        style.comet_color = parse_rgba_value(v, "comet_color")?;
    }
    let route_style_out = style.clone();
    let curved_arc = opt_bool(args, "curved_arc")?.unwrap_or(false);
    let draw_on_s = opt_draw_on(args)?;

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;
    let point_count = points.len();

    let mut layer = Layer::new(
        name,
        out_s,
        LayerKind::Route {
            points,
            style,
            draw_on_s,
            curved_arc,
            bezier_nodes: Vec::new(),
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "name": name,
        "point_count": point_count,
        "dashed": route_style_out.dashed,
        "dash_speed_px_s": route_style_out.dash_speed_px_s,
        "casing_width": route_style_out.casing_width,
        "casing_color": route_style_out.casing_color,
        "glow": route_style_out.glow,
        "chevron_enabled": route_style_out.chevron_enabled,
        "chevron_spacing_px": route_style_out.chevron_spacing_px,
        "chevron_speed_px_s": route_style_out.chevron_speed_px_s,
        "comet_enabled": route_style_out.comet_enabled,
        "comet_period_s": route_style_out.comet_period_s,
        "comet_color": route_style_out.comet_color
    }))
}

fn tool_add_image_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let image_path = PathBuf::from(req_str(args, "image_path")?);
    let lon = req_f64(args, "lon")?;
    let lat = req_f64(args, "lat")?;
    let height = opt_f64(args, "height")?.unwrap_or(0.0);
    let width_px = match opt_f64(args, "width_px")? {
        Some(w) if w > 0.0 => w as f32,
        Some(_) => return Err("Parameter 'width_px' must be > 0".into()),
        None => 96.0,
    };
    let height_px = match opt_f64(args, "height_px")? {
        Some(h) if h > 0.0 => h as f32,
        Some(_) => return Err("Parameter 'height_px' must be > 0".into()),
        None => 96.0,
    };
    let path_layer_id = match opt_str(args, "path_layer_id") {
        Some(s) if s.trim().is_empty() => {
            return Err("Parameter 'path_layer_id' must be a non-empty string".into());
        }
        Some(s) => Some(s.to_string()),
        None => None,
    };
    let orientation = match opt_str(args, "orientation") {
        Some(explicit) => parse_orientation(Some(explicit))?,
        None if path_layer_id.is_some() => OrientationMode::FollowPath,
        None => OrientationMode::Billboard,
    };
    let scale_with_zoom = opt_bool(args, "scale_with_zoom")?.unwrap_or(false);
    let ref_zoom = opt_f64(args, "ref_zoom")?;
    let show_shadow = opt_bool(args, "show_shadow")?.unwrap_or(false);
    let show_stem = opt_bool(args, "show_stem")?.unwrap_or(false);

    let name = image_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Image")
        .to_string();

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;

    let mut layer = Layer::new(
        name.clone(),
        out_s,
        LayerKind::Image {
            path: image_path,
            anchor: Anchor {
                lon,
                lat,
                height,
                orientation,
                ref_zoom,
                scale_with_zoom,
                show_shadow,
                show_stem,
            },
            width_px,
            height_px,
            path_layer_id: path_layer_id.clone(),
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    if let Some(Some(pid)) = parse_optional_parent_id(args, &layer.id, scene)? {
        layer.parent_id = Some(pid);
    }
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    let orientation_str = orientation_to_str(orientation);

    Ok(json!({
        "layer_id": layer_id,
        "name": name,
        "orientation": orientation_str,
        "path_layer_id": path_layer_id
    }))
}

fn tool_add_audio_track(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let audio_path = PathBuf::from(req_str(args, "audio_path")?);
    let role_str = opt_str(args, "role").unwrap_or("voiceover");
    let role = match role_str {
        "voiceover" => AudioRole::Voiceover,
        "bgm" => AudioRole::Bgm,
        "sfx" => AudioRole::Sfx,
        other => {
            return Err(format!(
                "Invalid role '{other}': expected 'voiceover', 'bgm', or 'sfx'"
            ))
        }
    };
    let start_s = opt_f64(args, "start_s")?.unwrap_or(0.0).max(0.0);
    let volume = opt_f64(args, "volume")?.unwrap_or(1.0).max(0.0) as f32;
    let fade_in_s = opt_f64(args, "fade_in_s")?.unwrap_or(0.0).max(0.0);
    let fade_out_s = opt_f64(args, "fade_out_s")?.unwrap_or(0.0).max(0.0);

    let name = audio_path
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Audio")
        .to_string();
    let track_id = Uuid::new_v4().to_string();

    let mut project = load_existing(&path)?;
    project.audio_tracks.push(AudioTrack {
        id: track_id.clone(),
        name: name.clone(),
        role,
        path: audio_path,
        start_s,
        volume,
        fade_in_s,
        fade_out_s,
    });

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "track_id": track_id,
        "name": name,
        "role": role_str
    }))
}

fn tool_update_or_remove_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let layer_id = req_str(args, "layer_id")?;
    let remove = opt_bool(args, "remove")?.unwrap_or(false);

    let mut project = load_existing(&path)?;
    let mut found: Option<(usize, usize)> = None;
    for (si, scene) in project.scenes.iter().enumerate() {
        if let Some(li) = scene.layers.iter().position(|l| l.id == layer_id) {
            found = Some((si, li));
            break;
        }
    }
    let Some((si, li)) = found else {
        return Err(format!("Layer not found: '{layer_id}'"));
    };

    if remove {
        project.scenes[si].layers.remove(li);
        save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;
        return Ok(json!({
            "layer_id": layer_id,
            "removed": true
        }));
    }

    let mainland_arg = opt_bool(args, "mainland_only")?;
    let min_ratio_arg = opt_f64(args, "min_island_ratio")?.map(|r| (r as f32).clamp(0.0, 1.0));
    let hatch_enabled_arg = opt_bool(args, "hatch_enabled")?;
    let hatch_angle_arg = opt_f64(args, "hatch_angle_deg")?.map(|v| (v as f32).clamp(0.0, 180.0));
    let hatch_spacing_arg = opt_f64(args, "hatch_spacing_px")?.map(|v| (v as f32).clamp(4.0, 64.0));
    let hatch_width_arg = opt_f64(args, "hatch_width_px")?.map(|v| (v as f32).clamp(0.5, 12.0));
    let hatch_color_arg = match args.get("hatch_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "hatch_color")?),
    };
    let stroke_dashed_arg = opt_bool(args, "stroke_dashed")?;
    let stroke_dash_speed_arg = opt_f64(args, "stroke_dash_speed_px_s")?.map(|v| v as f32);
    let poly_vis04_flag_code = opt_nullable_str(args, "flag_code")?;
    let poly_vis04_fill_img = opt_nullable_path(args, "fill_image_path")?;
    let poly_vis04_fill_op = opt_f64(args, "fill_image_opacity")?.map(|v| (v as f32).clamp(0.0, 1.0));
    let poly_vis06_scale = opt_f64(args, "fill_image_scale")?.map(|v| (v as f32).clamp(0.15, 3.0));
    let poly_vis06_off_x = opt_f64(args, "fill_image_offset_x")?.map(|v| (v as f32).clamp(-1.0, 1.0));
    let poly_vis06_off_y = opt_f64(args, "fill_image_offset_y")?.map(|v| (v as f32).clamp(-1.0, 1.0));
    let poly_vis06_edge_extend = opt_bool(args, "fill_image_edge_extend")?;
    let poly_vis06_blend_mode = match opt_str(args, "blend_mode") {
        None => None,
        Some(s) => Some(parse_blend_mode(s)?),
    };
    let poly_vis04_lift_px = opt_f64(args, "lift_px")?.map(|v| (v as f32).clamp(0.0, 36.0));
    let poly_vis04_lift_side = match args.get("lift_side_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "lift_side_color")?),
    };
    let poly_vis04_lift_shadow = opt_f64(args, "lift_shadow")?.map(|v| (v as f32).clamp(0.0, 1.0));
    let callout_preset_arg = opt_str(args, "preset").map(String::from);
    let callout_img_arg = opt_nullable_path(args, "image_path")?;
    let callout_stat_a_lbl = opt_str(args, "stat_a_label").map(String::from);
    let callout_stat_a_val = opt_f64(args, "stat_a_value")?;
    let callout_stat_b_lbl = opt_str(args, "stat_b_label").map(String::from);
    let callout_stat_b_val = opt_f64(args, "stat_b_value")?;
    let callout_stat_b_col = match args.get("stat_b_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "stat_b_color")?),
    };
    let route_dashed_arg = opt_bool(args, "dashed")?;
    let route_dash_speed_arg = opt_f64(args, "dash_speed_px_s")?.map(|v| v as f32);
    let route_casing_width_arg = opt_f64(args, "casing_width")?.map(|v| v.max(0.0) as f32);
    let route_casing_color_arg = match args.get("casing_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "casing_color")?),
    };
    let route_glow_arg = opt_f64(args, "glow")?.map(|v| v.max(0.0) as f32);
    let route_chevron_enabled_arg = opt_bool(args, "chevron_enabled")?;
    let route_chevron_spacing_arg =
        opt_f64(args, "chevron_spacing_px")?.map(|v| (v as f32).clamp(12.0, 160.0));
    let route_chevron_speed_arg = opt_f64(args, "chevron_speed_px_s")?.map(|v| v as f32);
    let route_comet_enabled_arg = opt_bool(args, "comet_enabled")?;
    let route_comet_period_arg =
        opt_f64(args, "comet_period_s")?.map(|v| (v as f32).clamp(0.3, 12.0));
    let route_comet_color_arg = match args.get("comet_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "comet_color")?),
    };
    let pulse_enabled_arg = opt_bool(args, "pulse_enabled")?;
    let pulse_period_arg = opt_f64(args, "pulse_period_s")?.map(|v| (v as f32).clamp(0.3, 6.0));
    let pulse_max_radius_arg =
        opt_f64(args, "pulse_max_radius_px")?.map(|v| (v as f32).clamp(8.0, 160.0));
    let pulse_rings_arg =
        opt_f64(args, "pulse_rings")?.map(|v| (v.round() as i64).clamp(1, 4) as u8);
    let marker_style_arg = match opt_str(args, "marker_style") {
        None => None,
        Some(s) => Some(parse_pin_marker_style(s)?),
    };
    let letter_spacing_arg = opt_f64(args, "letter_spacing")?.map(|v| v as f32);
    let path_points_arg = match args.get("path_points") {
        None => None,
        Some(Value::Null) => Some(Vec::new()),
        Some(v) => Some(parse_optional_path_points(v)?),
    };
    let ov_title_arg = opt_str(args, "title").map(String::from);
    let ov_subtitle_arg = opt_str(args, "subtitle").map(String::from);
    let ov_x_arg = opt_f64(args, "x_pct")?.map(|v| (v as f32).clamp(0.0, 1.0));
    let ov_y_arg = opt_f64(args, "y_pct")?.map(|v| (v as f32).clamp(0.0, 1.0));
    let ov_w_arg = opt_f64(args, "width_pct")?.map(|v| (v as f32).clamp(0.08, 0.95));
    let ov_fs_arg = opt_f64(args, "font_size")?.map(|v| (v as f32).max(6.0));
    let ov_bg_arg = match args.get("bg_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "bg_color")?),
    };
    let ov_accent_arg = match args.get("accent_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "accent_color")?),
    };
    let ov_text_col_arg = match args.get("text_color") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_rgba_value(v, "text_color")?),
    };
    let ov_preset_arg = match opt_str(args, "preset") {
        None => None,
        Some(s) => Some(s.to_string()),
    };
    let font_family_arg = match args.get("font_family") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| "Parameter 'font_family' must be a string".to_string())?;
            Some(parse_font_family(s)?)
        }
    };
    let show_shadow_arg = opt_bool(args, "show_shadow")?;
    let show_stem_arg = opt_bool(args, "show_stem")?;
    let next_parent_opt = parse_optional_parent_id(args, layer_id, &project.scenes[si])?;

    let (
        name,
        visible,
        in_s,
        out_s,
        parent_id,
        fade_in_s,
        fade_out_s,
        pop_in_s,
        entrance_anim,
        anim_in_s,
        idle_anim,
        idle_speed,
        motion_blur,
        poly_filter,
        poly_vis06_out,
        route_ani,
        pin_pulse,
        updated_font_family,
        updated_callout_vis,
    ) = {
        let layer = &mut project.scenes[si].layers[li];
        if let Some(new_name) = opt_str(args, "name") {
            layer.name = new_name.to_string();
        }
        if let Some(vis) = opt_bool(args, "visible")? {
            layer.visible = vis;
        }
        let next_in = opt_f64(args, "in_s")?.unwrap_or(layer.in_s);
        let next_out = opt_f64(args, "out_s")?.unwrap_or(layer.out_s);
        if next_in < 0.0 || next_out < next_in {
            return Err(format!(
                "Invalid layer timing: in_s={next_in}, out_s={next_out}"
            ));
        }
        layer.in_s = next_in;
        layer.out_s = next_out;
        if let Some(next_parent) = next_parent_opt {
            layer.parent_id = next_parent;
        }
        apply_layer_fx(layer, args)?;
        if let Some(anchor) = layer.anchor_mut() {
            if let Some(s) = show_shadow_arg {
                anchor.show_shadow = s;
            }
            if let Some(s) = show_stem_arg {
                anchor.show_stem = s;
            }
        }
        let mut updated_font_family = None;
        let mut pin_pulse = None;
        let mut route_ani = None;
        let mut updated_callout_vis = None;
        let mut poly_vis06_out = None;
        let poly_filter = match &mut layer.kind {
            LayerKind::Polygon { style, .. } => {
                if let Some(m) = mainland_arg {
                    style.mainland_only = m;
                }
                if let Some(r) = min_ratio_arg {
                    style.min_island_ratio = r;
                }
                if let Some(sd) = stroke_dashed_arg {
                    style.stroke_dashed = sd;
                }
                if let Some(sp) = stroke_dash_speed_arg {
                    style.stroke_dash_speed_px_s = sp;
                }
                if let Some(he) = hatch_enabled_arg {
                    style.hatch_enabled = he;
                }
                if let Some(ha) = hatch_angle_arg {
                    style.hatch_angle_deg = ha;
                }
                if let Some(hs) = hatch_spacing_arg {
                    style.hatch_spacing_px = hs;
                }
                if let Some(hw) = hatch_width_arg {
                    style.hatch_width_px = hw;
                }
                if let Some(hc) = hatch_color_arg {
                    style.hatch_color = hc;
                }
                if let Some(ref fc) = poly_vis04_flag_code {
                    style.flag_code = fc.as_deref().map(|s| s.to_ascii_lowercase());
                }
                if let Some(ref ip) = poly_vis04_fill_img {
                    style.fill_image_path = ip.clone();
                }
                if let Some(op) = poly_vis04_fill_op {
                    style.fill_image_opacity = op;
                }
                if let Some(sc) = poly_vis06_scale {
                    style.fill_image_scale = sc;
                }
                if let Some(ox) = poly_vis06_off_x {
                    style.fill_image_offset_x = ox;
                }
                if let Some(oy) = poly_vis06_off_y {
                    style.fill_image_offset_y = oy;
                }
                if let Some(ee) = poly_vis06_edge_extend {
                    style.fill_image_edge_extend = ee;
                }
                if let Some(bm) = poly_vis06_blend_mode {
                    style.blend_mode = bm;
                }
                if let Some(lp) = poly_vis04_lift_px {
                    style.lift_px = lp;
                }
                if let Some(lc) = poly_vis04_lift_side {
                    style.lift_side_color = lc;
                }
                if let Some(ls) = poly_vis04_lift_shadow {
                    style.lift_shadow = ls;
                }
                poly_vis06_out = Some((
                    style.fill_image_scale,
                    style.fill_image_offset_x,
                    style.fill_image_offset_y,
                    style.fill_image_edge_extend,
                    blend_mode_to_str(style.blend_mode),
                ));
                Some((
                    style.mainland_only,
                    style.min_island_ratio,
                    style.stroke_dashed,
                    style.stroke_dash_speed_px_s,
                    style.hatch_enabled,
                    style.hatch_angle_deg,
                    style.hatch_spacing_px,
                    style.hatch_width_px,
                    style.hatch_color,
                    style.flag_code.clone(),
                    style.fill_image_path.clone(),
                    style.fill_image_opacity,
                    style.lift_px,
                    style.lift_side_color,
                    style.lift_shadow,
                ))
            }
            LayerKind::Route { style, .. } => {
                if let Some(v) = route_dashed_arg {
                    style.dashed = v;
                }
                if let Some(v) = route_dash_speed_arg {
                    style.dash_speed_px_s = v;
                }
                if let Some(v) = route_casing_width_arg {
                    style.casing_width = v;
                }
                if let Some(v) = route_casing_color_arg {
                    style.casing_color = v;
                }
                if let Some(v) = route_glow_arg {
                    style.glow = v;
                }
                if let Some(v) = route_chevron_enabled_arg {
                    style.chevron_enabled = v;
                }
                if let Some(v) = route_chevron_spacing_arg {
                    style.chevron_spacing_px = v;
                }
                if let Some(v) = route_chevron_speed_arg {
                    style.chevron_speed_px_s = v;
                }
                if let Some(v) = route_comet_enabled_arg {
                    style.comet_enabled = v;
                }
                if let Some(v) = route_comet_period_arg {
                    style.comet_period_s = v;
                }
                if let Some(v) = route_comet_color_arg {
                    style.comet_color = v;
                }
                route_ani = Some(style.clone());
                None
            }
            LayerKind::Pin {
                marker_style,
                pulse_enabled,
                pulse_period_s,
                pulse_max_radius_px,
                pulse_rings,
                ..
            } => {
                if let Some(ms) = marker_style_arg {
                    *marker_style = ms;
                }
                if let Some(pe) = pulse_enabled_arg {
                    *pulse_enabled = pe;
                }
                if let Some(pp) = pulse_period_arg {
                    *pulse_period_s = pp;
                }
                if let Some(pm) = pulse_max_radius_arg {
                    *pulse_max_radius_px = pm;
                }
                if let Some(pr) = pulse_rings_arg {
                    *pulse_rings = pr;
                }
                pin_pulse = Some((
                    *pulse_enabled,
                    *pulse_period_s,
                    *pulse_max_radius_px,
                    *pulse_rings,
                ));
                None
            }
            LayerKind::Text {
                style, path_points, ..
            } => {
                if let Some(ff) = font_family_arg {
                    style.font_family = ff;
                }
                if let Some(ls) = letter_spacing_arg {
                    style.letter_spacing = ls;
                }
                if let Some(pts) = path_points_arg {
                    *path_points = pts;
                }
                updated_font_family = Some(font_family_to_str(style.font_family));
                None
            }
            LayerKind::Overlay2D {
                title,
                subtitle,
                x_pct,
                y_pct,
                width_pct,
                style,
            } => {
                if let Some(ref p) = ov_preset_arg {
                    style.preset = parse_overlay_preset(p)?;
                }
                if let Some(ref t) = ov_title_arg {
                    *title = t.clone();
                }
                if let Some(ref s) = ov_subtitle_arg {
                    *subtitle = s.clone();
                }
                if let Some(x) = ov_x_arg {
                    *x_pct = x;
                }
                if let Some(y) = ov_y_arg {
                    *y_pct = y;
                }
                if let Some(w) = ov_w_arg {
                    *width_pct = w;
                }
                if let Some(ff) = font_family_arg {
                    style.font_family = ff;
                }
                if let Some(fs) = ov_fs_arg {
                    style.font_size = fs;
                }
                if let Some(ref ip) = callout_img_arg {
                    style.image_path = ip.clone();
                }
                if let Some(ref fc) = poly_vis04_flag_code {
                    style.flag_code = fc.as_deref().map(|s| s.to_ascii_lowercase());
                }
                if let Some(c) = ov_bg_arg {
                    style.bg_color = c;
                }
                if let Some(c) = ov_accent_arg {
                    style.accent_color = c;
                }
                if let Some(c) = ov_text_col_arg {
                    style.text_color = c;
                }
                updated_font_family = Some(font_family_to_str(style.font_family));
                None
            }
            LayerKind::Callout { style, .. } => {
                if let Some(ff) = font_family_arg {
                    style.font_family = ff;
                }
                if let Some(ref p) = callout_preset_arg {
                    style.preset = parse_callout_preset(p)?;
                }
                if let Some(ref fc) = poly_vis04_flag_code {
                    style.flag_code = fc.as_deref().map(|s| s.to_ascii_lowercase());
                }
                if let Some(ref ip) = callout_img_arg {
                    style.image_path = ip.clone();
                }
                if let Some(ref l) = callout_stat_a_lbl {
                    style.stat_a_label = l.clone();
                }
                if let Some(v) = callout_stat_a_val {
                    style.stat_a_value = v;
                }
                if let Some(ref l) = callout_stat_b_lbl {
                    style.stat_b_label = l.clone();
                }
                if let Some(v) = callout_stat_b_val {
                    style.stat_b_value = v;
                }
                if let Some(c) = callout_stat_b_col {
                    style.stat_b_color = c;
                }
                updated_font_family = Some(font_family_to_str(style.font_family));
                updated_callout_vis = Some(style.clone());
                None
            }
            _ => None,
        };
        (
            layer.name.clone(),
            layer.visible,
            layer.in_s,
            layer.out_s,
            layer.parent_id.clone(),
            layer.fade_in_s,
            layer.fade_out_s,
            layer.pop_in_s,
            layer.entrance_anim,
            layer.anim_in_s,
            layer.idle_anim,
            layer.idle_speed,
            layer.motion_blur,
            poly_filter,
            poly_vis06_out,
            route_ani,
            pin_pulse,
            updated_font_family,
            updated_callout_vis,
        )
    };

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    let mut out = json!({
        "layer_id": layer_id,
        "removed": false,
        "name": name,
        "visible": visible,
        "in_s": in_s,
        "out_s": out_s,
        "parent_id": parent_id,
        "fade_in_s": fade_in_s,
        "fade_out_s": fade_out_s,
        "pop_in_s": pop_in_s,
        "entrance_anim": entrance_anim_to_str(entrance_anim),
        "anim_in_s": anim_in_s,
        "idle_anim": idle_anim_to_str(idle_anim),
        "idle_speed": idle_speed,
        "motion_blur": motion_blur
    });
    if let Some((
        mainland_only,
        min_island_ratio,
        stroke_dashed,
        stroke_dash_speed_px_s,
        hatch_enabled,
        hatch_angle_deg,
        hatch_spacing_px,
        hatch_width_px,
        hatch_color,
        flag_code,
        fill_image_path,
        fill_image_opacity,
        lift_px,
        lift_side_color,
        lift_shadow,
    )) = poly_filter
    {
        out["mainland_only"] = json!(mainland_only);
        out["min_island_ratio"] = json!(min_island_ratio);
        out["stroke_dashed"] = json!(stroke_dashed);
        out["stroke_dash_speed_px_s"] = json!(stroke_dash_speed_px_s);
        out["hatch_enabled"] = json!(hatch_enabled);
        out["hatch_angle_deg"] = json!(hatch_angle_deg);
        out["hatch_spacing_px"] = json!(hatch_spacing_px);
        out["hatch_width_px"] = json!(hatch_width_px);
        out["hatch_color"] = json!(hatch_color);
        out["flag_code"] = json!(flag_code);
        out["fill_image_path"] = json!(fill_image_path);
        out["fill_image_opacity"] = json!(fill_image_opacity);
        out["lift_px"] = json!(lift_px);
        out["lift_side_color"] = json!(lift_side_color);
        out["lift_shadow"] = json!(lift_shadow);
    }
    if let Some((scale, ox, oy, edge_extend, blend_mode)) = poly_vis06_out {
        out["fill_image_scale"] = json!(scale);
        out["fill_image_offset_x"] = json!(ox);
        out["fill_image_offset_y"] = json!(oy);
        out["fill_image_edge_extend"] = json!(edge_extend);
        out["blend_mode"] = json!(blend_mode);
    }
    if let Some(rs) = route_ani {
        out["dashed"] = json!(rs.dashed);
        out["dash_speed_px_s"] = json!(rs.dash_speed_px_s);
        out["casing_width"] = json!(rs.casing_width);
        out["casing_color"] = json!(rs.casing_color);
        out["glow"] = json!(rs.glow);
        out["chevron_enabled"] = json!(rs.chevron_enabled);
        out["chevron_spacing_px"] = json!(rs.chevron_spacing_px);
        out["chevron_speed_px_s"] = json!(rs.chevron_speed_px_s);
        out["comet_enabled"] = json!(rs.comet_enabled);
        out["comet_period_s"] = json!(rs.comet_period_s);
        out["comet_color"] = json!(rs.comet_color);
    }
    if let Some((pulse_enabled, pulse_period_s, pulse_max_radius_px, pulse_rings)) = pin_pulse {
        out["pulse_enabled"] = json!(pulse_enabled);
        out["pulse_period_s"] = json!(pulse_period_s);
        out["pulse_max_radius_px"] = json!(pulse_max_radius_px);
        out["pulse_rings"] = json!(pulse_rings);
    }
    if let Some(ff) = updated_font_family {
        out["font_family"] = json!(ff);
    }
    if let Some(cs) = updated_callout_vis {
        out["preset"] = json!(callout_preset_to_str(cs.preset));
        out["flag_code"] = json!(cs.flag_code);
        out["image_path"] = json!(cs.image_path);
        out["stat_a_label"] = json!(cs.stat_a_label);
        out["stat_a_value"] = json!(cs.stat_a_value);
        out["stat_b_label"] = json!(cs.stat_b_label);
        out["stat_b_value"] = json!(cs.stat_b_value);
        out["stat_b_color"] = json!(cs.stat_b_color);
    }
    Ok(out)
}

fn parse_pin_marker_style(s: &str) -> Result<PinMarkerStyle, String> {
    match s {
        "dot" => Ok(PinMarkerStyle::Dot),
        "target_reticle" => Ok(PinMarkerStyle::TargetReticle),
        "shockwave" => Ok(PinMarkerStyle::Shockwave),
        other => Err(format!(
            "Invalid marker_style '{other}' (expected dot, target_reticle, or shockwave)"
        )),
    }
}

fn pin_marker_style_to_str(m: PinMarkerStyle) -> &'static str {
    match m {
        PinMarkerStyle::Dot => "dot",
        PinMarkerStyle::TargetReticle => "target_reticle",
        PinMarkerStyle::Shockwave => "shockwave",
    }
}

fn parse_overlay_preset(s: &str) -> Result<Overlay2DPreset, String> {
    match s {
        "chapter_title" => Ok(Overlay2DPreset::ChapterTitle),
        "photo_frame" => Ok(Overlay2DPreset::PhotoFrame),
        "fact_box" => Ok(Overlay2DPreset::FactBox),
        other => Err(format!(
            "Invalid overlay preset '{other}' (expected chapter_title, photo_frame, or fact_box)"
        )),
    }
}

fn overlay_preset_to_str(p: Overlay2DPreset) -> &'static str {
    match p {
        Overlay2DPreset::ChapterTitle => "chapter_title",
        Overlay2DPreset::PhotoFrame => "photo_frame",
        Overlay2DPreset::FactBox => "fact_box",
    }
}

fn parse_optional_path_points(v: &Value) -> Result<Vec<[f64; 2]>, String> {
    let arr = v
        .as_array()
        .ok_or_else(|| "Parameter 'path_points' must be an array of [lon, lat]".to_string())?;
    if !arr.is_empty() && arr.len() < 2 {
        return Err("Parameter 'path_points' must be empty or contain at least 2 points".into());
    }
    let mut pts = Vec::with_capacity(arr.len());
    for item in arr {
        let pair = item
            .as_array()
            .ok_or_else(|| "Each path point must be [lon, lat]".to_string())?;
        if pair.len() != 2 {
            return Err("Each path point must have exactly 2 elements".into());
        }
        let lon = pair[0]
            .as_f64()
            .ok_or_else(|| "Path point lon must be numeric".to_string())?;
        let lat = pair[1]
            .as_f64()
            .ok_or_else(|| "Path point lat must be numeric".to_string())?;
        pts.push([lon, lat]);
    }
    Ok(pts)
}

fn tool_add_overlay_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let title = req_str(args, "title")?.to_string();
    let subtitle = opt_str(args, "subtitle").unwrap_or("").to_string();
    let preset = match opt_str(args, "preset") {
        None => Overlay2DPreset::ChapterTitle,
        Some(s) => parse_overlay_preset(s)?,
    };
    let x_pct = opt_f64(args, "x_pct")?.unwrap_or(0.5).clamp(0.0, 1.0) as f32;
    let y_pct = opt_f64(args, "y_pct")?.unwrap_or(0.22).clamp(0.0, 1.0) as f32;
    let width_pct = opt_f64(args, "width_pct")?.unwrap_or(0.42).clamp(0.08, 0.95) as f32;

    let mut style = Overlay2DStyle {
        preset,
        ..Overlay2DStyle::default()
    };
    if let Some(s) = opt_str(args, "font_family") {
        style.font_family = parse_font_family(s)?;
    }
    if let Some(fs) = opt_f64(args, "font_size")? {
        if fs <= 0.0 {
            return Err("Parameter 'font_size' must be > 0".into());
        }
        style.font_size = fs as f32;
    }
    if let Some(ip) = opt_nullable_path(args, "image_path")? {
        style.image_path = ip;
    }
    if let Some(fc) = opt_nullable_str(args, "flag_code")? {
        style.flag_code = fc.map(|s| s.to_ascii_lowercase());
    }
    if let Some(v) = args.get("bg_color") {
        style.bg_color = parse_rgba_value(v, "bg_color")?;
    }
    if let Some(v) = args.get("accent_color") {
        style.accent_color = parse_rgba_value(v, "accent_color")?;
    }
    if let Some(v) = args.get("text_color") {
        style.text_color = parse_rgba_value(v, "text_color")?;
    }

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;

    let mut layer = Layer::new(
        title.clone(),
        out_s,
        LayerKind::Overlay2D {
            title: title.clone(),
            subtitle,
            x_pct,
            y_pct,
            width_pct,
            style: style.clone(),
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "title": title,
        "preset": overlay_preset_to_str(preset),
        "font_family": font_family_to_str(style.font_family),
        "x_pct": x_pct,
        "y_pct": y_pct,
        "width_pct": width_pct
    }))
}

fn tool_add_callout_layer(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let title = req_str(args, "title")?;
    let subtitle = opt_str(args, "subtitle").unwrap_or("").to_string();
    let lon = req_f64(args, "lon")?;
    let lat = req_f64(args, "lat")?;
    let height = opt_f64(args, "height")?.unwrap_or(0.0);

    let mut style = CalloutStyle::default();
    if let Some(p) = opt_str(args, "preset") {
        style.preset = parse_callout_preset(p)?;
    }
    if let Some(v) = args.get("font_family") {
        let s = v
            .as_str()
            .ok_or_else(|| "Parameter 'font_family' must be a string".to_string())?;
        style.font_family = parse_font_family(s)?;
    }
    if let Some(offset) = opt_f32_pair(args, "offset_px")? {
        style.offset_px = offset;
    }
    if let Some(fs) = opt_f64(args, "font_size")? {
        if fs <= 0.0 {
            return Err("Parameter 'font_size' must be > 0".into());
        }
        style.font_size = fs as f32;
    }
    if let Some(v) = args.get("bg_color") {
        style.bg_color = parse_rgba_value(v, "bg_color")?;
    }
    if let Some(v) = args.get("accent_color") {
        style.accent_color = parse_rgba_value(v, "accent_color")?;
    }
    if let Some(v) = args.get("text_color") {
        style.text_color = parse_rgba_value(v, "text_color")?;
    }
    if let Some(v) = opt_f64(args, "counter_start")? {
        style.counter_start = v;
    }
    if let Some(v) = opt_f64(args, "counter_end")? {
        style.counter_end = v;
    }
    if let Some(v) = args.get("counter_decimals") {
        let d = v
            .as_u64()
            .ok_or_else(|| "Parameter 'counter_decimals' must be an integer 0..=6".to_string())?;
        style.counter_decimals = d.min(6) as u8;
    }
    if let Some(s) = opt_str(args, "counter_prefix") {
        style.counter_prefix = s.to_string();
    }
    if let Some(s) = opt_str(args, "counter_suffix") {
        style.counter_suffix = s.to_string();
    }
    if let Some(fc) = opt_nullable_str(args, "flag_code")? {
        style.flag_code = fc.map(|s| s.to_ascii_lowercase());
    }
    if let Some(ip) = opt_nullable_path(args, "image_path")? {
        style.image_path = ip;
    }
    if let Some(s) = opt_str(args, "stat_a_label") {
        style.stat_a_label = s.to_string();
    }
    if let Some(v) = opt_f64(args, "stat_a_value")? {
        style.stat_a_value = v;
    }
    if let Some(s) = opt_str(args, "stat_b_label") {
        style.stat_b_label = s.to_string();
    }
    if let Some(v) = opt_f64(args, "stat_b_value")? {
        style.stat_b_value = v;
    }
    if let Some(v) = args.get("stat_b_color") {
        style.stat_b_color = parse_rgba_value(v, "stat_b_color")?;
    }

    let mut project = load_existing(&path)?;
    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;

    let preset_str = callout_preset_to_str(style.preset);
    let font_family_str = font_family_to_str(style.font_family);
    let mut layer = Layer::new(
        title,
        out_s,
        LayerKind::Callout {
            title: title.to_string(),
            subtitle,
            anchor: Anchor {
                lon,
                lat,
                height,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style,
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    if let Some(Some(pid)) = parse_optional_parent_id(args, &layer.id, scene)? {
        layer.parent_id = Some(pid);
    }
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "name": title,
        "preset": preset_str,
        "font_family": font_family_str
    }))
}

fn tool_add_historical_border(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let era_query = req_str(args, "era_id")?.trim();
    if era_query.is_empty() {
        return Err("Parameter 'era_id' cannot be empty".into());
    }
    let query = req_str(args, "query")?.trim();
    if query.is_empty() {
        return Err("Parameter 'query' cannot be empty".into());
    }

    let era = resolve_historical_era(era_query).ok_or_else(|| {
        let available: Vec<String> = HISTORICAL_ERAS
            .iter()
            .map(|e| format!("{} ({})", e.id, e.label))
            .collect();
        format!(
            "Historical era '{era_query}' not found. Available eras: {}",
            available.join(", ")
        )
    })?;

    let mut project = load_existing(&path)?;
    let entities = ctx
        .rt
        .block_on(ctx.historical_client.load_era(era))
        .map_err(|e| format!("Failed to load historical era '{}': {e}", era.label))?;

    let q_lower = query.to_ascii_lowercase();
    let entity = entities
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(query))
        .or_else(|| {
            entities
                .iter()
                .filter(|e| e.name.to_ascii_lowercase().contains(&q_lower))
                .min_by_key(|e| e.name.len())
        })
        .ok_or_else(|| {
            let sample: Vec<&str> = entities.iter().take(20).map(|e| e.name.as_str()).collect();
            format!(
                "Entity '{query}' not found in era '{}'. Sample entities ({} total): {}",
                era.label,
                entities.len(),
                sample.join(", ")
            )
        })?;

    let mut style = PolygonStyle::default();
    if let Some(v) = args.get("fill") {
        style.fill = parse_rgba_value(v, "fill")?;
    }
    if let Some(v) = args.get("stroke") {
        style.stroke = parse_rgba_value(v, "stroke")?;
    }
    if let Some(w) = opt_f64(args, "stroke_width")? {
        style.stroke_width = w.max(0.0) as f32;
    }
    if let Some(g) = opt_f64(args, "glow")? {
        style.glow = g.max(0.0) as f32;
    }
    if let Some(d) = opt_f64(args, "dim_outside")? {
        style.dim_outside = (d as f32).clamp(0.0, 1.0);
    }
    if let Some(m) = opt_bool(args, "mainland_only")? {
        style.mainland_only = m;
    }
    if let Some(r) = opt_f64(args, "min_island_ratio")? {
        style.min_island_ratio = (r as f32).clamp(0.0, 1.0);
    }
    if let Some(sd) = opt_bool(args, "stroke_dashed")? {
        style.stroke_dashed = sd;
    }
    if let Some(sp) = opt_f64(args, "stroke_dash_speed_px_s")? {
        style.stroke_dash_speed_px_s = sp as f32;
    }
    apply_polygon_vis04_args(&mut style, args)?;
    let draw_on_s = opt_draw_on(args)?;

    let layer_name = opt_str(args, "name")
        .map(String::from)
        .unwrap_or_else(|| format!("{} ({})", entity.name, era.label));
    let entity_name = entity.name.clone();
    let ring_count = entity.rings.len();
    let bbox = entity.bbox;
    let rings = entity.rings.clone();

    let scene = ensure_first_scene_mut(&mut project);
    let (in_s, out_s) = opt_in_out(args, scene.duration_s)?;
    let mut layer = Layer::new(
        layer_name,
        out_s,
        LayerKind::Polygon {
            rings,
            style,
            draw_on_s,
            bezier_nodes: Vec::new(),
        },
    );
    layer.in_s = in_s;
    apply_layer_fx(&mut layer, args)?;
    let layer_id = layer.id.clone();
    scene.layers.push(layer);

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "layer_id": layer_id,
        "entity_name": entity_name,
        "era": era.label,
        "ring_count": ring_count,
        "bbox": bbox
    }))
}

fn tool_manage_subtitles(args: &Value) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let action = req_str(args, "action")?;
    let mut project = load_existing(&path)?;

    let resp = match action {
        "add_cue" => {
            let start_s = req_f64(args, "start_s")?;
            let end_s = req_f64(args, "end_s")?;
            let text = req_str(args, "text")?.trim();
            if start_s < 0.0 || end_s <= start_s {
                return Err(format!(
                    "Invalid cue timing: start_s={start_s}, end_s={end_s}"
                ));
            }
            if text.is_empty() {
                return Err("Parameter 'text' cannot be empty".into());
            }
            let cue = SubtitleCue::new(start_s, end_s, text);
            let cue_id = cue.id.clone();
            project.subtitles.push(cue);
            project.subtitles.sort_by(|a, b| {
                a.start_s
                    .partial_cmp(&b.start_s)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.end_s.partial_cmp(&b.end_s).unwrap_or(std::cmp::Ordering::Equal))
            });
            json!({
                "action": "add_cue",
                "cue_id": cue_id,
                "subtitle_count": project.subtitles.len()
            })
        }
        "import_srt" => {
            let srt_path = req_path(args, "srt_path")?;
            let content = std::fs::read_to_string(&srt_path)
                .map_err(|e| format!("Failed to read SRT '{}': {e}", srt_path.display()))?;
            let cues = parse_srt(&content);
            if cues.is_empty() {
                return Err(format!("No valid subtitle cues found in '{}'", srt_path.display()));
            }
            let imported_count = cues.len();
            project.subtitles = cues;
            json!({
                "action": "import_srt",
                "imported_count": imported_count,
                "subtitle_count": project.subtitles.len()
            })
        }
        "clear" => {
            let removed_count = project.subtitles.len();
            project.subtitles.clear();
            json!({
                "action": "clear",
                "removed_count": removed_count,
                "subtitle_count": 0
            })
        }
        "set_style" => {
            let st_obj = args
                .get("style")
                .and_then(Value::as_object)
                .ok_or_else(|| "Action 'set_style' requires a 'style' object".to_string())?;
            let st = &mut project.subtitle_style;
            if let Some(v) = st_obj.get("enabled") {
                st.enabled = v
                    .as_bool()
                    .ok_or_else(|| "Parameter 'style.enabled' must be a boolean".to_string())?;
            }
            if let Some(v) = st_obj.get("font_family") {
                let s = v
                    .as_str()
                    .ok_or_else(|| "Parameter 'style.font_family' must be a string".to_string())?;
                st.font_family = parse_font_family(s)?;
            }
            if let Some(v) = st_obj.get("font_size") {
                let fs = parse_finite_f64_value(v, "style.font_size")?;
                if fs <= 0.0 {
                    return Err("Parameter 'style.font_size' must be > 0".into());
                }
                st.font_size = fs as f32;
            }
            if let Some(v) = st_obj.get("bottom_margin_pct") {
                st.bottom_margin_pct =
                    parse_finite_f64_value(v, "style.bottom_margin_pct")?.clamp(0.0, 0.5) as f32;
            }
            if let Some(v) = st_obj.get("color") {
                st.color = parse_rgba_value(v, "style.color")?;
            }
            if let Some(v) = st_obj.get("stroke_color") {
                st.stroke_color = parse_rgba_value(v, "style.stroke_color")?;
            }
            if let Some(v) = st_obj.get("stroke_width") {
                let sw = parse_finite_f64_value(v, "style.stroke_width")?;
                if sw < 0.0 {
                    return Err("Parameter 'style.stroke_width' must be >= 0".into());
                }
                st.stroke_width = sw as f32;
            }
            if let Some(v) = st_obj.get("bg_pill") {
                st.bg_pill = v
                    .as_bool()
                    .ok_or_else(|| "Parameter 'style.bg_pill' must be a boolean".to_string())?;
            }
            if let Some(v) = st_obj.get("bg_color") {
                st.bg_color = parse_rgba_value(v, "style.bg_color")?;
            }
            json!({
                "action": "set_style",
                "subtitle_style": project.subtitle_style,
                "subtitle_count": project.subtitles.len()
            })
        }
        other => {
            return Err(format!(
                "Invalid action '{other}': expected 'add_cue', 'import_srt', 'clear', or 'set_style'"
            ))
        }
    };

    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;
    Ok(resp)
}

fn tool_apply_style_preset(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let preset_name = req_str(args, "preset_name")?.trim();
    if preset_name.is_empty() {
        return Err("Parameter 'preset_name' cannot be empty".into());
    }

    let presets = load_presets_from_dir(&ctx.presets_dir);
    let available: Vec<String> = presets.iter().map(|p| p.name.clone()).collect();
    let preset = presets
        .iter()
        .find(|p| p.name == preset_name)
        .or_else(|| presets.iter().find(|p| p.name.eq_ignore_ascii_case(preset_name)))
        .ok_or_else(|| {
            format!(
                "Style preset '{preset_name}' not found. Available presets: {}",
                available.join(", ")
            )
        })?;

    let mut project = load_existing(&path)?;
    preset.apply_to(&mut project);
    save_project_atomic(&path, &project).map_err(|e| format!("Failed to save project: {e}"))?;

    Ok(json!({
        "applied": preset.name,
        "available_presets": available
    }))
}

fn tool_render_frame_png(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let t = req_f64(args, "t")?;
    if t < 0.0 {
        return Err("Parameter 't' must be >= 0".into());
    }
    let output_png = req_path(args, "output_png")?;
    let fetch_online = opt_bool(args, "fetch_online_tiles")?.unwrap_or(true);

    let project = load_existing(&path)?;
    if project.scenes.is_empty() {
        return Err("Project contains no scenes".into());
    }

    let (w, h) = resolve_preview_dimensions(
        project.meta.width,
        project.meta.height,
        args.get("width").and_then(Value::as_u64),
        args.get("height").and_then(Value::as_u64),
    );

    let (scene, local_t) = scene_at_time(&project, t);
    let cam = evaluate_scene_camera(scene, local_t);
    let pb = evaluate_projection(&scene.camera_keyframes, project.settings.projection, local_t);
    let basemap = basemap_by_id(&project.settings.basemap_id);

    if fetch_online {
        let mut needed: HashSet<TileCoord> = HashSet::new();
        let frustum = frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.from);
        for coord in visible_tiles_for_frustum(&frustum) {
            needed.insert(coord);
            for parent in parent_tiles(coord, 2) {
                needed.insert(parent);
            }
        }
        if pb.is_blending() {
            let frustum_to = frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.to);
            for coord in visible_tiles_for_frustum(&frustum_to) {
                needed.insert(coord);
                for parent in parent_tiles(coord, 2) {
                    needed.insert(parent);
                }
            }
        }
        let mut unique: Vec<TileCoord> = needed.into_iter().collect();
        unique.sort_by_key(|c| (c.z, c.y, c.x));
        let _ = ctx.rt.block_on(ctx.tiles.ensure_tiles_concurrent(
            basemap,
            &unique,
            Duration::from_secs(6),
            DEFAULT_FETCH_PARALLELISM,
            None,
            |_, _| {},
        ));
        if project.settings.terrain.enabled {
            let mut dem_set: HashSet<TileCoord> = HashSet::new();
            for coord in dem_tiles_for_visual_coords(&unique) {
                dem_set.insert(coord);
                for parent in parent_tiles(coord, 2) {
                    dem_set.insert(parent);
                }
            }
            let mut dem_unique: Vec<TileCoord> = dem_set.into_iter().collect();
            dem_unique.sort_by_key(|c| (c.z, c.y, c.x));
            let _ = ctx.rt.block_on(ctx.tiles.ensure_tiles_concurrent(
                &TERRARIUM_ELEVATION,
                &dem_unique,
                Duration::from_secs(6),
                DEFAULT_FETCH_PARALLELISM,
                None,
                |_, _| {},
            ));
        }
        let flag_codes = collect_project_flag_codes(&project);
        if !flag_codes.is_empty() {
            ctx.rt
                .block_on(ctx.tiles.flags().ensure_flags(&flag_codes, Duration::from_secs(6)));
        }
    }

    // Mirrors CpuFrameRenderer::compose_pixmap directly using tc-render's public CPU passes
    // so headless environments without a GPU driver can still inspect rendered frames.
    let mut pixmap = Pixmap::new(w, h).ok_or_else(|| "Failed to allocate render pixmap".to_string())?;
    let mut bg_cache = BackgroundCache::default();
    let mut assets = AnchorAssets::new();
    let background = scene.effective_background(&project.settings);
    let map_style = &project.settings.map_style;
    let atmosphere = &project.settings.globe_atmosphere;
    let terrain = &project.settings.terrain;
    let a = pb.blend.clamp(0.0, 1.0);
    let blending = pb.from != pb.to && a > 1e-4 && a < 1.0 - 1e-4;
    let elev_opt = terrain.enabled.then(|| {
        let frustums = if blending {
            vec![
                frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.from),
                frustum_for_camera(&cam, w, h, basemap.max_zoom, pb.to),
            ]
        } else {
            let mode = if a >= 1.0 - 1e-4 { pb.to } else { pb.from };
            vec![frustum_for_camera(&cam, w, h, basemap.max_zoom, mode)]
        };
        ElevationField::load_for_frustums(&frustums, &ctx.tiles, None, terrain.exaggeration)
    });
    let elev_ref = elev_opt.as_ref();
    let relief_active =
        is_3d_relief_active(terrain, &cam, false) && elev_ref.is_some_and(|e| !e.is_empty());
    let drape_elev = relief_active.then_some(elev_ref).flatten();

    if !blending {
        let mode = if a >= 1.0 - 1e-4 { pb.to } else { pb.from };
        render_tiles_pass(
            &mut pixmap,
            &cam,
            basemap,
            &ctx.tiles,
            None,
            false,
            background,
            map_style,
            &project.settings.post_fx,
            false,
            mode,
            atmosphere,
            terrain,
            elev_ref,
            relief_active,
            &mut bg_cache,
        );
        render_graticule(&mut pixmap, &cam, &project.settings.graticule, mode);
        render_vector_layers(
            &mut pixmap,
            &cam,
            scene,
            local_t,
            mode,
            drape_elev,
            &mut assets,
            Some(ctx.tiles.flags()),
            None,
        );
        render_anchor_layers(
            &mut pixmap,
            &cam,
            scene,
            local_t,
            &mut assets,
            mode,
            drape_elev,
            None,
            Some(ctx.tiles.flags()),
            None,
        );
    } else {
        render_tiles_pass(
            &mut pixmap,
            &cam,
            basemap,
            &ctx.tiles,
            None,
            false,
            background,
            map_style,
            &project.settings.post_fx,
            false,
            pb.from,
            atmosphere,
            terrain,
            elev_ref,
            relief_active,
            &mut bg_cache,
        );
        render_graticule(&mut pixmap, &cam, &project.settings.graticule, pb.from);
        render_vector_layers(
            &mut pixmap,
            &cam,
            scene,
            local_t,
            pb.from,
            drape_elev,
            &mut assets,
            Some(ctx.tiles.flags()),
            None,
        );
        render_anchor_layers(
            &mut pixmap,
            &cam,
            scene,
            local_t,
            &mut assets,
            pb.from,
            drape_elev,
            None,
            Some(ctx.tiles.flags()),
            None,
        );

        let mut pixmap_to =
            Pixmap::new(w, h).ok_or_else(|| "Failed to allocate render pixmap".to_string())?;
        render_tiles_pass(
            &mut pixmap_to,
            &cam,
            basemap,
            &ctx.tiles,
            None,
            false,
            background,
            map_style,
            &project.settings.post_fx,
            false,
            pb.to,
            atmosphere,
            terrain,
            elev_ref,
            relief_active,
            &mut bg_cache,
        );
        render_graticule(&mut pixmap_to, &cam, &project.settings.graticule, pb.to);
        render_vector_layers(
            &mut pixmap_to,
            &cam,
            scene,
            local_t,
            pb.to,
            drape_elev,
            &mut assets,
            Some(ctx.tiles.flags()),
            None,
        );
        render_anchor_layers(
            &mut pixmap_to,
            &cam,
            scene,
            local_t,
            &mut assets,
            pb.to,
            drape_elev,
            None,
            Some(ctx.tiles.flags()),
            None,
        );

        blend_pixmaps_rgba(&mut pixmap, &pixmap_to, a);
    }
    let frame_seed = (t.max(0.0) * project.meta.fps.max(1) as f64).round() as u32;
    tc_render::postfx_pass::render_vignette_and_grain_pass(
        &mut pixmap,
        &project.settings.post_fx,
        frame_seed,
        false,
    );
    render_overlay2d_layers(
        &mut pixmap,
        scene,
        local_t,
        &mut assets,
        Some(ctx.tiles.flags()),
        None,
    );
    tc_render::subtitle_pass::render_subtitles_pass(
        &mut pixmap,
        &project.subtitles,
        &project.subtitle_style,
        t,
    );
    tc_render::postfx_pass::render_watermark_pass(
        &mut pixmap,
        &project.settings.post_fx,
        &mut assets,
    );

    if let Some(parent) = output_png.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create output directory: {e}"))?;
        }
    }
    pixmap
        .save_png(&output_png)
        .map_err(|e| format!("Failed to save PNG '{}': {e}", output_png.display()))?;

    Ok(json!({
        "output_png": output_png.to_string_lossy(),
        "width": w,
        "height": h,
        "t": t
    }))
}

fn tool_export_mp4(args: &Value, ctx: &McpContext) -> Result<Value, String> {
    let path = req_path(args, "path")?;
    let output_mp4 = req_path(args, "output_mp4")?;
    let crf = match args.get("crf") {
        Some(v) => v
            .as_u64()
            .ok_or_else(|| "Parameter 'crf' must be an integer between 0 and 51".to_string())?
            .min(51) as u8,
        None => 18,
    };
    let fetch_online_tiles = opt_bool(args, "fetch_online_tiles")?.unwrap_or(true);

    let project = load_existing(&path)?;
    let duration_s = project.total_duration_s();
    let mut settings = ExportSettings::default_for(output_mp4.clone());
    settings.crf = crf;
    settings.fetch_online_tiles = fetch_online_tiles;
    let cancel = Arc::new(AtomicBool::new(false));

    ctx.rt
        .block_on(export_project_mp4(
            &project,
            &ctx.tiles,
            &settings,
            cancel,
            |_progress| {},
        ))
        .map_err(|e| format!("MP4 export failed: {e}"))?;

    Ok(json!({
        "output_mp4": output_mp4.to_string_lossy(),
        "duration_s": duration_s
    }))
}

fn resolve_preview_dimensions(
    proj_w: u32,
    proj_h: u32,
    req_w: Option<u64>,
    req_h: Option<u64>,
) -> (u32, u32) {
    let pw = proj_w.max(1) as f64;
    let ph = proj_h.max(1) as f64;
    let aspect = pw / ph;

    let (w, h) = match (req_w, req_h) {
        (Some(w), Some(h)) => (w as f64, h as f64),
        (Some(w), None) => {
            let wf = w as f64;
            (wf, (wf / aspect).round())
        }
        (None, Some(h)) => {
            let hf = h as f64;
            ((hf * aspect).round(), hf)
        }
        (None, None) => {
            let max_edge = 960.0;
            let scale = (max_edge / pw.max(ph)).min(1.0);
            ((pw * scale).round(), (ph * scale).round())
        }
    };

    ((w as u32).clamp(16, 3840), (h as u32).clamp(16, 3840))
}

fn scene_at_time(project: &Project, t: f64) -> (&Scene, f64) {
    let mut acc = 0.0;
    for scene in &project.scenes {
        let dur = scene.duration_s.max(0.0);
        if t < acc + dur {
            return (scene, (t - acc).max(0.0));
        }
        acc += dur;
    }
    let last = project.scenes.last().expect("scenes checked non-empty");
    (last, last.duration_s.max(0.0))
}

fn ensure_first_scene_mut(project: &mut Project) -> &mut Scene {
    if project.scenes.is_empty() {
        project.scenes.push(Scene::default_indonesia("Scene 1"));
    }
    &mut project.scenes[0]
}

fn load_existing(path: &Path) -> Result<Project, String> {
    if !path.exists() {
        return Err(format!("Project file not found: '{}'", path.display()));
    }
    load_project(path).map_err(|e| format!("Failed to load project '{}': {e}", path.display()))
}

fn req_str<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing or invalid string parameter '{key}'"))
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn req_path(args: &Value, key: &str) -> Result<PathBuf, String> {
    let s = req_str(args, key)?.trim();
    if s.is_empty() {
        return Err(format!("Parameter '{key}' cannot be empty"));
    }
    Ok(PathBuf::from(s))
}

fn req_f64(args: &Value, key: &str) -> Result<f64, String> {
    args.get(key)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Missing or invalid numeric parameter '{key}'"))
}

fn opt_f64(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite())
            .map(Some)
            .ok_or_else(|| format!("Parameter '{key}' must be a finite number")),
    }
}

fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("Parameter '{key}' must be a boolean")),
    }
}

fn parse_rgba_value(v: &Value, key: &str) -> Result<[u8; 4], String> {
    let arr = v
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or_else(|| format!("Parameter '{key}' must be an [r, g, b, a] array"))?;
    let mut out = [0u8; 4];
    for (i, item) in arr.iter().enumerate() {
        let n = item
            .as_u64()
            .filter(|&x| x <= 255)
            .ok_or_else(|| format!("{key}[{i}] must be an integer 0..=255"))?;
        out[i] = n as u8;
    }
    Ok(out)
}

fn parse_color_hex_or_rgba(v: &Value, key: &str) -> Result<[u8; 4], String> {
    if let Some(s) = v.as_str() {
        let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if hex.len() == 6 || hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16)
                .map_err(|_| format!("Invalid hex color for '{key}': '{s}'"))?;
            let g = u8::from_str_radix(&hex[2..4], 16)
                .map_err(|_| format!("Invalid hex color for '{key}': '{s}'"))?;
            let b = u8::from_str_radix(&hex[4..6], 16)
                .map_err(|_| format!("Invalid hex color for '{key}': '{s}'"))?;
            let a = if hex.len() == 8 {
                u8::from_str_radix(&hex[6..8], 16)
                    .map_err(|_| format!("Invalid hex color for '{key}': '{s}'"))?
            } else {
                255
            };
            return Ok([r, g, b, a]);
        }
        return Err(format!(
            "Parameter '{key}' hex string must be '#rrggbb' or '#rrggbbaa', got '{s}'"
        ));
    }
    parse_rgba_value(v, key)
}

fn parse_finite_f64_value(v: &Value, key: &str) -> Result<f64, String> {
    v.as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Parameter '{key}' must be a finite number"))
}

fn opt_f32_pair(args: &Value, key: &str) -> Result<Option<[f32; 2]>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let arr = v
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| format!("Parameter '{key}' must be a [x, y] array"))?;
            let x = parse_finite_f64_value(&arr[0], &format!("{key}[0]"))? as f32;
            let y = parse_finite_f64_value(&arr[1], &format!("{key}[1]"))? as f32;
            Ok(Some([x, y]))
        }
    }
}

fn parse_orientation(s: Option<&str>) -> Result<OrientationMode, String> {
    match s.unwrap_or("billboard") {
        "flat_on_map" => Ok(OrientationMode::FlatOnMap),
        "billboard" => Ok(OrientationMode::Billboard),
        "follow_path" => Ok(OrientationMode::FollowPath),
        "standing_3d" => Ok(OrientationMode::Standing3D),
        other => Err(format!(
            "Invalid orientation '{other}': expected 'flat_on_map', 'billboard', 'follow_path', or 'standing_3d'"
        )),
    }
}

fn orientation_to_str(orientation: OrientationMode) -> &'static str {
    match orientation {
        OrientationMode::FlatOnMap => "flat_on_map",
        OrientationMode::Billboard => "billboard",
        OrientationMode::FollowPath => "follow_path",
        OrientationMode::Standing3D => "standing_3d",
    }
}

fn parse_font_family(s: &str) -> Result<FontFamily, String> {
    match s {
        "sans" => Ok(FontFamily::Sans),
        "serif" => Ok(FontFamily::Serif),
        "condensed" => Ok(FontFamily::Condensed),
        "mono" => Ok(FontFamily::Mono),
        other => Err(format!(
            "Invalid font_family '{other}': expected 'sans', 'serif', 'condensed', or 'mono'"
        )),
    }
}

fn font_family_to_str(family: FontFamily) -> &'static str {
    match family {
        FontFamily::Sans => "sans",
        FontFamily::Serif => "serif",
        FontFamily::Condensed => "condensed",
        FontFamily::Mono => "mono",
    }
}

fn opt_nullable_str(args: &Value, key: &str) -> Result<Option<Option<String>>, String> {
    match args.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(Some(None))
            } else {
                Ok(Some(Some(t.to_string())))
            }
        }
        Some(_) => Err(format!("Parameter '{key}' must be a string or null")),
    }
}

fn opt_nullable_path(args: &Value, key: &str) -> Result<Option<Option<PathBuf>>, String> {
    Ok(opt_nullable_str(args, key)?.map(|inner| inner.map(PathBuf::from)))
}

fn parse_blend_mode(s: &str) -> Result<BlendModeKind, String> {
    match s {
        "normal" => Ok(BlendModeKind::Normal),
        "multiply" => Ok(BlendModeKind::Multiply),
        "screen" => Ok(BlendModeKind::Screen),
        "overlay" => Ok(BlendModeKind::Overlay),
        "add" => Ok(BlendModeKind::Add),
        "soft_light" => Ok(BlendModeKind::SoftLight),
        "hard_light" => Ok(BlendModeKind::HardLight),
        "darken" => Ok(BlendModeKind::Darken),
        "lighten" => Ok(BlendModeKind::Lighten),
        "color" => Ok(BlendModeKind::Color),
        other => Err(format!(
            "Invalid blend_mode '{other}': expected normal, multiply, screen, overlay, add, soft_light, hard_light, darken, lighten, or color"
        )),
    }
}

fn blend_mode_to_str(mode: BlendModeKind) -> &'static str {
    match mode {
        BlendModeKind::Normal => "normal",
        BlendModeKind::Multiply => "multiply",
        BlendModeKind::Screen => "screen",
        BlendModeKind::Overlay => "overlay",
        BlendModeKind::Add => "add",
        BlendModeKind::SoftLight => "soft_light",
        BlendModeKind::HardLight => "hard_light",
        BlendModeKind::Darken => "darken",
        BlendModeKind::Lighten => "lighten",
        BlendModeKind::Color => "color",
    }
}

fn apply_polygon_vis04_args(style: &mut PolygonStyle, args: &Value) -> Result<(), String> {
    if let Some(fc) = opt_nullable_str(args, "flag_code")? {
        style.flag_code = fc.map(|s| s.to_ascii_lowercase());
    }
    if let Some(ip) = opt_nullable_path(args, "fill_image_path")? {
        style.fill_image_path = ip;
    }
    if let Some(op) = opt_f64(args, "fill_image_opacity")? {
        style.fill_image_opacity = (op as f32).clamp(0.0, 1.0);
    }
    if let Some(sc) = opt_f64(args, "fill_image_scale")? {
        style.fill_image_scale = (sc as f32).clamp(0.15, 3.0);
    }
    if let Some(ox) = opt_f64(args, "fill_image_offset_x")? {
        style.fill_image_offset_x = (ox as f32).clamp(-1.0, 1.0);
    }
    if let Some(oy) = opt_f64(args, "fill_image_offset_y")? {
        style.fill_image_offset_y = (oy as f32).clamp(-1.0, 1.0);
    }
    if let Some(ee) = opt_bool(args, "fill_image_edge_extend")? {
        style.fill_image_edge_extend = ee;
    }
    if let Some(bm) = opt_str(args, "blend_mode") {
        style.blend_mode = parse_blend_mode(bm)?;
    }
    if let Some(lp) = opt_f64(args, "lift_px")? {
        style.lift_px = (lp as f32).clamp(0.0, 36.0);
    }
    if let Some(v) = args.get("lift_side_color") {
        style.lift_side_color = parse_rgba_value(v, "lift_side_color")?;
    }
    if let Some(ls) = opt_f64(args, "lift_shadow")? {
        style.lift_shadow = (ls as f32).clamp(0.0, 1.0);
    }
    Ok(())
}

fn parse_callout_preset(s: &str) -> Result<CalloutPreset, String> {
    match s {
        "card" => Ok(CalloutPreset::Card),
        "leader_label" => Ok(CalloutPreset::LeaderLabel),
        "era_badge" => Ok(CalloutPreset::EraBadge),
        "counter" => Ok(CalloutPreset::Counter),
        "flag_card" => Ok(CalloutPreset::FlagCard),
        "stat_bar" => Ok(CalloutPreset::StatBar),
        "bracket_stamp" => Ok(CalloutPreset::BracketStamp),
        "pill_tag" => Ok(CalloutPreset::PillTag),
        other => Err(format!(
            "Invalid callout preset '{other}': expected 'card', 'leader_label', 'era_badge', 'counter', 'flag_card', 'stat_bar', 'bracket_stamp', or 'pill_tag'"
        )),
    }
}

fn callout_preset_to_str(preset: CalloutPreset) -> &'static str {
    match preset {
        CalloutPreset::Card => "card",
        CalloutPreset::LeaderLabel => "leader_label",
        CalloutPreset::EraBadge => "era_badge",
        CalloutPreset::Counter => "counter",
        CalloutPreset::FlagCard => "flag_card",
        CalloutPreset::StatBar => "stat_bar",
        CalloutPreset::BracketStamp => "bracket_stamp",
        CalloutPreset::PillTag => "pill_tag",
    }
}

fn parse_watermark_corner(s: &str) -> Result<WatermarkCorner, String> {
    match s {
        "top_left" => Ok(WatermarkCorner::TopLeft),
        "top_right" => Ok(WatermarkCorner::TopRight),
        "bottom_left" => Ok(WatermarkCorner::BottomLeft),
        "bottom_right" => Ok(WatermarkCorner::BottomRight),
        other => Err(format!(
            "Invalid watermark_corner '{other}': expected 'top_left', 'top_right', 'bottom_left', or 'bottom_right'"
        )),
    }
}

fn parse_entrance_anim(s: &str) -> Result<EntranceAnim, String> {
    match s {
        "none" => Ok(EntranceAnim::None),
        "typewriter" => Ok(EntranceAnim::Typewriter),
        "slide_up" => Ok(EntranceAnim::SlideUp),
        "slide_left" => Ok(EntranceAnim::SlideLeft),
        "drop_in" => Ok(EntranceAnim::DropIn),
        "wipe_left_to_right" => Ok(EntranceAnim::WipeLeftToRight),
        "wipe_top_to_bottom" => Ok(EntranceAnim::WipeTopToBottom),
        "tracking_expand" => Ok(EntranceAnim::TrackingExpand),
        other => Err(format!(
            "Invalid entrance_anim '{other}': expected none, typewriter, slide_up, slide_left, drop_in, wipe_left_to_right, wipe_top_to_bottom, or tracking_expand"
        )),
    }
}

fn entrance_anim_to_str(anim: EntranceAnim) -> &'static str {
    match anim {
        EntranceAnim::None => "none",
        EntranceAnim::Typewriter => "typewriter",
        EntranceAnim::SlideUp => "slide_up",
        EntranceAnim::SlideLeft => "slide_left",
        EntranceAnim::DropIn => "drop_in",
        EntranceAnim::WipeLeftToRight => "wipe_left_to_right",
        EntranceAnim::WipeTopToBottom => "wipe_top_to_bottom",
        EntranceAnim::TrackingExpand => "tracking_expand",
    }
}

fn parse_idle_anim(s: &str) -> Result<IdleAnim, String> {
    match s {
        "none" => Ok(IdleAnim::None),
        "pulse_glow" => Ok(IdleAnim::PulseGlow),
        "float" => Ok(IdleAnim::Float),
        other => Err(format!(
            "Invalid idle_anim '{other}': expected none, pulse_glow, or float"
        )),
    }
}

fn idle_anim_to_str(anim: IdleAnim) -> &'static str {
    match anim {
        IdleAnim::None => "none",
        IdleAnim::PulseGlow => "pulse_glow",
        IdleAnim::Float => "float",
    }
}

fn apply_layer_fx(layer: &mut Layer, args: &Value) -> Result<(), String> {
    if let Some(v) = opt_f64(args, "fade_in_s")? {
        if v < 0.0 {
            return Err("Parameter 'fade_in_s' must be >= 0".into());
        }
        layer.fade_in_s = v;
    }
    if let Some(v) = opt_f64(args, "fade_out_s")? {
        if v < 0.0 {
            return Err("Parameter 'fade_out_s' must be >= 0".into());
        }
        layer.fade_out_s = v;
    }
    if let Some(v) = opt_f64(args, "pop_in_s")? {
        if v < 0.0 {
            return Err("Parameter 'pop_in_s' must be >= 0".into());
        }
        layer.pop_in_s = v;
    }
    if let Some(v) = args.get("entrance_anim") {
        let s = v
            .as_str()
            .ok_or_else(|| "Parameter 'entrance_anim' must be a string".to_string())?;
        layer.entrance_anim = parse_entrance_anim(s)?;
    }
    if let Some(v) = opt_f64(args, "anim_in_s")? {
        if v < 0.0 {
            return Err("Parameter 'anim_in_s' must be >= 0".into());
        }
        layer.anim_in_s = v;
    }
    if let Some(v) = args.get("idle_anim") {
        let s = v
            .as_str()
            .ok_or_else(|| "Parameter 'idle_anim' must be a string".to_string())?;
        layer.idle_anim = parse_idle_anim(s)?;
    }
    if let Some(v) = opt_f64(args, "idle_speed")? {
        layer.idle_speed = (v as f32).clamp(0.1, 8.0);
    }
    if let Some(mb) = opt_bool(args, "motion_blur")? {
        layer.motion_blur = mb;
    }
    Ok(())
}

fn parse_optional_parent_id(
    args: &Value,
    layer_id: &str,
    scene: &Scene,
) -> Result<Option<Option<String>>, String> {
    let Some(val) = args.get("parent_id") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(Some(None));
    }
    let Some(s) = val.as_str() else {
        return Err("Parameter 'parent_id' must be a string or null".into());
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Ok(Some(None));
    }
    if !scene.layers.iter().any(|l| l.id == trimmed) {
        return Err(format!("Parent layer not found: '{trimmed}'"));
    }
    if scene.would_create_parent_cycle(layer_id, trimmed) {
        return Err(format!(
            "Setting parent_id='{trimmed}' on layer '{layer_id}' would create a cycle"
        ));
    }
    Ok(Some(Some(trimmed.to_string())))
}

fn resolve_historical_era(era_query: &str) -> Option<&'static HistoricalEra> {
    let q = era_query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return None;
    }
    HISTORICAL_ERAS
        .iter()
        .find(|e| e.id.eq_ignore_ascii_case(&q) || e.label.eq_ignore_ascii_case(&q))
        .or_else(|| {
            HISTORICAL_ERAS.iter().find(|e| {
                e.label.to_ascii_lowercase().contains(&q) || e.id.to_ascii_lowercase().contains(&q)
            })
        })
}

fn opt_in_out(args: &Value, default_out: f64) -> Result<(f64, f64), String> {
    let in_s = opt_f64(args, "in_s")?.unwrap_or(0.0);
    let out_s = opt_f64(args, "out_s")?.unwrap_or(default_out);
    if in_s < 0.0 || out_s < in_s {
        return Err(format!("Invalid timing range: in_s={in_s}, out_s={out_s}"));
    }
    Ok((in_s, out_s))
}

fn opt_draw_on(args: &Value) -> Result<Option<(f64, f64)>, String> {
    match args.get("draw_on_s") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let arr = v
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| "Parameter 'draw_on_s' must be [start_s, end_s] or null".to_string())?;
            let start = arr[0]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| "draw_on_s[0] must be a finite number".to_string())?;
            let end = arr[1]
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or_else(|| "draw_on_s[1] must be a finite number".to_string())?;
            Ok(Some((start, end)))
        }
    }
}

fn compute_rings_bbox(rings: &[Vec<[f64; 2]>]) -> [f64; 4] {
    let (mut min_lon, mut min_lat, mut max_lon, mut max_lat) =
        (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for ring in rings {
        for p in ring {
            min_lon = min_lon.min(p[0]);
            min_lat = min_lat.min(p[1]);
            max_lon = max_lon.max(p[0]);
            max_lat = max_lat.max(p[1]);
        }
    }
    if min_lon.is_finite() {
        [min_lon, min_lat, max_lon, max_lat]
    } else {
        [0.0, 0.0, 0.0, 0.0]
    }
}
