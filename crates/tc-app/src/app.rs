use crate::audio_play::PreviewAudio;
use crate::panels;
use crate::theme;
use crate::viewport::{handle_viewport_interactions, screen_to_lonlat, DrawTool};
use eframe::egui;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tc_anim::anchor::{evaluate_layer_keyframe, project_anchor};
use tc_anim::camera::{evaluate_camera, CameraState};
use tc_core::history::HistoryStack;
use tc_core::project::{
    Anchor, CameraKeyframe, EasingKind, Layer, LayerKeyframe, LayerKind, OrientationMode,
    PolygonStyle, Project, RouteStyle, Scene,
};
use tc_core::storage::{load_project, save_project_atomic, write_autosave};
use tc_export::mp4::{export_project_mp4, ExportProgress, ExportSettings};
use tc_geo::formats::{import_geo_file, GeoGeometry};
use tc_geo::search::{SearchClient, SearchResult};
use tc_render::scene::{RenderConfig, SceneRenderer};
use tc_tiles::basemap::basemap_by_id;
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::TileManager;

pub struct ExportState {
    pub open_dialog: bool,
    pub output_path: String,
    pub crf: u8,
    pub running: bool,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<Mutex<Option<ExportProgress>>>,
    pub status: Arc<Mutex<String>>,
}

pub struct TerraCraftApp {
    pub rt: tokio::runtime::Runtime,
    pub project: Project,
    pub project_path: Option<PathBuf>,
    pub history: HistoryStack,
    pub active_scene_idx: usize,
    pub selected_layer_idx: Option<usize>,
    pub selected_kf_idx: Option<usize>,
    pub playhead_s: f64,
    pub playing: bool,
    pub last_tick: Instant,
    pub last_autosave: Instant,
    pub camera_override: Option<CameraState>,
    pub tool: DrawTool,
    pub draft_points: Vec<[f64; 2]>,
    pub tiles: TileManager,
    pub search_client: SearchClient,
    pub search_query: String,
    pub search_results: Arc<Mutex<Vec<SearchResult>>>,
    pub search_busy: Arc<AtomicBool>,
    pub status_msg: String,
    pub audio: PreviewAudio,
    pub renderer: SceneRenderer,
    pub preview_tex: Option<egui::TextureHandle>,
    pub export: ExportState,
    pub pending_boundary: Arc<Mutex<Option<(String, Vec<Vec<[f64; 2]>>)>>>,
    pub boundary_status: Arc<Mutex<Option<String>>>,
    pub hover_preview_query: Option<String>,
    pub hover_preview_rings: Arc<Mutex<Option<(String, Vec<Vec<[f64; 2]>>)>>>,
    pub dragging_layer_idx: Option<usize>,
    pub cached_tile_mb: f64,
    pub last_cache_check: Instant,
    pub last_disk_mtime: Option<SystemTime>,
    pub last_mtime_check: Instant,
}

impl TerraCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
        let cache_dir = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("cache");
        let tiles = TileManager::new(
            DiskTileCache::new(cache_dir.join("tiles"), 2048 * 1024 * 1024),
            4,
        );
        let cached_tile_mb = tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
        let search_client = SearchClient::new(cache_dir.join("geo"));
        let wgpu_state = cc.wgpu_render_state.as_ref().expect("wgpu render state");
        let renderer = SceneRenderer::new(
            &wgpu_state.device,
            &wgpu_state.queue,
            wgpu::TextureFormat::Rgba8Unorm,
        );

        let default_out = std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("out")
            .join("terracraft_export.mp4")
            .to_string_lossy()
            .to_string();

        Self {
            rt,
            project: Project::default_portrait("Untitled Map"),
            project_path: None,
            history: HistoryStack::new(40),
            active_scene_idx: 0,
            selected_layer_idx: None,
            selected_kf_idx: None,
            playhead_s: 0.0,
            playing: false,
            last_tick: Instant::now(),
            last_autosave: Instant::now(),
            camera_override: None,
            tool: DrawTool::Navigate,
            draft_points: Vec::new(),
            tiles,
            search_client,
            search_query: String::new(),
            search_results: Arc::new(Mutex::new(Vec::new())),
            search_busy: Arc::new(AtomicBool::new(false)),
            status_msg: "Ready".into(),
            audio: PreviewAudio::new(),
            renderer,
            preview_tex: None,
            export: ExportState {
                open_dialog: false,
                output_path: default_out,
                crf: 18,
                running: false,
                cancel: Arc::new(AtomicBool::new(false)),
                progress: Arc::new(Mutex::new(None)),
                status: Arc::new(Mutex::new(String::new())),
            },
            pending_boundary: Arc::new(Mutex::new(None)),
            boundary_status: Arc::new(Mutex::new(None)),
            hover_preview_query: None,
            hover_preview_rings: Arc::new(Mutex::new(None)),
            dragging_layer_idx: None,
            cached_tile_mb,
            last_cache_check: Instant::now(),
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

    pub fn current_camera(&self) -> CameraState {
        if let Some(ov) = self.camera_override {
            ov
        } else {
            evaluate_camera(&self.active_scene().camera_keyframes, self.playhead_s)
        }
    }

    pub fn record_snapshot(&mut self, prev: Project) {
        let next = self.project.clone();
        self.history.push(prev, next);
    }

    pub fn add_camera_keyframe(&mut self) {
        let prev = self.project.clone();
        let cam = self.current_camera();
        let t = self.playhead_s;
        let scene = self.active_scene_mut();
        scene.camera_keyframes.retain(|k| (k.t - t).abs() > 0.03);
        scene.camera_keyframes.push(CameraKeyframe {
            t,
            lon: cam.lon,
            lat: cam.lat,
            zoom: cam.zoom,
            pitch: cam.pitch,
            bearing: cam.bearing,
            roll: cam.roll,
            fov: cam.fov,
            ease: EasingKind::SmoothFlyTo,
        });
        scene
            .camera_keyframes
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        self.camera_override = None;
        self.record_snapshot(prev);
        self.status_msg = format!("Added keyframe at {:.2}s", t);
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
                let rings = match feat.geometry {
                    GeoGeometry::Polygon(r) => r,
                    GeoGeometry::LineString(pts) => vec![pts],
                    GeoGeometry::Point(_) => Vec::new(),
                };
                if !rings.is_empty() {
                    *slot.lock().unwrap() = Some((q_clone, rings));
                    return;
                }
            }
            *slot.lock().unwrap() = None;
        });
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
                    let rings = match feat.geometry {
                        GeoGeometry::Polygon(r) => r,
                        GeoGeometry::LineString(pts) => vec![pts],
                        GeoGeometry::Point(_) => Vec::new(),
                    };
                    if !rings.is_empty() {
                        *pending.lock().unwrap() = Some((feat.name.unwrap_or(trimmed), rings));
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
                                    },
                                    color: [125, 225, 255, 255],
                                    radius_px: 10.0,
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
        let target = if force_dialog || self.project_path.is_none() {
            rfd::FileDialog::new()
                .add_filter("TerraCraft Project", &["terracraft.json", "json"])
                .set_file_name("project.terracraft.json")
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
            .add_filter("TerraCraft Project", &["terracraft.json", "json"])
            .pick_file()
        {
            match load_project(&path) {
                Ok(p) => {
                    self.project = p;
                    self.project_path = Some(path.clone());
                    self.last_disk_mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
                    self.last_mtime_check = Instant::now();
                    self.active_scene_idx = 0;
                    self.selected_layer_idx = None;
                    self.playhead_s = 0.0;
                    self.camera_override = None;
                    self.status_msg = format!("Opened {}", path.display());
                }
                Err(e) => self.status_msg = format!("Open failed: {e}"),
            }
        }
    }

    pub fn start_export(&mut self) {
        if self.export.running {
            return;
        }
        let project = self.project.clone();
        let tiles = self.tiles.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = self.export.progress.clone();
        let status = self.export.status.clone();
        let settings = ExportSettings {
            output_path: PathBuf::from(&self.export.output_path),
            crf: self.export.crf,
            preset: "medium".into(),
            wait_for_tiles_timeout: Duration::from_secs(6),
            fetch_online_tiles: true,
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

    pub fn finish_draft_shape(&mut self) {
        if self.draft_points.len() < 2 {
            self.draft_points.clear();
            return;
        }
        let prev = self.project.clone();
        let dur = self.active_scene().duration_s;
        let pts = std::mem::take(&mut self.draft_points);
        let layer = match self.tool {
            DrawTool::DrawPolygon if pts.len() >= 3 => Layer::new(
                "Custom Polygon",
                dur,
                LayerKind::Polygon {
                    rings: vec![pts],
                    style: PolygonStyle::default(),
                    draw_on_s: None,
                },
            ),
            DrawTool::DrawRoute => Layer::new(
                "Custom Route",
                dur,
                LayerKind::Route {
                    points: pts,
                    style: RouteStyle::default(),
                    draw_on_s: Some((0.0, dur.min(3.0))),
                    curved_arc: false,
                },
            ),
            _ => return,
        };
        self.active_scene_mut().layers.push(layer);
        self.tool = DrawTool::Navigate;
        self.record_snapshot(prev);
        self.status_msg = "Added drawn shape".into();
    }
}

impl eframe::App for TerraCraftApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64();
        self.last_tick = now;

        // Absorb completed async boundary fetches
        let boundary = self.pending_boundary.lock().unwrap().take();
        if let Some((name, rings)) = boundary {
            let prev = self.project.clone();
            let dur = self.active_scene().duration_s;
            self.active_scene_mut().layers.push(Layer::new(
                name.clone(),
                dur,
                LayerKind::Polygon {
                    rings,
                    style: PolygonStyle::default(),
                    draw_on_s: None,
                },
            ));
            self.record_snapshot(prev);
            self.status_msg = format!("Highlighted '{name}'");
        }
        if let Some(msg) = self.boundary_status.lock().unwrap().take() {
            self.status_msg = msg;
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

        // Periodic auto-save every 60s
        if let Some(ref p) = self.project_path {
            if now.duration_since(self.last_autosave) >= Duration::from_secs(60) {
                let _ = write_autosave(p, &self.project);
                self.last_autosave = now;
            }
        }
        // Refresh cached tile folder size every 4 seconds (avoid per-frame disk walk)
        if now.duration_since(self.last_cache_check) >= Duration::from_secs(4) {
            self.cached_tile_mb = self.tiles.cache_size_bytes() as f64 / (1024.0 * 1024.0);
            self.last_cache_check = now;
        }
        // Poll for external .terracraft.json edits (e.g. from tc-mcp) every ~1.0s when idle
        if let Some(ref p) = self.project_path {
            if !self.playing && self.dragging_layer_idx.is_none() && !self.export.running {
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
                                self.status_msg = "Reloaded external changes".into();
                            }
                            // Silently ignore transient read/parse errors mid-write and retry next tick.
                        }
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(1000));
            }
        }

        // Hotkeys
        if !ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Space)) {
                self.playing = !self.playing;
                if self.playing {
                    self.camera_override = None;
                    self.audio.play_from(&self.project.audio_tracks, self.playhead_s);
                } else {
                    self.audio.stop();
                }
            }
            if ctx.input(|i| i.key_pressed(egui::Key::K)) {
                self.add_camera_keyframe();
            }
            if ctx.input(|i| i.key_pressed(egui::Key::N)) {
                let mut cam = self.current_camera();
                cam.bearing = 0.0;
                cam.pitch = 0.0;
                self.camera_override = Some(cam);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
                self.save_project(false);
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Z)) {
                if let Some(prev) = self.history.undo(self.project.clone()) {
                    self.project = prev;
                    self.status_msg = "Undo".into();
                }
            }
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Y)) {
                if let Some(next) = self.history.redo(self.project.clone()) {
                    self.project = next;
                    self.status_msg = "Redo".into();
                }
            }
        }

        // Advance playback clock
        if self.playing {
            let dur = self.active_scene().duration_s.max(0.1);
            self.playhead_s += dt;
            if self.playhead_s >= dur {
                self.playhead_s = 0.0;
                self.playing = false;
                self.audio.stop();
            } else {
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }

        panels::draw_top_bar(self, ctx);
        panels::draw_tool_bar(self, ctx);
        panels::draw_right_dock(self, ctx);
        crate::timeline::draw_bottom_timeline(self, ctx);
        panels::draw_export_modal(self, ctx);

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

            // Direct manipulation: drag any anchored Pin/Text/Image right on the canvas
            // (in Move mode for selected layer, OR in Pan mode when grabbing directly on an element!)
            let mut dragged_layer = false;
            let primary_down = ui.input(|i| i.pointer.primary_down());
            if !primary_down {
                self.dragging_layer_idx = None;
            }
            if response.drag_started_by(egui::PointerButton::Primary) {
                if self.tool == DrawTool::MoveLayer {
                    self.dragging_layer_idx = self.selected_layer_idx;
                } else if self.tool == DrawTool::Navigate {
                    if let Some(pos) = response.interact_pointer_pos() {
                        let scene_idx = self.active_scene_idx.min(self.project.scenes.len().saturating_sub(1));
                        let scene = &self.project.scenes[scene_idx];
                        let mut hit: Option<(usize, f32)> = None;
                        for (i, layer) in scene.layers.iter().enumerate() {
                            if !layer.visible || layer.locked || self.playhead_s < layer.in_s || self.playhead_s > layer.out_s {
                                continue;
                            }
                            let Some(base_anchor) = layer.anchor() else { continue };
                            let eff = if let Some(kf) = evaluate_layer_keyframe(&layer.keyframes, self.playhead_s) {
                                Anchor {
                                    lon: kf.lon,
                                    lat: kf.lat,
                                    height: kf.height,
                                    orientation: base_anchor.orientation,
                                    ref_zoom: base_anchor.ref_zoom,
                                    scale_with_zoom: base_anchor.scale_with_zoom,
                                }
                            } else {
                                *base_anchor
                            };
                            if let Some(tx) = project_anchor(&cam, &eff, None, vw, vh) {
                                let sp = egui::pos2(rect.left() + tx.screen_pos.x, rect.top() + tx.screen_pos.y);
                                let dist = sp.distance(pos);
                                if dist <= 28.0 && hit.map(|(_, best)| dist < best).unwrap_or(true) {
                                    hit = Some((i, dist));
                                }
                            }
                        }
                        if let Some((i, _)) = hit {
                            self.selected_layer_idx = Some(i);
                            self.dragging_layer_idx = Some(i);
                        }
                    }
                }
            }
            if let (Some(idx), true, Some(pos)) = (
                self.dragging_layer_idx,
                response.dragged_by(egui::PointerButton::Primary),
                response.interact_pointer_pos(),
            ) {
                if let Some([lon, lat]) = screen_to_lonlat(pos, rect, &cam) {
                    let t = self.playhead_s;
                    if let Some(layer) = self.active_scene_mut().layers.get_mut(idx) {
                        if let Some(anchor) = layer.anchor_mut() {
                            anchor.lon = lon;
                            anchor.lat = lat;
                            dragged_layer = true;
                        }
                        if let Some(kf) = layer.keyframes.iter_mut().find(|k| (k.t - t).abs() < 0.08) {
                            kf.lon = lon;
                            kf.lat = lat;
                        }
                    }
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                }
            }
            if !dragged_layer
                && handle_viewport_interactions(ui, rect, &response, &mut cam, self.tool, &mut self.draft_points)
            {
                self.camera_override = Some(cam);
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
            if let Some((pq, prings)) = self.hover_preview_rings.lock().unwrap().as_ref() {
                if self.hover_preview_query.as_deref() == Some(pq.as_str()) {
                    let mut cloned = self.project.scenes[scene_idx].clone();
                    cloned.layers.push(Layer::new(
                        "__hover_preview__",
                        cloned.duration_s.max(1000.0),
                        LayerKind::Polygon {
                            rings: prings.clone(),
                            style: PolygonStyle {
                                fill: [80, 215, 255, 65],
                                stroke: [110, 235, 255, 240],
                                stroke_width: 3.0,
                                glow: 8.0,
                                dim_outside: 0.0,
                                mainland_only: false,
                                min_island_ratio: 0.0,
                            },
                            draw_on_s: None,
                        },
                    ));
                    preview_scene_opt = Some(cloned);
                }
            }
            let scene = preview_scene_opt
                .as_ref()
                .unwrap_or(&self.project.scenes[scene_idx]);
            let bg = scene.effective_background(&self.project.settings);
            let rt_handle = self.rt.handle();
            let pixmap = self.renderer.compose_pixmap(
                scene,
                self.playhead_s,
                &cam,
                basemap,
                &self.tiles,
                Some(rt_handle),
                bg,
                cfg,
            );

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

            // Show anchor crosshair ONLY when Move tool is active or while actively dragging an element
            let show_crosshair = (self.tool == DrawTool::MoveLayer || self.dragging_layer_idx.is_some()) && !self.playing;
            if show_crosshair {
                if let Some(idx) = self.selected_layer_idx {
                    if let Some(layer) = self.active_scene().layers.get(idx) {
                        if let Some(base_anchor) = layer.anchor() {
                            let eff = if let Some(kf) = evaluate_layer_keyframe(&layer.keyframes, self.playhead_s) {
                                Anchor {
                                    lon: kf.lon,
                                    lat: kf.lat,
                                    height: kf.height,
                                    orientation: base_anchor.orientation,
                                    ref_zoom: base_anchor.ref_zoom,
                                    scale_with_zoom: base_anchor.scale_with_zoom,
                                }
                            } else {
                                *base_anchor
                            };
                            if let Some(tx) = project_anchor(&cam, &eff, None, vw, vh) {
                                let sp = egui::pos2(rect.left() + tx.screen_pos.x, rect.top() + tx.screen_pos.y);
                                let col = egui::Color32::from_rgb(90, 225, 255);
                                painter.circle_stroke(sp, 14.0, egui::Stroke::new(1.5_f32, col));
                                painter.line_segment([sp + egui::vec2(-18.0, 0.0), sp + egui::vec2(18.0, 0.0)], egui::Stroke::new(1.0_f32, col));
                                painter.line_segment([sp + egui::vec2(0.0, -18.0), sp + egui::vec2(0.0, 18.0)], egui::Stroke::new(1.0_f32, col));
                            }
                        }
                    }
                }
            }
        });
    }
}
