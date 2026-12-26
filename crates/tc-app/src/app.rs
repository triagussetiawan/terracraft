use crate::audio_play::PreviewAudio;
use crate::panels;
use crate::theme;
use crate::viewport::{
    apply_draft_target_drag, apply_handle_drag, handle_camera_orbit_and_zoom,
    hit_test_draft_vertices_and_handles, hit_test_vertices_and_handles, layer_display_nodes,
    mutate_bezier_nodes_and_resample, paint_anchor_highlight, paint_edit_vertices_overlay,
    paint_pen_overlay, pan_camera, project_lonlat, screen_to_lonlat, DrawTool, PenKind,
    VertexDragTarget, CLOSE_POLYGON_RADIUS_PX, DEFAULT_BEZIER_SEGMENTS,
};
use eframe::egui;
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tc_anim::anchor::{
    evaluate_layer_keyframe, project_anchor, project_anchor_globe, GlobeCamera,
};
use tc_anim::camera::{evaluate_projection, evaluate_scene_camera, CameraState};
use tc_core::history::HistoryStack;
use tc_core::preset::{load_presets_from_dir, save_preset_to_dir, StylePreset};
use tc_core::project::{
    sample_bezier_path, Anchor, BezierNode, CameraKeyframe, EasingKind, Layer, LayerGroup,
    LayerKeyframe, LayerKind, OrientationMode, PolygonStyle, Project, ProjectionMode, RouteStyle,
    Scene, SubtitleCue,
};
use tc_core::srt::parse_srt;
use tc_core::storage::{detect_newer_autosave, load_project, save_project_atomic, write_autosave};
use tc_export::colab::{export_colab_bundle, extract_project_bundle_zip, ColabBundleOptions};
use tc_export::mp4::{
    export_project_mp4, resolve_asset_path, resolve_project_assets, ExportProgress, ExportSettings,
};
use tc_geo::formats::{import_geo_file, GeoGeometry};
use tc_geo::historical::{HistoricalClient, HistoricalEntity, HISTORICAL_ERAS};
use tc_geo::projection::wrap_lon;
use tc_geo::search::{SearchClient, SearchResult};
use tc_render::anchor_pass::resolve_parent_delta;
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_render::terrain::{dem_tiles_for_visual_coords, is_3d_relief_active};
use tc_render::tiles_pass::frustum_for_camera;
use tc_tiles::basemap::{basemap_by_id, TERRARIUM_ELEVATION};
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::{TileManager, DEFAULT_FETCH_PARALLELISM};
use tc_tiles::frustum::{parent_tiles, visible_tiles_for_frustum, TileCoord};
use uuid::Uuid;

pub struct ExportState {
    pub open_dialog: bool,
    pub output_path: String,
    pub last_mp4_dir: Option<PathBuf>,
    pub crf: u8,
    pub running: bool,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<Option<ExportProgress>>>,
    pub status: Arc<Mutex<String>>,
    pub colab_output_path: String,
    pub last_bundle_dir: Option<PathBuf>,
    pub colab_include_tiles: bool,
    pub colab_running: Arc<AtomicBool>,
    pub colab_status: Arc<Mutex<String>>,
    pub colab_is_warning: Arc<Mutex<bool>>,
    pub colab_is_error: Arc<Mutex<bool>>,
}

pub struct TerraCraftApp {
    pub rt: tokio::runtime::Runtime,
    pub project: Project,
    pub has_open_project: bool,
    pub project_path: Option<PathBuf>,
    pub loaded_zip_temp_dir: Option<PathBuf>,
    pub loaded_zip_source_path: Option<PathBuf>,
    pub loaded_asset_base_dir: Option<PathBuf>,
    pub loaded_bundle_stem: Option<String>,
    pub history: HistoryStack,
    pub active_scene_idx: usize,
    pub selected_layer_idx: Option<usize>,
    pub selected_cam_kfs: BTreeSet<usize>,
    pub copied_cam_kfs: Vec<CameraKeyframe>,
    pub kf_drag_initial_ts: Vec<(usize, f64)>,
    pub kf_drag_anchor_t: Option<f64>,
    pub kf_drag_undo_snapshot: Option<Project>,
    pub kf_marquee_start: Option<egui::Pos2>,
    pub kf_marquee_additive: bool,
    pub kf_marquee_base_sel: BTreeSet<usize>,
    pub graph_drag_undo_snapshot: Option<Project>,
    pub cam_kf_blend_drag_undo_snapshot: Option<Project>,
    pub map_style_drag_undo_snapshot: Option<Project>,
    pub post_fx_drag_undo_snapshot: Option<Project>,
    pub globe_atmo_drag_undo_snapshot: Option<Project>,
    pub terrain_drag_undo_snapshot: Option<Project>,
    pub graticule_drag_undo_snapshot: Option<Project>,
    pub camera_fx_drag_undo_snapshot: Option<Project>,
    pub effect_drag_undo_snapshot: Option<Project>,
    pub auto_keyframe: bool,
    pub auto_kf_camera_dirty: bool,
    pub orbit_angle_deg: f64,
    pub orbit_duration_s: f64,
    pub orbit_pitch_deg: Option<f64>,
    pub selected_audio_idx: Option<usize>,
    pub selected_subtitle_idx: Option<usize>,
    pub subtitle_drag_undo_snapshot: Option<Project>,
    pub pending_autosave_recovery: Option<(PathBuf, PathBuf)>,
    pub playhead_s: f64,
    pub playing: bool,
    pub last_tick: Instant,
    pub last_autosave: Instant,
    pub camera_override: Option<CameraState>,
    pub tool: DrawTool,
    pub pen_kind: PenKind,
    pub draft_nodes: Vec<BezierNode>,
    pub draft_redo_nodes: Vec<BezierNode>,
    pub pen_dragging_node: Option<usize>,
    pub pen_drag_target: Option<VertexDragTarget>,
    pub pen_press_pos: Option<egui::Pos2>,
    pub active_vertex_idx: Option<usize>,
    pub dragging_vertex: Option<VertexDragTarget>,
    pub pending_undo_snapshot: Option<Project>,
    pub tiles: TileManager,
    pub search_client: SearchClient,
    pub search_query: String,
    pub search_results: Arc<Mutex<Vec<SearchResult>>>,
    pub search_busy: Arc<AtomicBool>,
    pub historical_client: HistoricalClient,
    pub selected_era_idx: usize,
    pub historical_filter: String,
    pub historical_entities: Arc<Mutex<Vec<HistoricalEntity>>>,
    pub historical_loaded_label: Arc<Mutex<Option<String>>>,
    pub historical_busy: Arc<AtomicBool>,
    pub historical_status: Arc<Mutex<Option<String>>>,
    pub status_msg: String,
    pub audio: PreviewAudio,
    pub renderer: SceneRenderer,
    pub preview_tex: Option<egui::TextureHandle>,
    pub export: ExportState,
    pub pending_boundary: Arc<Mutex<Option<(String, GeoGeometry, bool)>>>,
    pub boundary_status: Arc<Mutex<Option<String>>>,
    pub hover_preview_query: Option<String>,
    pub hover_preview_rings: Arc<Mutex<Option<(String, GeoGeometry)>>>,
    pub dragging_layer_idx: Option<usize>,
    pub dragging_layer_moved: bool,
    pub timeline_zoom: f32,
    pub timeline_scroll_s: f64,
    pub timeline_drag_layer_idx: Option<usize>,
    pub expanded_layers: HashSet<String>,
    pub cached_tile_mb: f64,
    pub last_cache_check: Instant,
    pub prefetch_running: Arc<AtomicBool>,
    pub prefetch_cancel: Arc<AtomicBool>,
    pub prefetch_progress: Arc<Mutex<(u64, u64)>>,
    pub prefetch_status: Arc<Mutex<Option<String>>>,
    pub presets_dir: PathBuf,
    pub style_presets: Vec<StylePreset>,
    pub selected_preset_idx: usize,
    pub new_preset_name: String,
    pub last_disk_mtime: Option<SystemTime>,
    pub last_mtime_check: Instant,
}

impl TerraCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let cache_dir = cwd.join("cache");
        let presets_dir = cwd.join("presets");
        let style_presets = load_presets_from_dir(&presets_dir);
        let tiles = TileManager::new(
            DiskTileCache::new(cache_dir.join("tiles"), 2048 * 1024 * 1024),
            4,
        );
        let cached_tile_mb = tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
        let search_client = SearchClient::new(cache_dir.join("geo"));
        let historical_client = HistoricalClient::new(cache_dir.join("historical"));
        let selected_era_idx = HISTORICAL_ERAS
            .iter()
            .position(|e| e.id == "1492")
            .unwrap_or(0);
        let wgpu_state = cc.wgpu_render_state.as_ref().expect("wgpu render state");
        let renderer = SceneRenderer::new(
            &wgpu_state.device,
            &wgpu_state.queue,
            wgpu::TextureFormat::Rgba8Unorm,
        );

        let default_out_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("out");
        let default_out = default_out_dir
            .join("terracraft_export.mp4")
            .to_string_lossy()
            .to_string();
        let default_colab_zip = default_out_dir
            .join("terracraft_bundle.zip")
            .to_string_lossy()
            .to_string();

        Self {
            rt,
            project: Project::blank_portrait("Untitled Map"),
            has_open_project: false,
            project_path: None,
            loaded_zip_temp_dir: None,
            loaded_zip_source_path: None,
            loaded_asset_base_dir: None,
            loaded_bundle_stem: None,
            history: HistoryStack::new(40),
            active_scene_idx: 0,
            selected_layer_idx: None,
            selected_cam_kfs: BTreeSet::new(),
            copied_cam_kfs: Vec::new(),
            kf_drag_initial_ts: Vec::new(),
            kf_drag_anchor_t: None,
            kf_drag_undo_snapshot: None,
            kf_marquee_start: None,
            kf_marquee_additive: false,
            kf_marquee_base_sel: BTreeSet::new(),
            graph_drag_undo_snapshot: None,
            cam_kf_blend_drag_undo_snapshot: None,
            map_style_drag_undo_snapshot: None,
            post_fx_drag_undo_snapshot: None,
            globe_atmo_drag_undo_snapshot: None,
            terrain_drag_undo_snapshot: None,
            graticule_drag_undo_snapshot: None,
            camera_fx_drag_undo_snapshot: None,
            effect_drag_undo_snapshot: None,
            auto_keyframe: false,
            auto_kf_camera_dirty: false,
            orbit_angle_deg: 180.0,
            orbit_duration_s: 4.0,
            orbit_pitch_deg: None,
            selected_audio_idx: None,
            selected_subtitle_idx: None,
            subtitle_drag_undo_snapshot: None,
            pending_autosave_recovery: None,
            playhead_s: 0.0,
            playing: false,
            last_tick: Instant::now(),
            last_autosave: Instant::now(),
            camera_override: None,
            tool: DrawTool::Select,
            pen_kind: PenKind::Route,
            draft_nodes: Vec::new(),
            draft_redo_nodes: Vec::new(),
            pen_dragging_node: None,
            pen_drag_target: None,
            pen_press_pos: None,
            active_vertex_idx: None,
            dragging_vertex: None,
            pending_undo_snapshot: None,
            tiles,
            search_client,
            search_query: String::new(),
            search_results: Arc::new(Mutex::new(Vec::new())),
            search_busy: Arc::new(AtomicBool::new(false)),
            historical_client,
            selected_era_idx,
            historical_filter: String::new(),
            historical_entities: Arc::new(Mutex::new(Vec::new())),
            historical_loaded_label: Arc::new(Mutex::new(None)),
            historical_busy: Arc::new(AtomicBool::new(false)),
            historical_status: Arc::new(Mutex::new(None)),
            status_msg: "Ready".into(),
            audio: PreviewAudio::new(),
            renderer,
            preview_tex: None,
            export: ExportState {
                open_dialog: false,
                output_path: default_out,
                last_mp4_dir: None,
                crf: 18,
                running: false,
                cancel: Arc::new(AtomicBool::new(false)),
                progress: Arc::new(Mutex::new(None)),
                status: Arc::new(Mutex::new(String::new())),
                colab_output_path: default_colab_zip,
                last_bundle_dir: None,
                colab_include_tiles: false,
                colab_running: Arc::new(AtomicBool::new(false)),
                colab_status: Arc::new(Mutex::new(String::new())),
                colab_is_warning: Arc::new(Mutex::new(false)),
                colab_is_error: Arc::new(Mutex::new(false)),
            },
            pending_boundary: Arc::new(Mutex::new(None)),
            boundary_status: Arc::new(Mutex::new(None)),
            hover_preview_query: None,
            hover_preview_rings: Arc::new(Mutex::new(None)),
            dragging_layer_idx: None,
            dragging_layer_moved: false,
            timeline_zoom: 1.0,
            timeline_scroll_s: 0.0,
            timeline_drag_layer_idx: None,
            expanded_layers: HashSet::new(),
            cached_tile_mb,
            last_cache_check: Instant::now(),
            prefetch_running: Arc::new(AtomicBool::new(false)),
            prefetch_cancel: Arc::new(AtomicBool::new(false)),
            prefetch_progress: Arc::new(Mutex::new((0, 0))),
            prefetch_status: Arc::new(Mutex::new(None)),
            presets_dir,
            style_presets,
            selected_preset_idx: 0,
            new_preset_name: String::new(),
            last_disk_mtime: None,
            last_mtime_check: Instant::now(),
        }
    }

    pub fn active_scene(&self) -> &Scene {
        let idx = self.active_scene_idx.min(self.project.scenes.len().saturating_sub(1));
        &self.project.scenes[idx]
    }

    pub fn active_scene_mut(&mut self) -> &mut Scene {
        let idx = self.active_scene_idx.min(self.project.scenes.len().saturating_sub(1));
        &mut self.project.scenes[idx]
    }

    pub fn active_scene_start_s(&self) -> f64 {
        let idx = self.active_scene_idx.min(self.project.scenes.len().saturating_sub(1));
        self.project.scenes[..idx]
            .iter()
            .map(|s| s.duration_s.max(0.0))
            .sum()
    }

    pub fn current_camera(&self) -> CameraState {
        if let Some(ov) = self.camera_override {
            ov
        } else {
            evaluate_scene_camera(self.active_scene(), self.playhead_s)
        }
    }

    pub fn record_snapshot(&mut self, prev: Project) {
        let next = self.project.clone();
        self.history.push(prev, next);
    }

    pub fn can_undo(&self) -> bool {
        can_undo_unified(self.tool, &self.draft_nodes, &self.history)
    }

    pub fn can_redo(&self) -> bool {
        can_redo_unified(self.tool, &self.draft_redo_nodes, &self.history)
    }

    pub fn clear_draft(&mut self) {
        self.draft_nodes.clear();
        self.draft_redo_nodes.clear();
        self.pen_dragging_node = None;
        self.pen_drag_target = None;
        self.pen_press_pos = None;
    }

    pub fn perform_undo(&mut self) {
        if self.tool == DrawTool::Pen && !self.draft_nodes.is_empty() {
            self.pen_dragging_node = None;
            self.pen_drag_target = None;
            self.pen_press_pos = None;
        }
        perform_undo_unified(
            self.tool,
            &mut self.draft_nodes,
            &mut self.draft_redo_nodes,
            &mut self.history,
            &mut self.project,
            &mut self.status_msg,
        );
    }

    pub fn perform_redo(&mut self) {
        if self.tool == DrawTool::Pen && !self.draft_redo_nodes.is_empty() {
            self.pen_dragging_node = None;
            self.pen_drag_target = None;
            self.pen_press_pos = None;
        }
        perform_redo_unified(
            self.tool,
            &mut self.draft_nodes,
            &mut self.draft_redo_nodes,
            &mut self.history,
            &mut self.project,
            &mut self.status_msg,
        );
    }

    pub fn select_layer(&mut self, idx: usize) {
        if self.selected_layer_idx != Some(idx) {
            self.active_vertex_idx = None;
            self.dragging_vertex = None;
        }
        self.selected_layer_idx = Some(idx);
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
    }

    pub fn clear_cam_kf_interaction(&mut self) {
        self.kf_drag_initial_ts.clear();
        self.kf_drag_anchor_t = None;
        self.kf_drag_undo_snapshot = None;
        self.kf_marquee_start = None;
        self.kf_marquee_additive = false;
        self.kf_marquee_base_sel.clear();
    }

    pub fn select_audio(&mut self, idx: usize) {
        self.selected_audio_idx = Some(idx);
        self.selected_layer_idx = None;
        self.selected_subtitle_idx = None;
        self.selected_cam_kfs.clear();
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
    }

    pub fn select_subtitle(&mut self, idx: usize) {
        self.selected_subtitle_idx = Some(idx);
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_cam_kfs.clear();
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
    }

    pub fn add_subtitle_cue(&mut self) {
        let prev = self.project.clone();
        let scene_start = self.active_scene_start_s();
        let dur = self.active_scene().duration_s.max(0.5);
        let local_start = self.playhead_s.clamp(0.0, (dur - 0.1).max(0.0));
        let local_end = (local_start + 3.0).min(dur.max(local_start + 0.1));
        self.project.subtitles.push(SubtitleCue::new(
            scene_start + local_start,
            scene_start + local_end,
            "New caption",
        ));
        let new_idx = self.project.subtitles.len() - 1;
        self.select_subtitle(new_idx);
        self.record_snapshot(prev);
        self.status_msg = format!("Added subtitle at {local_start:.2}s");
    }

    pub fn import_srt_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SRT Subtitles", &["srt"])
            .pick_file()
        {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    let cues = parse_srt(&content);
                    if cues.is_empty() {
                        self.status_msg = "No valid cues found in .srt file".into();
                        return;
                    }
                    let count = cues.len();
                    let prev = self.project.clone();
                    self.project.subtitles = cues;
                    self.select_subtitle(0);
                    self.record_snapshot(prev);
                    self.status_msg = format!("Imported {count} subtitle cue(s)");
                }
                Err(e) => {
                    self.status_msg = format!("SRT import failed: {e}");
                }
            }
        }
    }

    pub fn select_camera(&mut self) {
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
    }

    pub fn select_camera_kf(&mut self, idx: usize) {
        self.selected_cam_kfs.clear();
        self.selected_cam_kfs.insert(idx);
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
    }

    pub fn toggle_camera_kf(&mut self, idx: usize) {
        if !self.selected_cam_kfs.remove(&idx) {
            self.selected_cam_kfs.insert(idx);
        }
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
    }

    pub fn select_all_camera_kfs(&mut self) {
        let len = self.active_scene().camera_keyframes.len();
        self.selected_cam_kfs = (0..len).collect();
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
        if len > 0 {
            self.status_msg = format!("Selected all {len} keyframe(s)");
        }
    }

    pub fn delete_selected_camera_kfs(&mut self) {
        if self.selected_cam_kfs.is_empty() {
            return;
        }
        let prev = self.project.clone();
        let selected = self.selected_cam_kfs.clone();
        let removed = delete_camera_kfs_batch(
            &mut self.active_scene_mut().camera_keyframes,
            &selected,
        );
        self.selected_cam_kfs.clear();
        self.clear_cam_kf_interaction();
        if removed > 0 {
            self.record_snapshot(prev);
            self.status_msg = format!("Deleted {removed} keyframe(s)");
        }
    }

    pub fn copy_selected_camera_kfs(&mut self) {
        if self.selected_cam_kfs.is_empty() {
            return;
        }
        let copied = copy_camera_kfs_sorted(
            &self.active_scene().camera_keyframes,
            &self.selected_cam_kfs,
        );
        let count = copied.len();
        if count > 0 {
            self.copied_cam_kfs = copied;
            self.status_msg = format!("Copied {count} keyframe(s)");
        }
    }

    pub fn paste_camera_kfs(&mut self) {
        if self.copied_cam_kfs.is_empty() {
            return;
        }
        let prev = self.project.clone();
        let playhead_s = self.playhead_s;
        let dur = self.active_scene().duration_s.max(0.5);
        let copied = self.copied_cam_kfs.clone();
        let pasted_indices = paste_camera_kfs_at(
            &mut self.active_scene_mut().camera_keyframes,
            &copied,
            playhead_s,
            dur,
        );
        let count = pasted_indices.len();
        if count > 0 {
            self.selected_cam_kfs = pasted_indices;
            self.selected_layer_idx = None;
            self.selected_audio_idx = None;
            self.selected_subtitle_idx = None;
            self.active_vertex_idx = None;
            self.dragging_vertex = None;
            self.camera_override = None;
            self.record_snapshot(prev);
            self.status_msg = format!("Pasted {count} keyframe(s)");
        }
    }

    pub fn generate_camera_orbit(&mut self, delta_deg: f64, duration_s: f64, target_pitch: f64) {
        let start_cam = self.current_camera();
        let start_t = self.playhead_s;
        let max_t = self.active_scene().duration_s.max(0.0);
        let generated = generate_orbit_keyframes(
            start_cam,
            start_t,
            duration_s,
            delta_deg,
            target_pitch,
            max_t,
        );
        let count = generated.len();
        if count == 0 {
            return;
        }
        let prev = self.project.clone();
        let inserted = insert_camera_kfs_batch(&mut self.active_scene_mut().camera_keyframes, generated);
        self.selected_cam_kfs = inserted;
        self.selected_layer_idx = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
        self.camera_override = None;
        self.auto_kf_camera_dirty = false;
        self.record_snapshot(prev);
        self.status_msg = format!("Generated {delta_deg:.0}° orbit ({count} keyframes)");
    }

    pub fn toggle_layer_expanded(&mut self, layer_id: &str) -> bool {
        toggle_layer_expanded_set(&mut self.expanded_layers, layer_id)
    }

    pub fn toggle_layer_3d_switch(&mut self, idx: usize) -> bool {
        let Some(layer) = self.active_scene().layers.get(idx) else {
            return false;
        };
        if layer.anchor().is_none() {
            return false;
        }
        let prev = self.project.clone();
        let changed = self
            .active_scene_mut()
            .layers
            .get_mut(idx)
            .map(toggle_layer_3d_orientation)
            .unwrap_or(false);
        if changed {
            self.record_snapshot(prev);
        }
        changed
    }

    pub fn toggle_layer_motion_blur(&mut self, idx: usize) -> bool {
        if idx >= self.active_scene().layers.len() {
            return false;
        }
        let prev = self.project.clone();
        if let Some(layer) = self.active_scene_mut().layers.get_mut(idx) {
            layer.motion_blur = !layer.motion_blur;
        }
        self.record_snapshot(prev);
        true
    }

    pub fn duplicate_selected_layer(&mut self) {
        let Some(idx) = self.selected_layer_idx else {
            return;
        };
        if idx >= self.active_scene().layers.len() {
            return;
        }
        let prev = self.project.clone();
        let mut cloned = self.active_scene().layers[idx].clone();
        cloned.id = Uuid::new_v4().to_string();
        cloned.name = format!("{} (copy)", cloned.name);
        let cloned_name = cloned.name.clone();
        let insert_idx = idx + 1;
        self.active_scene_mut().layers.insert(insert_idx, cloned);
        self.select_layer(insert_idx);
        self.record_snapshot(prev);
        self.status_msg = format!("Duplicated '{cloned_name}'");
    }

    pub fn create_layer_group(&mut self) {
        let prev = self.project.clone();
        let mut n = self.active_scene().groups.len() + 1;
        while self
            .active_scene()
            .groups
            .iter()
            .any(|g| g.name == format!("Group {n}"))
        {
            n += 1;
        }
        let group = LayerGroup::new(format!("Group {n}"));
        let gid = group.id.clone();
        let gname = group.name.clone();
        let sel_idx = self.selected_layer_idx;
        let scene = self.active_scene_mut();
        scene.groups.push(group);
        if let Some(idx) = sel_idx {
            if let Some(layer) = scene.layers.get_mut(idx) {
                layer.group_id = Some(gid);
            }
        }
        self.record_snapshot(prev);
        self.status_msg = format!("Created '{gname}'");
    }

    pub fn delete_layer_group(&mut self, group_id: &str) {
        let Some(pos) = self
            .active_scene()
            .groups
            .iter()
            .position(|g| g.id == group_id)
        else {
            return;
        };
        let prev = self.project.clone();
        let removed = self.active_scene_mut().groups.remove(pos);
        for layer in &mut self.active_scene_mut().layers {
            if layer.group_id.as_deref() == Some(group_id) {
                layer.group_id = None;
            }
        }
        self.record_snapshot(prev);
        self.status_msg = format!("Ungrouped '{}'", removed.name);
    }

    pub fn move_layer(&mut self, from_idx: usize, insert_before_idx: usize, new_group_id: Option<Option<String>>) {
        let prev = self.project.clone();
        let (moved, final_idx) = move_layer_to_slot(
            &mut self.active_scene_mut().layers,
            from_idx,
            insert_before_idx,
        );
        let mut group_changed = false;
        if let Some(gid_opt) = new_group_id {
            if let Some(layer) = self.active_scene_mut().layers.get_mut(final_idx) {
                if layer.group_id != gid_opt {
                    layer.group_id = gid_opt;
                    group_changed = true;
                }
            }
        }
        if moved || group_changed {
            if self.selected_layer_idx == Some(from_idx) {
                self.selected_layer_idx = Some(final_idx);
            } else if let Some(sel) = self.selected_layer_idx {
                if from_idx < sel && final_idx >= sel {
                    self.selected_layer_idx = Some(sel.saturating_sub(1));
                } else if from_idx > sel && final_idx <= sel {
                    self.selected_layer_idx = Some(sel + 1);
                }
            }
            self.record_snapshot(prev);
        }
    }

    pub fn project_asset_base_dir(&self) -> Option<&std::path::Path> {
        self.project_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .or(self.loaded_asset_base_dir.as_deref())
    }

    fn reset_editor_state_after_load(&mut self, status: String) {
        self.active_scene_idx = 0;
        self.selected_layer_idx = None;
        self.selected_cam_kfs.clear();
        self.clear_cam_kf_interaction();
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.subtitle_drag_undo_snapshot = None;
        self.globe_atmo_drag_undo_snapshot = None;
        self.terrain_drag_undo_snapshot = None;
        self.graticule_drag_undo_snapshot = None;
        self.camera_fx_drag_undo_snapshot = None;
        self.effect_drag_undo_snapshot = None;
        self.timeline_zoom = 1.0;
        self.timeline_scroll_s = 0.0;
        self.timeline_drag_layer_idx = None;
        self.expanded_layers.clear();
        self.playhead_s = 0.0;
        self.playing = false;
        self.audio.stop();
        self.camera_override = None;
        self.clear_draft();
        self.status_msg = status;
    }

    pub fn sync_export_paths_for_loaded_project(&mut self) {
        if !self.export.running {
            let mp4_name = suggested_export_filename(
                self.loaded_bundle_stem.as_deref(),
                &self.project.meta.title,
                "mp4",
                "terracraft_export",
            );
            self.export.output_path = sync_export_target_path(
                &self.export.output_path,
                self.export.last_mp4_dir.as_deref(),
                &mp4_name,
            );
            self.export.status.lock().unwrap().clear();
        }
        if !self.export.colab_running.load(Ordering::Relaxed) {
            let zip_name = suggested_export_filename(
                self.loaded_bundle_stem.as_deref(),
                &self.project.meta.title,
                "zip",
                "terracraft_bundle",
            );
            self.export.colab_output_path = sync_export_target_path(
                &self.export.colab_output_path,
                self.export.last_bundle_dir.as_deref(),
                &zip_name,
            );
            self.export.colab_status.lock().unwrap().clear();
            *self.export.colab_is_warning.lock().unwrap() = false;
            *self.export.colab_is_error.lock().unwrap() = false;
        }
    }

    pub fn close_project(&mut self) {
        self.playing = false;
        self.audio.stop();
        self.prefetch_cancel.store(true, Ordering::Relaxed);
        cleanup_zip_temp_dir(&mut self.loaded_zip_temp_dir);
        self.loaded_zip_source_path = None;
        self.loaded_asset_base_dir = None;
        self.loaded_bundle_stem = None;
        self.project = Project::blank_portrait("Untitled Map");
        self.project_path = None;
        self.last_disk_mtime = None;
        self.history = HistoryStack::new(40);
        self.active_scene_idx = 0;
        self.selected_layer_idx = None;
        self.selected_cam_kfs.clear();
        self.copied_cam_kfs.clear();
        self.clear_cam_kf_interaction();
        self.graph_drag_undo_snapshot = None;
        self.cam_kf_blend_drag_undo_snapshot = None;
        self.map_style_drag_undo_snapshot = None;
        self.post_fx_drag_undo_snapshot = None;
        self.globe_atmo_drag_undo_snapshot = None;
        self.terrain_drag_undo_snapshot = None;
        self.graticule_drag_undo_snapshot = None;
        self.camera_fx_drag_undo_snapshot = None;
        self.effect_drag_undo_snapshot = None;
        self.selected_audio_idx = None;
        self.selected_subtitle_idx = None;
        self.subtitle_drag_undo_snapshot = None;
        self.pending_autosave_recovery = None;
        self.playhead_s = 0.0;
        self.camera_override = None;
        self.auto_kf_camera_dirty = false;
        self.tool = DrawTool::Select;
        self.clear_draft();
        self.active_vertex_idx = None;
        self.dragging_vertex = None;
        self.pending_undo_snapshot = None;
        self.dragging_layer_idx = None;
        self.dragging_layer_moved = false;
        self.timeline_zoom = 1.0;
        self.timeline_scroll_s = 0.0;
        self.timeline_drag_layer_idx = None;
        self.expanded_layers.clear();
        self.preview_tex = None;
        self.export.open_dialog = false;
        if !self.export.running {
            *self.export.progress.lock().unwrap() = None;
            self.export.status.lock().unwrap().clear();
        }
        if !self.export.colab_running.load(Ordering::Relaxed) {
            self.export.colab_status.lock().unwrap().clear();
            *self.export.colab_is_warning.lock().unwrap() = false;
            *self.export.colab_is_error.lock().unwrap() = false;
        }
        *self.pending_boundary.lock().unwrap() = None;
        *self.boundary_status.lock().unwrap() = None;
        self.hover_preview_query = None;
        *self.hover_preview_rings.lock().unwrap() = None;
        self.has_open_project = false;
        self.status_msg = "Ready".into();
    }

    pub fn load_project_from_path(&mut self, orig_path: PathBuf, source_path: &std::path::Path, status: String) {
        match load_project(source_path) {
            Ok(p) => {
                cleanup_zip_temp_dir(&mut self.loaded_zip_temp_dir);
                self.loaded_zip_source_path = None;
                self.loaded_asset_base_dir = None;
                self.loaded_bundle_stem = None;
                self.project = p;
                self.has_open_project = true;
                self.project_path = Some(orig_path.clone());
                self.last_disk_mtime = std::fs::metadata(&orig_path)
                    .and_then(|m| m.modified())
                    .ok();
                self.last_mtime_check = Instant::now();
                self.reset_editor_state_after_load(status);
                self.sync_export_paths_for_loaded_project();
            }
            Err(e) => self.status_msg = format!("Open failed: {e}"),
        }
    }

    pub fn load_project_from_zip(&mut self, zip_path: &std::path::Path) {
        let session_dir = std::env::temp_dir()
            .join("terracraft_zip_sessions")
            .join(Uuid::new_v4().to_string());
        let cache_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("cache");
        let extracted = match extract_project_bundle_zip(zip_path, &session_dir, Some(&cache_dir)) {
            Ok(res) => res,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&session_dir);
                self.status_msg = format!("Open zip failed: {e}");
                return;
            }
        };
        match load_project(&extracted.project_json_path) {
            Ok(p) => {
                cleanup_zip_temp_dir(&mut self.loaded_zip_temp_dir);
                self.project = p;
                self.has_open_project = true;
                self.project_path = None;
                self.last_disk_mtime = None;
                self.last_mtime_check = Instant::now();
                self.loaded_zip_temp_dir = Some(session_dir);
                self.loaded_zip_source_path = Some(zip_path.to_path_buf());
                self.loaded_asset_base_dir = Some(extracted.base_dir);
                let raw_stem = zip_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("project");
                self.loaded_bundle_stem = Some(sanitize_filename_stem(raw_stem));
                if extracted.tiles_copied > 0 {
                    self.cached_tile_mb = self.tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
                    self.last_cache_check = Instant::now();
                }
                let zip_name = zip_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("bundle.zip");
                let status = if extracted.flags_copied > 0 || extracted.tiles_copied > 0 {
                    format!(
                        "Opened {zip_name} ({} flags, {} tiles synced)",
                        extracted.flags_copied, extracted.tiles_copied
                    )
                } else {
                    format!("Opened {zip_name}")
                };
                self.reset_editor_state_after_load(status);
                self.sync_export_paths_for_loaded_project();
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&session_dir);
                self.status_msg = format!("Open failed: {e}");
            }
        }
    }

    pub fn open_project_path(&mut self, path: PathBuf) {
        if is_zip_path(&path) {
            self.load_project_from_zip(&path);
        } else if let Some(autosave_path) = detect_newer_autosave(&path) {
            self.pending_autosave_recovery = Some((path, autosave_path));
            self.status_msg = "Newer auto-save found".into();
        } else {
            let status = format!("Opened {}", path.display());
            self.load_project_from_path(path.clone(), &path, status);
        }
    }

    pub fn add_camera_keyframe(&mut self) {
        let prev = self.project.clone();
        let cam = self.current_camera();
        let t = self.playhead_s;
        let scene = self.active_scene_mut();
        let preserved = upsert_camera_keyframe(&mut scene.camera_keyframes, t, cam);
        let kf_len = scene.camera_keyframes.len();
        self.selected_cam_kfs.retain(|&idx| idx < kf_len);
        self.camera_override = None;
        self.auto_kf_camera_dirty = false;
        self.record_snapshot(prev);
        self.status_msg = if preserved {
            format!("Updated keyframe at {:.2}s", t)
        } else {
            format!("Added keyframe at {:.2}s", t)
        };
    }

    /// Record a `LayerKeyframe` at the current playhead for `idx` without adding a new undo snapshot
    /// (called on release of an anchored layer drag, which already pushed 1 undo snapshot).
    pub fn auto_record_layer_keyframe(&mut self, idx: usize) {
        let t = self.playhead_s;
        let updated = {
            let scene = self.active_scene_mut();
            let Some(layer) = scene.layers.get_mut(idx) else {
                return;
            };
            let Some(anchor) = layer.anchor().copied() else {
                return;
            };
            upsert_layer_keyframe_at(layer, t, anchor.lon, anchor.lat, anchor.height);
            layer.name.clone()
        };
        self.status_msg = format!("Auto-keyframed '{updated}' at {t:.2}s");
    }

    pub fn trigger_search(&mut self) {
        let query = self.search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let client = self.search_client.clone();
        let out = self.search_results.clone();
        let busy = self.search_busy.clone();
        busy.store(true, Ordering::Relaxed);
        self.status_msg = format!("Searching '{query}'...");
        self.rt.spawn(async move {
            if let Ok(res) = client.search(&query).await {
                *out.lock().unwrap() = res;
            }
            busy.store(false, Ordering::Relaxed);
        });
    }

    pub fn trigger_load_historical_era(&mut self) {
        if self.historical_busy.load(Ordering::Relaxed) {
            return;
        }
        let idx = self
            .selected_era_idx
            .min(HISTORICAL_ERAS.len().saturating_sub(1));
        let era = HISTORICAL_ERAS[idx];
        let client = self.historical_client.clone();
        let entities_slot = self.historical_entities.clone();
        let label_slot = self.historical_loaded_label.clone();
        let status_slot = self.historical_status.clone();
        let busy = self.historical_busy.clone();
        busy.store(true, Ordering::Relaxed);
        self.status_msg = format!("Loading {} borders...", era.label);
        self.rt.spawn(async move {
            match client.load_era(&era).await {
                Ok(entities) => {
                    let count = entities.len();
                    *entities_slot.lock().unwrap() = entities;
                    *label_slot.lock().unwrap() = Some(era.label.to_string());
                    *status_slot.lock().unwrap() =
                        Some(format!("Loaded {count} historical borders ({})", era.label));
                }
                Err(e) => {
                    *status_slot.lock().unwrap() = Some(e);
                }
            }
            busy.store(false, Ordering::Relaxed);
        });
    }

    pub fn apply_selected_style_preset(&mut self) {
        let Some(preset) = self.style_presets.get(self.selected_preset_idx).cloned() else {
            return;
        };
        let prev = self.project.clone();
        preset.apply_to(&mut self.project);
        self.map_style_drag_undo_snapshot = None;
        self.post_fx_drag_undo_snapshot = None;
        self.record_snapshot(prev);
        self.status_msg = format!("Applied preset '{}'", preset.name);
    }

    pub fn save_current_style_preset(&mut self) {
        let name = self.new_preset_name.trim().to_string();
        if name.is_empty() {
            self.status_msg = "Enter a preset name first".into();
            return;
        }
        let preset = StylePreset::from_project(&name, &self.project);
        match save_preset_to_dir(&self.presets_dir, &preset) {
            Ok(_) => {
                self.style_presets = load_presets_from_dir(&self.presets_dir);
                if let Some(pos) = self.style_presets.iter().position(|p| p.name == preset.name) {
                    self.selected_preset_idx = pos;
                }
                self.new_preset_name.clear();
                self.status_msg = format!("Saved preset '{}'", preset.name);
            }
            Err(e) => {
                self.status_msg = format!("Preset save failed: {e}");
            }
        }
    }

    pub fn start_corridor_prefetch(&mut self) {
        if self.prefetch_running.load(Ordering::Relaxed) {
            return;
        }
        let basemap = basemap_by_id(&self.project.settings.basemap_id);
        let w = self.project.meta.width.max(2);
        let h = self.project.meta.height.max(2);
        let unique = collect_corridor_tiles(
            self.active_scene(),
            w,
            h,
            basemap.max_zoom,
            self.project.settings.projection,
        );
        let terrain_enabled = self.project.settings.terrain.enabled;
        let dem_unique: Vec<TileCoord> = if terrain_enabled {
            let mut set: HashSet<TileCoord> = HashSet::new();
            for coord in dem_tiles_for_visual_coords(&unique) {
                set.insert(coord);
                for parent in parent_tiles(coord, 1) {
                    set.insert(parent);
                }
            }
            let mut v: Vec<TileCoord> = set.into_iter().collect();
            v.sort_by_key(|c| (c.z, c.y, c.x));
            v
        } else {
            Vec::new()
        };
        let visual_total = unique.len() as u64;
        let total = visual_total + dem_unique.len() as u64;
        if total == 0 {
            self.status_msg = "No corridor tiles to cache".into();
            return;
        }

        let tiles = self.tiles.clone();
        let running = self.prefetch_running.clone();
        let cancel = self.prefetch_cancel.clone();
        let progress = self.prefetch_progress.clone();
        let status = self.prefetch_status.clone();

        cancel.store(false, Ordering::Relaxed);
        running.store(true, Ordering::Relaxed);
        *progress.lock().unwrap() = (0, total);
        self.status_msg = format!("Pre-caching 0 / {total} tiles...");

        self.rt.spawn(async move {
            let mut missing = tiles
                .ensure_tiles_concurrent(
                    basemap,
                    &unique,
                    Duration::from_secs(6),
                    DEFAULT_FETCH_PARALLELISM,
                    Some(&cancel),
                    |done, _tot| {
                        *progress.lock().unwrap() = (done as u64, total);
                    },
                )
                .await;
            if !dem_unique.is_empty() && !cancel.load(Ordering::Relaxed) {
                let dem_missing = tiles
                    .ensure_tiles_concurrent(
                        &TERRARIUM_ELEVATION,
                        &dem_unique,
                        Duration::from_secs(6),
                        DEFAULT_FETCH_PARALLELISM,
                        Some(&cancel),
                        |done, _tot| {
                            *progress.lock().unwrap() = (visual_total + done as u64, total);
                        },
                    )
                    .await;
                missing.extend(dem_missing);
            }
            let (done, _) = *progress.lock().unwrap();
            let msg = if cancel.load(Ordering::Relaxed) {
                format!("Tile pre-cache cancelled ({done}/{total} tiles)")
            } else if missing.is_empty() {
                format!("Cached {total} corridor tiles")
            } else {
                format!(
                    "Cached {}/{total} tiles ({} unavailable)",
                    total.saturating_sub(missing.len() as u64),
                    missing.len()
                )
            };
            *status.lock().unwrap() = Some(msg);
            running.store(false, Ordering::Relaxed);
        });
    }

    pub fn cancel_corridor_prefetch(&mut self) {
        if self.prefetch_running.load(Ordering::Relaxed) {
            self.prefetch_cancel.store(true, Ordering::Relaxed);
            self.status_msg = "Cancelling tile pre-cache...".into();
        }
    }

    pub fn set_hover_preview(&mut self, query: Option<String>) {
        if self.hover_preview_query == query {
            return;
        }
        self.hover_preview_query = query.clone();
        let Some(q) = query else {
            *self.hover_preview_rings.lock().unwrap() = None;
            return;
        };
        let cache_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("cache")
            .join("geo");
        let slot = self.hover_preview_rings.clone();
        let q_clone = q.clone();
        // Fast non-blocking background lookup against local Natural Earth / disk cache
        self.rt.spawn(async move {
            if let Some(feat) = tc_geo::search::lookup_local_boundary_sync(&q_clone, &cache_dir) {
                let valid = match &feat.geometry {
                    GeoGeometry::Polygon(r) => !r.is_empty(),
                    GeoGeometry::LineString(pts) => pts.len() >= 2,
                    GeoGeometry::Point(_) => false,
                };
                if valid {
                    *slot.lock().unwrap() = Some((q_clone, feat.geometry));
                    return;
                }
            }
            *slot.lock().unwrap() = None;
        });
    }

    pub fn add_context_keyframe(&mut self) {
        match resolve_k_shortcut_target(self.active_scene(), self.selected_layer_idx) {
            KeyframeShortcutTarget::Layer => self.add_layer_keyframe(),
            KeyframeShortcutTarget::Camera => self.add_camera_keyframe(),
        }
    }

    pub fn add_layer_keyframe(&mut self) {
        let Some(idx) = self.selected_layer_idx else {
            self.status_msg = "Select a layer first to add a keyframe".into();
            return;
        };
        let t = self.playhead_s;
        let prev = self.project.clone();
        let added = {
            let scene = self.active_scene_mut();
            let Some(layer) = scene.layers.get_mut(idx) else {
                return;
            };
            let Some(anchor) = layer.anchor().copied() else {
                self.status_msg = "Layer keyframes apply to Pin, Text, or Image layers".into();
                return;
            };
            let current = evaluate_layer_keyframe(&layer.keyframes, t).unwrap_or(LayerKeyframe {
                t,
                lon: anchor.lon,
                lat: anchor.lat,
                height: anchor.height,
                scale: 1.0,
                opacity: 1.0,
            });
            layer.keyframes.retain(|k| (k.t - t).abs() > 0.03);
            layer.keyframes.push(LayerKeyframe { t, ..current });
            layer
                .keyframes
                .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            layer.name.clone()
        };
        self.record_snapshot(prev);
        self.status_msg = format!("Added keyframe for '{added}' at {t:.2}s");
    }

    pub fn trigger_highlight_boundary(&mut self, name: String) {
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            self.status_msg = "Type a country/island/sea name first".into();
            return;
        }
        let client = self.search_client.clone();
        let pending = self.pending_boundary.clone();
        let bstatus = self.boundary_status.clone();
        self.status_msg = format!("Fetching border for '{trimmed}'...");
        self.rt.spawn(async move {
            match client.fetch_boundary_geojson(&trimmed).await {
                Ok(Some(feat)) => {
                    let valid = match &feat.geometry {
                        GeoGeometry::Polygon(r) => !r.is_empty(),
                        GeoGeometry::LineString(pts) => pts.len() >= 2,
                        GeoGeometry::Point(_) => false,
                    };
                    if valid {
                        let is_water = tc_geo::search::is_water_query(&trimmed)
                            || feat
                                .name
                                .as_deref()
                                .map(tc_geo::search::is_water_query)
                                .unwrap_or(false);
                        *pending.lock().unwrap() =
                            Some((feat.name.unwrap_or(trimmed), feat.geometry, is_water));
                    } else {
                        *bstatus.lock().unwrap() = Some(format!("No border polygon for '{trimmed}'"));
                    }
                }
                Ok(None) => {
                    *bstatus.lock().unwrap() = Some(format!("Border not found for '{trimmed}'"));
                }
                Err(e) => {
                    *bstatus.lock().unwrap() = Some(format!("Border fetch error: {e}"));
                }
            }
        });
    }

    pub fn import_geo_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Geographic", &["geojson", "json", "kml", "gpx", "csv"])
            .pick_file()
        {
            match import_geo_file(&path) {
                Ok(res) => {
                    let prev = self.project.clone();
                    let dur = self.active_scene().duration_s;
                    let count = res.features.len();
                    let warnings = res.warnings.len();
                    for feat in res.features {
                        let name = feat.name.unwrap_or_else(|| "Imported".into());
                        let layer = match feat.geometry {
                            GeoGeometry::Polygon(rings) => Layer::new(
                                name,
                                dur,
                                LayerKind::Polygon {
                                    rings,
                                    style: PolygonStyle::default(),
                                    draw_on_s: Some((0.0, dur.min(3.0))),
                                    bezier_nodes: Vec::new(),
                                },
                            ),
                            GeoGeometry::LineString(points) => Layer::new(
                                name,
                                dur,
                                LayerKind::Route {
                                    points,
                                    style: RouteStyle::default(),
                                    draw_on_s: Some((0.0, dur.min(3.0))),
                                    curved_arc: false,
                                    bezier_nodes: Vec::new(),
                                },
                            ),
                            GeoGeometry::Point(pt) => Layer::new(
                                name.clone(),
                                dur,
                                LayerKind::Pin {
                                    label: name,
                                    anchor: Anchor {
                                        lon: pt[0],
                                        lat: pt[1],
                                        height: 0.0,
                                        orientation: OrientationMode::Billboard,
                                        ref_zoom: Some(self.current_camera().zoom),
                                        scale_with_zoom: false,
                                        show_shadow: false,
                                        show_stem: false,
                                    },
                                    color: [125, 225, 255, 255],
                                    radius_px: 10.0,
                                    marker_style: tc_core::project::PinMarkerStyle::Dot,
                                    pulse_enabled: false,
                                    pulse_period_s: tc_core::project::default_pulse_period_s(),
                                    pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                                    pulse_rings: tc_core::project::default_pulse_rings(),
                                },
                            ),
                        };
                        self.active_scene_mut().layers.push(layer);
                    }
                    self.record_snapshot(prev);
                    self.status_msg = format!("Imported {count} features ({warnings} warnings)");
                }
                Err(e) => self.status_msg = format!("Import failed: {e}"),
            }
        }
    }

    pub fn save_project(&mut self, force_dialog: bool) {
        let target = if should_prompt_save_as(force_dialog, self.project_path.as_deref()) {
            let suggested = suggested_project_save_filename(self.loaded_bundle_stem.as_deref());
            rfd::FileDialog::new()
                .add_filter("TerraCraft Project", &["terracraft.json", "json"])
                .set_file_name(suggested)
                .save_file()
        } else {
            self.project_path.clone()
        };
        if let Some(path) = target {
            match save_project_atomic(&path, &self.project) {
                Ok(_) => {
                    self.project_path = Some(path.clone());
                    self.last_disk_mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                    self.last_mtime_check = Instant::now();
                    self.status_msg = format!("Saved {}", path.display());
                }
                Err(e) => self.status_msg = format!("Save failed: {e}"),
            }
        }
    }

    pub fn open_project(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("TerraCraft Project / Bundle", &["zip", "terracraft.json", "json"])
            .pick_file()
        {
            self.open_project_path(path);
        }
    }

    pub fn start_export(&mut self) {
        if self.export.running || self.export.output_path.trim().is_empty() {
            return;
        }
        let project = self.project.clone();
        let tiles = self.tiles.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = self.export.progress.clone();
        let status = self.export.status.clone();
        let asset_base_dir = self.project_asset_base_dir().map(PathBuf::from);
        let settings = ExportSettings {
            output_path: PathBuf::from(self.export.output_path.trim()),
            crf: self.export.crf,
            preset: "medium".into(),
            wait_for_tiles_timeout: Duration::from_secs(6),
            fetch_online_tiles: true,
            asset_base_dir,
        };
        self.export.cancel = cancel.clone();
        self.export.running = true;
        *status.lock().unwrap() = "Exporting...".into();

        self.rt.spawn(async move {
            let res = export_project_mp4(&project, &tiles, &settings, cancel, |p| {
                *progress.lock().unwrap() = Some(p);
            })
            .await;
            match res {
                Ok(_) => *status.lock().unwrap() = "Done!".into(),
                Err(e) => *status.lock().unwrap() = format!("Stopped: {e}"),
            }
        });
    }

    pub fn start_colab_bundle_export(&mut self) {
        if self.export.colab_running.load(Ordering::Relaxed)
            || self.export.colab_output_path.trim().is_empty()
        {
            return;
        }
        let dest_path = PathBuf::from(self.export.colab_output_path.trim());
        if self
            .loaded_zip_source_path
            .as_deref()
            .is_some_and(|src| paths_refer_to_same_file(src, &dest_path))
        {
            *self.export.colab_is_warning.lock().unwrap() = false;
            *self.export.colab_is_error.lock().unwrap() = true;
            *self.export.colab_status.lock().unwrap() = SOURCE_ZIP_OVERWRITE_ERR.to_string();
            return;
        }
        let base_dir = self.project_asset_base_dir().map(PathBuf::from);
        let project = match base_dir.as_deref() {
            Some(dir) => resolve_project_assets(&self.project, dir),
            None => self.project.clone(),
        };
        let cache_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("cache");
        let opts = ColabBundleOptions {
            output_zip: dest_path,
            include_cached_tiles: self.export.colab_include_tiles,
            cache_dir,
        };
        let running = self.export.colab_running.clone();
        let status = self.export.colab_status.clone();
        let is_warning = self.export.colab_is_warning.clone();
        let is_error = self.export.colab_is_error.clone();

        running.store(true, Ordering::Relaxed);
        *status.lock().unwrap() = "Bundling archive...".into();
        *is_warning.lock().unwrap() = false;
        *is_error.lock().unwrap() = false;

        std::thread::spawn(move || {
            match export_colab_bundle(&project, &opts) {
                Ok(report) => {
                    let mb = report.zip_bytes as f64 / (1024.0 * 1024.0);
                    let mut msg = format!("Bundled {} assets, {:.1} MB", report.assets_bundled, mb);
                    if report.tiles_bundled > 0 {
                        msg.push_str(&format!(", {} tiles", report.tiles_bundled));
                    }
                    msg.push_str(&format!(" -> {}", report.output_zip.to_string_lossy()));
                    if !report.missing_assets.is_empty() {
                        let sample: Vec<&str> = report
                            .missing_assets
                            .iter()
                            .take(3)
                            .map(|s| s.as_str())
                            .collect();
                        let extra = if report.missing_assets.len() > 3 {
                            format!(" (+{} more)", report.missing_assets.len() - 3)
                        } else {
                            String::new()
                        };
                        msg.push_str(&format!(
                            "\nWarning: {} missing asset(s): {}{}",
                            report.missing_assets.len(),
                            sample.join(", "),
                            extra
                        ));
                        *is_warning.lock().unwrap() = true;
                    }
                    *status.lock().unwrap() = msg;
                }
                Err(e) => {
                    *is_error.lock().unwrap() = true;
                    *status.lock().unwrap() = format!("Bundle failed: {e}");
                }
            }
            running.store(false, Ordering::Relaxed);
        });
    }

    pub fn finish_draft_shape(&mut self) {
        let min_pts = self.pen_kind.min_points();
        if self.draft_nodes.len() < min_pts {
            let label = match self.pen_kind {
                PenKind::Polygon => "polygon",
                PenKind::Route => "route",
            };
            self.status_msg = format!("Need at least {min_pts} points for a {label}");
            return;
        }
        let prev = self.project.clone();
        let dur = self.active_scene().duration_s;
        let nodes = std::mem::take(&mut self.draft_nodes);
        let layer = match self.pen_kind {
            PenKind::Polygon => {
                let rings = vec![sample_bezier_path(&nodes, true, DEFAULT_BEZIER_SEGMENTS)];
                Layer::new(
                    "Custom Polygon",
                    dur,
                    LayerKind::Polygon {
                        rings,
                        style: PolygonStyle::default(),
                        draw_on_s: None,
                        bezier_nodes: nodes,
                    },
                )
            }
            PenKind::Route => {
                let points = sample_bezier_path(&nodes, false, DEFAULT_BEZIER_SEGMENTS);
                Layer::new(
                    "Custom Route",
                    dur,
                    LayerKind::Route {
                        points,
                        style: RouteStyle::default(),
                        draw_on_s: Some((0.0, dur.min(3.0))),
                        curved_arc: false,
                        bezier_nodes: nodes,
                    },
                )
            }
        };
        let label = layer.name.clone();
        self.active_scene_mut().layers.push(layer);
        let new_idx = self.active_scene().layers.len() - 1;
        self.select_layer(new_idx);
        self.tool = DrawTool::Select;
        self.draft_redo_nodes.clear();
        self.pen_dragging_node = None;
        self.pen_drag_target = None;
        self.pen_press_pos = None;
        self.record_snapshot(prev);
        self.status_msg = format!("Added {label}");
    }
}

impl Drop for TerraCraftApp {
    fn drop(&mut self) {
        cleanup_zip_temp_dir(&mut self.loaded_zip_temp_dir);
    }
}

impl eframe::App for TerraCraftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;

        // Accept dragged-and-dropped .zip / .terracraft.json / .json project files
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty()
            && !self.export.running
            && !self.export.colab_running.load(Ordering::Relaxed)
            && self.pending_autosave_recovery.is_none()
        {
            if let Some(path) = dropped.into_iter().find(|p| is_supported_project_drop_path(p)) {
                self.open_project_path(path);
            } else {
                self.status_msg =
                    "Unsupported dropped file (use .zip, .terracraft.json, or .json)".into();
            }
        }

        // Absorb completed async boundary fetches
        let boundary = if self.has_open_project {
            self.pending_boundary.lock().unwrap().take()
        } else {
            None
        };
        if let Some((name, geom, is_water)) = boundary {
            let kind_opt = match geom {
                GeoGeometry::Polygon(rings) => {
                    let style = if is_water {
                        PolygonStyle {
                            fill: [56, 152, 236, 95],
                            stroke: [96, 192, 255, 255],
                            ..PolygonStyle::default()
                        }
                    } else {
                        PolygonStyle::default()
                    };
                    Some(LayerKind::Polygon {
                        rings,
                        style,
                        draw_on_s: None,
                        bezier_nodes: Vec::new(),
                    })
                }
                GeoGeometry::LineString(points) => Some(LayerKind::Route {
                    points,
                    style: RouteStyle {
                        color: [72, 180, 255, 255],
                        width: 4.0,
                        arrow_head: false,
                        ..RouteStyle::default()
                    },
                    draw_on_s: None,
                    curved_arc: false,
                    bezier_nodes: Vec::new(),
                }),
                GeoGeometry::Point(_) => None,
            };
            if let Some(kind) = kind_opt {
                let prev = self.project.clone();
                let dur = self.active_scene().duration_s;
                self.active_scene_mut()
                    .layers
                    .push(Layer::new(name.clone(), dur, kind));
                self.record_snapshot(prev);
                self.status_msg = format!("Highlighted '{name}'");
            }
        }
        if let Some(msg) = self.boundary_status.lock().unwrap().take() {
            self.status_msg = msg;
        }
        if let Some(msg) = self.historical_status.lock().unwrap().take() {
            self.status_msg = msg;
        }
        if self.historical_busy.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(msg) = self.prefetch_status.lock().unwrap().take() {
            self.status_msg = msg;
            self.cached_tile_mb = self.tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
            self.last_cache_check = now;
        }
        if self.prefetch_running.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Check export completion status
        if self.export.running {
            let st = self.export.status.lock().unwrap().clone();
            if st == "Done!" || st.starts_with("Stopped:") {
                self.export.running = false;
                self.status_msg = st;
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.export.colab_running.load(Ordering::Relaxed) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Periodic auto-save every 60s
        if self.has_open_project {
            if let Some(ref p) = self.project_path {
                if now.duration_since(self.last_autosave) >= Duration::from_secs(60) {
                    let _ = write_autosave(p, &self.project);
                    self.last_autosave = now;
                }
            }
        }
        // Refresh cached tile folder size every 4 seconds (avoid per-frame disk walk)
        if self.has_open_project && now.duration_since(self.last_cache_check) >= Duration::from_secs(4) {
            self.cached_tile_mb = self.tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
            self.last_cache_check = now;
        }
        // Poll for external .terracraft.json edits (e.g. from tc-mcp) every ~1.0s when idle
        if self.has_open_project {
            if let Some(ref p) = self.project_path {
                if !self.playing
                && self.dragging_layer_idx.is_none()
                && self.timeline_drag_layer_idx.is_none()
                && self.dragging_vertex.is_none()
                && self.pen_dragging_node.is_none()
                && self.pen_drag_target.is_none()
                && self.kf_drag_anchor_t.is_none()
                && self.kf_marquee_start.is_none()
                && self.graph_drag_undo_snapshot.is_none()
                && self.cam_kf_blend_drag_undo_snapshot.is_none()
                && self.subtitle_drag_undo_snapshot.is_none()
                && !self.export.running
            {
                if now.duration_since(self.last_mtime_check) >= Duration::from_secs(1) {
                    self.last_mtime_check = now;
                    if let Ok(mtime) = std::fs::metadata(p).and_then(|m| m.modified()) {
                        let is_newer = self
                            .last_disk_mtime
                            .map(|prev| mtime > prev)
                            .unwrap_or(true);
                        if is_newer {
                            if let Ok(reloaded) = load_project(p) {
                                self.project = reloaded;
                                self.last_disk_mtime = Some(mtime);
                                self.camera_override = None;
                                if !self.project.scenes.is_empty() {
                                    self.active_scene_idx =
                                        self.active_scene_idx.min(self.project.scenes.len() - 1);
                                } else {
                                    self.active_scene_idx = 0;
                                }
                                let layer_count = self
                                    .project
                                    .scenes
                                    .get(self.active_scene_idx)
                                    .map(|s| s.layers.len())
                                    .unwrap_or(0);
                                self.selected_layer_idx = if layer_count == 0 {
                                    None
                                } else {
                                    self.selected_layer_idx.map(|i| i.min(layer_count - 1))
                                };
                                let audio_count = self.project.audio_tracks.len();
                                self.selected_audio_idx = if audio_count == 0 {
                                    None
                                } else {
                                    self.selected_audio_idx.map(|i| i.min(audio_count - 1))
                                };
                                let subtitle_count = self.project.subtitles.len();
                                self.selected_subtitle_idx = if subtitle_count == 0 {
                                    None
                                } else {
                                    self.selected_subtitle_idx.map(|i| i.min(subtitle_count - 1))
                                };
                                let kf_count = self
                                    .project
                                    .scenes
                                    .get(self.active_scene_idx)
                                    .map(|s| s.camera_keyframes.len())
                                    .unwrap_or(0);
                                self.selected_cam_kfs.retain(|&i| i < kf_count);
                                self.status_msg = "Reloaded external changes".into();
                            }
                            // Silently ignore transient read/parse errors mid-write and retry next tick.
                        }
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(1000));
            }
        }
        }

        // Hotkeys
        if !ctx.wants_keyboard_input() {
            if !self.export.open_dialog
                && self.pending_autosave_recovery.is_none()
                && ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::O))
            {
                self.open_project();
            }
        }
        if !self.has_open_project {
            panels::draw_top_bar(self, ctx);
            panels::draw_autosave_recovery_modal(self, ctx);
            panels::draw_start_screen(self, ctx);
            return;
        }

        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.playing = !self.playing;
                if self.playing {
                    self.last_tick = Instant::now();
                    self.camera_override = None;
                    let base_dir = self.project_asset_base_dir().map(PathBuf::from);
                    self.audio.play_from(
                        &self.project.audio_tracks,
                        self.playhead_s,
                        base_dir.as_deref(),
                    );
                } else {
                    self.audio.stop();
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::K)) {
                self.add_context_keyframe();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::N)) {
                let mut cam = self.current_camera();
                cam.bearing = 0.0;
                cam.pitch = 0.0;
                self.camera_override = Some(cam);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::V)) {
                self.tool = DrawTool::Select;
                self.pen_dragging_node = None;
                self.pen_drag_target = None;
                self.pen_press_pos = None;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::P)) {
                self.tool = DrawTool::Pen;
                self.dragging_vertex = None;
                self.dragging_layer_idx = None;
                self.pending_undo_snapshot = None;
            }
            if self.tool == DrawTool::Pen
                && !self.export.open_dialog
                && self.pending_autosave_recovery.is_none()
            {
                if ctx.input(|i| i.key_pressed(egui::Key::Backspace)) && !self.draft_nodes.is_empty()
                {
                    self.perform_undo();
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.finish_draft_shape();
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.clear_draft();
                    self.tool = DrawTool::Select;
                    self.status_msg = "Cancelled draft".into();
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
                self.save_project(false);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Z)) {
                self.perform_undo();
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Y)) {
                self.perform_redo();
            }
            if !self.export.open_dialog && self.pending_autosave_recovery.is_none() {
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::A)) {
                    self.select_all_camera_kfs();
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::D))
                    && self.selected_layer_idx.is_some()
                {
                    self.duplicate_selected_layer();
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::C))
                    && !self.selected_cam_kfs.is_empty()
                {
                    self.copy_selected_camera_kfs();
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::V))
                    && !self.copied_cam_kfs.is_empty()
                {
                    self.paste_camera_kfs();
                }
                if ctx.input(|i| i.key_pressed(egui::Key::Delete))
                    && !self.selected_cam_kfs.is_empty()
                {
                    self.delete_selected_camera_kfs();
                }
            }
        }

        // Advance playback clock (clamp dt so idle pauses / spikes never jump across transitions)
        let mut playback_keep_running = false;
        if self.playing {
            let dur = self.active_scene().duration_s.max(0.1);
            self.playhead_s += dt.clamp(0.0, 0.1);
            if self.playhead_s >= dur {
                self.playhead_s = 0.0;
                self.playing = false;
                self.audio.stop();
            } else {
                playback_keep_running = true;
            }
        }

        panels::draw_top_bar(self, ctx);
        panels::draw_tool_bar(self, ctx);
        panels::draw_right_dock(self, ctx);
        crate::timeline::draw_bottom_timeline(self, ctx);
        panels::draw_export_modal(self, ctx);
        panels::draw_autosave_recovery_modal(self, ctx);

        // Central interactive map viewport (ALWAYS centered for both 9:16 and 16:9)
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(theme::SURROUND_FILL))
            .show(ctx, |ui| {
            let full = ui.max_rect().shrink(8.0);
            let aspect = self.project.meta.width as f32 / self.project.meta.height.max(1) as f32;
            let mut vh = full.height().max(120.0);
            let mut vw = vh * aspect;
            if vw > full.width() {
                vw = full.width().max(120.0);
                vh = vw / aspect;
            }
            let rect = egui::Rect::from_center_size(full.center(), egui::vec2(vw, vh));
            let response = ui.interact(
                rect,
                ui.make_persistent_id("map_viewport_canvas"),
                egui::Sense::click_and_drag(),
            );

            let mut cam = self.current_camera();
            if self.playing || !self.auto_keyframe {
                self.auto_kf_camera_dirty = false;
            }
            let (
                primary_down,
                primary_pressed,
                secondary_down,
                middle_down,
                alt_held,
                ctrl_held,
                pointer_pos,
                pointer_delta,
            ) = ui.input(|i| {
                (
                    i.pointer.primary_down(),
                    i.pointer.primary_pressed(),
                    i.pointer.secondary_down(),
                    i.pointer.middle_down(),
                    i.modifiers.alt,
                    i.modifiers.ctrl,
                    i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
                    i.pointer.delta(),
                )
            });
            if !primary_down {
                if let Some(released_idx) = self.dragging_layer_idx.take() {
                    if self.dragging_layer_moved && self.auto_keyframe && !self.playing {
                        self.auto_record_layer_keyframe(released_idx);
                    }
                    self.dragging_layer_moved = false;
                }
                self.dragging_vertex = None;
                self.pen_dragging_node = None;
                self.pen_drag_target = None;
                self.pen_press_pos = None;
                self.pending_undo_snapshot = None;
            }
            if !primary_down && !secondary_down && !middle_down && self.auto_kf_camera_dirty {
                if self.auto_keyframe && !self.playing {
                    self.add_camera_keyframe();
                } else {
                    self.auto_kf_camera_dirty = false;
                }
            }

            // Snapshot editable vertex geometry for the currently selected Route/Polygon layer.
            let editable_geom: Option<(usize, Vec<BezierNode>, bool)> = if !self.playing {
                self.selected_layer_idx.and_then(|idx| {
                    let scene_idx = self
                        .active_scene_idx
                        .min(self.project.scenes.len().saturating_sub(1));
                    let scene = &self.project.scenes[scene_idx];
                    let layer = scene.layers.get(idx)?;
                    if !scene.is_layer_effectively_visible(layer)
                        || scene.is_layer_effectively_locked(layer)
                    {
                        return None;
                    }
                    let (nodes, closed) = layer_display_nodes(&layer.kind)?;
                    Some((idx, nodes, closed))
                })
            } else {
                None
            };
            if let Some((_, ref nodes, _)) = editable_geom {
                if self.active_vertex_idx.map(|i| i >= nodes.len()).unwrap_or(false) {
                    self.active_vertex_idx = None;
                }
            }

            let mut hovered_vertex_target: Option<VertexDragTarget> = None;
            let mut hovered_anchor_idx: Option<usize> = None;
            let mut pen_hover_target: Option<VertexDragTarget> = None;
            let mut pen_close_hover = false;

            let projection_blend = evaluate_projection(
                &self.active_scene().camera_keyframes,
                self.project.settings.projection,
                self.playhead_s,
            );
            let projection = projection_blend.dominant();
            let cached_elev = self.renderer.last_elevation();
            let drape_elev = is_3d_relief_active(
                &self.project.settings.terrain,
                &cam,
                self.project.settings.draft_preview,
            )
            .then_some(cached_elev.as_deref())
            .flatten()
            .filter(|e| !e.is_empty());

            // Compute screen-space anchored element hit-test helper
            let hit_test_anchors = |pos: egui::Pos2, app: &TerraCraftApp, cam: &CameraState| {
                let scene_idx = app
                    .active_scene_idx
                    .min(app.project.scenes.len().saturating_sub(1));
                let scene = &app.project.scenes[scene_idx];
                let gc_opt = (projection == ProjectionMode::Globe)
                    .then(|| GlobeCamera::from_camera(cam, vw as f64, vh as f64));
                let mut hit: Option<(usize, f32)> = None;
                for (i, layer) in scene.layers.iter().enumerate() {
                    if !scene.is_layer_effectively_visible(layer)
                        || scene.is_layer_effectively_locked(layer)
                        || app.playhead_s < layer.in_s
                        || app.playhead_s > layer.out_s
                    {
                        continue;
                    }
                    let Some(base_anchor) = layer.anchor() else {
                        continue;
                    };
                    let mut eff = if let Some(kf) =
                        evaluate_layer_keyframe(&layer.keyframes, app.playhead_s)
                    {
                        Anchor {
                            lon: kf.lon,
                            lat: kf.lat,
                            height: kf.height,
                            orientation: base_anchor.orientation,
                            ref_zoom: base_anchor.ref_zoom,
                            scale_with_zoom: base_anchor.scale_with_zoom,
                            show_shadow: base_anchor.show_shadow,
                            show_stem: base_anchor.show_stem,
                        }
                    } else {
                        *base_anchor
                    };
                    let delta = resolve_parent_delta(layer, &scene.layers, app.playhead_s);
                    eff.lon = wrap_lon(eff.lon + delta.0);
                    eff.lat += delta.1;
                    eff.height += delta.2;
                    if let Some(elev) = drape_elev {
                        eff.height += elev.ground_height_px(eff.lon, eff.lat, cam, gc_opt.as_ref());
                    }
                    if let Some(tx) = if projection == ProjectionMode::Globe {
                        project_anchor_globe(cam, &eff, None, vw, vh)
                    } else {
                        project_anchor(cam, &eff, None, vw, vh)
                    } {
                        let sp = egui::pos2(
                            rect.left() + tx.screen_pos.x,
                            rect.top() + tx.screen_pos.y,
                        );
                        let dist = sp.distance(pos);
                        if dist <= 28.0 && hit.map(|(_, best)| dist < best).unwrap_or(true) {
                            hit = Some((i, dist));
                        }
                    }
                }
                hit.map(|(i, _)| i)
            };

            // Scroll zoom + right/middle drag tilt/bearing always remain available.
            let orbit_zoom = handle_camera_orbit_and_zoom(ui, &response, &mut cam);
            if orbit_zoom.any() {
                self.camera_override = Some(cam);
                if self.auto_keyframe && !self.playing {
                    if orbit_zoom.zoomed {
                        self.add_camera_keyframe();
                    } else if orbit_zoom.orbited {
                        self.auto_kf_camera_dirty = true;
                    }
                }
            }

            match self.tool {
                DrawTool::Select => {
                    // Hover detection for cursor & highlights
                    if let Some(pos) = pointer_pos {
                        if response.hovered()
                            && self.dragging_vertex.is_none()
                            && self.dragging_layer_idx.is_none()
                            && !alt_held
                        {
                            if let Some((_, ref nodes, _)) = editable_geom {
                                hovered_vertex_target = hit_test_vertices_and_handles(
                                    pos,
                                    rect,
                                    &cam,
                                    nodes,
                                    self.active_vertex_idx,
                                    projection,
                                    drape_elev,
                                );
                            }
                            if hovered_vertex_target.is_none() {
                                hovered_anchor_idx = hit_test_anchors(pos, self, &cam);
                            }
                            if hovered_vertex_target.is_some() || hovered_anchor_idx.is_some() {
                                ctx.set_cursor_icon(egui::CursorIcon::Grab);
                            }
                        }
                    }

                    // Right-click a vertex to delete it (keeping min 2 for Route / min 3 for Polygon)
                    if response.secondary_clicked() {
                        if let (Some(pos), Some((layer_idx, ref nodes, closed))) =
                            (response.interact_pointer_pos(), editable_geom.as_ref())
                        {
                            if let Some(VertexDragTarget::Node(vidx)) =
                                hit_test_vertices_and_handles(
                                    pos,
                                    rect,
                                    &cam,
                                    nodes,
                                    self.active_vertex_idx,
                                    projection,
                                    drape_elev,
                                )
                            {
                                let min_nodes = if *closed { 3 } else { 2 };
                                if nodes.len() > min_nodes {
                                    let prev = self.project.clone();
                                    let layer_idx = *layer_idx;
                                    if let Some(layer) =
                                        self.active_scene_mut().layers.get_mut(layer_idx)
                                    {
                                        mutate_bezier_nodes_and_resample(
                                            &mut layer.kind,
                                            |bn, _| {
                                                if vidx < bn.len() {
                                                    bn.remove(vidx);
                                                }
                                            },
                                        );
                                    }
                                    self.active_vertex_idx = None;
                                    self.record_snapshot(prev);
                                    self.status_msg = "Deleted vertex".into();
                                } else {
                                    self.status_msg = format!(
                                        "Minimum {min_nodes} vertices required"
                                    );
                                }
                            }
                        }
                    }

                    // Primary press: Alt+Drag always pans; otherwise try vertex/handle, then anchor.
                    if primary_pressed && response.hovered() && !alt_held {
                        if let Some(pos) = pointer_pos {
                            if let Some((_, ref nodes, _)) = editable_geom {
                                if let Some(target) = hit_test_vertices_and_handles(
                                    pos,
                                    rect,
                                    &cam,
                                    nodes,
                                    self.active_vertex_idx,
                                    projection,
                                    drape_elev,
                                ) {
                                    self.active_vertex_idx = Some(target.node_index());
                                    self.dragging_vertex = Some(target);
                                    self.pending_undo_snapshot = Some(self.project.clone());
                                }
                            }
                            if self.dragging_vertex.is_none() {
                                if let Some(i) = hit_test_anchors(pos, self, &cam) {
                                    self.select_layer(i);
                                    self.dragging_layer_idx = Some(i);
                                    self.dragging_layer_moved = false;
                                    self.pending_undo_snapshot = Some(self.project.clone());
                                }
                            }
                        }
                    }

                    // Active vertex or handle drag
                    let mut consumed_drag = false;
                    if let (Some(target), true, Some(pos)) =
                        (self.dragging_vertex, primary_down, pointer_pos)
                    {
                        consumed_drag = true;
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                        if pointer_delta.length_sq() > 0.01 {
                            if let Some(lonlat) = screen_to_lonlat(pos, rect, &cam, projection) {
                                if let Some(prev) = self.pending_undo_snapshot.take() {
                                    self.record_snapshot(prev);
                                }
                                if let Some(layer_idx) = self.selected_layer_idx {
                                    if let Some(layer) =
                                        self.active_scene_mut().layers.get_mut(layer_idx)
                                    {
                                        mutate_bezier_nodes_and_resample(
                                            &mut layer.kind,
                                            |nodes, _| match target {
                                                VertexDragTarget::Node(i) => {
                                                    if let Some(node) = nodes.get_mut(i) {
                                                        node.pos = lonlat;
                                                    }
                                                }
                                                VertexDragTarget::Handle(i, side) => {
                                                    if let Some(node) = nodes.get_mut(i) {
                                                        apply_handle_drag(
                                                            node,
                                                            side,
                                                            lonlat,
                                                            alt_held,
                                                        );
                                                    }
                                                }
                                            },
                                        );
                                    }
                                }
                            }
                        }
                    } else if let (Some(idx), true, Some(pos)) =
                        (self.dragging_layer_idx, primary_down, pointer_pos)
                    {
                        consumed_drag = true;
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                        if pointer_delta.length_sq() > 0.01 {
                            if let Some([lon, lat]) = screen_to_lonlat(pos, rect, &cam, projection)
                            {
                                if let Some(prev) = self.pending_undo_snapshot.take() {
                                    self.record_snapshot(prev);
                                }
                                self.dragging_layer_moved = true;
                                let t = self.playhead_s;
                                let delta = {
                                    let scene = self.active_scene();
                                    scene
                                        .layers
                                        .get(idx)
                                        .map(|l| resolve_parent_delta(l, &scene.layers, t))
                                        .unwrap_or((0.0, 0.0, 0.0))
                                };
                                let local_lon = wrap_lon(lon - delta.0);
                                let local_lat = lat - delta.1;
                                if let Some(layer) =
                                    self.active_scene_mut().layers.get_mut(idx)
                                {
                                    if let Some(anchor) = layer.anchor_mut() {
                                        anchor.lon = local_lon;
                                        anchor.lat = local_lat;
                                    }
                                    if let Some(kf) =
                                        layer.keyframes.iter_mut().find(|k| (k.t - t).abs() < 0.08)
                                    {
                                        kf.lon = local_lon;
                                        kf.lat = local_lat;
                                    }
                                }
                            }
                        }
                    }

                    // Empty map drag OR Alt + Left Drag always pans the camera.
                    if !consumed_drag && response.dragged_by(egui::PointerButton::Primary) {
                        pan_camera(&mut cam, rect, response.drag_delta(), projection);
                        self.camera_override = Some(cam);
                        if self.auto_keyframe && !self.playing {
                            self.auto_kf_camera_dirty = true;
                        }
                    }
                }
                DrawTool::Pen => {
                    // Active drag on an existing draft vertex or handle (evaluated before Alt-pan
                    // so holding Alt mid-drag breaks handle symmetry instead of panning).
                    if let (Some(target), true, Some(pos)) =
                        (self.pen_drag_target, primary_down, pointer_pos)
                    {
                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                        if pointer_delta.length_sq() > 0.01 {
                            if let Some(cur) = screen_to_lonlat(pos, rect, &cam, projection) {
                                apply_draft_target_drag(
                                    &mut self.draft_nodes,
                                    target,
                                    cur,
                                    alt_held,
                                );
                            }
                        }
                    } else if let (Some(node_idx), true, Some(pos), Some(press_pos)) = (
                        self.pen_dragging_node,
                        primary_down,
                        pointer_pos,
                        self.pen_press_pos,
                    ) {
                        // Holding and dragging right after pointer down pulls symmetric Bezier handles.
                        if pos.distance(press_pos) >= 3.0 {
                            if let Some(cur) = screen_to_lonlat(pos, rect, &cam, projection) {
                                if let Some(node) = self.draft_nodes.get_mut(node_idx) {
                                    apply_handle_drag(
                                        node,
                                        crate::viewport::HandleSide::Out,
                                        cur,
                                        alt_held,
                                    );
                                }
                            }
                        }
                    } else if alt_held {
                        if response.dragged_by(egui::PointerButton::Primary) {
                            pan_camera(&mut cam, rect, response.drag_delta(), projection);
                            self.camera_override = Some(cam);
                            if self.auto_keyframe && !self.playing {
                                self.auto_kf_camera_dirty = true;
                            }
                        }
                    } else {
                        if let Some(pos) = pointer_pos {
                            // Without Ctrl held, hovering within 12px of node 0 offers Polygon close.
                            if self.pen_kind == PenKind::Polygon
                                && self.draft_nodes.len() >= 3
                                && !ctrl_held
                            {
                                if let Some(first_sp) = project_lonlat(
                                    self.draft_nodes[0].pos[0],
                                    self.draft_nodes[0].pos[1],
                                    rect,
                                    &cam,
                                    projection,
                                    drape_elev,
                                ) {
                                    if first_sp.distance(pos) <= CLOSE_POLYGON_RADIUS_PX {
                                        pen_close_hover = true;
                                    }
                                }
                            }
                            if !pen_close_hover {
                                let active_idx = self.draft_nodes.len().checked_sub(1);
                                pen_hover_target = hit_test_draft_vertices_and_handles(
                                    pos,
                                    rect,
                                    &cam,
                                    &self.draft_nodes,
                                    active_idx,
                                    projection,
                                    drape_elev,
                                );
                            }
                            if response.hovered() {
                                ctx.set_cursor_icon(if pen_close_hover {
                                    egui::CursorIcon::PointingHand
                                } else if pen_hover_target.is_some() {
                                    egui::CursorIcon::Grab
                                } else if ctrl_held {
                                    egui::CursorIcon::Default
                                } else {
                                    egui::CursorIcon::Crosshair
                                });
                            }
                        }

                        // Pointer down priority: close polygon (without Ctrl) -> drag existing draft
                        // vertex/handle (direct or Ctrl+Drag) -> append new node (without Ctrl).
                        if primary_pressed && response.hovered() {
                            if let Some(pos) = pointer_pos {
                                if pen_close_hover {
                                    self.finish_draft_shape();
                                } else if let Some(target) = pen_hover_target {
                                    self.pen_drag_target = Some(target);
                                    self.pen_press_pos = Some(pos);
                                } else if !ctrl_held {
                                    if let Some(lonlat) =
                                        screen_to_lonlat(pos, rect, &cam, projection)
                                    {
                                        let idx = push_draft_node(
                                            &mut self.draft_nodes,
                                            &mut self.draft_redo_nodes,
                                            BezierNode::sharp(lonlat),
                                        );
                                        self.pen_dragging_node = Some(idx);
                                        self.pen_press_pos = Some(pos);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let rw = (vw as u32).clamp(160, 1280);
            let rh = (vh as u32).clamp(160, 1280);
            let cfg = RenderConfig {
                width: rw,
                height: rh,
                draft: self.project.settings.draft_preview,
            };
            let basemap = basemap_by_id(&self.project.settings.basemap_id);
            let scene_idx = self.active_scene_idx.min(self.project.scenes.len().saturating_sub(1));
            let mut preview_scene_opt: Option<Scene> = None;
            if let Some((pq, pgeom)) = self.hover_preview_rings.lock().unwrap().as_ref() {
                if self.hover_preview_query.as_deref() == Some(pq.as_str()) {
                    let mut cloned = self.project.scenes[scene_idx].clone();
                    let kind = match pgeom {
                        GeoGeometry::Polygon(prings) => LayerKind::Polygon {
                            rings: prings.clone(),
                            style: PolygonStyle {
                                fill: [80, 215, 255, 65],
                                stroke: [110, 235, 255, 240],
                                stroke_width: 3.0,
                                glow: 8.0,
                                dim_outside: 0.0,
                                mainland_only: false,
                                min_island_ratio: 0.0,
                                ..PolygonStyle::default()
                            },
                            draw_on_s: None,
                            bezier_nodes: Vec::new(),
                        },
                        GeoGeometry::LineString(pts) => LayerKind::Route {
                            points: pts.clone(),
                            style: RouteStyle {
                                color: [110, 235, 255, 240],
                                width: 4.0,
                                arrow_head: false,
                                glow: 6.0,
                                ..RouteStyle::default()
                            },
                            draw_on_s: None,
                            curved_arc: false,
                            bezier_nodes: Vec::new(),
                        },
                        GeoGeometry::Point(_) => LayerKind::Polygon {
                            rings: Vec::new(),
                            style: PolygonStyle::default(),
                            draw_on_s: None,
                            bezier_nodes: Vec::new(),
                        },
                    };
                    cloned.layers.push(Layer::new(
                        "__hover_preview__",
                        cloned.duration_s.max(1000.0),
                        kind,
                    ));
                    preview_scene_opt = Some(cloned);
                }
            }
            let global_subtitle_t: f64 = self.project.scenes[..scene_idx]
                .iter()
                .map(|s| s.duration_s.max(0.0))
                .sum::<f64>()
                + self.playhead_s;
            let scene = preview_scene_opt
                .as_ref()
                .unwrap_or(&self.project.scenes[scene_idx]);
            let bg = scene.effective_background(&self.project.settings);
            let map_style = &self.project.settings.map_style;
            let post_fx = &self.project.settings.post_fx;
            let atmosphere = &self.project.settings.globe_atmosphere;
            let frame_seed = (global_subtitle_t.max(0.0) * self.project.meta.fps.max(1) as f64)
                .round() as u32;
            let rt_handle = self.rt.handle();
            // Pre-warm upcoming projection tiles before crossfade starts during playback
            if self.playing {
                let lookahead_t = (self.playhead_s + 1.0).min(scene.duration_s.max(0.0));
                let next_pb = evaluate_projection(
                    &scene.camera_keyframes,
                    self.project.settings.projection,
                    lookahead_t,
                );
                let next_cam = evaluate_scene_camera(scene, lookahead_t);
                let warm_mode = if next_pb.from != projection_blend.from
                    && next_pb.from != projection_blend.to
                {
                    Some(next_pb.from)
                } else if next_pb.is_blending()
                    && next_pb.to != projection_blend.from
                    && next_pb.to != projection_blend.to
                {
                    Some(next_pb.to)
                } else {
                    None
                };
                if let Some(mode) = warm_mode {
                    let frustum = frustum_for_camera(&next_cam, rw, rh, basemap.max_zoom, mode);
                    for coord in visible_tiles_for_frustum(&frustum) {
                        let _ = self.tiles.get_or_request(basemap, coord, rt_handle);
                    }
                }
            }
            // Use stride-2 tile sampling during live playback crossfades or active motion
            // with 3D Terrain enabled so silhouettes stay visible without stalling or flickering overlays.
            let active_motion = self.playing
                || orbit_zoom.any()
                || self.dragging_vertex.is_some()
                || self.dragging_layer_idx.is_some()
                || self.pen_dragging_node.is_some()
                || self.pen_drag_target.is_some()
                || self.terrain_drag_undo_snapshot.is_some()
                || self.graticule_drag_undo_snapshot.is_some()
                || self.camera_fx_drag_undo_snapshot.is_some()
                || self.map_style_drag_undo_snapshot.is_some()
                || self.globe_atmo_drag_undo_snapshot.is_some()
                || response.dragged_by(egui::PointerButton::Primary)
                || response.dragged_by(egui::PointerButton::Secondary)
                || response.dragged_by(egui::PointerButton::Middle);
            let tile_draft = cfg.draft
                || (self.playing && projection_blend.is_blending())
                || (active_motion && self.project.settings.terrain.enabled);
            let base_dir = self.project_asset_base_dir();
            let (preview_scene, preview_bg, preview_fx) =
                resolve_preview_assets(scene, bg, post_fx, base_dir);
            let pixmap = self.renderer.compose_pixmap_tile_draft(
                &preview_scene,
                self.playhead_s,
                &cam,
                basemap,
                &self.tiles,
                Some(rt_handle),
                &preview_bg,
                map_style,
                &preview_fx,
                frame_seed,
                &self.project.subtitles,
                &self.project.subtitle_style,
                global_subtitle_t,
                projection_blend,
                atmosphere,
                &self.project.settings.terrain,
                &self.project.settings.graticule,
                cfg,
                tile_draft,
                None,
            );
            let overlay_elev = self.renderer.last_elevation();
            let overlay_drape = is_3d_relief_active(
                &self.project.settings.terrain,
                &cam,
                cfg.draft,
            )
            .then_some(overlay_elev.as_deref())
            .flatten()
            .filter(|e| !e.is_empty());

            let color_img = egui::ColorImage::from_rgba_unmultiplied(
                [pixmap.width() as usize, pixmap.height() as usize],
                pixmap.data(),
            );
            match &mut self.preview_tex {
                Some(tex) => tex.set(color_img, egui::TextureOptions::LINEAR),
                None => {
                    self.preview_tex =
                        Some(ctx.load_texture("map_viewport", color_img, egui::TextureOptions::LINEAR));
                }
            }
            let painter = ui.painter();
            if let Some(tex) = &self.preview_tex {
                painter.image(
                    tex.id(),
                    rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            // Crisp subtle frame around the centered video canvas
            painter.rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                egui::StrokeKind::Outside,
            );

            // Interactive overlays painted on top of the viewport frame
            if !self.playing {
                if self.tool == DrawTool::Pen {
                    let cursor_lonlat = pointer_pos
                        .filter(|p| rect.contains(*p))
                        .and_then(|p| screen_to_lonlat(p, rect, &cam, projection));
                    paint_pen_overlay(
                        painter,
                        rect,
                        &cam,
                        &self.draft_nodes,
                        self.pen_kind,
                        cursor_lonlat,
                        self.pen_dragging_node
                            .or_else(|| self.pen_drag_target.map(|t| t.node_index())),
                        pen_hover_target.or(self.pen_drag_target),
                        pen_close_hover,
                        projection,
                        overlay_drape,
                    );
                } else {
                    // Draw editable vertex dots & Bezier handles for selected manual Route/Polygon
                    if let Some((_, ref nodes, _)) = editable_geom {
                        paint_edit_vertices_overlay(
                            painter,
                            rect,
                            &cam,
                            nodes,
                            self.active_vertex_idx,
                            hovered_vertex_target.or(self.dragging_vertex),
                            projection,
                            overlay_drape,
                        );
                    }

                    // Draw subtle highlight ring for hovered or actively dragged anchored element
                    let highlight_idx = self.dragging_layer_idx.or(hovered_anchor_idx);
                    if let Some(idx) = highlight_idx {
                        let scene = self.active_scene();
                        if let Some(layer) = scene.layers.get(idx) {
                            if let Some(base_anchor) = layer.anchor() {
                                let mut eff = if let Some(kf) =
                                    evaluate_layer_keyframe(&layer.keyframes, self.playhead_s)
                                {
                                    Anchor {
                                        lon: kf.lon,
                                        lat: kf.lat,
                                        height: kf.height,
                                        orientation: base_anchor.orientation,
                                        ref_zoom: base_anchor.ref_zoom,
                                        scale_with_zoom: base_anchor.scale_with_zoom,
                                        show_shadow: base_anchor.show_shadow,
                                        show_stem: base_anchor.show_stem,
                                    }
                                } else {
                                    *base_anchor
                                };
                                let delta = resolve_parent_delta(layer, &scene.layers, self.playhead_s);
                                eff.lon = wrap_lon(eff.lon + delta.0);
                                eff.lat += delta.1;
                                eff.height += delta.2;
                                if let Some(elev) = overlay_drape {
                                    let gc_opt = (projection == ProjectionMode::Globe)
                                        .then(|| GlobeCamera::from_camera(&cam, vw as f64, vh as f64));
                                    eff.height += elev.ground_height_px(
                                        eff.lon,
                                        eff.lat,
                                        &cam,
                                        gc_opt.as_ref(),
                                    );
                                }
                                if let Some(tx) = if projection == ProjectionMode::Globe {
                                    project_anchor_globe(&cam, &eff, None, vw, vh)
                                } else {
                                    project_anchor(&cam, &eff, None, vw, vh)
                                } {
                                    let sp = egui::pos2(
                                        rect.left() + tx.screen_pos.x,
                                        rect.top() + tx.screen_pos.y,
                                    );
                                    paint_anchor_highlight(
                                        painter,
                                        sp,
                                        self.dragging_layer_idx.is_some(),
                                    );
                                }
                            }
                        }
                    }
                }
            }
        });

        // Frame-paced playback repaint measured after rendering so slow frames never add an extra 33ms stall
        if playback_keep_running {
            match playback_repaint_delay(now.elapsed(), Duration::from_millis(33)) {
                None => ctx.request_repaint(),
                Some(delay) => ctx.request_repaint_after(delay),
            }
        }
    }
}

/// Return the message to show inside the Start Screen error box if `status_msg`
/// represents a failed project open or unsupported drop.
pub fn start_screen_error_message(status_msg: &str) -> Option<&str> {
    let trimmed = status_msg.trim();
    if trimmed.starts_with("Open failed:")
        || trimmed.starts_with("Open zip failed:")
        || trimmed.starts_with("Unsupported dropped file")
    {
        Some(trimmed)
    } else {
        None
    }
}

/// Remove an extracted `.zip` session directory (best-effort, ignoring delete errors).
pub fn cleanup_zip_temp_dir(slot: &mut Option<PathBuf>) {
    if let Some(dir) = slot.take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

pub fn sanitize_filename_stem(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_underscore = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
            last_underscore = false;
        } else if !last_underscore && !out.is_empty() {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

pub fn is_zip_path(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
}

pub fn is_supported_project_drop_path(path: &std::path::Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let low = name.to_ascii_lowercase();
    low.ends_with(".zip") || low.ends_with(".terracraft.json") || low.ends_with(".json")
}

pub fn should_prompt_save_as(force_dialog: bool, project_path: Option<&std::path::Path>) -> bool {
    force_dialog || project_path.is_none()
}

pub fn suggested_project_save_filename(loaded_bundle_stem: Option<&str>) -> String {
    let stem = loaded_bundle_stem
        .map(sanitize_filename_stem)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "project".to_string());
    format!("{stem}.terracraft.json")
}

pub fn suggested_export_filename(
    loaded_bundle_stem: Option<&str>,
    project_title: &str,
    ext: &str,
    fallback_stem: &str,
) -> String {
    let clean_ext = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    let stem = loaded_bundle_stem
        .map(sanitize_filename_stem)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let t = sanitize_filename_stem(project_title);
            (!t.is_empty()).then_some(t)
        })
        .unwrap_or_else(|| fallback_stem.to_string());
    format!("{stem}.{clean_ext}")
}

pub const SOURCE_ZIP_OVERWRITE_ERR: &str =
    "Destination matches the opened source .zip. Choose a different folder or filename.";

pub fn sync_export_target_path(
    current_path: &str,
    last_dir: Option<&std::path::Path>,
    suggested_filename: &str,
) -> String {
    let chosen_dir = last_dir
        .filter(|d| !d.as_os_str().is_empty())
        .or_else(|| {
            let trimmed = current_path.trim();
            if trimmed.is_empty() {
                None
            } else {
                std::path::Path::new(trimmed)
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
            }
        });
    match chosen_dir {
        Some(dir) => dir.join(suggested_filename).to_string_lossy().to_string(),
        None => suggested_filename.to_string(),
    }
}

fn normalize_path_for_compare(path: &std::path::Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };

    let mut clean = PathBuf::new();
    for comp in abs.components() {
        match comp {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }

    let mut s = clean.to_string_lossy().replace('\\', "/");
    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix("//?/") {
            s = stripped.to_string();
        }
        s = s.to_lowercase();
    }
    while s.len() > 1 && s.ends_with('/') {
        #[cfg(windows)]
        if s.len() == 3 && s.as_bytes()[1] == b':' {
            break;
        }
        s.pop();
    }
    s
}

pub fn paths_refer_to_same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    let (norm_a, norm_b) = match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => (
            normalize_path_for_compare(&ca),
            normalize_path_for_compare(&cb),
        ),
        _ => (
            normalize_path_for_compare(a),
            normalize_path_for_compare(b),
        ),
    };
    norm_a == norm_b
}

pub fn dialog_start_dir(
    last_dir: Option<&std::path::Path>,
    current_path: &str,
) -> Option<PathBuf> {
    if let Some(dir) = last_dir {
        if dir.is_dir() {
            return Some(dir.to_path_buf());
        }
    }
    let trimmed = current_path.trim();
    if !trimmed.is_empty() {
        if let Some(parent) = std::path::Path::new(trimmed).parent() {
            if !parent.as_os_str().is_empty() && parent.is_dir() {
                return Some(parent.to_path_buf());
            }
        }
    }
    None
}

/// Shorten a file path cleanly to fit `max_chars`, keeping the drive/root prefix and filename.
pub fn compact_path_label(path: &str, max_chars: usize) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return "Not selected".to_string();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 3 {
        return chars[chars.len().saturating_sub(max_chars)..]
            .iter()
            .collect();
    }
    // Keep a short prefix (drive/first segment) and as much of the filename tail as fits.
    let head_len = max_chars.min(12) / 3;
    let sep_pos = trimmed.rfind(['\\', '/']).map(|idx| trimmed[..idx].chars().count());
    let file_len = sep_pos
        .map(|pos| chars.len().saturating_sub(pos))
        .unwrap_or(0);
    let tail_budget = max_chars.saturating_sub(head_len + 1);
    if file_len > 0 && file_len <= tail_budget {
        let tail_start = chars.len() - tail_budget;
        let head: String = chars[..head_len].iter().collect();
        let tail: String = chars[tail_start..].iter().collect();
        return format!("{head}…{tail}");
    }
    let tail_len = max_chars - 1;
    let tail: String = chars[chars.len() - tail_len..].iter().collect();
    format!("…{tail}")
}

/// Compute remaining repaint delay for frame-paced playback.
/// Returns `None` when the frame already exceeded `target` (repaint immediately).
pub fn playback_repaint_delay(elapsed: Duration, target: Duration) -> Option<Duration> {
    target.checked_sub(elapsed).filter(|d| !d.is_zero())
}

pub fn push_draft_node(
    draft_nodes: &mut Vec<BezierNode>,
    draft_redo_nodes: &mut Vec<BezierNode>,
    node: BezierNode,
) -> usize {
    draft_redo_nodes.clear();
    draft_nodes.push(node);
    draft_nodes.len() - 1
}

pub fn can_undo_unified(
    tool: DrawTool,
    draft_nodes: &[BezierNode],
    history: &HistoryStack,
) -> bool {
    (tool == DrawTool::Pen && !draft_nodes.is_empty()) || history.can_undo()
}

pub fn can_redo_unified(
    tool: DrawTool,
    draft_redo_nodes: &[BezierNode],
    history: &HistoryStack,
) -> bool {
    (tool == DrawTool::Pen && !draft_redo_nodes.is_empty()) || history.can_redo()
}

pub fn perform_undo_unified(
    tool: DrawTool,
    draft_nodes: &mut Vec<BezierNode>,
    draft_redo_nodes: &mut Vec<BezierNode>,
    history: &mut HistoryStack,
    project: &mut Project,
    status_msg: &mut String,
) -> bool {
    if tool == DrawTool::Pen && !draft_nodes.is_empty() {
        if let Some(node) = draft_nodes.pop() {
            draft_redo_nodes.push(node);
            *status_msg = "Undo Pen point".into();
            return true;
        }
    }
    if let Some(prev) = history.undo(project.clone()) {
        *project = prev;
        *status_msg = "Undo".into();
        return true;
    }
    false
}

pub fn perform_redo_unified(
    tool: DrawTool,
    draft_nodes: &mut Vec<BezierNode>,
    draft_redo_nodes: &mut Vec<BezierNode>,
    history: &mut HistoryStack,
    project: &mut Project,
    status_msg: &mut String,
) -> bool {
    if tool == DrawTool::Pen && !draft_redo_nodes.is_empty() {
        if let Some(node) = draft_redo_nodes.pop() {
            draft_nodes.push(node);
            *status_msg = "Redo Pen point".into();
            return true;
        }
    }
    if let Some(next) = history.redo(project.clone()) {
        *project = next;
        *status_msg = "Redo".into();
        return true;
    }
    false
}

pub fn delete_camera_kfs_batch(
    keyframes: &mut Vec<CameraKeyframe>,
    selected: &BTreeSet<usize>,
) -> usize {
    let mut removed = 0;
    for &idx in selected.iter().rev() {
        if idx < keyframes.len() {
            keyframes.remove(idx);
            removed += 1;
        }
    }
    removed
}

pub fn copy_camera_kfs_sorted(
    keyframes: &[CameraKeyframe],
    selected: &BTreeSet<usize>,
) -> Vec<CameraKeyframe> {
    let mut out: Vec<CameraKeyframe> = selected
        .iter()
        .filter_map(|&idx| keyframes.get(idx).cloned())
        .collect();
    out.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    out
}

pub fn insert_camera_kfs_batch(
    keyframes: &mut Vec<CameraKeyframe>,
    incoming: Vec<CameraKeyframe>,
) -> BTreeSet<usize> {
    if incoming.is_empty() {
        return BTreeSet::new();
    }
    keyframes.retain(|existing| incoming.iter().all(|n| (existing.t - n.t).abs() > 0.03));

    let mut tagged: Vec<(CameraKeyframe, bool)> = keyframes
        .drain(..)
        .map(|kf| (kf, false))
        .chain(incoming.into_iter().map(|kf| (kf, true)))
        .collect();
    tagged.sort_by(|(a, _), (b, _)| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));

    let mut new_selected = BTreeSet::new();
    for (idx, (kf, is_new)) in tagged.into_iter().enumerate() {
        keyframes.push(kf);
        if is_new {
            new_selected.insert(idx);
        }
    }
    new_selected
}

/// Generate evenly spaced `Linear` camera orbit keyframes split into segments of at most `90°`
/// so `shortest_angle_delta` always rotates in the requested direction (including `180°`, `360°`, `-360°`).
/// Preserves `(lon, lat, zoom, roll, fov)`, smoothly interpolates `pitch` to `target_pitch`,
/// and clamps all timestamps to `0.0..=max_t`.
pub fn generate_orbit_keyframes(
    start_cam: CameraState,
    start_t: f64,
    duration_s: f64,
    delta_deg: f64,
    target_pitch: f64,
    max_t: f64,
) -> Vec<CameraKeyframe> {
    let max_t = max_t.max(0.0);
    let t0 = start_t.clamp(0.0, max_t);
    let t1 = (t0 + duration_s.max(0.0)).clamp(0.0, max_t);
    let abs_delta = delta_deg.abs();
    let segments = if abs_delta < 1e-6 {
        1
    } else {
        (abs_delta / 90.0).ceil() as usize
    };
    let start_pitch = start_cam.pitch.clamp(0.0, 75.0);
    let end_pitch = target_pitch.clamp(0.0, 75.0);

    let mut out = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let frac = i as f64 / segments as f64;
        let t = (t0 + (t1 - t0) * frac).clamp(0.0, max_t);
        let bearing = (start_cam.bearing + delta_deg * frac).rem_euclid(360.0);
        let pitch = start_pitch + (end_pitch - start_pitch) * frac;
        out.push(CameraKeyframe {
            t,
            lon: start_cam.lon,
            lat: start_cam.lat,
            zoom: start_cam.zoom,
            pitch,
            bearing,
            roll: start_cam.roll,
            fov: start_cam.fov,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        });
    }
    out
}

pub fn paste_camera_kfs_at(
    keyframes: &mut Vec<CameraKeyframe>,
    copied: &[CameraKeyframe],
    playhead_s: f64,
    duration_s: f64,
) -> BTreeSet<usize> {
    if copied.is_empty() {
        return BTreeSet::new();
    }
    let dur = duration_s.max(0.0);
    let mut sorted_copied = copied.to_vec();
    sorted_copied.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    let first_t = sorted_copied[0].t;

    let pasted: Vec<CameraKeyframe> = sorted_copied
        .into_iter()
        .map(|mut kf| {
            kf.t = (playhead_s + (kf.t - first_t)).clamp(0.0, dur);
            kf
        })
        .collect();

    keyframes.retain(|existing| pasted.iter().all(|p| (existing.t - p.t).abs() > 0.03));

    let mut tagged: Vec<(CameraKeyframe, bool)> = keyframes
        .drain(..)
        .map(|kf| (kf, false))
        .chain(pasted.into_iter().map(|kf| (kf, true)))
        .collect();
    tagged.sort_by(|(a, _), (b, _)| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));

    let mut new_selected = BTreeSet::new();
    for (idx, (kf, is_pasted)) in tagged.into_iter().enumerate() {
        keyframes.push(kf);
        if is_pasted {
            new_selected.insert(idx);
        }
    }
    new_selected
}

pub fn clamp_batch_move_dt(initial_ts: &[(usize, f64)], raw_dt: f64, duration_s: f64) -> f64 {
    if initial_ts.is_empty() {
        return 0.0;
    }
    let dur = duration_s.max(0.0);
    let min_t = initial_ts
        .iter()
        .map(|(_, t)| *t)
        .fold(f64::INFINITY, f64::min);
    let max_t = initial_ts
        .iter()
        .map(|(_, t)| *t)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_allowed = -min_t;
    let max_allowed = dur - max_t;
    if min_allowed <= max_allowed {
        raw_dt.clamp(min_allowed, max_allowed)
    } else {
        0.0
    }
}

pub fn sort_camera_kfs_preserving_selection(
    keyframes: &mut Vec<CameraKeyframe>,
    selected: &BTreeSet<usize>,
) -> BTreeSet<usize> {
    let mut order: Vec<usize> = (0..keyframes.len()).collect();
    order.sort_by(|&a, &b| {
        keyframes[a]
            .t
            .partial_cmp(&keyframes[b].t)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let old = std::mem::take(keyframes);
    let mut slots: Vec<Option<CameraKeyframe>> = old.into_iter().map(Some).collect();
    let mut new_selected = BTreeSet::new();
    for (new_idx, old_idx) in order.into_iter().enumerate() {
        if let Some(kf) = slots[old_idx].take() {
            keyframes.push(kf);
            if selected.contains(&old_idx) {
                new_selected.insert(new_idx);
            }
        }
    }
    new_selected
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyframeShortcutTarget {
    Layer,
    Camera,
}

pub fn resolve_k_shortcut_target(
    scene: &Scene,
    selected_layer_idx: Option<usize>,
) -> KeyframeShortcutTarget {
    match selected_layer_idx.and_then(|idx| scene.layers.get(idx)) {
        Some(layer) if layer.anchor().is_some() => KeyframeShortcutTarget::Layer,
        _ => KeyframeShortcutTarget::Camera,
    }
}

/// Insert or update a camera keyframe at `t`.
/// If an existing keyframe lies within `0.03s` of `t`, its `ease` is preserved instead of
/// resetting back to `SmoothFlyTo`. Returns `true` when an existing keyframe was updated.
pub fn upsert_camera_keyframe(
    keyframes: &mut Vec<CameraKeyframe>,
    t: f64,
    cam: CameraState,
) -> bool {
    let existing = keyframes
        .iter()
        .find(|k| (k.t - t).abs() <= 0.03)
        .copied();
    keyframes.retain(|k| (k.t - t).abs() > 0.03);
    keyframes.push(CameraKeyframe {
        t,
        lon: cam.lon,
        lat: cam.lat,
        zoom: cam.zoom,
        pitch: cam.pitch,
        bearing: cam.bearing,
        roll: cam.roll,
        fov: cam.fov,
        ease: existing.map(|k| k.ease).unwrap_or(EasingKind::SmoothFlyTo),
        projection: existing.and_then(|k| k.projection),
        projection_blend_s: existing.map(|k| k.projection_blend_s).unwrap_or(0.5),
    });
    keyframes.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    existing.is_some()
}

/// Insert or update a `LayerKeyframe` at `t` with `(lon, lat, height)`, preserving existing
/// `scale` and `opacity` if replacing a keyframe within `0.03s`.
pub fn upsert_layer_keyframe_at(
    layer: &mut Layer,
    t: f64,
    lon: f64,
    lat: f64,
    height: f64,
) {
    let base = evaluate_layer_keyframe(&layer.keyframes, t);
    let existing = layer.keyframes.iter().find(|k| (k.t - t).abs() <= 0.03);
    let scale = existing
        .map(|k| k.scale)
        .or_else(|| base.as_ref().map(|k| k.scale))
        .unwrap_or(1.0);
    let opacity = existing
        .map(|k| k.opacity)
        .or_else(|| base.as_ref().map(|k| k.opacity))
        .unwrap_or(1.0);
    layer.keyframes.retain(|k| (k.t - t).abs() > 0.03);
    layer.keyframes.push(LayerKeyframe {
        t,
        lon,
        lat,
        height,
        scale,
        opacity,
    });
    layer
        .keyframes
        .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
}

pub fn toggle_layer_expanded_set(expanded: &mut HashSet<String>, layer_id: &str) -> bool {
    if expanded.contains(layer_id) {
        expanded.remove(layer_id);
        false
    } else {
        expanded.insert(layer_id.to_string());
        true
    }
}

pub fn toggle_layer_3d_orientation(layer: &mut Layer) -> bool {
    let Some(anchor) = layer.anchor_mut() else {
        return false;
    };
    anchor.orientation = match anchor.orientation {
        OrientationMode::Standing3D => OrientationMode::FlatOnMap,
        _ => OrientationMode::Standing3D,
    };
    true
}

pub fn move_layer_to_slot(
    layers: &mut Vec<Layer>,
    from_idx: usize,
    insert_before_idx: usize,
) -> (bool, usize) {
    let len = layers.len();
    if from_idx >= len {
        return (false, from_idx);
    }
    let clamped_insert = insert_before_idx.min(len);
    let target_idx = if from_idx < clamped_insert {
        clamped_insert - 1
    } else {
        clamped_insert
    };
    if target_idx == from_idx {
        return (false, from_idx);
    }
    let layer = layers.remove(from_idx);
    layers.insert(target_idx, layer);
    (true, target_idx)
}

pub fn collect_corridor_tiles(
    scene: &Scene,
    width: u32,
    height: u32,
    max_zoom: u8,
    default_projection: ProjectionMode,
) -> Vec<TileCoord> {
    let dur = scene.duration_s.max(0.0);
    let max_step = (dur * 2.0).floor() as usize;
    let mut needed: HashSet<TileCoord> = HashSet::new();
    let mut sample_at = |t: f64| {
        let cam = evaluate_scene_camera(scene, t);
        let pb = evaluate_projection(&scene.camera_keyframes, default_projection, t);
        let frustum = frustum_for_camera(&cam, width, height, max_zoom, pb.from);
        for coord in visible_tiles_for_frustum(&frustum) {
            needed.insert(coord);
            for parent in parent_tiles(coord, 1) {
                needed.insert(parent);
            }
        }
        if pb.is_blending() {
            let frustum_to = frustum_for_camera(&cam, width, height, max_zoom, pb.to);
            for coord in visible_tiles_for_frustum(&frustum_to) {
                needed.insert(coord);
                for parent in parent_tiles(coord, 1) {
                    needed.insert(parent);
                }
            }
        }
    };
    for step in 0..=max_step {
        sample_at((step as f64 * 0.5).min(dur));
    }
    if dur > max_step as f64 * 0.5 + 1e-6 {
        sample_at(dur);
    }
    let mut unique: Vec<TileCoord> = needed.into_iter().collect();
    unique.sort_by_key(|c| (c.z, c.y, c.x));
    unique
}

fn scene_has_relative_asset(scene: &Scene) -> bool {
    if scene
        .background
        .as_ref()
        .and_then(|bg| bg.image_path.as_deref())
        .is_some_and(|p| p.is_relative())
    {
        return true;
    }
    scene.layers.iter().any(|layer| match &layer.kind {
        LayerKind::Image { path, .. } => path.is_relative(),
        LayerKind::Polygon { style, .. } => style
            .fill_image_path
            .as_deref()
            .is_some_and(|p| p.is_relative()),
        LayerKind::Callout { style, .. } => style
            .image_path
            .as_deref()
            .is_some_and(|p| p.is_relative()),
        LayerKind::Overlay2D { style, .. } => style
            .image_path
            .as_deref()
            .is_some_and(|p| p.is_relative()),
        _ => false,
    })
}

pub(crate) fn resolve_preview_assets<'a>(
    scene: &'a Scene,
    bg: &'a tc_core::project::MapBackground,
    post_fx: &'a tc_core::project::PostFxSettings,
    base_dir: Option<&std::path::Path>,
) -> (
    std::borrow::Cow<'a, Scene>,
    std::borrow::Cow<'a, tc_core::project::MapBackground>,
    std::borrow::Cow<'a, tc_core::project::PostFxSettings>,
) {
    use std::borrow::Cow;
    let Some(base) = base_dir.filter(|p| !p.as_os_str().is_empty()) else {
        return (Cow::Borrowed(scene), Cow::Borrowed(bg), Cow::Borrowed(post_fx));
    };

    let resolved_scene = if scene_has_relative_asset(scene) {
        let mut cloned = scene.clone();
        if let Some(ref mut sbg) = cloned.background {
            if let Some(ref mut p) = sbg.image_path {
                *p = resolve_asset_path(p, Some(base));
            }
        }
        for layer in &mut cloned.layers {
            match &mut layer.kind {
                LayerKind::Image { path, .. } => {
                    *path = resolve_asset_path(path, Some(base));
                }
                LayerKind::Polygon { style, .. } => {
                    if let Some(ref mut p) = style.fill_image_path {
                        *p = resolve_asset_path(p, Some(base));
                    }
                }
                LayerKind::Callout { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        *p = resolve_asset_path(p, Some(base));
                    }
                }
                LayerKind::Overlay2D { style, .. } => {
                    if let Some(ref mut p) = style.image_path {
                        *p = resolve_asset_path(p, Some(base));
                    }
                }
                _ => {}
            }
        }
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(scene)
    };

    let resolved_bg = if bg.image_path.as_deref().is_some_and(|p| p.is_relative()) {
        let mut cloned = bg.clone();
        if let Some(ref mut p) = cloned.image_path {
            *p = resolve_asset_path(p, Some(base));
        }
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(bg)
    };

    let resolved_fx = if post_fx
        .watermark_path
        .as_deref()
        .is_some_and(|p| p.is_relative())
    {
        let mut cloned = post_fx.clone();
        if let Some(ref mut p) = cloned.watermark_path {
            *p = resolve_asset_path(p, Some(base));
        }
        Cow::Owned(cloned)
    } else {
        Cow::Borrowed(post_fx)
    };

    (resolved_scene, resolved_bg, resolved_fx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_undo_redo_pen_draft_and_fallthrough_to_history() {
        let initial_project = Project::default_portrait("Before");
        let mut project = initial_project.clone();
        project.meta.title = "After".into();
        let mut history = HistoryStack::new(20);
        history.push(initial_project.clone(), project.clone());

        let mut draft_nodes = Vec::new();
        let mut draft_redo_nodes = Vec::new();
        let mut status = String::new();
        let n1 = BezierNode::sharp([100.0, -6.0]);
        let n2 = BezierNode::sharp([105.0, -6.5]);
        let n3 = BezierNode::sharp([110.0, -7.0]);

        push_draft_node(&mut draft_nodes, &mut draft_redo_nodes, n1);
        push_draft_node(&mut draft_nodes, &mut draft_redo_nodes, n2);
        assert_eq!(draft_nodes.len(), 2);
        assert!(can_undo_unified(DrawTool::Pen, &draft_nodes, &history));
        assert!(!can_redo_unified(DrawTool::Pen, &draft_redo_nodes, &history));

        // Undo pops node 2 into draft_redo_nodes
        assert!(perform_undo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert_eq!(draft_nodes, vec![n1]);
        assert_eq!(draft_redo_nodes, vec![n2]);
        assert_eq!(status, "Undo Pen point");
        assert!(can_redo_unified(DrawTool::Pen, &draft_redo_nodes, &history));

        // Redo restores node 2
        assert!(perform_redo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert_eq!(draft_nodes, vec![n1, n2]);
        assert!(draft_redo_nodes.is_empty());
        assert_eq!(status, "Redo Pen point");

        // Undo again, then placing a new node clears draft_redo_nodes
        assert!(perform_undo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert_eq!(draft_redo_nodes.len(), 1);
        push_draft_node(&mut draft_nodes, &mut draft_redo_nodes, n3);
        assert!(draft_redo_nodes.is_empty());
        assert_eq!(draft_nodes, vec![n1, n3]);

        // Undo past empty draft_nodes falls through cleanly to project history undo
        assert!(perform_undo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert!(perform_undo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert!(draft_nodes.is_empty());
        assert_eq!(project.meta.title, "After");

        assert!(perform_undo_unified(
            DrawTool::Pen,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert_eq!(project.meta.title, "Before");
        assert_eq!(status, "Undo");
    }

    #[test]
    fn unified_undo_redo_ignores_draft_nodes_outside_pen_mode() {
        let initial_project = Project::default_portrait("Before");
        let mut project = initial_project.clone();
        project.meta.title = "After".into();
        let mut history = HistoryStack::new(20);
        history.push(initial_project, project.clone());

        let mut draft_nodes = vec![BezierNode::sharp([10.0, 20.0])];
        let mut draft_redo_nodes = vec![BezierNode::sharp([30.0, 40.0])];
        let mut status = String::new();

        assert!(perform_undo_unified(
            DrawTool::Select,
            &mut draft_nodes,
            &mut draft_redo_nodes,
            &mut history,
            &mut project,
            &mut status,
        ));
        assert_eq!(draft_nodes.len(), 1);
        assert_eq!(draft_redo_nodes.len(), 1);
        assert_eq!(project.meta.title, "Before");
        assert_eq!(status, "Undo");

        assert!(!can_redo_unified(DrawTool::Select, &draft_redo_nodes, &HistoryStack::new(5)));
    }

    fn mk_kf(t: f64, lon: f64, ease: EasingKind) -> CameraKeyframe {
        CameraKeyframe {
            t,
            lon,
            lat: -2.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 50.0,
            ease,
            projection: None,
            projection_blend_s: 0.5,
        }
    }

    #[test]
    fn batch_delete_removes_descending_without_panicking() {
        let mut kfs = vec![
            mk_kf(0.0, 100.0, EasingKind::Linear),
            mk_kf(1.0, 101.0, EasingKind::EaseIn),
            mk_kf(2.0, 102.0, EasingKind::EaseOut),
            mk_kf(3.0, 103.0, EasingKind::EaseInOut),
            mk_kf(4.0, 104.0, EasingKind::SmoothFlyTo),
        ];
        let mut sel = BTreeSet::new();
        sel.insert(0);
        sel.insert(2);
        sel.insert(4);
        sel.insert(99); // Out-of-bounds index must be safely ignored.

        let removed = delete_camera_kfs_batch(&mut kfs, &sel);
        assert_eq!(removed, 3);
        assert_eq!(kfs.len(), 2);
        assert_eq!(kfs[0].lon, 101.0);
        assert_eq!(kfs[1].lon, 103.0);
    }

    #[test]
    fn copy_paste_offsets_clamps_replaces_and_sorts() {
        let mut kfs = vec![
            mk_kf(0.0, 100.0, EasingKind::Linear),
            mk_kf(2.0, 102.0, EasingKind::EaseIn),
            mk_kf(5.0, 105.0, EasingKind::EaseOut),
            mk_kf(6.0, 106.0, EasingKind::Linear),
        ];
        let mut sel = BTreeSet::new();
        sel.insert(2);
        sel.insert(1);
        let copied = copy_camera_kfs_sorted(&kfs, &sel);
        assert_eq!(copied.len(), 2);
        assert_eq!(copied[0].t, 2.0);
        assert_eq!(copied[1].t, 5.0);

        // Paste anchored at t = 6.02 (within 0.03s of existing t = 6.0, replacing it),
        // second keyframe offset +3.0s clamps to duration_s = 8.0.
        let pasted_sel = paste_camera_kfs_at(&mut kfs, &copied, 6.02, 8.0);
        assert_eq!(kfs.len(), 5);
        assert_eq!(pasted_sel, BTreeSet::from([3, 4]));
        assert!((kfs[3].t - 6.02).abs() < 1e-6);
        assert_eq!(kfs[3].lon, 102.0);
        assert!((kfs[4].t - 8.0).abs() < 1e-6);
        assert_eq!(kfs[4].lon, 105.0);
        // Existing frames remain sorted and intact.
        assert_eq!(kfs[0].t, 0.0);
        assert_eq!(kfs[1].t, 2.0);
        assert_eq!(kfs[2].t, 5.0);
    }

    #[test]
    fn clamp_batch_move_dt_keeps_group_within_bounds() {
        let initial = vec![(1, 2.0), (2, 6.0)];
        assert_eq!(clamp_batch_move_dt(&initial, 1.5, 10.0), 1.5);
        // Dragging past left edge clamps at -min_t (-2.0).
        assert_eq!(clamp_batch_move_dt(&initial, -5.0, 10.0), -2.0);
        // Dragging past right edge clamps at dur - max_t (4.0).
        assert_eq!(clamp_batch_move_dt(&initial, 7.0, 10.0), 4.0);
        assert_eq!(clamp_batch_move_dt(&[], 3.0, 10.0), 0.0);
    }

    #[test]
    fn sort_camera_kfs_preserving_selection_tracks_moved_indices() {
        let mut kfs = vec![
            mk_kf(5.0, 100.0, EasingKind::Linear),
            mk_kf(1.0, 101.0, EasingKind::EaseIn),
            mk_kf(3.0, 102.0, EasingKind::EaseOut),
        ];
        let sel = BTreeSet::from([0, 2]);
        let new_sel = sort_camera_kfs_preserving_selection(&mut kfs, &sel);
        assert_eq!(kfs[0].lon, 101.0);
        assert_eq!(kfs[1].lon, 102.0);
        assert_eq!(kfs[2].lon, 100.0);
        assert_eq!(new_sel, BTreeSet::from([1, 2]));
    }

    #[test]
    fn move_layer_to_slot_reorders_up_down_and_handles_noop() {
        let mk = |name: &str| {
            Layer::new(
                name,
                5.0,
                LayerKind::Text {
                    text: name.into(),
                    anchor: Anchor {
                        lon: 100.0,
                        lat: 0.0,
                        height: 0.0,
                        orientation: OrientationMode::Billboard,
                        ref_zoom: None,
                        scale_with_zoom: false,
                        show_shadow: false,
                        show_stem: false,
                    },
                    style: tc_core::project::TextStyle::default(),
                    path_points: Vec::new(),
                },
            )
        };
        let mut layers = vec![mk("A"), mk("B"), mk("C"), mk("D")];

        // Move A down to end (insert before 4 -> final index 3)
        let (moved, idx) = move_layer_to_slot(&mut layers, 0, 4);
        assert!(moved);
        assert_eq!(idx, 3);
        let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["B", "C", "D", "A"]);

        // Move A back to index 1
        let (moved, idx) = move_layer_to_slot(&mut layers, 3, 1);
        assert!(moved);
        assert_eq!(idx, 1);
        let names: Vec<&str> = layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["B", "A", "C", "D"]);

        // No-op moves return false
        assert_eq!(move_layer_to_slot(&mut layers, 1, 1), (false, 1));
        assert_eq!(move_layer_to_slot(&mut layers, 1, 2), (false, 1));
        assert_eq!(move_layer_to_slot(&mut layers, 9, 0), (false, 9));
    }

    #[test]
    fn toggle_layer_3d_orientation_switches_standing_and_flat_only_for_anchored() {
        let mut pin = Layer::new(
            "Pin",
            5.0,
            LayerKind::Pin {
                label: "Pin".into(),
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
                color: [255, 0, 0, 255],
                radius_px: 10.0,
                marker_style: tc_core::project::PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: tc_core::project::default_pulse_period_s(),
                pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                pulse_rings: tc_core::project::default_pulse_rings(),
            },
        );
        // First toggle from Billboard enters Standing3D; subsequent toggles flip Standing3D <-> FlatOnMap.
        assert!(toggle_layer_3d_orientation(&mut pin));
        assert_eq!(pin.anchor().unwrap().orientation, OrientationMode::Standing3D);
        assert!(toggle_layer_3d_orientation(&mut pin));
        assert_eq!(pin.anchor().unwrap().orientation, OrientationMode::FlatOnMap);
        assert!(toggle_layer_3d_orientation(&mut pin));
        assert_eq!(pin.anchor().unwrap().orientation, OrientationMode::Standing3D);

        // Non-anchored vector layer returns false and stays unchanged.
        let mut route = Layer::new(
            "Route",
            5.0,
            LayerKind::Route {
                points: vec![[0.0, 0.0], [1.0, 1.0]],
                style: RouteStyle::default(),
                draw_on_s: None,
                curved_arc: false,
                bezier_nodes: Vec::new(),
            },
        );
        assert!(!toggle_layer_3d_orientation(&mut route));
    }

    #[test]
    fn toggle_layer_expanded_set_adds_and_removes_ids() {
        let mut expanded = HashSet::new();
        assert!(!expanded.contains("layer-a"));
        assert!(toggle_layer_expanded_set(&mut expanded, "layer-a"));
        assert!(expanded.contains("layer-a"));
        assert!(toggle_layer_expanded_set(&mut expanded, "layer-b"));
        assert_eq!(expanded.len(), 2);
        assert!(!toggle_layer_expanded_set(&mut expanded, "layer-a"));
        assert!(!expanded.contains("layer-a"));
        assert!(expanded.contains("layer-b"));
    }

    #[test]
    fn resolve_k_shortcut_target_dispatches_anchored_to_layer_else_camera() {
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
        let mut scene = Project::default_portrait("K Test").scenes.remove(0);
        scene.layers.push(Layer::new(
            "Pin",
            5.0,
            LayerKind::Pin {
                label: "Pin".into(),
                anchor,
                color: [255, 255, 255, 255],
                radius_px: 8.0,
                marker_style: tc_core::project::PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: tc_core::project::default_pulse_period_s(),
                pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                pulse_rings: tc_core::project::default_pulse_rings(),
            },
        ));
        scene.layers.push(Layer::new(
            "Text",
            5.0,
            LayerKind::Text {
                text: "Hello".into(),
                anchor,
                style: tc_core::project::TextStyle::default(),
                path_points: Vec::new(),
            },
        ));
        scene.layers.push(Layer::new(
            "Image",
            5.0,
            LayerKind::Image {
                path: "icon.png".into(),
                anchor,
                width_px: 64.0,
                height_px: 64.0,
                path_layer_id: None,
            },
        ));
        scene.layers.push(Layer::new(
            "Polygon",
            5.0,
            LayerKind::Polygon {
                rings: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]],
                style: PolygonStyle::default(),
                draw_on_s: None,
                bezier_nodes: Vec::new(),
            },
        ));
        scene.layers.push(Layer::new(
            "Route",
            5.0,
            LayerKind::Route {
                points: vec![[0.0, 0.0], [1.0, 1.0]],
                style: RouteStyle::default(),
                draw_on_s: None,
                curved_arc: false,
                bezier_nodes: Vec::new(),
            },
        ));

        // Camera (None) and out-of-bounds dispatch to Camera
        assert_eq!(resolve_k_shortcut_target(&scene, None), KeyframeShortcutTarget::Camera);
        assert_eq!(resolve_k_shortcut_target(&scene, Some(99)), KeyframeShortcutTarget::Camera);
        // Anchored layers dispatch to Layer
        assert_eq!(resolve_k_shortcut_target(&scene, Some(0)), KeyframeShortcutTarget::Layer);
        assert_eq!(resolve_k_shortcut_target(&scene, Some(1)), KeyframeShortcutTarget::Layer);
        assert_eq!(resolve_k_shortcut_target(&scene, Some(2)), KeyframeShortcutTarget::Layer);
        // Non-anchored vector layers dispatch to Camera
        assert_eq!(resolve_k_shortcut_target(&scene, Some(3)), KeyframeShortcutTarget::Camera);
        assert_eq!(resolve_k_shortcut_target(&scene, Some(4)), KeyframeShortcutTarget::Camera);
    }

    #[test]
    fn upsert_camera_keyframe_preserves_existing_bezier_within_tolerance() {
        let custom = EasingKind::CubicBezier([0.16, 1.0, 0.30, 1.0]);
        let mut kfs = vec![
            mk_kf(0.0, 100.0, EasingKind::Linear),
            mk_kf(2.0, 106.8, custom),
            mk_kf(5.0, 120.0, EasingKind::EaseOut),
        ];
        let cam_updated = CameraState {
            lon: 110.0,
            lat: -7.5,
            zoom: 7.2,
            pitch: 25.0,
            bearing: 15.0,
            roll: -2.0,
            fov: 48.0,
        };

        // Within 0.03s of t = 2.0: replaces position and preserves CubicBezier easing
        upsert_camera_keyframe(&mut kfs, 2.02, cam_updated);
        assert_eq!(kfs.len(), 3);
        assert!((kfs[1].t - 2.02).abs() < 1e-6);
        assert_eq!(kfs[1].lon, 110.0);
        assert_eq!(kfs[1].ease, custom);

        // Farther than 0.03s from any existing keyframe: inserts with SmoothFlyTo
        upsert_camera_keyframe(&mut kfs, 3.5, cam_updated);
        assert_eq!(kfs.len(), 4);
        assert_eq!(kfs[2].t, 3.5);
        assert_eq!(kfs[2].ease, EasingKind::SmoothFlyTo);
    }

    #[test]
    fn generate_orbit_keyframes_splits_360_and_neg_180_into_le_90_deg_linear_steps() {
        let start_cam = CameraState {
            lon: 106.8,
            lat: -6.2,
            zoom: 7.0,
            pitch: 10.0,
            bearing: 20.0,
            roll: -1.5,
            fov: 46.0,
        };

        // 360 deg orbit -> 4 segments (5 keyframes), each step <= 90 deg, all timestamps clamped.
        let kfs_360 = generate_orbit_keyframes(start_cam, 2.0, 4.0, 360.0, 42.0, 10.0);
        assert_eq!(kfs_360.len(), 5);
        assert!((kfs_360[0].t - 2.0).abs() < 1e-6);
        assert!((kfs_360[4].t - 6.0).abs() < 1e-6);
        let mut accum_pos = 0.0;
        for w in kfs_360.windows(2) {
            let d = tc_anim::camera::shortest_angle_delta(w[0].bearing, w[1].bearing);
            assert!(d > 0.0 && d <= 90.0 + 1e-6, "expected positive step <= 90, got {d}");
            assert_eq!(w[0].ease, EasingKind::Linear);
            accum_pos += d;
        }
        assert!((accum_pos - 360.0).abs() < 1e-6);
        for k in &kfs_360 {
            assert!((k.lon - 106.8).abs() < 1e-6);
            assert!((k.lat - (-6.2)).abs() < 1e-6);
            assert!((k.zoom - 7.0).abs() < 1e-6);
            assert!((k.roll - (-1.5)).abs() < 1e-6);
            assert!((k.fov - 46.0).abs() < 1e-6);
            assert!(k.t >= 0.0 && k.t <= 10.0);
        }
        assert!((kfs_360[0].pitch - 10.0).abs() < 1e-6);
        assert!((kfs_360[4].pitch - 42.0).abs() < 1e-6);

        // -180 deg orbit starting near end of timeline clamps timestamps to max_t = 5.0.
        let kfs_neg180 = generate_orbit_keyframes(start_cam, 3.0, 6.0, -180.0, 42.0, 5.0);
        assert_eq!(kfs_neg180.len(), 3);
        let mut accum_neg = 0.0;
        for w in kfs_neg180.windows(2) {
            let d = tc_anim::camera::shortest_angle_delta(w[0].bearing, w[1].bearing);
            assert!(d < 0.0 && d >= -90.0 - 1e-6, "expected negative step >= -90, got {d}");
            assert_eq!(w[0].ease, EasingKind::Linear);
            accum_neg += d;
        }
        assert!((accum_neg - (-180.0)).abs() < 1e-6);
        for k in &kfs_neg180 {
            assert!(k.t >= 0.0 && k.t <= 5.0);
        }
        assert!((kfs_neg180[2].t - 5.0).abs() < 1e-6);
    }

    #[test]
    fn insert_orbit_keyframes_replaces_within_tolerance_sorts_and_selects() {
        let mut existing = vec![
            mk_kf(0.0, 100.0, EasingKind::SmoothFlyTo),
            mk_kf(2.01, 102.0, EasingKind::EaseIn), // within 0.03s of 2.0 -> replaced
            mk_kf(8.0, 108.0, EasingKind::EaseOut),
        ];
        let start_cam = CameraState {
            lon: 110.0,
            lat: -2.0,
            zoom: 6.0,
            pitch: 30.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
        };
        let orbit = generate_orbit_keyframes(start_cam, 2.0, 2.0, 180.0, 42.0, 10.0);
        let sel = insert_camera_kfs_batch(&mut existing, orbit);
        assert_eq!(existing.len(), 5); // 0.0, 2.0, 3.0, 4.0, 8.0
        assert_eq!(sel, BTreeSet::from([1, 2, 3]));
        assert!((existing[1].lon - 110.0).abs() < 1e-6);
        assert!((existing[4].t - 8.0).abs() < 1e-6);
    }

    #[test]
    fn playback_repaint_delay_returns_remaining_budget_or_none_when_overrun() {
        let target = Duration::from_millis(33);
        assert_eq!(
            playback_repaint_delay(Duration::from_millis(10), target),
            Some(Duration::from_millis(23))
        );
        assert_eq!(playback_repaint_delay(target, target), None);
        assert_eq!(
            playback_repaint_delay(Duration::from_millis(50), target),
            None
        );
    }

    #[test]
    fn resolve_preview_assets_resolves_all_relative_slots_without_mutating_originals() {
        use std::borrow::Cow;
        use std::path::Path;
        use tc_core::project::{
            Anchor, BackgroundMode, CalloutStyle, Layer, LayerKind, MapBackground,
            OrientationMode, Overlay2DStyle, PolygonStyle, PostFxSettings, Scene,
        };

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

        assert_eq!(
            r_bg.image_path.as_deref(),
            Some(base.join("assets/default_bg.png").as_path())
        );
        assert_eq!(
            r_fx.watermark_path.as_deref(),
            Some(base.join("assets/wm.png").as_path())
        );
        assert_eq!(
            r_scene.background.as_ref().unwrap().image_path.as_deref(),
            Some(base.join("assets/scene_bg.png").as_path())
        );
    match &r_scene.layers[0].kind {
        LayerKind::Image { path, .. } => assert_eq!(*path, base.join("assets/ship.png")),
        _ => panic!("expected image"),
    }
    match &r_scene.layers[1].kind {
        LayerKind::Image { path, .. } => assert_eq!(*path, abs_img),
        _ => panic!("expected abs image"),
    }
        match &r_scene.layers[2].kind {
            LayerKind::Polygon { style, .. } => {
                assert_eq!(
                    style.fill_image_path.as_deref(),
                    Some(base.join("assets/tex.png").as_path())
                );
            }
            _ => panic!("expected polygon"),
        }
        match &r_scene.layers[3].kind {
            LayerKind::Callout { style, .. } => {
                assert_eq!(
                    style.image_path.as_deref(),
                    Some(base.join("assets/card.png").as_path())
                );
            }
            _ => panic!("expected callout"),
        }
        match &r_scene.layers[4].kind {
            LayerKind::Overlay2D { style, .. } => {
                assert_eq!(
                    style.image_path.as_deref(),
                    Some(base.join("assets/ov.png").as_path())
                );
            }
            _ => panic!("expected overlay2d"),
        }

        // Originals remain portable relative paths.
        assert_eq!(
            bg.image_path.as_deref(),
            Some(Path::new("assets/default_bg.png"))
        );
        assert_eq!(
            post_fx.watermark_path.as_deref(),
            Some(Path::new("assets/wm.png"))
        );

        // Unsaved project (base_dir = None) returns borrowed originals unchanged.
        let (u_scene, u_bg, u_fx) = resolve_preview_assets(&scene, &bg, &post_fx, None);
        assert!(matches!(u_scene, Cow::Borrowed(_)));
        assert!(matches!(u_bg, Cow::Borrowed(_)));
        assert!(matches!(u_fx, Cow::Borrowed(_)));
    }

    #[test]
    fn save_project_prompts_save_as_when_project_path_is_none() {
        let existing = std::path::Path::new("C:/projects/demo.terracraft.json");
        assert!(should_prompt_save_as(false, None));
        assert!(should_prompt_save_as(true, None));
        assert!(should_prompt_save_as(true, Some(existing)));
        assert!(!should_prompt_save_as(false, Some(existing)));

        assert_eq!(
            suggested_project_save_filename(Some("My_Bundle")),
            "My_Bundle.terracraft.json"
        );
        assert_eq!(
            suggested_project_save_filename(Some("  ")),
            "project.terracraft.json"
        );
        assert_eq!(
            suggested_project_save_filename(None),
            "project.terracraft.json"
        );
    }

    #[test]
    fn export_filename_and_drop_filter_helpers_work() {
        assert_eq!(
            suggested_export_filename(Some("VOC_Short"), "Ignored Title", "mp4", "terracraft_export"),
            "VOC_Short.mp4"
        );
        assert_eq!(
            suggested_export_filename(None, "History of Majapahit!", ".ZIP", "terracraft_bundle"),
            "History_of_Majapahit.zip"
        );
        assert_eq!(
            suggested_export_filename(None, "!!!", "zip", "terracraft_bundle"),
            "terracraft_bundle.zip"
        );
        assert!(is_zip_path(std::path::Path::new("bundle.ZIP")));
        assert!(!is_zip_path(std::path::Path::new("project.terracraft.json")));
        assert!(is_supported_project_drop_path(std::path::Path::new("a/b.zip")));
        assert!(is_supported_project_drop_path(std::path::Path::new("a/b.terracraft.json")));
        assert!(is_supported_project_drop_path(std::path::Path::new("a/b.JSON")));
        assert!(!is_supported_project_drop_path(std::path::Path::new("a/b.mp4")));
    }

    #[test]
    fn compact_path_label_preserves_short_and_elides_long_paths() {
        assert_eq!(compact_path_label("", 20), "Not selected");
        assert_eq!(compact_path_label("   ", 20), "Not selected");
        assert_eq!(
            compact_path_label("C:\\out\\video.mp4", 40),
            "C:\\out\\video.mp4"
        );
        let long = "G:\\My Drive\\TerraCraft\\Bundles\\2026\\majapahit_episode_01.zip";
        let shortened = compact_path_label(long, 32);
        assert!(shortened.chars().count() <= 32, "got len {}: {shortened}", shortened.chars().count());
        assert!(shortened.contains('…'), "expected ellipsis in {shortened}");
        assert!(
            shortened.ends_with("majapahit_episode_01.zip"),
            "expected filename tail preserved, got {shortened}"
        );
        // Very narrow budget still respects max_chars and handles Unicode safely.
        let unicode = "G:\\My Drive\\Peta Nusantara\\éxport_🌏.mp4";
        let tiny = compact_path_label(unicode, 12);
        assert!(tiny.chars().count() <= 12);
    }

    #[test]
    fn sync_export_target_path_preserves_dir_and_updates_filename() {
        let last_dir = std::path::Path::new("D:\\Exports\\Batch2");
        assert_eq!(
            sync_export_target_path("C:\\Old\\ep1.zip", Some(last_dir), "ep2.zip"),
            last_dir.join("ep2.zip").to_string_lossy()
        );
        // Empty last_dir falls back to parent of current_path.
        assert_eq!(
            sync_export_target_path(
                "C:\\Old\\ep1.mp4",
                Some(std::path::Path::new("")),
                "ep2.mp4"
            ),
            std::path::Path::new("C:\\Old")
                .join("ep2.mp4")
                .to_string_lossy()
        );
        assert_eq!(
            sync_export_target_path("D:\\Out\\ep1.zip", None, "ep2.zip"),
            std::path::Path::new("D:\\Out")
                .join("ep2.zip")
                .to_string_lossy()
        );
        // No parent dir returns bare suggested filename.
        assert_eq!(sync_export_target_path("ep1.mp4", None, "ep2.mp4"), "ep2.mp4");
        assert_eq!(sync_export_target_path("", None, "ep2.zip"), "ep2.zip");
    }

    #[test]
    fn paths_refer_to_same_file_distinguishes_folder_and_matches_normalized() {
        let tmp = std::env::temp_dir().join(format!("tc_zip02_test_{}", Uuid::new_v4()));
        let dir_a = tmp.join("folder_a");
        let dir_b = tmp.join("folder_b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        let file_a = dir_a.join("demo.zip");
        let file_b = dir_b.join("demo.zip");
        std::fs::write(&file_a, b"a").unwrap();
        std::fs::write(&file_b, b"b").unwrap();

        assert!(paths_refer_to_same_file(&file_a, &file_a));
        assert!(paths_refer_to_same_file(
            &file_a,
            &dir_a.join("..").join("folder_a").join("demo.zip")
        ));
        assert!(!paths_refer_to_same_file(&file_a, &file_b));

        #[cfg(windows)]
        {
            let upper = PathBuf::from(file_a.to_string_lossy().to_uppercase());
            assert!(paths_refer_to_same_file(&file_a, &upper));
            let missing_a = PathBuf::from("C:\\Projects\\FolderA\\Episode.ZIP");
            let missing_b = PathBuf::from("c:/projects/foldera/./episode.zip");
            let missing_c = PathBuf::from("c:/projects/folderb/episode.zip");
            assert!(paths_refer_to_same_file(&missing_a, &missing_b));
            assert!(!paths_refer_to_same_file(&missing_a, &missing_c));
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn start_screen_error_message_filters_only_open_and_drop_errors() {
        assert_eq!(start_screen_error_message("Ready"), None);
        assert_eq!(start_screen_error_message("Newer auto-save found"), None);
        assert_eq!(start_screen_error_message("Project closed"), None);
        assert_eq!(start_screen_error_message("   "), None);
        assert_eq!(
            start_screen_error_message("Open failed: invalid json"),
            Some("Open failed: invalid json")
        );
        assert_eq!(
            start_screen_error_message("Open zip failed: missing project.json"),
            Some("Open zip failed: missing project.json")
        );
        assert_eq!(
            start_screen_error_message(
                "Unsupported dropped file (use .zip, .terracraft.json, or .json)"
            ),
            Some("Unsupported dropped file (use .zip, .terracraft.json, or .json)")
        );
    }
}
