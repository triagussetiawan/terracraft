use crate::app::TerraCraftApp;
use crate::graph_editor::{draw_graph_editor, easing_to_bezier_points};
use crate::theme::{
    self, active_properties_mode, aspect_fps_label, camera_with_reset_view,
    filter_and_rank_search_results, primary_cta_button, truncate_chars, PropertiesMode,
};
use crate::viewport::{DrawTool, PenKind};
use eframe::egui::{self, CornerRadius, Margin, Stroke};
use std::sync::atomic::Ordering;
use tc_core::project::{
    Anchor, AudioRole, AudioTrack, BackgroundMode, BlendModeKind, CalloutPreset, CalloutStyle,
    CameraShakeEvent, EasingKind, EntranceAnim, FontFamily, GraticuleSettings, IdleAnim, Layer,
    LayerKind, MapStyle, OrientationMode, Overlay2DPreset, Overlay2DStyle, PinMarkerStyle,
    PolygonStyle, Project, ProjectionMode, RouteStyle, Scene, TerrainSettings, TextStyle,
    WatermarkCorner,
};
use tc_geo::historical::{HistoricalEntity, HISTORICAL_ERAS};
use tc_tiles::basemap::BASEMAPS;
use uuid::Uuid;

fn bar_frame(bottom_border: bool) -> egui::Frame {
    let stroke = if bottom_border {
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
    } else {
        Stroke::NONE
    };
    egui::Frame::NONE
        .fill(theme::PANEL_FILL)
        .stroke(stroke)
        .inner_margin(Margin::symmetric(10, 4))
}

pub fn draw_top_bar(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::TopBottomPanel::top("top_bar")
        .exact_height(34.0)
        .frame(bar_frame(true))
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.strong(egui::RichText::new("TerraCraft").color(theme::TEXT_PRIMARY));
                ui.separator();

                ui.menu_button("File", |ui| {
                    if ui.button("New 9:16 (Short)").clicked() {
                        reset_to_new_project(
                            app,
                            Project::blank_portrait("Untitled Short"),
                            "New 9:16 Short project",
                        );
                        ui.close_menu();
                    }
                    if ui.button("New 16:9 (Long)").clicked() {
                        reset_to_new_project(
                            app,
                            Project::blank_landscape("Untitled Long"),
                            "New 16:9 Long project",
                        );
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Open...").clicked() {
                        app.open_project();
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(app.has_open_project, egui::Button::new("Save"))
                        .clicked()
                    {
                        app.save_project(false);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(app.has_open_project, egui::Button::new("Save As..."))
                        .clicked()
                    {
                        app.save_project(true);
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(app.has_open_project, egui::Button::new("Close Project"))
                        .clicked()
                    {
                        app.close_project();
                        ui.close_menu();
                    }
                });

                if ui
                    .add_enabled(
                        app.has_open_project && app.can_undo(),
                        egui::Button::new("Undo"),
                    )
                    .on_hover_text("Undo last action or Pen point (Ctrl+Z)")
                    .clicked()
                {
                    app.perform_undo();
                }
                if ui
                    .add_enabled(
                        app.has_open_project && app.can_redo(),
                        egui::Button::new("Redo"),
                    )
                    .on_hover_text("Redo last undone action or Pen point (Ctrl+Y)")
                    .clicked()
                {
                    app.perform_redo();
                }

                ui.separator();

                let active_name = app
                    .project
                    .scenes
                    .get(app.active_scene_idx)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Scene 1".into());
                ui.add_enabled_ui(app.has_open_project, |ui| {
                    egui::ComboBox::from_id_salt("scene_selector_combo")
                        .selected_text(truncate_chars(&active_name, 18))
                        .width(126.0)
                        .show_ui(ui, |ui| {
                            for i in 0..app.project.scenes.len() {
                                let name = app.project.scenes[i].name.clone();
                                if ui
                                    .selectable_label(app.active_scene_idx == i, name)
                                    .clicked()
                                {
                                    app.active_scene_idx = i;
                                    app.selected_layer_idx = None;
                                    app.selected_cam_kfs.clear();
                                    app.clear_cam_kf_interaction();
                                    app.selected_audio_idx = None;
                                    app.selected_subtitle_idx = None;
                                    app.playhead_s = 0.0;
                                    app.camera_override = None;
                                }
                            }
                        });
                });
                if ui
                    .add_enabled(app.has_open_project, egui::Button::new("+ Scene"))
                    .on_hover_text("Add a new scene to this project")
                    .clicked()
                {
                    let n = app.project.scenes.len() + 1;
                    app.project
                        .scenes
                        .push(Scene::blank(format!("Scene {n}")));
                    app.active_scene_idx = app.project.scenes.len() - 1;
                    app.selected_layer_idx = None;
                    app.selected_cam_kfs.clear();
                    app.clear_cam_kf_interaction();
                    app.selected_audio_idx = None;
                    app.selected_subtitle_idx = None;
                    app.playhead_s = 0.0;
                    app.camera_override = None;
                    app.status_msg = format!("Added Scene {n}");
                }

                if app.has_open_project {
                    let meta_text = aspect_fps_label(
                        app.project.meta.width,
                        app.project.meta.height,
                        app.project.meta.fps,
                    );
                    ui.label(egui::RichText::new(meta_text).small().color(theme::TEXT_MUTED));
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if ui
                        .add_enabled(app.has_open_project, primary_cta_button("Export MP4"))
                        .clicked()
                    {
                        app.export.open_dialog = true;
                    }
                    ui.add_enabled(
                        app.has_open_project,
                        egui::Checkbox::new(&mut app.project.settings.draft_preview, "Draft FX"),
                    );

                    if app.has_open_project {
                        let max_chars = ((ui.available_width() - 12.0).max(0.0) / 6.4) as usize;
                        if max_chars >= 6 {
                            let shown = truncate_chars(&app.status_msg, max_chars);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(shown).small().color(theme::TEXT_MUTED),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&app.status_msg);
                        }
                    }
                });
            });
        });
}

fn reset_to_new_project(app: &mut TerraCraftApp, project: Project, msg: &str) {
    crate::app::cleanup_zip_temp_dir(&mut app.loaded_zip_temp_dir);
    app.loaded_zip_source_path = None;
    app.loaded_asset_base_dir = None;
    app.loaded_bundle_stem = None;
    app.project = project;
    app.has_open_project = true;
    app.project_path = None;
    app.last_disk_mtime = None;
    app.history = tc_core::history::HistoryStack::new(40);
    app.active_scene_idx = 0;
    app.selected_layer_idx = None;
    app.selected_cam_kfs.clear();
    app.clear_cam_kf_interaction();
    app.selected_audio_idx = None;
    app.selected_subtitle_idx = None;
    app.subtitle_drag_undo_snapshot = None;
    app.map_style_drag_undo_snapshot = None;
    app.post_fx_drag_undo_snapshot = None;
    app.globe_atmo_drag_undo_snapshot = None;
    app.terrain_drag_undo_snapshot = None;
    app.graticule_drag_undo_snapshot = None;
    app.camera_fx_drag_undo_snapshot = None;
    app.effect_drag_undo_snapshot = None;
    app.timeline_zoom = 1.0;
    app.timeline_scroll_s = 0.0;
    app.timeline_drag_layer_idx = None;
    app.expanded_layers.clear();
    app.playhead_s = 0.0;
    app.playing = false;
    app.audio.stop();
    app.camera_override = None;
    app.clear_draft();
    app.dragging_vertex = None;
    app.active_vertex_idx = None;
    app.pending_undo_snapshot = None;
    app.status_msg = msg.into();
    app.sync_export_paths_for_loaded_project();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartScreenAction {
    Open,
    NewPortrait,
    NewLandscape,
}

fn render_start_screen_panel(
    ctx: &egui::Context,
    dragging_files: bool,
    error_msg: Option<&str>,
) -> (Option<StartScreenAction>, egui::Rect, egui::Rect) {
    let border_color = if dragging_files {
        theme::ACCENT_AMBER
    } else {
        theme::BORDER_SUBTLE
    };
    let mut action: Option<StartScreenAction> = None;
    let mut panel_rect = egui::Rect::NOTHING;
    let mut card_rect = egui::Rect::NOTHING;

    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(theme::SURROUND_FILL))
        .show(ctx, |ui| {
            let full = ui.max_rect();
            panel_rect = full;
            let card_w = 400.0_f32.min((full.width() - 32.0).max(240.0));
            let content_w = (card_w - 48.0).max(180.0);
            let est_h = if error_msg.is_some() { 268.0 } else { 216.0 };
            let top_pad = ((full.height() - est_h) * 0.5).max(16.0);
            let side_pad = ((full.width() - card_w) * 0.5).max(16.0);

            ui.add_space(top_pad);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    let frame_resp = egui::Frame::NONE
                        .fill(theme::PANEL_FILL)
                        .stroke(Stroke::new(1.0_f32, border_color))
                        .corner_radius(CornerRadius::same(theme::ROUNDING))
                        .inner_margin(Margin::same(24))
                        .show(ui, |ui| {
                            ui.set_width(content_w);
                            ui.set_max_width(content_w);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 10.0;

                                ui.label(
                                    egui::RichText::new("TerraCraft")
                                        .size(22.0)
                                        .strong()
                                        .color(theme::TEXT_PRIMARY),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "Open a project (.zip or .terracraft.json) or start a blank map.",
                                        )
                                        .color(theme::TEXT_MUTED),
                                    )
                                    .wrap(),
                                );

                                if let Some(err) = error_msg {
                                    egui::Frame::NONE
                                        .fill(egui::Color32::from_rgb(43, 23, 27))
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            egui::Color32::from_rgb(127, 47, 56),
                                        ))
                                        .corner_radius(CornerRadius::same(theme::ROUNDING))
                                        .inner_margin(Margin::symmetric(10, 8))
                                        .show(ui, |ui| {
                                            ui.set_width((content_w - 20.0).max(120.0));
                                            ui.vertical(|ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(err)
                                                            .small()
                                                            .color(egui::Color32::from_rgb(
                                                                255, 180, 180,
                                                            )),
                                                    )
                                                    .wrap(),
                                                );
                                            });
                                        });
                                }

                                ui.add_space(2.0);
                                if ui
                                    .add(
                                        primary_cta_button("Open Project / .zip...")
                                            .min_size(egui::vec2(content_w, 34.0)),
                                    )
                                    .clicked()
                                {
                                    action = Some(StartScreenAction::Open);
                                }

                                let gap = 8.0_f32;
                                let half_w = ((content_w - gap) * 0.5).max(80.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    if ui
                                        .add(
                                            egui::Button::new("New 9:16 (Short)")
                                                .min_size(egui::vec2(half_w, 30.0)),
                                        )
                                        .clicked()
                                    {
                                        action = Some(StartScreenAction::NewPortrait);
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new("New 16:9 (Long)")
                                                .min_size(egui::vec2(half_w, 30.0)),
                                        )
                                        .clicked()
                                    {
                                        action = Some(StartScreenAction::NewLandscape);
                                    }
                                });

                                ui.add_space(2.0);
                                let (hint_text, hint_color) = if dragging_files {
                                    (
                                        "Drop a .zip or .terracraft.json file to open.",
                                        theme::ACCENT_AMBER,
                                    )
                                } else {
                                    (
                                        "Drag and drop a .zip or .terracraft.json file anywhere in this window.",
                                        theme::TEXT_MUTED,
                                    )
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(hint_text).small().color(hint_color),
                                    )
                                    .wrap(),
                                );
                            });
                        });
                    card_rect = frame_resp.response.rect;
                });
            });
        });

    (action, panel_rect, card_rect)
}

pub fn draw_start_screen(app: &mut TerraCraftApp, ctx: &egui::Context) {
    let dragging_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
    let error_msg = crate::app::start_screen_error_message(&app.status_msg).map(str::to_string);
    let (action, _, _) = render_start_screen_panel(ctx, dragging_files, error_msg.as_deref());
    match action {
        Some(StartScreenAction::Open) => app.open_project(),
        Some(StartScreenAction::NewPortrait) => reset_to_new_project(
            app,
            Project::blank_portrait("Untitled Short"),
            "New 9:16 Short project",
        ),
        Some(StartScreenAction::NewLandscape) => reset_to_new_project(
            app,
            Project::blank_landscape("Untitled Long"),
            "New 16:9 Long project",
        ),
        None => {}
    }
}

pub fn draw_tool_bar(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::TopBottomPanel::top("tool_bar")
        .exact_height(32.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL_FILL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                .inner_margin(Margin::symmetric(10, 3)),
        )
        .show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;

                // Mode tools (Select [V] & Pen [P])
                if ui
                    .selectable_label(app.tool == DrawTool::Select, "Select (V)")
                    .on_hover_text(
                        "Pan/zoom map, drag Pin/Text/Image directly, Alt+Drag to force pan, or edit Route/Polygon vertices & Bezier handles",
                    )
                    .clicked()
                {
                    app.tool = DrawTool::Select;
                    app.pen_dragging_node = None;
                    app.pen_drag_target = None;
                    app.pen_press_pos = None;
                }
                if ui
                    .selectable_label(app.tool == DrawTool::Pen, "Pen (P)")
                    .on_hover_text(
                        "Click to place corners, click-and-drag for Cubic Bezier curves | Drag dot / Ctrl+Drag: adjust | Ctrl+Z: Undo | Enter: Finish | Esc: Cancel",
                    )
                    .clicked()
                {
                    app.tool = DrawTool::Pen;
                    app.dragging_vertex = None;
                    app.dragging_layer_idx = None;
                }

                if app.tool == DrawTool::Pen {
                    ui.separator();
                    ui.selectable_value(&mut app.pen_kind, PenKind::Route, "Route")
                        .on_hover_text("Draw an open route or arrow path");
                    ui.selectable_value(&mut app.pen_kind, PenKind::Polygon, "Polygon")
                        .on_hover_text("Draw a closed polygon shape");
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!("{} pts", app.draft_nodes.len()))
                            .small()
                            .color(theme::ACCENT_AMBER),
                    );
                    let can_finish = app.draft_nodes.len() >= app.pen_kind.min_points();
                    if ui
                        .add_enabled(can_finish, egui::Button::new("Finish").small())
                        .on_hover_text("Complete shape (Enter)")
                        .clicked()
                    {
                        app.finish_draft_shape();
                    }
                    if ui
                        .small_button("Cancel")
                        .on_hover_text("Discard draft and return to Select (Esc)")
                        .clicked()
                    {
                        app.clear_draft();
                        app.tool = DrawTool::Select;
                    }
                }

                ui.separator();

                // Add actions
                let cam = app.current_camera();
                let dur = app.active_scene().duration_s;
                if ui.small_button("+ Pin").clicked() {
                    let prev = app.project.clone();
                    app.active_scene_mut().layers.push(Layer::new(
                        "Pin",
                        dur,
                        LayerKind::Pin {
                            label: "Marker".into(),
                            anchor: Anchor {
                                lon: cam.lon,
                                lat: cam.lat,
                                height: 0.0,
                                orientation: OrientationMode::Billboard,
                                ref_zoom: Some(cam.zoom),
                                scale_with_zoom: false,
                                show_shadow: false,
                                show_stem: false,
                            },
                            color: [255, 118, 128, 255],
                            radius_px: 10.0,
                            marker_style: PinMarkerStyle::Dot,
                            pulse_enabled: false,
                            pulse_period_s: tc_core::project::default_pulse_period_s(),
                            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                            pulse_rings: tc_core::project::default_pulse_rings(),
                        },
                    ));
                    let new_idx = app.active_scene().layers.len() - 1;
                    app.select_layer(new_idx);
                    app.record_snapshot(prev);
                    app.status_msg = "Added Pin layer".into();
                }
                if ui.small_button("+ Text").clicked() {
                    let prev = app.project.clone();
                    app.active_scene_mut().layers.push(Layer::new(
                        "Label",
                        dur,
                        LayerKind::Text {
                            text: "Label".into(),
                            anchor: Anchor {
                                lon: cam.lon,
                                lat: cam.lat,
                                height: 0.0,
                                orientation: OrientationMode::FlatOnMap,
                                ref_zoom: Some(cam.zoom),
                                scale_with_zoom: true,
                                show_shadow: false,
                                show_stem: false,
                            },
                            style: TextStyle::default(),
                            path_points: Vec::new(),
                        },
                    ));
                    let new_idx = app.active_scene().layers.len() - 1;
                    app.select_layer(new_idx);
                    app.record_snapshot(prev);
                    app.status_msg = "Added Text layer".into();
                }
                if ui.small_button("+ Image").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Image / SVG", &["png", "jpg", "jpeg", "webp", "svg"])
                        .pick_file()
                    {
                        let prev = app.project.clone();
                        app.active_scene_mut().layers.push(Layer::new(
                            "Image",
                            dur,
                            LayerKind::Image {
                                path: p,
                                anchor: Anchor {
                                    lon: cam.lon,
                                    lat: cam.lat,
                                    height: 0.0,
                                    orientation: OrientationMode::FlatOnMap,
                                    ref_zoom: Some(cam.zoom),
                                    scale_with_zoom: true,
                                    show_shadow: false,
                                    show_stem: false,
                                },
                                width_px: 96.0,
                                height_px: 96.0,
                                path_layer_id: None,
                            },
                        ));
                        let new_idx = app.active_scene().layers.len() - 1;
                        app.select_layer(new_idx);
                        app.record_snapshot(prev);
                        app.status_msg = "Added Image layer".into();
                    }
                }
                if ui.small_button("+ Callout").clicked() {
                    let prev = app.project.clone();
                    let mut layer = Layer::new(
                        "Callout",
                        dur,
                        LayerKind::Callout {
                            title: "Callout Title".into(),
                            subtitle: "Historical detail".into(),
                            anchor: Anchor {
                                lon: cam.lon,
                                lat: cam.lat,
                                height: 0.0,
                                orientation: OrientationMode::Billboard,
                                ref_zoom: Some(cam.zoom),
                                scale_with_zoom: false,
                                show_shadow: false,
                                show_stem: false,
                            },
                            style: CalloutStyle::default(),
                        },
                    );
                    layer.pop_in_s = 0.35;
                    layer.fade_out_s = 0.25;
                    app.active_scene_mut().layers.push(layer);
                    let new_idx = app.active_scene().layers.len() - 1;
                    app.select_layer(new_idx);
                    app.record_snapshot(prev);
                    app.status_msg = "Added Callout layer".into();
                }
                if ui.small_button("+ Overlay").clicked() {
                    let prev = app.project.clone();
                    let mut layer = Layer::new(
                        "Overlay",
                        dur,
                        LayerKind::Overlay2D {
                            title: "Chapter Title".into(),
                            subtitle: "Subtitle or caption".into(),
                            x_pct: 0.5,
                            y_pct: 0.22,
                            width_pct: 0.42,
                            style: Overlay2DStyle::default(),
                        },
                    );
                    layer.fade_in_s = 0.25;
                    layer.fade_out_s = 0.25;
                    layer.pop_in_s = 0.30;
                    app.active_scene_mut().layers.push(layer);
                    let new_idx = app.active_scene().layers.len() - 1;
                    app.select_layer(new_idx);
                    app.record_snapshot(prev);
                    app.status_msg = "Added 2D Overlay layer".into();
                }
                if ui.small_button("Import Geo").clicked() {
                    app.import_geo_dialog();
                }
                if ui.small_button("+ Audio").clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Audio", &["wav", "mp3", "ogg"])
                        .pick_file()
                    {
                        let name = p
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| "Audio".into());
                        let display = name.clone();
                        app.project.audio_tracks.push(AudioTrack {
                            id: Uuid::new_v4().to_string(),
                            name,
                            role: AudioRole::Voiceover,
                            path: p,
                            start_s: 0.0,
                            volume: 1.0,
                            fade_in_s: 0.0,
                            fade_out_s: 0.0,
                        });
                        app.status_msg = format!("Added audio '{display}'");
                    }
                }
                if ui
                    .small_button("+ Subtitle")
                    .on_hover_text("Add a 3.0s caption cue at the playhead")
                    .clicked()
                {
                    app.add_subtitle_cue();
                }
            });
        });
}

pub fn draw_right_dock(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::SidePanel::right("right_dock")
        .resizable(true)
        .default_width(304.0)
        .min_width(264.0)
        .max_width(440.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL_FILL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                .inner_margin(Margin::symmetric(10, 8)),
        )
        .show(ctx, |ui| {
            egui::CollapsingHeader::new(
                egui::RichText::new("Map & Search")
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            )
            .id_salt("map_and_search_header")
            .default_open(true)
            .show(ui, |ui| {
                draw_map_and_search_section(app, ui);
            });
            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);
            draw_contextual_properties_section(app, ui);
        });
}

fn draw_map_and_search_section(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    ui.add_space(2.0);

    // Basemap selector
    ui.horizontal(|ui| {
        let bm_name = BASEMAPS
            .iter()
            .find(|b| b.id == app.project.settings.basemap_id)
            .map(|b| b.name)
            .unwrap_or("Esri Satellite");
        let combo_w = ui.available_width().max(120.0);
        egui::ComboBox::from_id_salt("basemap_combo")
            .selected_text(bm_name)
            .width(combo_w)
            .show_ui(ui, |ui| {
                for bm in BASEMAPS {
                    ui.selectable_value(
                        &mut app.project.settings.basemap_id,
                        bm.id.to_string(),
                        bm.name,
                    );
                }
            });
    });

    ui.add_space(3.0);

    // Compact segmented Projection toggle directly under Basemap
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(
            egui::RichText::new("Projection:")
                .small()
                .color(theme::TEXT_MUTED),
        );
        let current_proj = app.project.settings.projection;
        let seg_btn = |ui: &mut egui::Ui, label: &str, active: bool| -> egui::Response {
            let (fill, text, stroke) = if active {
                (
                    theme::ACCENT_AMBER,
                    theme::ACCENT_DARK_TEXT,
                    Stroke::new(1.0_f32, theme::ACCENT_AMBER),
                )
            } else {
                (
                    theme::SURFACE_ELEVATED,
                    theme::TEXT_PRIMARY,
                    Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                )
            };
            ui.add(
                egui::Button::new(egui::RichText::new(label).small().color(text))
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(CornerRadius::same(theme::ROUNDING)),
            )
        };
        if seg_btn(ui, "Flat", current_proj == ProjectionMode::Mercator).clicked()
            && current_proj != ProjectionMode::Mercator
        {
            let prev = app.project.clone();
            app.project.settings.projection = ProjectionMode::Mercator;
            app.globe_atmo_drag_undo_snapshot = None;
            app.record_snapshot(prev);
            app.status_msg = "Projection: Flat Mercator".into();
        }
        if seg_btn(ui, "3D Globe", current_proj == ProjectionMode::Globe).clicked()
            && current_proj != ProjectionMode::Globe
        {
            let prev = app.project.clone();
            app.project.settings.projection = ProjectionMode::Globe;
            app.globe_atmo_drag_undo_snapshot = None;
            app.record_snapshot(prev);
            app.status_msg = "Projection: 3D Globe".into();
        }
    });

    // Inline Globe Atmosphere row shown only when 3D Globe mode is active
    if app.project.settings.projection == ProjectionMode::Globe {
        let mut atmo = app.project.settings.globe_atmosphere.clone();
        let mut discrete_changed = false;
        let mut drag_started = false;
        let mut drag_stopped = false;
        let mut value_changed = false;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ui.checkbox(&mut atmo.enabled, "Atmosphere").changed() {
                discrete_changed = true;
            }
            let c_resp = ui
                .color_edit_button_srgba_unmultiplied(&mut atmo.color)
                .on_hover_text("Atmosphere rim glow color");
            if c_resp.changed() {
                discrete_changed = true;
            }
            let slider_w = (ui.available_width() - 48.0).max(54.0);
            ui.spacing_mut().slider_width = slider_w;
            let s_resp = ui
                .add(
                    egui::Slider::new(&mut atmo.intensity, 0.0..=1.0)
                        .fixed_decimals(2)
                        .show_value(true),
                )
                .on_hover_text("Atmosphere rim glow intensity");
            drag_started |= s_resp.drag_started();
            drag_stopped |= s_resp.drag_stopped();
            value_changed |= s_resp.changed();
        });

        if discrete_changed {
            let prev = app.project.clone();
            app.project.settings.globe_atmosphere = atmo;
            app.globe_atmo_drag_undo_snapshot = None;
            app.record_snapshot(prev);
        } else {
            if drag_started && app.globe_atmo_drag_undo_snapshot.is_none() {
                app.globe_atmo_drag_undo_snapshot = Some(app.project.clone());
            }
            if value_changed {
                app.project.settings.globe_atmosphere = atmo;
            }
            if drag_stopped {
                if let Some(prev) = app.globe_atmo_drag_undo_snapshot.take() {
                    if prev.settings.globe_atmosphere != app.project.settings.globe_atmosphere {
                        app.record_snapshot(prev);
                    }
                }
            }
        }
    }

    ui.add_space(3.0);

    // Compact collapsible 3D Terrain card (AWS Terrarium hillshade + tilted ray-marched relief)
    egui::CollapsingHeader::new(
        egui::RichText::new("3D Terrain")
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("terrain_section_header")
    .default_open(app.project.settings.terrain.enabled)
    .show(ui, |ui| {
        let mut terrain = app.project.settings.terrain.clone();
        let mut discrete_changed = false;
        let mut reset_clicked = false;
        let mut drag_started = false;
        let mut drag_stopped = false;
        let mut value_changed = false;

        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut terrain.enabled, "3D Terrain")
                .on_hover_text("Load free AWS Open Data Terrarium elevation tiles for hillshade and relief")
                .changed()
            {
                discrete_changed = true;
            }
            if terrain.enabled {
                if ui
                    .checkbox(&mut terrain.relief_3d, "3D Relief")
                    .on_hover_text("True 3D mountain silhouettes when tilted (Full/Export); Draft uses fast Hillshade")
                    .changed()
                {
                    discrete_changed = true;
                }
            }
        });

        if terrain.enabled {
            ui.add_space(2.0);
            egui::Grid::new("terrain_params_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    let slider_w = (ui.available_width() - 96.0).max(88.0);
                    ui.spacing_mut().slider_width = slider_w;

                    ui.label(egui::RichText::new("Exaggeration").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut terrain.exaggeration, 0.0..=5.0)
                            .fixed_decimals(2)
                            .suffix("x"),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();

                    ui.label(egui::RichText::new("Hillshade").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut terrain.hillshade_strength, 0.0..=1.0)
                            .fixed_decimals(2),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();

                    ui.label(egui::RichText::new("Sun Azimuth").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut terrain.sun_azimuth_deg, 0.0..=360.0)
                            .fixed_decimals(0)
                            .suffix("°"),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();

                    ui.label(egui::RichText::new("Sun Altitude").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut terrain.sun_altitude_deg, 5.0..=85.0)
                            .fixed_decimals(0)
                            .suffix("°"),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();
                });

            ui.add_space(2.0);
            if ui
                .small_button("Reset")
                .on_hover_text("Reset terrain relief and sun lighting values")
                .clicked()
            {
                reset_clicked = true;
            }
        }

        if reset_clicked {
            let prev = app.project.clone();
            app.project.settings.terrain = TerrainSettings {
                enabled: true,
                ..TerrainSettings::default()
            };
            app.terrain_drag_undo_snapshot = None;
            app.record_snapshot(prev);
            app.status_msg = "Reset 3D Terrain settings".into();
        } else if discrete_changed {
            let prev = app.project.clone();
            app.project.settings.terrain = terrain;
            app.terrain_drag_undo_snapshot = None;
            app.record_snapshot(prev);
            app.status_msg = if app.project.settings.terrain.enabled {
                "3D Terrain enabled".into()
            } else {
                "3D Terrain disabled".into()
            };
        } else {
            if drag_started && app.terrain_drag_undo_snapshot.is_none() {
                app.terrain_drag_undo_snapshot = Some(app.project.clone());
            }
            if value_changed {
                app.project.settings.terrain = terrain;
            }
            if drag_stopped {
                if let Some(prev) = app.terrain_drag_undo_snapshot.take() {
                    if prev.settings.terrain != app.project.settings.terrain {
                        app.record_snapshot(prev);
                    }
                }
            }
        }
    });

    ui.add_space(3.0);

    // Compact collapsible Graticule Grid card (Flat Mercator + curved 3D Globe)
    egui::CollapsingHeader::new(
        egui::RichText::new("Graticule Grid")
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("graticule_section_header")
    .default_open(app.project.settings.graticule.enabled)
    .show(ui, |ui| {
        let mut grat = app.project.settings.graticule.clone();
        let mut discrete_changed = false;
        let mut drag_started = false;
        let mut drag_stopped = false;
        let mut value_changed = false;

        if ui
            .checkbox(&mut grat.enabled, "Show Lat/Lon Grid")
            .on_hover_text("Draw cartographic meridians and parallels under map layers")
            .changed()
        {
            discrete_changed = true;
        }
        if grat.enabled {
            egui::Grid::new("graticule_params_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    let slider_w = (ui.available_width() - 96.0).max(88.0);
                    ui.spacing_mut().slider_width = slider_w;

                    ui.label(egui::RichText::new("Step").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut grat.step_deg, 5.0..=45.0)
                            .fixed_decimals(0)
                            .suffix("°"),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();

                    ui.label(egui::RichText::new("Width").small().color(theme::TEXT_MUTED));
                    let r = ui.add(
                        egui::Slider::new(&mut grat.width_px, 0.5..=4.0)
                            .fixed_decimals(1)
                            .suffix("px"),
                    );
                    drag_started |= r.drag_started();
                    drag_stopped |= r.drag_stopped();
                    value_changed |= r.changed();
                    ui.end_row();

                    ui.label(egui::RichText::new("Color").small().color(theme::TEXT_MUTED));
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut grat.color)
                        .changed()
                    {
                        discrete_changed = true;
                    }
                    ui.end_row();
                });
            if ui.small_button("Reset").clicked() {
                grat = GraticuleSettings {
                    enabled: true,
                    ..GraticuleSettings::default()
                };
                discrete_changed = true;
            }
        }

        if discrete_changed {
            let prev = app.project.clone();
            app.project.settings.graticule = grat;
            app.graticule_drag_undo_snapshot = None;
            app.record_snapshot(prev);
        } else {
            if drag_started && app.graticule_drag_undo_snapshot.is_none() {
                app.graticule_drag_undo_snapshot = Some(app.project.clone());
            }
            if value_changed {
                app.project.settings.graticule = grat;
            }
            if drag_stopped {
                if let Some(prev) = app.graticule_drag_undo_snapshot.take() {
                    if prev.settings.graticule != app.project.settings.graticule {
                        app.record_snapshot(prev);
                    }
                }
            }
        }
    });

    ui.add_space(3.0);

    // Cache size + Clear + Smart Corridor Pre-Cache Path (or live progress + Cancel)
    let prefetch_running = app.prefetch_running.load(Ordering::Relaxed);
    ui.horizontal(|ui| {
        if prefetch_running {
            let (done, total) = *app.prefetch_progress.lock().unwrap();
            let frac = if total > 0 {
                (done as f32 / total as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cancel_reserve = 62.0;
            let bar_w = (ui.available_width() - cancel_reserve).max(90.0);
            ui.add(
                egui::ProgressBar::new(frac)
                    .desired_width(bar_w)
                    .desired_height(18.0)
                    .text(
                        egui::RichText::new(format!("Caching {done} / {total} tiles"))
                            .small()
                            .color(theme::TEXT_PRIMARY),
                    ),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Cancel")
                    .on_hover_text("Cancel background tile pre-caching")
                    .clicked()
                {
                    app.cancel_corridor_prefetch();
                }
            });
        } else {
            ui.label(
                egui::RichText::new(format!("Cache: {:.1} MB", app.cached_tile_mb))
                    .small()
                    .color(theme::TEXT_MUTED),
            );
            if ui
                .small_button("Clear")
                .on_hover_text("Clear cached map tiles from disk")
                .clicked()
            {
                match app.tiles.clear_cache() {
                    Ok(freed) => {
                        let freed_mb = freed as f64 / (1024.0 * 1024.0);
                        app.cached_tile_mb = 0.0;
                        app.status_msg = format!("Cleared {freed_mb:.1} MB tile cache");
                    }
                    Err(e) => app.status_msg = format!("Clear cache failed: {e}"),
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("Pre-Cache Path")
                    .on_hover_text(
                        "Pre-download map tiles along the camera's entire timeline path for smooth offline editing",
                    )
                    .clicked()
                {
                    app.start_corridor_prefetch();
                }
            });
        }
    });

    ui.add_space(4.0);

    // Search input + Go + + Border
    ui.horizontal(|ui| {
        let input_w = (ui.available_width() - 104.0).max(90.0);
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.search_query)
                .desired_width(input_w)
                .hint_text("Search country, city, sea..."),
        );
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter_pressed || ui.small_button("Go").clicked() {
            app.trigger_search();
        }
        if ui
            .small_button("+ Border")
            .on_hover_text("Fetch polygon border for the search query")
            .clicked()
        {
            let q = app.search_query.clone();
            app.trigger_highlight_boundary(q);
        }
    });

    if app.search_busy.load(Ordering::Relaxed) {
        ui.label(
            egui::RichText::new("Searching...")
                .small()
                .color(theme::TEXT_MUTED),
        );
    }

    // Search results rendered inside right dock (never shifts viewport)
    let raw_results = app.search_results.lock().unwrap().clone();
    if !raw_results.is_empty() {
        let results = filter_and_rank_search_results(&raw_results, &app.search_query, 5);
        ui.add_space(4.0);
        egui::Frame::NONE
            .fill(theme::SURFACE_ELEVATED)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("Results ({})", results.len()))
                            .small()
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Close").clicked() {
                            app.search_results.lock().unwrap().clear();
                            app.set_hover_preview(None);
                        }
                    });
                });
                ui.separator();

                let mut hovered_query: Option<String> = None;
                let mut clear_results = false;
                for r in &results {
                    ui.horizontal(|ui| {
                        let tag = friendly_category(&r.category);
                        ui.label(
                            egui::RichText::new(format!("[{tag}]"))
                                .small()
                                .monospace()
                                .color(theme::TAG_CATEGORY),
                        );

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let label_resp = ui
                                .small_button("+L")
                                .on_hover_text("Add a map-locked text label for this place");
                            if label_resp.hovered() {
                                hovered_query = Some(r.display_name.clone());
                            }
                            if label_resp.clicked() {
                                let short_label = r
                                    .display_name
                                    .split(',')
                                    .next()
                                    .unwrap_or(&r.display_name)
                                    .trim()
                                    .to_string();
                                let ref_z = r
                                    .bbox
                                    .map(|[w, s, e, n]| {
                                        let span = (e - w).abs().max((n - s).abs()).max(0.05);
                                        (360.0 / span).log2().clamp(2.0, 14.0)
                                    })
                                    .unwrap_or_else(|| app.current_camera().zoom);
                                let prev = app.project.clone();
                                let dur = app.active_scene().duration_s;
                                app.active_scene_mut().layers.push(Layer::new(
                                    short_label.clone(),
                                    dur,
                                    LayerKind::Text {
                                        text: short_label.clone(),
                                        anchor: Anchor {
                                            lon: r.lon,
                                            lat: r.lat,
                                            height: 0.0,
                                            orientation: OrientationMode::FlatOnMap,
                                            ref_zoom: Some(ref_z),
                                            scale_with_zoom: true,
                                            show_shadow: false,
                                            show_stem: false,
                                        },
                                        style: TextStyle::default(),
                                        path_points: Vec::new(),
                                    },
                                ));
                                let new_idx = app.active_scene().layers.len() - 1;
                                app.select_layer(new_idx);
                                app.record_snapshot(prev);
                                app.status_msg = format!("Added label '{short_label}'");
                                hovered_query = None;
                            }

                            let border_resp = ui
                                .small_button("+B")
                                .on_hover_text("Add highlight polygon border for this place");
                            if border_resp.hovered() {
                                hovered_query = Some(r.display_name.clone());
                            }
                            if border_resp.clicked() {
                                app.trigger_highlight_boundary(r.display_name.clone());
                                hovered_query = None;
                            }

                            let max_name_chars = ((ui.available_width() - 6.0).max(40.0) / 6.5) as usize;
                            let name_text = truncate_chars(&r.display_name, max_name_chars.max(8));
                            let name_resp = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(name_text).small().color(theme::TEXT_PRIMARY),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text(format!(
                                    "{}\nClick to fly camera here",
                                    r.display_name
                                ));
                            if name_resp.hovered() {
                                hovered_query = Some(r.display_name.clone());
                            }
                            if name_resp.clicked() {
                                let mut cam = app.current_camera();
                                cam.lon = r.lon;
                                cam.lat = r.lat;
                                if let Some([w, s, e, n]) = r.bbox {
                                    let span = (e - w).abs().max((n - s).abs()).max(0.05);
                                    cam.zoom = (360.0 / span).log2().clamp(2.0, 14.0);
                                }
                                app.camera_override = Some(cam);
                                app.status_msg = format!("Moved to {}", r.display_name);
                                clear_results = true;
                                hovered_query = None;
                            }
                        });
                    });
                }

                if clear_results {
                    app.search_results.lock().unwrap().clear();
                    app.set_hover_preview(None);
                } else {
                    app.set_hover_preview(hovered_query);
                }
            });
    } else {
        app.set_hover_preview(None);
    }

    ui.add_space(4.0);
    draw_style_presets_controls(app, ui);
    ui.add_space(4.0);
    draw_background_controls(app, ui);
    ui.add_space(4.0);
    draw_map_style_controls(app, ui);
    ui.add_space(4.0);
    draw_historical_era_controls(app, ui);
    ui.add_space(4.0);
    draw_post_fx_controls(app, ui);
}

fn draw_style_presets_controls(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let mut wants_apply = false;
    let mut wants_save = false;

    egui::CollapsingHeader::new(
        egui::RichText::new("Style Presets")
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("style_presets_header")
    .default_open(false)
    .show(ui, |ui| {
        egui::Frame::NONE
            .fill(theme::CARD_FILL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);

                ui.horizontal(|ui| {
                    let count = app.style_presets.len();
                    if count > 0 {
                        app.selected_preset_idx = app.selected_preset_idx.min(count - 1);
                    }
                    let selected_name = app
                        .style_presets
                        .get(app.selected_preset_idx)
                        .map(|p| p.name.clone())
                        .unwrap_or_else(|| "None".into());
                    let combo_w = (ui.available_width() - 56.0).max(96.0);
                    egui::ComboBox::from_id_salt("style_preset_combo")
                        .selected_text(truncate_chars(&selected_name, 24))
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            for (i, preset) in app.style_presets.iter().enumerate() {
                                ui.selectable_value(
                                    &mut app.selected_preset_idx,
                                    i,
                                    &preset.name,
                                );
                            }
                        });
                    if ui
                        .add_enabled(count > 0, egui::Button::new("Apply").small())
                        .on_hover_text(
                            "Apply basemap, background, map style, post-FX, and subtitle style (keeps scenes, layers, and audio)",
                        )
                        .clicked()
                    {
                        wants_apply = true;
                    }
                });

                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 88.0).max(80.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut app.new_preset_name)
                            .desired_width(input_w)
                            .hint_text("Preset name..."),
                    );
                    let enter_save =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let can_save = !app.new_preset_name.trim().is_empty();
                    if (enter_save && can_save)
                        || ui
                            .add_enabled(can_save, egui::Button::new("Save Preset").small())
                            .on_hover_text("Save current visual look to presets/ folder")
                            .clicked()
                    {
                        wants_save = true;
                    }
                });
            });
    });

    if wants_apply {
        app.apply_selected_style_preset();
    } else if wants_save {
        app.save_current_style_preset();
    }
}

fn draw_background_controls(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let scene_idx = app
        .active_scene_idx
        .min(app.project.scenes.len().saturating_sub(1));
    let was_override = app.project.scenes[scene_idx].background.is_some();
    let mut is_override = was_override;
    let mut bg = app.project.scenes[scene_idx]
        .effective_background(&app.project.settings)
        .clone();

    let mut override_changed = false;
    let mut discrete_changed = false;
    let mut value_changed = false;
    let mut status_update: Option<String> = None;

    egui::CollapsingHeader::new(
        egui::RichText::new("Background")
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("map_background_header")
    .default_open(false)
    .show(ui, |ui| {
        if ui
            .checkbox(&mut is_override, "Override for this scene")
            .on_hover_text("When unchecked, changes apply to all scenes inheriting the project default")
            .changed()
        {
            override_changed = true;
            discrete_changed = true;
        }

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Mode:").small().color(theme::TEXT_MUTED));
            let prev_mode = bg.mode;
            ui.selectable_value(&mut bg.mode, BackgroundMode::Solid, "Solid");
            ui.selectable_value(&mut bg.mode, BackgroundMode::Gradient, "Gradient");
            ui.selectable_value(&mut bg.mode, BackgroundMode::Image, "Image");
            if bg.mode != prev_mode {
                discrete_changed = true;
                value_changed = true;
            }
        });

        match bg.mode {
            BackgroundMode::Solid => {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Color:").small().color(theme::TEXT_MUTED));
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut bg.color_top)
                        .changed()
                    {
                        value_changed = true;
                    }
                });
            }
            BackgroundMode::Gradient => {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Top:").small().color(theme::TEXT_MUTED));
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut bg.color_top)
                        .changed()
                    {
                        value_changed = true;
                    }
                    ui.separator();
                    ui.label(egui::RichText::new("Bottom:").small().color(theme::TEXT_MUTED));
                    if ui
                        .color_edit_button_srgba_unmultiplied(&mut bg.color_bottom)
                        .changed()
                    {
                        value_changed = true;
                    }
                });
            }
            BackgroundMode::Image => {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("Pick Image...")
                        .on_hover_text("Choose a PNG, JPG, or WebP background image (cover-fit)")
                        .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
                            .pick_file()
                        {
                            let fname = p
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| "image".into());
                            bg.image_path = Some(p);
                            discrete_changed = true;
                            value_changed = true;
                            status_update = Some(format!("Background image set: {fname}"));
                        }
                    }
                    let has_image = bg.image_path.is_some();
                    if ui
                        .add_enabled(has_image, egui::Button::new("Clear").small())
                        .on_hover_text("Remove custom background image")
                        .clicked()
                    {
                        bg.image_path = None;
                        discrete_changed = true;
                        value_changed = true;
                        status_update = Some("Cleared background image".into());
                    }
                });
                if let Some(ref path) = bg.image_path {
                    let exists = background_asset_exists(path, app.project_asset_base_dir());
                    let label_text = path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.to_string_lossy().to_string());
                    let short = truncate_chars(&label_text, 28);
                    let color = if exists {
                        theme::TEXT_MUTED
                    } else {
                        theme::ACCENT_AMBER
                    };
                    let shown = if exists {
                        short
                    } else {
                        format!("Missing: {short}")
                    };
                    ui.label(egui::RichText::new(shown).small().color(color))
                        .on_hover_text(path.to_string_lossy().to_string());
                } else {
                    ui.label(
                        egui::RichText::new("No image selected (using fallback color)")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
        }

        if ui
            .add(
                egui::Slider::new(&mut bg.edge_fade, 0.0..=0.15)
                    .fixed_decimals(3)
                    .text("Edge Fade"),
            )
            .on_hover_text("Smooth blend width at polar map edges (0 = crisp edge)")
            .changed()
        {
            value_changed = true;
        }
    });

    if !override_changed && !value_changed {
        return;
    }

    let prev = if discrete_changed {
        Some(app.project.clone())
    } else {
        None
    };

    if override_changed {
        if is_override {
            let slot = &mut app.project.scenes[scene_idx].background;
            if slot.is_none() {
                *slot = Some(app.project.settings.default_background.clone());
            }
            if value_changed {
                *slot = Some(bg);
            }
        } else {
            app.project.scenes[scene_idx].background = None;
        }
    } else if is_override {
        app.project.scenes[scene_idx].background = Some(bg);
    } else {
        app.project.settings.default_background = bg;
        app.project.scenes[scene_idx].background = None;
    }

    if let Some(prev_proj) = prev {
        app.record_snapshot(prev_proj);
    }
    if let Some(msg) = status_update {
        app.status_msg = msg;
    }
}

fn map_style_presets() -> [(&'static str, MapStyle); 4] {
    [
        ("Default", MapStyle::default()),
        (
            "Cinematic Dark",
            MapStyle {
                brightness: -0.08,
                contrast: 1.18,
                saturation: 0.65,
                sepia: 0.0,
                tint_color: [22, 48, 72, 255],
                tint_strength: 0.16,
                paper_grain: 0.0,
            },
        ),
        (
            "Parchment",
            MapStyle {
                brightness: 0.05,
                contrast: 1.08,
                saturation: 0.35,
                sepia: 0.72,
                tint_color: [224, 196, 146, 255],
                tint_strength: 0.22,
                paper_grain: 0.10,
            },
        ),
        (
            "Editorial Mono",
            MapStyle {
                brightness: -0.04,
                contrast: 1.25,
                saturation: 0.0,
                sepia: 0.0,
                tint_color: [229, 160, 77, 255],
                tint_strength: 0.0,
                paper_grain: 0.04,
            },
        ),
    ]
}

fn draw_map_style_controls(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let mut style = app.project.settings.map_style.clone();
    let mut preset_clicked: Option<(&'static str, MapStyle)> = None;
    let mut reset_clicked = false;
    let mut drag_started = false;
    let mut drag_stopped = false;
    let mut value_changed = false;

    let presets = map_style_presets();
    let active_match = presets
        .iter()
        .position(|(_, p)| *p == style);

    egui::CollapsingHeader::new(
        egui::RichText::new("Map Style")
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("map_style_header")
    .default_open(false)
    .show(ui, |ui| {
        egui::Frame::NONE
            .fill(theme::CARD_FILL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);

                // 2x2 quick look presets
                let btn_w = ((ui.available_width() - 6.0) * 0.5).max(80.0);
                egui::Grid::new("map_style_presets_grid")
                    .num_columns(2)
                    .spacing([6.0, 4.0])
                    .show(ui, |ui| {
                        for (i, (label, preset)) in presets.iter().enumerate() {
                            let is_active = active_match == Some(i);
                            let mut btn = egui::Button::new(
                                egui::RichText::new(*label)
                                    .small()
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .min_size(egui::vec2(btn_w, 22.0))
                            .corner_radius(CornerRadius::same(theme::ROUNDING));
                            if is_active {
                                btn = btn
                                    .fill(theme::accent_amber_soft())
                                    .stroke(Stroke::new(1.0_f32, theme::ACCENT_AMBER));
                            }
                            if ui.add(btn).clicked() && style != *preset {
                                preset_clicked = Some((*label, preset.clone()));
                            }
                            if i % 2 == 1 {
                                ui.end_row();
                            }
                        }
                    });

                ui.separator();

                let slider_w = (ui.available_width() - 108.0).clamp(64.0, 150.0);
                ui.spacing_mut().slider_width = slider_w;
                egui::Grid::new("map_style_sliders_grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new("Brightness").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut style.brightness, -0.5..=0.5).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Contrast").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut style.contrast, 0.5..=2.0).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Saturation").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut style.saturation, 0.0..=2.0).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Sepia").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut style.sepia, 0.0..=1.0).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Tint").small().color(theme::TEXT_MUTED));
                        ui.horizontal(|ui| {
                            let c_resp = ui.color_edit_button_srgba_unmultiplied(&mut style.tint_color);
                            value_changed |= c_resp.changed();
                            ui.spacing_mut().slider_width = (slider_w - 30.0).max(40.0);
                            let r = ui.add(
                                egui::Slider::new(&mut style.tint_strength, 0.0..=0.6)
                                    .fixed_decimals(2),
                            );
                            drag_started |= r.drag_started();
                            drag_stopped |= r.drag_stopped();
                            value_changed |= r.changed();
                        });
                        ui.end_row();

                        ui.label(egui::RichText::new("Paper Grain").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut style.paper_grain, 0.0..=0.25).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();
                    });

                ui.horizontal(|ui| {
                    let is_default = style.is_identity();
                    if ui
                        .add_enabled(!is_default, egui::Button::new("Reset").small())
                        .on_hover_text("Reset map styling back to original basemap colors")
                        .clicked()
                    {
                        reset_clicked = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let note = if is_default {
                            "Unstyled (0 overhead)"
                        } else {
                            "Tiles only"
                        };
                        ui.label(egui::RichText::new(note).small().color(theme::TEXT_MUTED));
                    });
                });
            });
    });

    if let Some((label, preset)) = preset_clicked {
        let prev = app.project.clone();
        app.project.settings.map_style = preset;
        app.map_style_drag_undo_snapshot = None;
        app.record_snapshot(prev);
        app.status_msg = format!("Applied map style: {label}");
        return;
    }

    if reset_clicked {
        let prev = app.project.clone();
        app.project.settings.map_style = MapStyle::default();
        app.map_style_drag_undo_snapshot = None;
        app.record_snapshot(prev);
        app.status_msg = "Reset map style to Default".into();
        return;
    }

    if drag_started && app.map_style_drag_undo_snapshot.is_none() {
        app.map_style_drag_undo_snapshot = Some(app.project.clone());
    }

    if value_changed {
        app.project.settings.map_style = style;
    }

    if drag_stopped {
        if let Some(prev) = app.map_style_drag_undo_snapshot.take() {
            if prev.settings.map_style != app.project.settings.map_style {
                app.record_snapshot(prev);
            }
        }
    }
}

fn watermark_corner_label(corner: WatermarkCorner) -> &'static str {
    match corner {
        WatermarkCorner::TopLeft => "Top Left",
        WatermarkCorner::TopRight => "Top Right",
        WatermarkCorner::BottomLeft => "Bottom Left",
        WatermarkCorner::BottomRight => "Bottom Right",
    }
}

fn draw_post_fx_controls(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let mut fx = app.project.settings.post_fx.clone();
    let mut discrete_changed = false;
    let mut value_changed = false;
    let mut drag_started = false;
    let mut drag_stopped = false;

    egui::CollapsingHeader::new(
        egui::RichText::new("Post-FX & Overlay")
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("post_fx_overlay_header")
    .default_open(false)
    .show(ui, |ui| {
        egui::Frame::NONE
            .fill(theme::CARD_FILL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);
                let slider_w = (ui.available_width() - 90.0).clamp(72.0, 150.0);

                egui::Grid::new("post_fx_overlay_grid")
                    .num_columns(2)
                    .spacing([8.0, 5.0])
                    .show(ui, |ui| {
                        ui.spacing_mut().slider_width = slider_w;

                        ui.label(egui::RichText::new("Vignette").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut fx.vignette, 0.0..=1.0).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Film Grain").small().color(theme::TEXT_MUTED));
                        let r = ui.add(
                            egui::Slider::new(&mut fx.film_grain, 0.0..=0.25).fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Depth Haze").small().color(theme::TEXT_MUTED));
                        let r = ui
                            .add(
                                egui::Slider::new(&mut fx.depth_haze, 0.0..=1.0).fixed_decimals(2),
                            )
                            .on_hover_text(
                                "Aerial perspective haze for tilted 2.5D and 3D Globe views (skipped in Draft FX)",
                            );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Haze Color").small().color(theme::TEXT_MUTED));
                        let c_resp = ui
                            .color_edit_button_srgba_unmultiplied(&mut fx.depth_haze_color)
                            .on_hover_text("Color for distant atmospheric depth haze");
                        if c_resp.changed() {
                            discrete_changed = true;
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new("Motion Blur").small().color(theme::TEXT_MUTED));
                        if ui
                            .checkbox(&mut fx.motion_blur_enabled, "Export")
                            .on_hover_text(
                                "Adaptive shutter motion blur during MP4 export (skips still shots)",
                            )
                            .changed()
                        {
                            discrete_changed = true;
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new("Samples").small().color(theme::TEXT_MUTED));
                        let r = ui.add_enabled(
                            fx.motion_blur_enabled,
                            egui::Slider::new(&mut fx.motion_blur_samples, 2..=8),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Shutter").small().color(theme::TEXT_MUTED));
                        let r = ui.add_enabled(
                            fx.motion_blur_enabled,
                            egui::Slider::new(&mut fx.shutter_angle_deg, 45.0..=360.0)
                                .fixed_decimals(0)
                                .suffix("°"),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Watermark").small().color(theme::TEXT_MUTED));
                        ui.horizontal(|ui| {
                            if ui
                                .button(egui::RichText::new("Pick Logo...").small())
                                .on_hover_text("Select a PNG, JPG, WebP, or SVG watermark logo")
                                .clicked()
                            {
                                if let Some(p) = rfd::FileDialog::new()
                                    .add_filter(
                                        "Logo / Watermark",
                                        &["png", "jpg", "jpeg", "webp", "svg"],
                                    )
                                    .pick_file()
                                {
                                    fx.watermark_path = Some(p);
                                    discrete_changed = true;
                                }
                            }
                            if fx.watermark_path.is_some()
                                && ui
                                    .button(egui::RichText::new("Clear").small())
                                    .on_hover_text("Remove watermark logo")
                                    .clicked()
                            {
                                fx.watermark_path = None;
                                discrete_changed = true;
                            }
                        });
                        ui.end_row();

                        if let Some(ref p) = fx.watermark_path {
                            let fname = p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("logo");
                            ui.label(egui::RichText::new("File").small().color(theme::TEXT_MUTED));
                            ui.label(
                                egui::RichText::new(truncate_chars(fname, 20))
                                    .small()
                                    .color(theme::TEXT_PRIMARY),
                            )
                            .on_hover_text(p.to_string_lossy().as_ref());
                            ui.end_row();
                        }

                        ui.label(egui::RichText::new("Corner").small().color(theme::TEXT_MUTED));
                        let prev_corner = fx.watermark_corner;
                        egui::ComboBox::from_id_salt("watermark_corner_combo")
                            .selected_text(watermark_corner_label(fx.watermark_corner))
                            .width(slider_w)
                            .show_ui(ui, |ui| {
                                for c in [
                                    WatermarkCorner::TopLeft,
                                    WatermarkCorner::TopRight,
                                    WatermarkCorner::BottomLeft,
                                    WatermarkCorner::BottomRight,
                                ] {
                                    ui.selectable_value(
                                        &mut fx.watermark_corner,
                                        c,
                                        watermark_corner_label(c),
                                    );
                                }
                            });
                        if fx.watermark_corner != prev_corner {
                            discrete_changed = true;
                        }
                        ui.end_row();

                        ui.label(egui::RichText::new("Size").small().color(theme::TEXT_MUTED));
                        let r = ui.add_enabled(
                            fx.watermark_path.is_some(),
                            egui::Slider::new(&mut fx.watermark_scale, 0.04..=0.35)
                                .fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();

                        ui.label(egui::RichText::new("Opacity").small().color(theme::TEXT_MUTED));
                        let r = ui.add_enabled(
                            fx.watermark_path.is_some(),
                            egui::Slider::new(&mut fx.watermark_opacity, 0.0..=1.0)
                                .fixed_decimals(2),
                        );
                        drag_started |= r.drag_started();
                        drag_stopped |= r.drag_stopped();
                        value_changed |= r.changed();
                        ui.end_row();
                    });

                if ui.small_button("Reset Post-FX").clicked() {
                    let prev = app.project.clone();
                    app.project.settings.post_fx = tc_core::project::PostFxSettings::default();
                    app.post_fx_drag_undo_snapshot = None;
                    app.record_snapshot(prev);
                    app.status_msg = "Reset Post-FX & Overlay settings".into();
                    return;
                }
            });
    });

    if discrete_changed {
        let prev = app.project.clone();
        app.project.settings.post_fx = fx;
        app.post_fx_drag_undo_snapshot = None;
        app.record_snapshot(prev);
        return;
    }

    if drag_started && app.post_fx_drag_undo_snapshot.is_none() {
        app.post_fx_drag_undo_snapshot = Some(app.project.clone());
    }

    if value_changed {
        app.project.settings.post_fx = fx;
    }

    if drag_stopped {
        if let Some(prev) = app.post_fx_drag_undo_snapshot.take() {
            if prev.settings.post_fx != app.project.settings.post_fx {
                app.record_snapshot(prev);
            }
        }
    }
}

fn zoom_for_bbox(bbox: [f64; 4]) -> f64 {
    let [w, s, e, n] = bbox;
    let span = (e - w).abs().max((n - s).abs()).max(0.05);
    (360.0 / span).log2().clamp(2.0, 14.0)
}

enum HistoricalAction {
    Fly(HistoricalEntity),
    AddBorder(HistoricalEntity, String),
    AddLabel(HistoricalEntity, String),
}

fn draw_historical_era_controls(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let busy = app.historical_busy.load(Ordering::Relaxed);
    let mut wants_load = false;
    let mut action: Option<HistoricalAction> = None;

    egui::CollapsingHeader::new(
        egui::RichText::new("Historical Era")
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
    )
    .id_salt("historical_era_header")
    .default_open(false)
    .show(ui, |ui| {
        let loaded_label = app.historical_loaded_label.lock().unwrap().clone();
        egui::Frame::NONE
            .fill(theme::CARD_FILL)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(6.0, 5.0);

                ui.horizontal(|ui| {
                    let cur_idx = app
                        .selected_era_idx
                        .min(HISTORICAL_ERAS.len().saturating_sub(1));
                    let cur_label = HISTORICAL_ERAS[cur_idx].label;
                    let combo_w = (ui.available_width() - 82.0).clamp(96.0, 180.0);
                    egui::ComboBox::from_id_salt("historical_era_combo")
                        .selected_text(cur_label)
                        .width(combo_w)
                        .show_ui(ui, |ui| {
                            for (i, era) in HISTORICAL_ERAS.iter().enumerate() {
                                ui.selectable_value(&mut app.selected_era_idx, i, era.label);
                            }
                        });

                    let btn_text = if busy { "Loading..." } else { "Load Era" };
                    if ui
                        .add_enabled(!busy, egui::Button::new(btn_text).small())
                        .on_hover_text(
                            "Load historical borders from local cache or download from aourednik/historical-basemaps",
                        )
                        .clicked()
                    {
                        wants_load = true;
                    }
                });

                ui.add(
                    egui::TextEdit::singleline(&mut app.historical_filter)
                        .desired_width(f32::INFINITY)
                        .hint_text("Filter empire/kingdom..."),
                );

                let era_label = loaded_label.clone().unwrap_or_else(|| {
                    let idx = app
                        .selected_era_idx
                        .min(HISTORICAL_ERAS.len().saturating_sub(1));
                    HISTORICAL_ERAS[idx].label.to_string()
                });

                let entities = app.historical_entities.lock().unwrap();
                if busy {
                    ui.label(
                        egui::RichText::new("Loading historical borders...")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                } else if entities.is_empty() {
                    ui.label(
                        egui::RichText::new("Select an era and click Load Era.")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                } else {
                    let filter_q = app.historical_filter.trim().to_ascii_lowercase();
                    let matches: Vec<&HistoricalEntity> = if filter_q.is_empty() {
                        entities.iter().collect()
                    } else {
                        entities
                            .iter()
                            .filter(|e| e.name.to_ascii_lowercase().contains(&filter_q))
                            .collect()
                    };
                    let total_matches = matches.len();
                    let max_rows = 50usize;
                    let count_text = if let Some(ref lbl) = loaded_label {
                        if total_matches > max_rows {
                            format!("{lbl}: showing {max_rows} of {total_matches} matches")
                        } else if filter_q.is_empty() {
                            format!("{lbl}: {total_matches} entities")
                        } else {
                            format!("{lbl}: {total_matches} match(es)")
                        }
                    } else {
                        format!("{total_matches} entities")
                    };
                    ui.label(
                        egui::RichText::new(count_text)
                            .small()
                            .color(theme::TEXT_MUTED),
                    );

                    if matches.is_empty() {
                        ui.label(
                            egui::RichText::new(format!(
                                "No matches for '{}'",
                                app.historical_filter.trim()
                            ))
                            .small()
                            .color(theme::TEXT_MUTED),
                        );
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("historical_entities_scroll")
                            .max_height(150.0)
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                for entity in matches.into_iter().take(max_rows) {
                                    ui.horizontal(|ui| {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if ui
                                                    .small_button("+L")
                                                    .on_hover_text(
                                                        "Add map-locked text label at center",
                                                    )
                                                    .clicked()
                                                {
                                                    action = Some(HistoricalAction::AddLabel(
                                                        entity.clone(),
                                                        era_label.clone(),
                                                    ));
                                                }
                                                if ui
                                                    .small_button("+B")
                                                    .on_hover_text("Add polygon border layer")
                                                    .clicked()
                                                {
                                                    action = Some(HistoricalAction::AddBorder(
                                                        entity.clone(),
                                                        era_label.clone(),
                                                    ));
                                                }
                                                ui.with_layout(
                                                    egui::Layout::left_to_right(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        let max_chars = ((ui.available_width()
                                                            - 6.0)
                                                            .max(40.0)
                                                            / 6.3)
                                                            as usize;
                                                        let label = truncate_chars(
                                                            &entity.name,
                                                            max_chars.max(8),
                                                        );
                                                        if ui
                                                            .add(
                                                                egui::Button::new(
                                                                    egui::RichText::new(label)
                                                                        .small()
                                                                        .color(theme::TEXT_PRIMARY),
                                                                )
                                                                .frame(false),
                                                            )
                                                            .on_hover_text(format!(
                                                                "{}\nClick to fly camera here",
                                                                entity.name
                                                            ))
                                                            .clicked()
                                                        {
                                                            action = Some(HistoricalAction::Fly(
                                                                entity.clone(),
                                                            ));
                                                        }
                                                    },
                                                );
                                            },
                                        );
                                    });
                                }
                            });
                    }
                }
            });
    });

    if wants_load {
        app.trigger_load_historical_era();
    }

    if let Some(act) = action {
        match act {
            HistoricalAction::Fly(entity) => {
                let mut cam = app.current_camera();
                cam.lon = entity.center[0];
                cam.lat = entity.center[1];
                cam.zoom = zoom_for_bbox(entity.bbox);
                app.camera_override = Some(cam);
                app.status_msg = format!("Moved to {}", entity.name);
            }
            HistoricalAction::AddBorder(entity, era_label) => {
                let prev = app.project.clone();
                let dur = app.active_scene().duration_s;
                let layer_name = format!("{} ({era_label})", entity.name);
                app.active_scene_mut().layers.push(Layer::new(
                    layer_name.clone(),
                    dur,
                    LayerKind::Polygon {
                        rings: entity.rings,
                        style: PolygonStyle::default(),
                        draw_on_s: Some((0.0, dur.min(3.0))),
                        bezier_nodes: Vec::new(),
                    },
                ));
                let new_idx = app.active_scene().layers.len() - 1;
                app.select_layer(new_idx);
                app.record_snapshot(prev);
                app.status_msg = format!("Added border '{layer_name}'");
            }
            HistoricalAction::AddLabel(entity, era_label) => {
                let prev = app.project.clone();
                let dur = app.active_scene().duration_s;
                let ref_z = zoom_for_bbox(entity.bbox);
                let layer_name = format!("{} ({era_label})", entity.name);
                app.active_scene_mut().layers.push(Layer::new(
                    layer_name.clone(),
                    dur,
                    LayerKind::Text {
                        text: entity.name,
                        anchor: Anchor {
                            lon: entity.center[0],
                            lat: entity.center[1],
                            height: 0.0,
                            orientation: OrientationMode::FlatOnMap,
                            ref_zoom: Some(ref_z),
                            scale_with_zoom: true,
                            show_shadow: false,
                            show_stem: false,
                        },
                        style: TextStyle::default(),
                        path_points: Vec::new(),
                    },
                ));
                let new_idx = app.active_scene().layers.len() - 1;
                app.select_layer(new_idx);
                app.record_snapshot(prev);
                app.status_msg = format!("Added label '{layer_name}'");
            }
        }
    }
}

fn draw_contextual_properties_section(app: &mut TerraCraftApp, ui: &mut egui::Ui) {
    let layer_count = app.active_scene().layers.len();
    let audio_count = app.project.audio_tracks.len();
    let subtitle_count = app.project.subtitles.len();
    let mode = active_properties_mode(
        app.selected_layer_idx,
        layer_count,
        app.selected_audio_idx,
        audio_count,
        app.selected_subtitle_idx,
        subtitle_count,
    );
    let cam = app.current_camera();

    egui::ScrollArea::vertical()
        .id_salt("properties_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match mode {
            PropertiesMode::Layer(idx) => {
                let mut wants_duplicate = false;
                let mut wants_camera = false;
                let mut polygon_preset_prev: Option<(bool, f32)> = None;
                let mut hatch_undo: Option<(PolygonHatchState, EffectUndoFlags)> = None;
                let mut route_undo: Option<(RouteAniState, EffectUndoFlags)> = None;
                let mut motion_undo: Option<(LayerMotionState, EffectUndoFlags)> = None;
                let mut pulse_undo: Option<(PinPulseState, EffectUndoFlags)> = None;
                let mut marker_style_prev: Option<PinMarkerStyle> = None;
                let mut text_spacing_undo: Option<(f32, EffectUndoFlags)> = None;
                let mut overlay_undo: Option<(Overlay2DUndoState, EffectUndoFlags)> = None;
                let mut image_route_prev: Option<(Option<String>, OrientationMode)> = None;
                let mut callout_preset_prev: Option<CalloutPreset> = None;
                let mut callout_vis_undo: Option<(CalloutVisState, EffectUndoFlags)> = None;
                let mut font_family_prev: Option<FontFamily> = None;
                let mut group_change: Option<Option<String>> = None;

                let (route_options, group_options, cur_group_id, cur_has_anchor, cur_layer_name, cur_layer_id) = {
                    let scene = app.active_scene();
                    let layer = &scene.layers[idx];
                    let routes: Vec<(String, String)> = scene
                        .layers
                        .iter()
                        .filter(|l| matches!(l.kind, LayerKind::Route { .. }))
                        .map(|l| (l.id.clone(), l.name.clone()))
                        .collect();
                    let groups: Vec<(String, String)> = scene
                        .groups
                        .iter()
                        .map(|g| (g.id.clone(), g.name.clone()))
                        .collect();
                    (
                        routes,
                        groups,
                        layer.group_id.clone(),
                        layer.anchor().is_some(),
                        layer.name.clone(),
                        layer.id.clone(),
                    )
                };

                if let Some(layer) = app.active_scene_mut().layers.get_mut(idx) {
                    let has_anchor = cur_has_anchor;
                    ui.horizontal(|ui| {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            if ui
                                .small_button("Camera")
                                .on_hover_text("Switch to Camera properties")
                                .clicked()
                            {
                                wants_camera = true;
                            }
                            if ui
                                .small_button("Dup")
                                .on_hover_text("Duplicate this layer (Ctrl+D)")
                                .clicked()
                            {
                                wants_duplicate = true;
                            }
                            let max_title_chars = ((ui.available_width() - 8.0).max(40.0) / 6.5) as usize;
                            let title = format!(
                                "Effect Controls: {}",
                                truncate_chars(&cur_layer_name, max_title_chars.saturating_sub(17).max(6))
                            );
                            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(title)
                                            .strong()
                                            .color(theme::TEXT_PRIMARY),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&cur_layer_name);
                            });
                        });
                    });
                    ui.add_space(6.0);

                    // Card 1: Appearance (open by default)
                    effect_card(
                        ui,
                        ("ec_appearance", &cur_layer_id),
                        "Appearance",
                        true,
                        |ui| {
                            egui::Grid::new(("ec_appearance_grid", &cur_layer_id))
                                .num_columns(2)
                                .spacing([8.0, 6.0])
                                .show(ui, |ui| match &mut layer.kind {
                                    LayerKind::Polygon {
                                        style, draw_on_s, ..
                                    } => {
                                        let (preset_prev, h_undo) = edit_polygon_style(
                                            ui,
                                            style,
                                            draw_on_s,
                                            layer.in_s,
                                            layer.out_s,
                                        );
                                        polygon_preset_prev = preset_prev;
                                        hatch_undo = Some(h_undo);
                                    }
                                    LayerKind::Route {
                                        style,
                                        draw_on_s,
                                        curved_arc,
                                        ..
                                    } => {
                                        route_undo = Some(edit_route_style(
                                            ui,
                                            style,
                                            draw_on_s,
                                            layer.in_s,
                                            layer.out_s,
                                            curved_arc,
                                        ));
                                    }
                                    LayerKind::Text {
                                        text,
                                        style,
                                        path_points,
                                        ..
                                    } => {
                                        let old_spacing = style.letter_spacing;
                                        let mut sp_flags = EffectUndoFlags::default();
                                        prop_row(ui, "Text", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(text)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Label text"),
                                            );
                                        });
                                        prop_row(ui, "Font", |ui| {
                                            if let Some(old) = edit_font_family_combo(
                                                ui,
                                                "text_font_family_combo",
                                                &mut style.font_family,
                                            ) {
                                                font_family_prev = Some(old);
                                            }
                                        });
                                        prop_row(ui, "Color", |ui| {
                                            ui.color_edit_button_srgba_unmultiplied(
                                                &mut style.color,
                                            );
                                        });
                                        prop_row(ui, "Font Size", |ui| {
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut style.font_size,
                                                    8.0..=400.0,
                                                )
                                                .show_value(true),
                                            );
                                        });
                                        prop_row(ui, "Letter Spacing", |ui| {
                                            let r = ui.add(
                                                egui::Slider::new(
                                                    &mut style.letter_spacing,
                                                    -4.0..=32.0,
                                                )
                                                .fixed_decimals(1)
                                                .suffix("px"),
                                            );
                                            sp_flags.drag_started |= r.drag_started();
                                            sp_flags.drag_stopped |= r.drag_stopped();
                                        });
                                        if path_points.len() >= 2 {
                                            prop_row(ui, "Curved Path", |ui| {
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} pts",
                                                        path_points.len()
                                                    ))
                                                    .small()
                                                    .color(theme::ACCENT_AMBER),
                                                );
                                            });
                                        }
                                        prop_row(ui, "Stroke Color", |ui| {
                                            ui.color_edit_button_srgba_unmultiplied(
                                                &mut style.stroke_color,
                                            );
                                        });
                                        prop_row(ui, "Stroke W", |ui| {
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut style.stroke_width,
                                                    0.0..=20.0,
                                                )
                                                .show_value(true),
                                            );
                                        });
                                        if sp_flags.any() {
                                            text_spacing_undo = Some((old_spacing, sp_flags));
                                        }
                                    }
                                    LayerKind::Pin {
                                        label,
                                        color,
                                        radius_px,
                                        marker_style,
                                        pulse_enabled,
                                        pulse_period_s,
                                        pulse_max_radius_px,
                                        pulse_rings,
                                        ..
                                    } => {
                                        let old_pulse = PinPulseState {
                                            pulse_enabled: *pulse_enabled,
                                            pulse_period_s: *pulse_period_s,
                                            pulse_max_radius_px: *pulse_max_radius_px,
                                            pulse_rings: *pulse_rings,
                                        };
                                        let mut p_flags = EffectUndoFlags::default();
                                        prop_row(ui, "Label", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(label)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Pin label"),
                                            );
                                        });
                                        prop_row(ui, "Marker Style", |ui| {
                                            let ms_label = |m: PinMarkerStyle| match m {
                                                PinMarkerStyle::Dot => "Dot",
                                                PinMarkerStyle::TargetReticle => "Target Reticle",
                                                PinMarkerStyle::Shockwave => "Shockwave",
                                            };
                                            egui::ComboBox::from_id_salt("pin_marker_style_combo")
                                                .selected_text(ms_label(*marker_style))
                                                .show_ui(ui, |ui| {
                                                    for m in [
                                                        PinMarkerStyle::Dot,
                                                        PinMarkerStyle::TargetReticle,
                                                        PinMarkerStyle::Shockwave,
                                                    ] {
                                                        if ui
                                                            .selectable_label(
                                                                *marker_style == m,
                                                                ms_label(m),
                                                            )
                                                            .clicked()
                                                            && *marker_style != m
                                                        {
                                                            marker_style_prev = Some(*marker_style);
                                                            *marker_style = m;
                                                        }
                                                    }
                                                });
                                        });
                                        prop_row(ui, "Color", |ui| {
                                            ui.color_edit_button_srgba_unmultiplied(color);
                                        });
                                        prop_row(ui, "Radius", |ui| {
                                            ui.add(
                                                egui::Slider::new(radius_px, 4.0..=32.0)
                                                    .show_value(true),
                                            );
                                        });
                                        prop_row(ui, "Radar Pulse", |ui| {
                                            if ui
                                                .checkbox(pulse_enabled, "Enable")
                                                .on_hover_text(
                                                    "Emit animated expanding radar rings behind this pin",
                                                )
                                                .changed()
                                            {
                                                p_flags.discrete_changed = true;
                                            }
                                        });
                                        if *pulse_enabled {
                                            prop_row(ui, "Period (s)", |ui| {
                                                let r = ui
                                                    .add(
                                                        egui::Slider::new(
                                                            pulse_period_s,
                                                            0.3..=6.0,
                                                        )
                                                        .fixed_decimals(2)
                                                        .suffix("s")
                                                        .show_value(true),
                                                    )
                                                    .on_hover_text("Duration of one pulse cycle");
                                                p_flags.record_slider(&r);
                                            });
                                            prop_row(ui, "Max Radius", |ui| {
                                                let r = ui
                                                    .add(
                                                        egui::Slider::new(
                                                            pulse_max_radius_px,
                                                            8.0..=160.0,
                                                        )
                                                        .fixed_decimals(0)
                                                        .suffix("px")
                                                        .show_value(true),
                                                    )
                                                    .on_hover_text(
                                                        "Maximum expanded ring radius (scaled to viewport)",
                                                    );
                                                p_flags.record_slider(&r);
                                            });
                                            prop_row(ui, "Rings", |ui| {
                                                let mut rings_u32 = (*pulse_rings).clamp(1, 4) as u32;
                                                let r = ui
                                                    .add(
                                                        egui::Slider::new(&mut rings_u32, 1..=4)
                                                            .show_value(true),
                                                    )
                                                    .on_hover_text("Number of staggered pulse rings");
                                                if r.changed() {
                                                    *pulse_rings = rings_u32.clamp(1, 4) as u8;
                                                }
                                                p_flags.record_slider(&r);
                                            });
                                        }
                                        pulse_undo = Some((old_pulse, p_flags));
                                    }
                                    LayerKind::Image {
                                        anchor,
                                        width_px,
                                        height_px,
                                        path_layer_id,
                                        ..
                                    } => {
                                        prop_row(ui, "Size", |ui| {
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::DragValue::new(width_px)
                                                        .range(4.0..=2048.0)
                                                        .prefix("W: "),
                                                );
                                                ui.add(
                                                    egui::DragValue::new(height_px)
                                                        .range(4.0..=2048.0)
                                                        .prefix("H: "),
                                                );
                                            });
                                        });
                                        let current_route_label = match path_layer_id.as_deref() {
                                            None => "None",
                                            Some(id) => route_options
                                                .iter()
                                                .find(|(rid, _)| rid == id)
                                                .map(|(_, rname)| rname.as_str())
                                                .unwrap_or("Missing Route"),
                                        };
                                        prop_row(ui, "Follow Route", |ui| {
                                            egui::ComboBox::from_id_salt(
                                                "image_follow_route_combo",
                                            )
                                            .selected_text(truncate_chars(current_route_label, 18))
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        path_layer_id.is_none(),
                                                        "None",
                                                    )
                                                    .clicked()
                                                {
                                                    image_route_prev = apply_image_follow_route(
                                                        path_layer_id,
                                                        anchor,
                                                        None,
                                                    );
                                                }
                                                for (rid, rname) in &route_options {
                                                    let selected = path_layer_id.as_deref()
                                                        == Some(rid.as_str());
                                                    if ui
                                                        .selectable_label(selected, rname)
                                                        .clicked()
                                                    {
                                                        image_route_prev = apply_image_follow_route(
                                                            path_layer_id,
                                                            anchor,
                                                            Some(rid.as_str()),
                                                        );
                                                    }
                                                }
                                            });
                                        });
                                    }
                                    LayerKind::Callout {
                                        title,
                                        subtitle,
                                        style,
                                        ..
                                    } => {
                                        let preset_label = |p: CalloutPreset| match p {
                                            CalloutPreset::Card => "Card",
                                            CalloutPreset::LeaderLabel => "Leader Label",
                                            CalloutPreset::EraBadge => "Era Badge",
                                            CalloutPreset::Counter => "Counter",
                                            CalloutPreset::FlagCard => "Flag Card",
                                            CalloutPreset::StatBar => "Stat Bar",
                                            CalloutPreset::BracketStamp => "Bracket Stamp",
                                            CalloutPreset::PillTag => "Pill Tag",
                                        };
                                        prop_row(ui, "Preset", |ui| {
                                            egui::ComboBox::from_id_salt("callout_preset_combo")
                                                .selected_text(preset_label(style.preset))
                                                .show_ui(ui, |ui| {
                                                    for p in [
                                                        CalloutPreset::Card,
                                                        CalloutPreset::LeaderLabel,
                                                        CalloutPreset::EraBadge,
                                                        CalloutPreset::Counter,
                                                        CalloutPreset::FlagCard,
                                                        CalloutPreset::StatBar,
                                                        CalloutPreset::BracketStamp,
                                                        CalloutPreset::PillTag,
                                                    ] {
                                                        let selected = style.preset == p;
                                                        if ui
                                                            .selectable_label(
                                                                selected,
                                                                preset_label(p),
                                                            )
                                                            .clicked()
                                                            && !selected
                                                        {
                                                            callout_preset_prev =
                                                                Some(style.preset);
                                                            style.preset = p;
                                                        }
                                                    }
                                                });
                                        });
                                        prop_row(ui, "Title", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(title)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Callout title"),
                                            );
                                        });
                                        prop_row(ui, "Subtitle", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(subtitle)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Optional subtitle"),
                                            );
                                        });
                                        if style.preset == CalloutPreset::Counter {
                                            prop_row(ui, "Range", |ui| {
                                                ui.horizontal(|ui| {
                                                    ui.add(
                                                        egui::DragValue::new(
                                                            &mut style.counter_start,
                                                        )
                                                        .speed(1.0)
                                                        .prefix("Start: "),
                                                    );
                                                    ui.add(
                                                        egui::DragValue::new(
                                                            &mut style.counter_end,
                                                        )
                                                        .speed(1.0)
                                                        .prefix("End: "),
                                                    );
                                                });
                                            });
                                            prop_row(ui, "Decimals", |ui| {
                                                ui.add(
                                                    egui::DragValue::new(
                                                        &mut style.counter_decimals,
                                                    )
                                                    .range(0..=2),
                                                );
                                            });
                                            prop_row(ui, "Prefix", |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut style.counter_prefix,
                                                    )
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("e.g. $"),
                                                );
                                            });
                                            prop_row(ui, "Suffix", |ui| {
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut style.counter_suffix,
                                                    )
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("e.g. M"),
                                                );
                                            });
                                        }
                                        if matches!(
                                            style.preset,
                                            CalloutPreset::FlagCard | CalloutPreset::StatBar
                                        ) {
                                            callout_vis_undo =
                                                Some(edit_callout_vis_fields(ui, style));
                                        }
                                        prop_row(ui, "Offset", |ui| {
                                            ui.horizontal(|ui| {
                                                ui.add(
                                                    egui::DragValue::new(&mut style.offset_px[0])
                                                        .range(-400.0..=400.0)
                                                        .speed(2.0)
                                                        .prefix("X: "),
                                                );
                                                ui.add(
                                                    egui::DragValue::new(&mut style.offset_px[1])
                                                        .range(-400.0..=400.0)
                                                        .speed(2.0)
                                                        .prefix("Y: "),
                                                );
                                            });
                                        });
                                        prop_row(ui, "Font", |ui| {
                                            if let Some(old) = edit_font_family_combo(
                                                ui,
                                                "callout_font_family_combo",
                                                &mut style.font_family,
                                            ) {
                                                font_family_prev = Some(old);
                                            }
                                        });
                                        prop_row(ui, "Font Size", |ui| {
                                            ui.add(
                                                egui::Slider::new(
                                                    &mut style.font_size,
                                                    12.0..=96.0,
                                                )
                                                .show_value(true),
                                            );
                                        });
                                        prop_row(ui, "Colors", |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label("BG");
                                                ui.color_edit_button_srgba_unmultiplied(
                                                    &mut style.bg_color,
                                                );
                                                ui.label("Accent");
                                                ui.color_edit_button_srgba_unmultiplied(
                                                    &mut style.accent_color,
                                                );
                                                ui.label("Text");
                                                ui.color_edit_button_srgba_unmultiplied(
                                                    &mut style.text_color,
                                                );
                                            });
                                        });
                                    }
                                    LayerKind::Overlay2D {
                                        title,
                                        subtitle,
                                        x_pct,
                                        y_pct,
                                        width_pct,
                                        style,
                                    } => {
                                        let old_ov = Overlay2DUndoState {
                                            x_pct: *x_pct,
                                            y_pct: *y_pct,
                                            width_pct: *width_pct,
                                            style: style.clone(),
                                        };
                                        let mut ov_flags = EffectUndoFlags::default();
                                        let preset_label = |p: Overlay2DPreset| match p {
                                            Overlay2DPreset::ChapterTitle => "Chapter Title",
                                            Overlay2DPreset::PhotoFrame => "Photo Frame",
                                            Overlay2DPreset::FactBox => "Fact Box",
                                        };
                                        prop_row(ui, "Preset", |ui| {
                                            egui::ComboBox::from_id_salt("overlay_preset_combo")
                                                .selected_text(preset_label(style.preset))
                                                .show_ui(ui, |ui| {
                                                    for p in [
                                                        Overlay2DPreset::ChapterTitle,
                                                        Overlay2DPreset::PhotoFrame,
                                                        Overlay2DPreset::FactBox,
                                                    ] {
                                                        if ui
                                                            .selectable_label(
                                                                style.preset == p,
                                                                preset_label(p),
                                                            )
                                                            .clicked()
                                                            && style.preset != p
                                                        {
                                                            style.preset = p;
                                                            ov_flags.discrete_changed = true;
                                                        }
                                                    }
                                                });
                                        });
                                        prop_row(ui, "Title", |ui| {
                                            ui.add(
                                                egui::TextEdit::singleline(title)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Overlay title"),
                                            );
                                        });
                                        prop_row(ui, "Subtitle", |ui| {
                                            ui.add(
                                                egui::TextEdit::multiline(subtitle)
                                                    .desired_rows(2)
                                                    .desired_width(f32::INFINITY)
                                                    .hint_text("Subtitle or body text"),
                                            );
                                        });
                                        prop_row(ui, "Position", |ui| {
                                            ui.horizontal(|ui| {
                                                let rx = ui.add(
                                                    egui::DragValue::new(x_pct)
                                                        .speed(0.01)
                                                        .range(0.0..=1.0)
                                                        .fixed_decimals(2)
                                                        .prefix("X "),
                                                );
                                                ov_flags.record_slider(&rx);
                                                let ry = ui.add(
                                                    egui::DragValue::new(y_pct)
                                                        .speed(0.01)
                                                        .range(0.0..=1.0)
                                                        .fixed_decimals(2)
                                                        .prefix("Y "),
                                                );
                                                ov_flags.record_slider(&ry);
                                            });
                                        });
                                        prop_row(ui, "Width", |ui| {
                                            let r = ui.add(
                                                egui::Slider::new(width_pct, 0.08..=0.95)
                                                    .fixed_decimals(2),
                                            );
                                            ov_flags.record_slider(&r);
                                        });
                                        prop_row(ui, "Font", |ui| {
                                            if let Some(old) = edit_font_family_combo(
                                                ui,
                                                "overlay_font_family_combo",
                                                &mut style.font_family,
                                            ) {
                                                font_family_prev = Some(old);
                                            }
                                        });
                                        prop_row(ui, "Font Size", |ui| {
                                            let r = ui.add(
                                                egui::Slider::new(&mut style.font_size, 10.0..=120.0)
                                                    .fixed_decimals(0),
                                            );
                                            ov_flags.record_slider(&r);
                                        });
                                        if style.preset == Overlay2DPreset::PhotoFrame {
                                            prop_row(ui, "Image", |ui| {
                                                ui.horizontal(|ui| {
                                                    if ui.small_button("Pick...").clicked() {
                                                        if let Some(p) = rfd::FileDialog::new()
                                                            .add_filter(
                                                                "Image / SVG",
                                                                &["png", "jpg", "jpeg", "webp", "svg"],
                                                            )
                                                            .pick_file()
                                                        {
                                                            style.image_path = Some(p);
                                                            ov_flags.discrete_changed = true;
                                                        }
                                                    }
                                                    if style.image_path.is_some()
                                                        && ui.small_button("Clear").clicked()
                                                    {
                                                        style.image_path = None;
                                                        ov_flags.discrete_changed = true;
                                                    }
                                                });
                                            });
                                            prop_row(ui, "Flag Code", |ui| {
                                                let mut code =
                                                    style.flag_code.clone().unwrap_or_default();
                                                if ui
                                                    .add(
                                                        egui::TextEdit::singleline(&mut code)
                                                            .desired_width(64.0)
                                                            .hint_text("id"),
                                                    )
                                                    .changed()
                                                {
                                                    let trimmed = code.trim().to_ascii_lowercase();
                                                    style.flag_code = if trimmed.is_empty() {
                                                        None
                                                    } else {
                                                        Some(trimmed)
                                                    };
                                                    ov_flags.discrete_changed = true;
                                                }
                                            });
                                        }
                                        prop_row(ui, "Colors", |ui| {
                                            ui.horizontal(|ui| {
                                                ui.label("BG");
                                                if ui
                                                    .color_edit_button_srgba_unmultiplied(
                                                        &mut style.bg_color,
                                                    )
                                                    .changed()
                                                {
                                                    ov_flags.discrete_changed = true;
                                                }
                                                ui.label("Accent");
                                                if ui
                                                    .color_edit_button_srgba_unmultiplied(
                                                        &mut style.accent_color,
                                                    )
                                                    .changed()
                                                {
                                                    ov_flags.discrete_changed = true;
                                                }
                                                ui.label("Text");
                                                if ui
                                                    .color_edit_button_srgba_unmultiplied(
                                                        &mut style.text_color,
                                                    )
                                                    .changed()
                                                {
                                                    ov_flags.discrete_changed = true;
                                                }
                                            });
                                        });
                                        if ov_flags.any() {
                                            overlay_undo = Some((old_ov, ov_flags));
                                        }
                                    }
                                });
                        },
                    );

                    // Card 2: 3D & Anchor (open by default for anchored layers)
                    if let Some(anchor) = layer.anchor_mut() {
                        ui.add_space(6.0);
                        effect_card(
                            ui,
                            ("ec_3d_anchor", &cur_layer_id),
                            "3D & Anchor",
                            true,
                            |ui| {
                                egui::Grid::new(("ec_3d_anchor_grid", &cur_layer_id))
                                    .num_columns(2)
                                    .spacing([8.0, 6.0])
                                    .show(ui, |ui| {
                                        edit_anchor(ui, anchor, cam.zoom);
                                    });
                            },
                        );
                    }

                    // Card 3: Group & Timing (collapsed by default)
                    ui.add_space(6.0);
                    effect_card(
                        ui,
                        ("ec_group_timing", &cur_layer_id),
                        "Group & Timing",
                        false,
                        |ui| {
                            egui::Grid::new(("ec_group_timing_grid", &cur_layer_id))
                                .num_columns(2)
                                .spacing([8.0, 6.0])
                                .show(ui, |ui| {
                                    prop_row(ui, "Name", |ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut layer.name)
                                                .desired_width(f32::INFINITY)
                                                .hint_text("Layer name"),
                                        );
                                    });
                                    let current_group_label = match cur_group_id.as_deref() {
                                        None => "None",
                                        Some(id) => group_options
                                            .iter()
                                            .find(|(gid, _)| gid == id)
                                            .map(|(_, gname)| gname.as_str())
                                            .unwrap_or("None"),
                                    };
                                    prop_row(ui, "Group", |ui| {
                                        egui::ComboBox::from_id_salt("layer_group_combo")
                                            .selected_text(truncate_chars(current_group_label, 18))
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(cur_group_id.is_none(), "None")
                                                    .clicked()
                                                    && cur_group_id.is_some()
                                                {
                                                    group_change = Some(None);
                                                }
                                                for (gid, gname) in &group_options {
                                                    let selected = cur_group_id.as_deref()
                                                        == Some(gid.as_str());
                                                    if ui
                                                        .selectable_label(selected, gname)
                                                        .clicked()
                                                        && !selected
                                                    {
                                                        group_change = Some(Some(gid.clone()));
                                                    }
                                                }
                                            });
                                    });
                                    prop_row(ui, "Timing", |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add(
                                                egui::DragValue::new(&mut layer.in_s)
                                                    .speed(0.1)
                                                    .prefix("In: ")
                                                    .suffix("s"),
                                            );
                                            ui.add(
                                                egui::DragValue::new(&mut layer.out_s)
                                                    .speed(0.1)
                                                    .prefix("Out: ")
                                                    .suffix("s"),
                                            );
                                        });
                                    });
                                    prop_row(ui, "Fade", |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.add(
                                                egui::DragValue::new(&mut layer.fade_in_s)
                                                    .speed(0.05)
                                                    .range(0.0..=10.0)
                                                    .prefix("In: ")
                                                    .suffix("s"),
                                            );
                                            ui.add(
                                                egui::DragValue::new(&mut layer.fade_out_s)
                                                    .speed(0.05)
                                                    .range(0.0..=10.0)
                                                    .prefix("Out: ")
                                                    .suffix("s"),
                                            );
                                            if has_anchor {
                                                ui.add(
                                                    egui::DragValue::new(&mut layer.pop_in_s)
                                                        .speed(0.05)
                                                        .range(0.0..=3.0)
                                                        .prefix("Pop-In: ")
                                                        .suffix("s"),
                                                );
                                            }
                                        });
                                    });
                                    motion_undo = Some(edit_layer_motion(ui, layer));
                                });
                        },
                    );
                }

                if let Some((old_mainland, old_ratio)) = polygon_preset_prev {
                    let mut prev = app.project.clone();
                    if let Some(LayerKind::Polygon { style, .. }) = prev
                        .scenes
                        .get_mut(app.active_scene_idx)
                        .and_then(|s| s.layers.get_mut(idx))
                        .map(|l| &mut l.kind)
                    {
                        style.mainland_only = old_mainland;
                        style.min_island_ratio = old_ratio;
                    }
                    app.record_snapshot(prev);
                }
                if let Some((old_hatch, flags)) = hatch_undo {
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        if let Some(LayerKind::Polygon { style, .. }) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            old_hatch.restore_into(style);
                        }
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            if let Some(LayerKind::Polygon { style, .. }) = prev
                                .scenes
                                .get_mut(app.active_scene_idx)
                                .and_then(|s| s.layers.get_mut(idx))
                                .map(|l| &mut l.kind)
                            {
                                old_hatch.restore_into(style);
                            }
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                let changed = prev
                                    .scenes
                                    .get(app.active_scene_idx)
                                    .and_then(|s| s.layers.get(idx))
                                    .zip(
                                        app.project
                                            .scenes
                                            .get(app.active_scene_idx)
                                            .and_then(|s| s.layers.get(idx)),
                                    )
                                    .map(|(a, b)| a.kind != b.kind)
                                    .unwrap_or(false);
                                if changed {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }
                }
                if let Some((old_route, flags)) = route_undo {
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        if let Some(LayerKind::Route { style, .. }) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            old_route.restore_into(style);
                        }
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            if let Some(LayerKind::Route { style, .. }) = prev
                                .scenes
                                .get_mut(app.active_scene_idx)
                                .and_then(|s| s.layers.get_mut(idx))
                                .map(|l| &mut l.kind)
                            {
                                old_route.restore_into(style);
                            }
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                let changed = prev
                                    .scenes
                                    .get(app.active_scene_idx)
                                    .and_then(|s| s.layers.get(idx))
                                    .zip(
                                        app.project
                                            .scenes
                                            .get(app.active_scene_idx)
                                            .and_then(|s| s.layers.get(idx)),
                                    )
                                    .map(|(a, b)| a.kind != b.kind)
                                    .unwrap_or(false);
                                if changed {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }
                }
                if let Some((old_motion, flags)) = motion_undo {
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        if let Some(l) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                        {
                            old_motion.restore_into(l);
                        }
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            if let Some(l) = prev
                                .scenes
                                .get_mut(app.active_scene_idx)
                                .and_then(|s| s.layers.get_mut(idx))
                            {
                                old_motion.restore_into(l);
                            }
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                let changed = prev
                                    .scenes
                                    .get(app.active_scene_idx)
                                    .and_then(|s| s.layers.get(idx))
                                    .zip(
                                        app.project
                                            .scenes
                                            .get(app.active_scene_idx)
                                            .and_then(|s| s.layers.get(idx)),
                                    )
                                    .map(|(a, b)| {
                                        a.entrance_anim != b.entrance_anim
                                            || (a.anim_in_s - b.anim_in_s).abs() > 1e-6
                                            || a.idle_anim != b.idle_anim
                                            || (a.idle_speed - b.idle_speed).abs() > 1e-6
                                    })
                                    .unwrap_or(false);
                                if changed {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }
                }
                if let Some(old_ms) = marker_style_prev {
                    let mut prev = app.project.clone();
                    if let Some(LayerKind::Pin { marker_style, .. }) = prev
                        .scenes
                        .get_mut(app.active_scene_idx)
                        .and_then(|s| s.layers.get_mut(idx))
                        .map(|l| &mut l.kind)
                    {
                        *marker_style = old_ms;
                    }
                    app.record_snapshot(prev);
                }
                if let Some((old_sp, flags)) = text_spacing_undo {
                    if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                        let mut prev = app.project.clone();
                        if let Some(LayerKind::Text { style, .. }) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            style.letter_spacing = old_sp;
                        }
                        app.effect_drag_undo_snapshot = Some(prev);
                    }
                    if flags.drag_stopped {
                        if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                            app.record_snapshot(prev);
                        }
                    }
                }
                if let Some((old_ov, flags)) = overlay_undo {
                    let restore = |proj: &mut Project| {
                        if let Some(LayerKind::Overlay2D {
                            x_pct,
                            y_pct,
                            width_pct,
                            style,
                            ..
                        }) = proj
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            *x_pct = old_ov.x_pct;
                            *y_pct = old_ov.y_pct;
                            *width_pct = old_ov.width_pct;
                            *style = old_ov.style.clone();
                        }
                    };
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        restore(&mut prev);
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            restore(&mut prev);
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                app.record_snapshot(prev);
                            }
                        }
                    }
                }
                if let Some((old_pulse, flags)) = pulse_undo {
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        if let Some(LayerKind::Pin {
                            pulse_enabled,
                            pulse_period_s,
                            pulse_max_radius_px,
                            pulse_rings,
                            ..
                        }) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            *pulse_enabled = old_pulse.pulse_enabled;
                            *pulse_period_s = old_pulse.pulse_period_s;
                            *pulse_max_radius_px = old_pulse.pulse_max_radius_px;
                            *pulse_rings = old_pulse.pulse_rings;
                        }
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            if let Some(LayerKind::Pin {
                                pulse_enabled,
                                pulse_period_s,
                                pulse_max_radius_px,
                                pulse_rings,
                                ..
                            }) = prev
                                .scenes
                                .get_mut(app.active_scene_idx)
                                .and_then(|s| s.layers.get_mut(idx))
                                .map(|l| &mut l.kind)
                            {
                                *pulse_enabled = old_pulse.pulse_enabled;
                                *pulse_period_s = old_pulse.pulse_period_s;
                                *pulse_max_radius_px = old_pulse.pulse_max_radius_px;
                                *pulse_rings = old_pulse.pulse_rings;
                            }
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                let changed = prev
                                    .scenes
                                    .get(app.active_scene_idx)
                                    .and_then(|s| s.layers.get(idx))
                                    .zip(
                                        app.project
                                            .scenes
                                            .get(app.active_scene_idx)
                                            .and_then(|s| s.layers.get(idx)),
                                    )
                                    .map(|(a, b)| a.kind != b.kind)
                                    .unwrap_or(false);
                                if changed {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }
                }
                if let Some((old_path_id, old_orient)) = image_route_prev {
                    let mut prev = app.project.clone();
                    if let Some(LayerKind::Image {
                        path_layer_id,
                        anchor,
                        ..
                    }) = prev
                        .scenes
                        .get_mut(app.active_scene_idx)
                        .and_then(|s| s.layers.get_mut(idx))
                        .map(|l| &mut l.kind)
                    {
                        *path_layer_id = old_path_id;
                        anchor.orientation = old_orient;
                    }
                    app.record_snapshot(prev);
                }
                if let Some(old_preset) = callout_preset_prev {
                    let mut prev = app.project.clone();
                    if let Some(LayerKind::Callout { style, .. }) = prev
                        .scenes
                        .get_mut(app.active_scene_idx)
                        .and_then(|s| s.layers.get_mut(idx))
                        .map(|l| &mut l.kind)
                    {
                        style.preset = old_preset;
                    }
                    app.record_snapshot(prev);
                }
                if let Some((old_vis, flags)) = callout_vis_undo {
                    if flags.discrete_changed {
                        let mut prev = app.project.clone();
                        if let Some(LayerKind::Callout { style, .. }) = prev
                            .scenes
                            .get_mut(app.active_scene_idx)
                            .and_then(|s| s.layers.get_mut(idx))
                            .map(|l| &mut l.kind)
                        {
                            old_vis.restore_into(style);
                        }
                        app.effect_drag_undo_snapshot = None;
                        app.record_snapshot(prev);
                    } else {
                        if flags.drag_started && app.effect_drag_undo_snapshot.is_none() {
                            let mut prev = app.project.clone();
                            if let Some(LayerKind::Callout { style, .. }) = prev
                                .scenes
                                .get_mut(app.active_scene_idx)
                                .and_then(|s| s.layers.get_mut(idx))
                                .map(|l| &mut l.kind)
                            {
                                old_vis.restore_into(style);
                            }
                            app.effect_drag_undo_snapshot = Some(prev);
                        }
                        if flags.drag_stopped {
                            if let Some(prev) = app.effect_drag_undo_snapshot.take() {
                                let changed = prev
                                    .scenes
                                    .get(app.active_scene_idx)
                                    .and_then(|s| s.layers.get(idx))
                                    .zip(
                                        app.project
                                            .scenes
                                            .get(app.active_scene_idx)
                                            .and_then(|s| s.layers.get(idx)),
                                    )
                                    .map(|(a, b)| a.kind != b.kind)
                                    .unwrap_or(false);
                                if changed {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }
                }
                if let Some(old_font) = font_family_prev {
                    let mut prev = app.project.clone();
                    match prev
                        .scenes
                        .get_mut(app.active_scene_idx)
                        .and_then(|s| s.layers.get_mut(idx))
                        .map(|l| &mut l.kind)
                    {
                        Some(LayerKind::Text { style, .. }) => {
                            style.font_family = old_font;
                        }
                        Some(LayerKind::Callout { style, .. }) => {
                            style.font_family = old_font;
                        }
                        Some(LayerKind::Overlay2D { style, .. }) => {
                            style.font_family = old_font;
                        }
                        _ => {}
                    }
                    app.record_snapshot(prev);
                }

                if let Some(new_gid) = group_change {
                    let prev = app.project.clone();
                    if let Some(layer) = app.active_scene_mut().layers.get_mut(idx) {
                        layer.group_id = new_gid;
                    }
                    app.record_snapshot(prev);
                }

                if wants_camera {
                    app.select_camera();
                } else if wants_duplicate {
                    app.duplicate_selected_layer();
                }
            }
            PropertiesMode::Audio(idx) => {
                let mut wants_camera = false;
                let mut wants_delete = false;
                if let Some(track) = app.project.audio_tracks.get_mut(idx) {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Properties: Audio")
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Camera")
                                .on_hover_text("Switch to Camera properties")
                                .clicked()
                            {
                                wants_camera = true;
                            }
                        });
                    });
                    ui.add_space(4.0);

                    ui.add(
                        egui::TextEdit::singleline(&mut track.name)
                            .desired_width(f32::INFINITY)
                            .hint_text("Track name"),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Role:");
                        egui::ComboBox::from_id_salt("audio_role_combo")
                            .selected_text(audio_role_label(track.role))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut track.role,
                                    AudioRole::Voiceover,
                                    "Voiceover",
                                );
                                ui.selectable_value(&mut track.role, AudioRole::Bgm, "Bgm");
                                ui.selectable_value(&mut track.role, AudioRole::Sfx, "Sfx");
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("Start (s):");
                        ui.add(
                            egui::DragValue::new(&mut track.start_s)
                                .speed(0.1)
                                .range(0.0..=3600.0)
                                .suffix("s"),
                        );
                    });
                    ui.add(egui::Slider::new(&mut track.volume, 0.0..=2.0).text("Volume"));
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut track.fade_in_s)
                                .speed(0.05)
                                .range(0.0..=60.0)
                                .prefix("Fade In: ")
                                .suffix("s"),
                        );
                        ui.add(
                            egui::DragValue::new(&mut track.fade_out_s)
                                .speed(0.05)
                                .range(0.0..=60.0)
                                .prefix("Fade Out: ")
                                .suffix("s"),
                        );
                    });
                    ui.add_space(6.0);
                    if ui.button("Delete Track").clicked() {
                        wants_delete = true;
                    }
                }
                if wants_delete {
                    let prev = app.project.clone();
                    let removed_name = app.project.audio_tracks.remove(idx).name;
                    app.selected_audio_idx = None;
                    app.record_snapshot(prev);
                    app.status_msg = format!("Deleted audio track '{removed_name}'");
                } else if wants_camera {
                    app.select_camera();
                }
            }
            PropertiesMode::Subtitle(idx) => {
                let mut wants_camera = false;
                let mut wants_import = false;
                let mut wants_add = false;
                let mut wants_delete = false;
                let mut discrete_style_prev: Option<(bool, bool)> = None;
                let mut subtitle_font_prev: Option<FontFamily> = None;
                let max_t = app.project.total_duration_s().max(app.active_scene().duration_s);

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Effect Controls: Subtitles")
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Camera")
                            .on_hover_text("Switch to Camera properties")
                            .clicked()
                        {
                            wants_camera = true;
                        }
                    });
                });
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui
                        .small_button("Import .srt")
                        .on_hover_text("Replace cues with subtitles from an .srt file")
                        .clicked()
                    {
                        wants_import = true;
                    }
                    if ui
                        .small_button("+ Cue")
                        .on_hover_text("Add a 3.0s caption cue at the playhead")
                        .clicked()
                    {
                        wants_add = true;
                    }
                    if ui
                        .small_button("Delete")
                        .on_hover_text("Delete the selected subtitle cue")
                        .clicked()
                    {
                        wants_delete = true;
                    }
                });
                ui.add_space(6.0);

                if let Some(cue) = app.project.subtitles.get_mut(idx) {
                    let cue_id = cue.id.clone();
                    effect_card(
                        ui,
                        ("ec_subtitle_cue", &cue_id),
                        "Selected Cue",
                        true,
                        |ui| {
                            egui::Grid::new(("ec_subtitle_cue_grid", &cue_id))
                                .num_columns(2)
                                .spacing([8.0, 6.0])
                                .show(ui, |ui| {
                                    prop_row(ui, "Timing", |ui| {
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(
                                                    egui::DragValue::new(&mut cue.start_s)
                                                        .speed(0.05)
                                                        .range(0.0..=max_t.max(0.1))
                                                        .fixed_decimals(2)
                                                        .prefix("Start: ")
                                                        .suffix("s"),
                                                )
                                                .changed()
                                            {
                                                if cue.end_s < cue.start_s + 0.1 {
                                                    cue.end_s = cue.start_s + 0.1;
                                                }
                                            }
                                            if ui
                                                .add(
                                                    egui::DragValue::new(&mut cue.end_s)
                                                        .speed(0.05)
                                                        .range((cue.start_s + 0.1)..=max_t.max(cue.start_s + 0.1))
                                                        .fixed_decimals(2)
                                                        .prefix("End: ")
                                                        .suffix("s"),
                                                )
                                                .changed()
                                            {
                                                cue.end_s = cue.end_s.max(cue.start_s + 0.1);
                                            }
                                        });
                                    });
                                    prop_row(ui, "Text", |ui| {
                                        ui.add(
                                            egui::TextEdit::multiline(&mut cue.text)
                                                .desired_rows(3)
                                                .desired_width(f32::INFINITY)
                                                .hint_text("Caption text"),
                                        );
                                    });
                                });
                        },
                    );
                }

                ui.add_space(6.0);
                {
                    let style = &mut app.project.subtitle_style;
                    let old_enabled = style.enabled;
                    let old_bg_pill = style.bg_pill;
                    effect_card(
                        ui,
                        "ec_subtitle_style",
                        "Subtitle Style",
                        true,
                        |ui| {
                            egui::Grid::new("ec_subtitle_style_grid")
                                .num_columns(2)
                                .spacing([8.0, 6.0])
                                .show(ui, |ui| {
                                    prop_row(ui, "Enabled", |ui| {
                                        if ui.checkbox(&mut style.enabled, "Show captions").changed()
                                        {
                                            discrete_style_prev = Some((old_enabled, old_bg_pill));
                                        }
                                    });
                                    prop_row(ui, "Font", |ui| {
                                        if let Some(old) = edit_font_family_combo(
                                            ui,
                                            "subtitle_font_family_combo",
                                            &mut style.font_family,
                                        ) {
                                            subtitle_font_prev = Some(old);
                                        }
                                    });
                                    prop_row(ui, "Font Size", |ui| {
                                        ui.add(
                                            egui::Slider::new(&mut style.font_size, 12.0..=72.0)
                                                .fixed_decimals(1)
                                                .show_value(true),
                                        );
                                    });
                                    prop_row(ui, "Bottom Margin", |ui| {
                                        let mut pct = (style.bottom_margin_pct.clamp(0.04, 0.45)
                                            * 100.0)
                                            .clamp(4.0, 45.0);
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut pct, 4.0..=45.0)
                                                    .fixed_decimals(1)
                                                    .suffix("%")
                                                    .show_value(true),
                                            )
                                            .on_hover_text(
                                                "Safe-zone distance from bottom edge (higher clears Shorts/Reels UI)",
                                            )
                                            .changed()
                                        {
                                            style.bottom_margin_pct =
                                                (pct / 100.0).clamp(0.04, 0.45);
                                        }
                                    });
                                    prop_row(ui, "Text / Outline", |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label("Text");
                                            ui.color_edit_button_srgba_unmultiplied(
                                                &mut style.color,
                                            );
                                            ui.label("Outline");
                                            ui.color_edit_button_srgba_unmultiplied(
                                                &mut style.stroke_color,
                                            );
                                        });
                                    });
                                    prop_row(ui, "Stroke W", |ui| {
                                        ui.add(
                                            egui::Slider::new(&mut style.stroke_width, 0.0..=12.0)
                                                .fixed_decimals(1)
                                                .show_value(true),
                                        );
                                    });
                                    prop_row(ui, "BG Pill", |ui| {
                                        ui.horizontal(|ui| {
                                            if ui.checkbox(&mut style.bg_pill, "Show").changed() {
                                                discrete_style_prev =
                                                    Some((old_enabled, old_bg_pill));
                                            }
                                            ui.label("BG Color");
                                            ui.color_edit_button_srgba_unmultiplied(
                                                &mut style.bg_color,
                                            );
                                        });
                                    });
                                });
                        },
                    );
                }

                if let Some((old_enabled, old_bg_pill)) = discrete_style_prev {
                    let mut prev = app.project.clone();
                    prev.subtitle_style.enabled = old_enabled;
                    prev.subtitle_style.bg_pill = old_bg_pill;
                    app.record_snapshot(prev);
                }
                if let Some(old_font) = subtitle_font_prev {
                    let mut prev = app.project.clone();
                    prev.subtitle_style.font_family = old_font;
                    app.record_snapshot(prev);
                }

                if wants_import {
                    app.import_srt_dialog();
                } else if wants_add {
                    app.add_subtitle_cue();
                } else if wants_delete {
                    let prev = app.project.clone();
                    if idx < app.project.subtitles.len() {
                        app.project.subtitles.remove(idx);
                    }
                    let remaining = app.project.subtitles.len();
                    app.selected_subtitle_idx = if remaining == 0 {
                        None
                    } else {
                        Some(idx.min(remaining - 1))
                    };
                    app.record_snapshot(prev);
                    app.status_msg = "Deleted subtitle cue".into();
                } else if wants_camera {
                    app.select_camera();
                }
            }
            PropertiesMode::Camera => {
                let mut reset_clicked = false;
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Properties: Camera")
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .small_button("Reset View")
                            .on_hover_text("Reset pitch, bearing, and roll to 0")
                            .clicked()
                        {
                            app.camera_override = Some(camera_with_reset_view(cam));
                            app.status_msg = "Camera view reset".into();
                            reset_clicked = true;
                        }
                    });
                });
                ui.add_space(4.0);

                let mut edited = cam;
                let mut changed = false;
                let mut drag_stopped = false;
                ui.horizontal(|ui| {
                    let r_lon = ui
                        .add(egui::DragValue::new(&mut edited.lon).speed(0.1).prefix("Lon: "));
                    changed |= r_lon.changed();
                    drag_stopped |= r_lon.drag_stopped();
                    let r_lat = ui
                        .add(egui::DragValue::new(&mut edited.lat).speed(0.1).prefix("Lat: "));
                    changed |= r_lat.changed();
                    drag_stopped |= r_lat.drag_stopped();
                });
                ui.add_space(2.0);
                let r_zoom = ui.add(egui::Slider::new(&mut edited.zoom, 1.0..=18.0).text("Zoom"));
                changed |= r_zoom.changed();
                drag_stopped |= r_zoom.drag_stopped();
                let r_pitch = ui.add(egui::Slider::new(&mut edited.pitch, 0.0..=75.0).text("Pitch"));
                changed |= r_pitch.changed();
                drag_stopped |= r_pitch.drag_stopped();
                let r_bearing = ui.add(egui::Slider::new(&mut edited.bearing, 0.0..=360.0).text("Bearing"));
                changed |= r_bearing.changed();
                drag_stopped |= r_bearing.drag_stopped();
                let r_roll = ui.add(egui::Slider::new(&mut edited.roll, -45.0..=45.0).text("Roll"));
                changed |= r_roll.changed();
                drag_stopped |= r_roll.drag_stopped();
                let r_fov = ui.add(egui::Slider::new(&mut edited.fov, 20.0..=80.0).text("FOV"));
                changed |= r_fov.changed();
                drag_stopped |= r_fov.drag_stopped();

                if changed {
                    app.camera_override = Some(edited);
                }
                if (drag_stopped || reset_clicked) && app.auto_keyframe && !app.playing {
                    app.add_camera_keyframe();
                }

                // Auto-Follow Target (locks camera lon/lat to an anchored layer dynamically)
                ui.add_space(6.0);
                let (follow_cur_id, follow_options) = {
                    let scene = app.active_scene();
                    let opts: Vec<(String, String)> = scene
                        .layers
                        .iter()
                        .filter(|l| l.anchor().is_some())
                        .map(|l| (l.id.clone(), l.name.clone()))
                        .collect();
                    (scene.camera_follow_layer_id.clone(), opts)
                };
                let follow_label = match follow_cur_id.as_deref() {
                    None => "None",
                    Some(id) => follow_options
                        .iter()
                        .find(|(lid, _)| lid == id)
                        .map(|(_, name)| name.as_str())
                        .unwrap_or("Missing Layer"),
                };
                let mut follow_change: Option<Option<String>> = None;
                ui.horizontal(|ui| {
                    ui.label("Auto-Follow:")
                        .on_hover_text("Dynamically lock camera lon/lat onto an anchored Pin, Text, or Image layer");
                    egui::ComboBox::from_id_salt("camera_auto_follow_combo")
                        .selected_text(truncate_chars(follow_label, 18))
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(follow_cur_id.is_none(), "None")
                                .clicked()
                                && follow_cur_id.is_some()
                            {
                                follow_change = Some(None);
                            }
                            for (lid, lname) in &follow_options {
                                let selected = follow_cur_id.as_deref() == Some(lid.as_str());
                                if ui.selectable_label(selected, lname).clicked() && !selected {
                                    follow_change = Some(Some(lid.clone()));
                                }
                            }
                        });
                });
                if let Some(new_target) = follow_change {
                    let prev = app.project.clone();
                    let target_name = new_target.as_ref().and_then(|id| {
                        follow_options
                            .iter()
                            .find(|(lid, _)| lid == id)
                            .map(|(_, name)| name.clone())
                    });
                    app.active_scene_mut().camera_follow_layer_id = new_target;
                    app.camera_override = None;
                    app.record_snapshot(prev);
                    app.status_msg = match target_name {
                        Some(name) => format!("Camera auto-following '{name}'"),
                        None => "Camera auto-follow disabled".into(),
                    };
                }

                // Collapsible 1-click Camera Orbit keyframe generator
                ui.add_space(6.0);
                let mut wants_generate_orbit = false;
                let default_pitch = if cam.pitch > 0.5 { cam.pitch } else { 42.0 };
                let mut orbit_pitch = app.orbit_pitch_deg.unwrap_or(default_pitch);
                effect_card(
                    ui,
                    "cam_orbit_card",
                    "Camera Orbit",
                    false,
                    |ui| {
                        egui::Grid::new("cam_orbit_grid")
                            .num_columns(2)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                prop_row(ui, "Angle", |ui| {
                                    ui.vertical(|ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 3.0;
                                            for deg in [90.0, 180.0, 360.0, -90.0] {
                                                let active =
                                                    (app.orbit_angle_deg - deg).abs() < 0.01;
                                                let lbl = format!("{deg:.0}°");
                                                if ui
                                                    .selectable_label(active, lbl)
                                                    .clicked()
                                                {
                                                    app.orbit_angle_deg = deg;
                                                }
                                            }
                                        });
                                        ui.add(
                                            egui::DragValue::new(&mut app.orbit_angle_deg)
                                                .speed(5.0)
                                                .range(-720.0..=720.0)
                                                .suffix("°"),
                                        );
                                    });
                                });
                                prop_row(ui, "Duration", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut app.orbit_duration_s)
                                            .speed(0.1)
                                            .range(0.5..=60.0)
                                            .suffix("s"),
                                    );
                                });
                                prop_row(ui, "Pitch", |ui| {
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut orbit_pitch)
                                                .speed(0.5)
                                                .range(0.0..=75.0)
                                                .suffix("°"),
                                        )
                                        .changed()
                                    {
                                        app.orbit_pitch_deg = Some(orbit_pitch);
                                    }
                                });
                            });
                        ui.add_space(6.0);
                        if ui
                            .button("Generate Orbit")
                            .on_hover_text(
                                "Insert Linear orbit keyframes starting at the playhead (<= 90° per segment)",
                            )
                            .clicked()
                        {
                            wants_generate_orbit = true;
                        }
                    },
                );
                if wants_generate_orbit {
                    app.generate_camera_orbit(
                        app.orbit_angle_deg,
                        app.orbit_duration_s,
                        orbit_pitch,
                    );
                }

                // Collapsible Camera Motion FX (Micro-Drift & Impact Shake)
                ui.add_space(6.0);
                let mut fx = app.active_scene().camera_fx.clone();
                let mut fx_discrete = false;
                let mut fx_drag_start = false;
                let mut fx_drag_stop = false;
                let mut fx_val_changed = false;
                let playhead_t = app.playhead_s;
                effect_card(
                    ui,
                    "cam_motion_fx_card",
                    "Camera Motion FX",
                    fx.drift_amount > 0.001 || !fx.shakes.is_empty(),
                    |ui| {
                        egui::Grid::new("cam_motion_fx_grid")
                            .num_columns(2)
                            .spacing([8.0, 6.0])
                            .show(ui, |ui| {
                                prop_row(ui, "Micro-Drift", |ui| {
                                    let r = ui.add(
                                        egui::Slider::new(&mut fx.drift_amount, 0.0..=1.0)
                                            .fixed_decimals(2),
                                    );
                                    fx_drag_start |= r.drag_started();
                                    fx_drag_stop |= r.drag_stopped();
                                    fx_val_changed |= r.changed();
                                });
                                prop_row(ui, "Drift Speed", |ui| {
                                    let r = ui.add(
                                        egui::Slider::new(&mut fx.drift_speed, 0.05..=2.5)
                                            .fixed_decimals(2)
                                            .suffix(" Hz"),
                                    );
                                    fx_drag_start |= r.drag_started();
                                    fx_drag_stop |= r.drag_stopped();
                                    fx_val_changed |= r.changed();
                                });
                            });
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui
                                .small_button("+ Impact Shake")
                                .on_hover_text("Add a decaying impact shake at the current playhead")
                                .clicked()
                            {
                                fx.shakes.push(CameraShakeEvent::new(playhead_t));
                                fx.shakes.sort_by(|a, b| {
                                    a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal)
                                });
                                fx_discrete = true;
                            }
                        });
                        let mut remove_shake: Option<usize> = None;
                        for (si, ev) in fx.shakes.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.label(
                                    egui::RichText::new(format!("{:.2}s", ev.t))
                                        .small()
                                        .monospace(),
                                );
                                let r1 = ui.add(
                                    egui::DragValue::new(&mut ev.duration_s)
                                        .speed(0.02)
                                        .range(0.05..=3.0)
                                        .fixed_decimals(2)
                                        .suffix("s"),
                                );
                                fx_drag_start |= r1.drag_started();
                                fx_drag_stop |= r1.drag_stopped();
                                fx_val_changed |= r1.changed();
                                let r2 = ui.add(
                                    egui::DragValue::new(&mut ev.intensity)
                                        .speed(0.05)
                                        .range(0.0..=2.0)
                                        .fixed_decimals(2)
                                        .prefix("I "),
                                );
                                fx_drag_start |= r2.drag_started();
                                fx_drag_stop |= r2.drag_stopped();
                                fx_val_changed |= r2.changed();
                                if ui.small_button("X").clicked() {
                                    remove_shake = Some(si);
                                }
                            });
                        }
                        if let Some(si) = remove_shake {
                            fx.shakes.remove(si);
                            fx_discrete = true;
                        }
                    },
                );
                if fx_discrete {
                    let prev = app.project.clone();
                    app.active_scene_mut().camera_fx = fx;
                    app.camera_fx_drag_undo_snapshot = None;
                    app.record_snapshot(prev);
                } else {
                    if fx_drag_start && app.camera_fx_drag_undo_snapshot.is_none() {
                        app.camera_fx_drag_undo_snapshot = Some(app.project.clone());
                    }
                    if fx_val_changed {
                        app.active_scene_mut().camera_fx = fx;
                    }
                    if fx_drag_stop {
                        if let Some(prev) = app.camera_fx_drag_undo_snapshot.take() {
                            if prev.scenes[app.active_scene_idx].camera_fx
                                != app.project.scenes[app.active_scene_idx].camera_fx
                            {
                                app.record_snapshot(prev);
                            }
                        }
                    }
                }

                let valid_sel: Vec<usize> = app
                    .selected_cam_kfs
                    .iter()
                    .copied()
                    .filter(|&i| i < app.active_scene().camera_keyframes.len())
                    .collect();
                if !valid_sel.is_empty() {
                    let header_text = if valid_sel.len() == 1 {
                        let kf_t = app.active_scene().camera_keyframes[valid_sel[0]].t;
                        format!("Selected Keyframe (t = {:.2}s)", kf_t)
                    } else {
                        format!("Selected Keyframes ({})", valid_sel.len())
                    };
                    let (common_ease, combo_label) = common_camera_kf_easing(
                        &app.active_scene().camera_keyframes,
                        &app.selected_cam_kfs,
                    );
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(header_text)
                            .small()
                            .strong()
                            .color(theme::TEXT_PRIMARY),
                    );
                    let mut new_ease: Option<EasingKind> = None;
                    ui.horizontal(|ui| {
                        ui.label("Easing:");
                        egui::ComboBox::from_id_salt("cam_kf_easing_combo")
                            .selected_text(combo_label)
                            .show_ui(ui, |ui| {
                                for option in SELECTABLE_EASINGS {
                                    let selected = common_ease == Some(option);
                                    if ui
                                        .selectable_label(selected, easing_label(option))
                                        .clicked()
                                        && common_ease != Some(option)
                                    {
                                        new_ease = Some(option);
                                    }
                                }
                            });
                    });
                    if let Some(ease) = new_ease {
                        let prev = app.project.clone();
                        let sel_set = app.selected_cam_kfs.clone();
                        if batch_apply_camera_kf_easing(app.active_scene_mut(), &sel_set, ease) {
                            app.record_snapshot(prev);
                            app.status_msg = if valid_sel.len() == 1 {
                                format!("Keyframe easing set to {}", easing_label(ease))
                            } else {
                                format!(
                                    "Set easing to {} for {} keyframes",
                                    easing_label(ease),
                                    valid_sel.len()
                                )
                            };
                        }
                    }

                    let (common_proj, proj_combo_label) = common_camera_kf_projection(
                        &app.active_scene().camera_keyframes,
                        &app.selected_cam_kfs,
                    );
                    let first_override_blend = valid_sel
                        .iter()
                        .filter_map(|&i| app.active_scene().camera_keyframes.get(i))
                        .find(|kf| kf.projection.is_some())
                        .map(|kf| kf.projection_blend_s);
                    let mut new_proj: Option<Option<ProjectionMode>> = None;
                    ui.horizontal(|ui| {
                        ui.label("Projection:");
                        egui::ComboBox::from_id_salt("cam_kf_projection_combo")
                            .selected_text(proj_combo_label)
                            .width(86.0)
                            .show_ui(ui, |ui| {
                                let options = [
                                    (None, "Inherit"),
                                    (Some(ProjectionMode::Mercator), "Flat"),
                                    (Some(ProjectionMode::Globe), "3D Globe"),
                                ];
                                for (opt, label) in options {
                                    let selected = common_proj == Some(opt);
                                    if ui.selectable_label(selected, label).clicked()
                                        && common_proj != Some(opt)
                                    {
                                        new_proj = Some(opt);
                                    }
                                }
                            });
                        if let Some(mut blend_s) = first_override_blend {
                            ui.label("Blend (s):");
                            let drag = ui
                                .add(
                                    egui::DragValue::new(&mut blend_s)
                                        .range(0.0..=3.0)
                                        .speed(0.05)
                                        .fixed_decimals(2),
                                )
                                .on_hover_text("0.0s = instant cut");
                            if drag.drag_started()
                                && app.cam_kf_blend_drag_undo_snapshot.is_none()
                            {
                                app.cam_kf_blend_drag_undo_snapshot = Some(app.project.clone());
                            }
                            if drag.changed() {
                                if !drag.dragged()
                                    && app.cam_kf_blend_drag_undo_snapshot.is_none()
                                {
                                    let prev = app.project.clone();
                                    let sel_set = app.selected_cam_kfs.clone();
                                    if batch_apply_camera_kf_blend_s(
                                        app.active_scene_mut(),
                                        &sel_set,
                                        blend_s,
                                    ) {
                                        app.record_snapshot(prev);
                                    }
                                } else {
                                    let sel_set = app.selected_cam_kfs.clone();
                                    batch_apply_camera_kf_blend_s(
                                        app.active_scene_mut(),
                                        &sel_set,
                                        blend_s,
                                    );
                                }
                            }
                            if drag.drag_stopped() {
                                if let Some(prev) = app.cam_kf_blend_drag_undo_snapshot.take() {
                                    if prev.scenes != app.project.scenes {
                                        app.record_snapshot(prev);
                                    }
                                }
                            }
                        }
                    });
                    if let Some(proj) = new_proj {
                        let prev = app.project.clone();
                        let sel_set = app.selected_cam_kfs.clone();
                        if batch_apply_camera_kf_projection(app.active_scene_mut(), &sel_set, proj)
                        {
                            app.record_snapshot(prev);
                            app.status_msg = format!(
                                "Keyframe projection set to {}",
                                projection_override_label(proj)
                            );
                        }
                    }

                    ui.add_space(6.0);
                    let current_pts = common_ease
                        .map(easing_to_bezier_points)
                        .unwrap_or_else(|| {
                            easing_to_bezier_points(
                                app.active_scene().camera_keyframes[valid_sel[0]].ease,
                            )
                        });
                    let mut ge_out = crate::graph_editor::GraphEditorOutput::default();
                    effect_card(
                        ui,
                        "cam_graph_editor_card",
                        "Graph Editor",
                        true,
                        |ui| {
                            ge_out = draw_graph_editor(ui, current_pts);
                        },
                    );
                    if ge_out.drag_started {
                        app.graph_drag_undo_snapshot = Some(app.project.clone());
                    }
                    if let Some(new_pts) = ge_out.new_points {
                        let new_bezier = EasingKind::CubicBezier(new_pts);
                        let sel_set = app.selected_cam_kfs.clone();
                        if ge_out.preset_clicked {
                            let prev = app.project.clone();
                            if batch_apply_camera_kf_easing(
                                app.active_scene_mut(),
                                &sel_set,
                                new_bezier,
                            ) {
                                app.record_snapshot(prev);
                                app.status_msg = if valid_sel.len() == 1 {
                                    format!(
                                        "Applied Bezier [{:.2}, {:.2}, {:.2}, {:.2}]",
                                        new_pts[0], new_pts[1], new_pts[2], new_pts[3]
                                    )
                                } else {
                                    format!(
                                        "Applied Bezier to {} keyframes",
                                        valid_sel.len()
                                    )
                                };
                            }
                        } else {
                            if let Some(prev) = app.graph_drag_undo_snapshot.take() {
                                app.record_snapshot(prev);
                            }
                            batch_apply_camera_kf_easing(
                                app.active_scene_mut(),
                                &sel_set,
                                new_bezier,
                            );
                        }
                    }
                    if ge_out.drag_stopped {
                        app.graph_drag_undo_snapshot = None;
                    }
                }
            }
        });
}

pub(crate) const SELECTABLE_EASINGS: [EasingKind; 5] = [
    EasingKind::Linear,
    EasingKind::EaseIn,
    EasingKind::EaseOut,
    EasingKind::EaseInOut,
    EasingKind::SmoothFlyTo,
];

pub(crate) fn easing_label(ease: EasingKind) -> &'static str {
    match ease {
        EasingKind::Linear => "Linear",
        EasingKind::EaseIn => "EaseIn",
        EasingKind::EaseOut => "EaseOut",
        EasingKind::EaseInOut => "EaseInOut",
        EasingKind::SmoothFlyTo => "SmoothFlyTo",
        EasingKind::CubicBezier(_) => "Custom Bezier",
    }
}

fn font_family_label(family: FontFamily) -> &'static str {
    match family {
        FontFamily::Sans => "Sans",
        FontFamily::Serif => "Serif",
        FontFamily::Condensed => "Condensed",
        FontFamily::Mono => "Mono",
    }
}

fn edit_font_family_combo(
    ui: &mut egui::Ui,
    id_salt: &str,
    family: &mut FontFamily,
) -> Option<FontFamily> {
    let mut prev = None;
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(font_family_label(*family))
        .show_ui(ui, |ui| {
            for candidate in [
                FontFamily::Sans,
                FontFamily::Serif,
                FontFamily::Condensed,
                FontFamily::Mono,
            ] {
                let selected = *family == candidate;
                if ui
                    .selectable_label(selected, font_family_label(candidate))
                    .clicked()
                    && !selected
                {
                    prev = Some(*family);
                    *family = candidate;
                }
            }
        });
    prev
}

fn audio_role_label(role: AudioRole) -> &'static str {
    match role {
        AudioRole::Voiceover => "Voiceover",
        AudioRole::Bgm => "Bgm",
        AudioRole::Sfx => "Sfx",
    }
}

pub(crate) fn common_camera_kf_easing(
    keyframes: &[tc_core::project::CameraKeyframe],
    selected: &std::collections::BTreeSet<usize>,
) -> (Option<EasingKind>, &'static str) {
    let mut iter = selected.iter().filter_map(|&idx| keyframes.get(idx));
    let Some(first) = iter.next() else {
        return (None, "None");
    };
    let common = first.ease;
    for kf in iter {
        if kf.ease != common {
            return (None, "Mixed");
        }
    }
    (Some(common), easing_label(common))
}

fn batch_apply_camera_kf_easing(
    scene: &mut Scene,
    selected: &std::collections::BTreeSet<usize>,
    ease: EasingKind,
) -> bool {
    let mut changed = false;
    for &idx in selected {
        if let Some(kf) = scene.camera_keyframes.get_mut(idx) {
            if kf.ease != ease {
                kf.ease = ease;
                changed = true;
            }
        }
    }
    changed
}

fn projection_override_label(proj: Option<ProjectionMode>) -> &'static str {
    match proj {
        None => "Inherit",
        Some(ProjectionMode::Mercator) => "Flat",
        Some(ProjectionMode::Globe) => "3D Globe",
    }
}

pub(crate) fn common_camera_kf_projection(
    keyframes: &[tc_core::project::CameraKeyframe],
    selected: &std::collections::BTreeSet<usize>,
) -> (Option<Option<ProjectionMode>>, &'static str) {
    let mut iter = selected.iter().filter_map(|&idx| keyframes.get(idx));
    let Some(first) = iter.next() else {
        return (None, "None");
    };
    let common = first.projection;
    for kf in iter {
        if kf.projection != common {
            return (None, "Mixed");
        }
    }
    (Some(common), projection_override_label(common))
}

fn batch_apply_camera_kf_projection(
    scene: &mut Scene,
    selected: &std::collections::BTreeSet<usize>,
    projection: Option<ProjectionMode>,
) -> bool {
    let mut changed = false;
    for &idx in selected {
        if let Some(kf) = scene.camera_keyframes.get_mut(idx) {
            if kf.projection != projection {
                kf.projection = projection;
                changed = true;
            }
        }
    }
    changed
}

fn batch_apply_camera_kf_blend_s(
    scene: &mut Scene,
    selected: &std::collections::BTreeSet<usize>,
    blend_s: f64,
) -> bool {
    let clamped = blend_s.clamp(0.0, 3.0);
    let mut changed = false;
    for &idx in selected {
        if let Some(kf) = scene.camera_keyframes.get_mut(idx) {
            if kf.projection.is_some() && (kf.projection_blend_s - clamped).abs() > 1e-6 {
                kf.projection_blend_s = clamped;
                changed = true;
            }
        }
    }
    changed
}

fn apply_image_follow_route(
    path_layer_id: &mut Option<String>,
    anchor: &mut Anchor,
    new_route_id: Option<&str>,
) -> Option<(Option<String>, OrientationMode)> {
    if path_layer_id.as_deref() == new_route_id {
        return None;
    }
    let prev = (path_layer_id.clone(), anchor.orientation);
    match new_route_id {
        Some(rid) => {
            *path_layer_id = Some(rid.to_string());
            anchor.orientation = OrientationMode::FollowPath;
        }
        None => {
            *path_layer_id = None;
        }
    }
    Some(prev)
}

fn resolve_autosave_choice<'a>(
    orig_path: &'a std::path::Path,
    autosave_path: &'a std::path::Path,
    restore: bool,
) -> (&'a std::path::Path, String) {
    if restore {
        (autosave_path, "Restored from auto-save".into())
    } else {
        (orig_path, format!("Opened {}", orig_path.display()))
    }
}

fn friendly_category(cat: &str) -> &'static str {
    match cat {
        "country" => "Country",
        "state" | "province" | "region" => "State",
        "administrative" => "Region",
        "city" => "City",
        "town" | "village" | "hamlet" => "Town",
        "county" => "County",
        "island" | "archipelago" => "Island",
        "sea" | "ocean" | "bay" | "strait" => "Sea",
        "river" | "stream" | "lake" => "Water",
        "residential" | "road" | "street" => "Street",
        _ => "Place",
    }
}

const EFFECT_LABEL_W: f32 = 88.0;

fn prop_row(ui: &mut egui::Ui, label: &str, add_control: impl FnOnce(&mut egui::Ui)) {
    ui.add_sized(
        [EFFECT_LABEL_W, 18.0],
        egui::Label::new(
            egui::RichText::new(label)
                .small()
                .color(theme::TEXT_MUTED),
        )
        .truncate(),
    );
    add_control(ui);
    ui.end_row();
}

fn effect_card(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    title: &str,
    default_open: bool,
    add_body: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(id_salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        id,
        default_open,
    );
    let is_open = state.is_open();

    egui::Frame::NONE
        .fill(theme::CARD_FILL)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(theme::ROUNDING))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            let hdr_resp = egui::Frame::NONE
                .fill(theme::CARD_HEADER_FILL)
                .corner_radius(if is_open {
                    CornerRadius {
                        nw: theme::ROUNDING,
                        ne: theme::ROUNDING,
                        sw: 0,
                        se: 0,
                    }
                } else {
                    CornerRadius::same(theme::ROUNDING)
                })
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (chev_rect, _) =
                            ui.allocate_exact_size(egui::vec2(10.0, 12.0), egui::Sense::hover());
                        let c = chev_rect.center();
                        let chev_pts = if is_open {
                            vec![
                                egui::pos2(c.x - 3.5, c.y - 2.0),
                                egui::pos2(c.x + 3.5, c.y - 2.0),
                                egui::pos2(c.x, c.y + 3.0),
                            ]
                        } else {
                            vec![
                                egui::pos2(c.x - 2.0, c.y - 3.5),
                                egui::pos2(c.x + 3.0, c.y),
                                egui::pos2(c.x - 2.0, c.y + 3.5),
                            ]
                        };
                        ui.painter().add(egui::Shape::convex_polygon(
                            chev_pts,
                            theme::TEXT_MUTED,
                            Stroke::NONE,
                        ));
                        ui.label(
                            egui::RichText::new(title)
                                .small()
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                    });
                })
                .response;

            let click_resp = ui.interact(hdr_resp.rect, id.with("hdr_click"), egui::Sense::click());
            if click_resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if click_resp.clicked() {
                state.toggle(ui);
                state.store(ui.ctx());
            }

            if state.is_open() {
                let y = hdr_resp.rect.bottom();
                ui.painter().line_segment(
                    [
                        egui::pos2(hdr_resp.rect.left(), y),
                        egui::pos2(hdr_resp.rect.right(), y),
                    ],
                    Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                );
                egui::Frame::NONE
                    .inner_margin(Margin::symmetric(8, 7))
                    .show(ui, |ui| {
                        add_body(ui);
                    });
            }
        });
}

#[derive(Default, Clone, Copy)]
struct EffectUndoFlags {
    discrete_changed: bool,
    drag_started: bool,
    drag_stopped: bool,
}

impl EffectUndoFlags {
    fn record_slider(&mut self, resp: &egui::Response) {
        self.drag_started |= resp.drag_started();
        self.drag_stopped |= resp.drag_stopped();
    }

    fn any(&self) -> bool {
        self.discrete_changed || self.drag_started || self.drag_stopped
    }
}

#[derive(Clone)]
struct PolygonHatchState {
    stroke_dashed: bool,
    stroke_dash_speed_px_s: f32,
    hatch_enabled: bool,
    hatch_angle_deg: f32,
    hatch_spacing_px: f32,
    hatch_width_px: f32,
    hatch_color: [u8; 4],
    fill_image_path: Option<std::path::PathBuf>,
    flag_code: Option<String>,
    fill_image_opacity: f32,
    fill_image_scale: f32,
    fill_image_offset_x: f32,
    fill_image_offset_y: f32,
    fill_image_edge_extend: bool,
    blend_mode: BlendModeKind,
    lift_px: f32,
    lift_side_color: [u8; 4],
    lift_shadow: f32,
}

impl PolygonHatchState {
    fn from_style(style: &PolygonStyle) -> Self {
        Self {
            stroke_dashed: style.stroke_dashed,
            stroke_dash_speed_px_s: style.stroke_dash_speed_px_s,
            hatch_enabled: style.hatch_enabled,
            hatch_angle_deg: style.hatch_angle_deg,
            hatch_spacing_px: style.hatch_spacing_px,
            hatch_width_px: style.hatch_width_px,
            hatch_color: style.hatch_color,
            fill_image_path: style.fill_image_path.clone(),
            flag_code: style.flag_code.clone(),
            fill_image_opacity: style.fill_image_opacity,
            fill_image_scale: style.fill_image_scale,
            fill_image_offset_x: style.fill_image_offset_x,
            fill_image_offset_y: style.fill_image_offset_y,
            fill_image_edge_extend: style.fill_image_edge_extend,
            blend_mode: style.blend_mode,
            lift_px: style.lift_px,
            lift_side_color: style.lift_side_color,
            lift_shadow: style.lift_shadow,
        }
    }

    fn restore_into(&self, style: &mut PolygonStyle) {
        style.stroke_dashed = self.stroke_dashed;
        style.stroke_dash_speed_px_s = self.stroke_dash_speed_px_s;
        style.hatch_enabled = self.hatch_enabled;
        style.hatch_angle_deg = self.hatch_angle_deg;
        style.hatch_spacing_px = self.hatch_spacing_px;
        style.hatch_width_px = self.hatch_width_px;
        style.hatch_color = self.hatch_color;
        style.fill_image_path = self.fill_image_path.clone();
        style.flag_code = self.flag_code.clone();
        style.fill_image_opacity = self.fill_image_opacity;
        style.fill_image_scale = self.fill_image_scale;
        style.fill_image_offset_x = self.fill_image_offset_x;
        style.fill_image_offset_y = self.fill_image_offset_y;
        style.fill_image_edge_extend = self.fill_image_edge_extend;
        style.blend_mode = self.blend_mode;
        style.lift_px = self.lift_px;
        style.lift_side_color = self.lift_side_color;
        style.lift_shadow = self.lift_shadow;
    }
}

fn blend_mode_label(mode: BlendModeKind) -> &'static str {
    match mode {
        BlendModeKind::Normal => "Normal",
        BlendModeKind::Multiply => "Multiply",
        BlendModeKind::Screen => "Screen",
        BlendModeKind::Overlay => "Overlay",
        BlendModeKind::Add => "Add",
        BlendModeKind::SoftLight => "Soft Light",
        BlendModeKind::HardLight => "Hard Light",
        BlendModeKind::Darken => "Darken",
        BlendModeKind::Lighten => "Lighten",
        BlendModeKind::Color => "Color",
    }
}

#[derive(Clone)]
struct CalloutVisState {
    image_path: Option<std::path::PathBuf>,
    flag_code: Option<String>,
    stat_a_label: String,
    stat_a_value: f64,
    stat_b_label: String,
    stat_b_value: f64,
    stat_b_color: [u8; 4],
}

impl CalloutVisState {
    fn from_style(style: &CalloutStyle) -> Self {
        Self {
            image_path: style.image_path.clone(),
            flag_code: style.flag_code.clone(),
            stat_a_label: style.stat_a_label.clone(),
            stat_a_value: style.stat_a_value,
            stat_b_label: style.stat_b_label.clone(),
            stat_b_value: style.stat_b_value,
            stat_b_color: style.stat_b_color,
        }
    }

    fn restore_into(&self, style: &mut CalloutStyle) {
        style.image_path = self.image_path.clone();
        style.flag_code = self.flag_code.clone();
        style.stat_a_label = self.stat_a_label.clone();
        style.stat_a_value = self.stat_a_value;
        style.stat_b_label = self.stat_b_label.clone();
        style.stat_b_value = self.stat_b_value;
        style.stat_b_color = self.stat_b_color;
    }
}

fn edit_callout_vis_fields(
    ui: &mut egui::Ui,
    style: &mut CalloutStyle,
) -> (CalloutVisState, EffectUndoFlags) {
    let old = CalloutVisState::from_style(style);
    let mut flags = EffectUndoFlags::default();

    match style.preset {
        CalloutPreset::FlagCard => {
            prop_row(ui, "Flag Code", |ui| {
                let mut code = style.flag_code.clone().unwrap_or_default();
                let resp = ui
                    .add(
                        egui::TextEdit::singleline(&mut code)
                            .desired_width(64.0)
                            .char_limit(2)
                            .hint_text("id"),
                    )
                    .on_hover_text(
                        "ISO 3166-1 alpha-2 country code (e.g. id, es, jp). Cached at cache/flags/",
                    );
                if resp.changed() {
                    let trimmed = code.trim().to_ascii_lowercase();
                    style.flag_code = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed)
                    };
                    flags.discrete_changed = true;
                }
            });
            prop_row(ui, "Thumb Image", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .small_button("Pick...")
                        .on_hover_text("Select a local PNG, JPG, WebP, or SVG thumbnail")
                        .clicked()
                    {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Image / SVG", &["png", "jpg", "jpeg", "webp", "svg"])
                            .pick_file()
                        {
                            style.image_path = Some(p);
                            flags.discrete_changed = true;
                        }
                    }
                    if ui
                        .add_enabled(style.image_path.is_some(), egui::Button::new("Clear").small())
                        .on_hover_text("Clear local thumbnail image")
                        .clicked()
                    {
                        style.image_path = None;
                        flags.discrete_changed = true;
                    }
                    if let Some(ref p) = style.image_path {
                        let fname = p
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| p.to_string_lossy().to_string());
                        ui.label(
                            egui::RichText::new(truncate_chars(&fname, 16))
                                .small()
                                .color(theme::TEXT_MUTED),
                        )
                        .on_hover_text(p.to_string_lossy().to_string());
                    }
                });
            });
        }
        CalloutPreset::StatBar => {
            prop_row(ui, "Stat A", |ui| {
                ui.horizontal(|ui| {
                    let lr = ui.add(
                        egui::TextEdit::singleline(&mut style.stat_a_label)
                            .desired_width(84.0)
                            .hint_text("Label A"),
                    );
                    if lr.changed() {
                        flags.discrete_changed = true;
                    }
                    let vr = ui.add(
                        egui::DragValue::new(&mut style.stat_a_value)
                            .speed(1.0)
                            .range(0.0..=1_000_000.0),
                    );
                    flags.record_slider(&vr);
                });
            });
            prop_row(ui, "Stat B", |ui| {
                ui.horizontal(|ui| {
                    let lr = ui.add(
                        egui::TextEdit::singleline(&mut style.stat_b_label)
                            .desired_width(84.0)
                            .hint_text("Label B"),
                    );
                    if lr.changed() {
                        flags.discrete_changed = true;
                    }
                    let vr = ui.add(
                        egui::DragValue::new(&mut style.stat_b_value)
                            .speed(1.0)
                            .range(0.0..=1_000_000.0),
                    );
                    flags.record_slider(&vr);
                });
            });
            prop_row(ui, "Bar B Color", |ui| {
                if ui
                    .color_edit_button_srgba_unmultiplied(&mut style.stat_b_color)
                    .on_hover_text("Color of the second comparison bar")
                    .changed()
                {
                    flags.discrete_changed = true;
                }
            });
        }
        _ => {}
    }

    (old, flags)
}

#[derive(Clone, Copy)]
struct RouteAniState {
    dashed: bool,
    dash_speed_px_s: f32,
    casing_width: f32,
    casing_color: [u8; 4],
    glow: f32,
    chevron_enabled: bool,
    chevron_spacing_px: f32,
    chevron_speed_px_s: f32,
    comet_enabled: bool,
    comet_period_s: f32,
    comet_color: [u8; 4],
}

impl RouteAniState {
    fn from_style(style: &RouteStyle) -> Self {
        Self {
            dashed: style.dashed,
            dash_speed_px_s: style.dash_speed_px_s,
            casing_width: style.casing_width,
            casing_color: style.casing_color,
            glow: style.glow,
            chevron_enabled: style.chevron_enabled,
            chevron_spacing_px: style.chevron_spacing_px,
            chevron_speed_px_s: style.chevron_speed_px_s,
            comet_enabled: style.comet_enabled,
            comet_period_s: style.comet_period_s,
            comet_color: style.comet_color,
        }
    }

    fn restore_into(&self, style: &mut RouteStyle) {
        style.dashed = self.dashed;
        style.dash_speed_px_s = self.dash_speed_px_s;
        style.casing_width = self.casing_width;
        style.casing_color = self.casing_color;
        style.glow = self.glow;
        style.chevron_enabled = self.chevron_enabled;
        style.chevron_spacing_px = self.chevron_spacing_px;
        style.chevron_speed_px_s = self.chevron_speed_px_s;
        style.comet_enabled = self.comet_enabled;
        style.comet_period_s = self.comet_period_s;
        style.comet_color = self.comet_color;
    }
}

#[derive(Clone, Copy)]
struct LayerMotionState {
    entrance_anim: EntranceAnim,
    anim_in_s: f64,
    idle_anim: IdleAnim,
    idle_speed: f32,
}

impl LayerMotionState {
    fn from_layer(layer: &Layer) -> Self {
        Self {
            entrance_anim: layer.entrance_anim,
            anim_in_s: layer.anim_in_s,
            idle_anim: layer.idle_anim,
            idle_speed: layer.idle_speed,
        }
    }

    fn restore_into(&self, layer: &mut Layer) {
        layer.entrance_anim = self.entrance_anim;
        layer.anim_in_s = self.anim_in_s;
        layer.idle_anim = self.idle_anim;
        layer.idle_speed = self.idle_speed;
    }
}

fn entrance_anim_label(anim: EntranceAnim) -> &'static str {
    match anim {
        EntranceAnim::None => "None",
        EntranceAnim::Typewriter => "Typewriter",
        EntranceAnim::SlideUp => "Slide Up",
        EntranceAnim::SlideLeft => "Slide Left",
        EntranceAnim::DropIn => "Drop-In",
        EntranceAnim::WipeLeftToRight => "Wipe L->R",
        EntranceAnim::WipeTopToBottom => "Wipe T->B",
        EntranceAnim::TrackingExpand => "Tracking Expand",
    }
}

fn idle_anim_label(anim: IdleAnim) -> &'static str {
    match anim {
        IdleAnim::None => "None",
        IdleAnim::PulseGlow => "Pulse Glow",
        IdleAnim::Float => "Float",
    }
}

fn edit_layer_motion(ui: &mut egui::Ui, layer: &mut Layer) -> (LayerMotionState, EffectUndoFlags) {
    let old = LayerMotionState::from_layer(layer);
    let mut flags = EffectUndoFlags::default();

    prop_row(ui, "Entrance", |ui| {
        egui::ComboBox::from_id_salt("layer_entrance_anim_combo")
            .selected_text(entrance_anim_label(layer.entrance_anim))
            .show_ui(ui, |ui| {
                for opt in [
                    EntranceAnim::None,
                    EntranceAnim::Typewriter,
                    EntranceAnim::SlideUp,
                    EntranceAnim::SlideLeft,
                    EntranceAnim::DropIn,
                    EntranceAnim::WipeLeftToRight,
                    EntranceAnim::WipeTopToBottom,
                    EntranceAnim::TrackingExpand,
                ] {
                    let selected = layer.entrance_anim == opt;
                    if ui
                        .selectable_label(selected, entrance_anim_label(opt))
                        .clicked()
                        && !selected
                    {
                        layer.entrance_anim = opt;
                        flags.discrete_changed = true;
                    }
                }
            });
    });
    if layer.entrance_anim != EntranceAnim::None {
        prop_row(ui, "Anim In (s)", |ui| {
            let r = ui.add(
                egui::DragValue::new(&mut layer.anim_in_s)
                    .speed(0.05)
                    .range(0.05..=10.0)
                    .fixed_decimals(2)
                    .suffix("s"),
            );
            flags.record_slider(&r);
        });
    }
    prop_row(ui, "Idle", |ui| {
        egui::ComboBox::from_id_salt("layer_idle_anim_combo")
            .selected_text(idle_anim_label(layer.idle_anim))
            .show_ui(ui, |ui| {
                for opt in [IdleAnim::None, IdleAnim::PulseGlow, IdleAnim::Float] {
                    let selected = layer.idle_anim == opt;
                    if ui
                        .selectable_label(selected, idle_anim_label(opt))
                        .clicked()
                        && !selected
                    {
                        layer.idle_anim = opt;
                        flags.discrete_changed = true;
                    }
                }
            });
    });
    if layer.idle_anim != IdleAnim::None {
        prop_row(ui, "Idle Speed", |ui| {
            let r = ui.add(
                egui::Slider::new(&mut layer.idle_speed, 0.1..=8.0)
                    .fixed_decimals(2)
                    .suffix("x")
                    .show_value(true),
            );
            flags.record_slider(&r);
        });
    }

    (old, flags)
}

#[derive(Clone, Copy)]
struct PinPulseState {
    pulse_enabled: bool,
    pulse_period_s: f32,
    pulse_max_radius_px: f32,
    pulse_rings: u8,
}

#[derive(Clone)]
struct Overlay2DUndoState {
    x_pct: f32,
    y_pct: f32,
    width_pct: f32,
    style: Overlay2DStyle,
}

fn edit_polygon_style(
    ui: &mut egui::Ui,
    style: &mut PolygonStyle,
    draw_on_s: &mut Option<(f64, f64)>,
    in_s: f64,
    out_s: f64,
) -> (Option<(bool, f32)>, (PolygonHatchState, EffectUndoFlags)) {
    let mut preset_prev: Option<(bool, f32)> = None;
    let old_hatch = PolygonHatchState::from_style(style);
    let mut hatch_flags = EffectUndoFlags::default();
    prop_row(ui, "Fill / Border", |ui| {
        ui.horizontal(|ui| {
            ui.color_edit_button_srgba_unmultiplied(&mut style.fill);
            ui.color_edit_button_srgba_unmultiplied(&mut style.stroke);
        });
    });
    prop_row(ui, "Blend Mode", |ui| {
        const ALL_MODES: [BlendModeKind; 10] = [
            BlendModeKind::Normal,
            BlendModeKind::Multiply,
            BlendModeKind::Screen,
            BlendModeKind::Overlay,
            BlendModeKind::Add,
            BlendModeKind::SoftLight,
            BlendModeKind::HardLight,
            BlendModeKind::Darken,
            BlendModeKind::Lighten,
            BlendModeKind::Color,
        ];
        egui::ComboBox::from_id_salt("polygon_blend_mode_combo")
            .selected_text(blend_mode_label(style.blend_mode))
            .show_ui(ui, |ui| {
                for mode in ALL_MODES {
                    if ui
                        .selectable_value(&mut style.blend_mode, mode, blend_mode_label(mode))
                        .changed()
                    {
                        hatch_flags.discrete_changed = true;
                    }
                }
            })
            .response
            .on_hover_text("Blend mode applied to polygon fill and masked flag or image");
    });
    prop_row(ui, "Stroke W", |ui| {
        ui.add(egui::Slider::new(&mut style.stroke_width, 1.0..=14.0).show_value(true));
    });
    prop_row(ui, "Dashed Border", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .checkbox(&mut style.stroke_dashed, "Enable")
                .on_hover_text("Render animated marching-ants dashed polygon border")
                .changed()
            {
                hatch_flags.discrete_changed = true;
            }
            if style.stroke_dashed {
                let r = ui
                    .add(
                        egui::Slider::new(&mut style.stroke_dash_speed_px_s, -160.0..=160.0)
                            .fixed_decimals(0)
                            .suffix("px/s")
                            .show_value(true),
                    )
                    .on_hover_text("Dash scroll speed (0 = static, negative reverses)");
                hatch_flags.record_slider(&r);
            }
        });
    });
    prop_row(ui, "Glow", |ui| {
        ui.add(egui::Slider::new(&mut style.glow, 0.0..=28.0).show_value(true));
    });
    prop_row(ui, "Dim Outside", |ui| {
        ui.add(egui::Slider::new(&mut style.dim_outside, 0.0..=0.85).show_value(true));
    });
    prop_row(ui, "Flag Code", |ui| {
        let mut code = style.flag_code.clone().unwrap_or_default();
        let resp = ui
            .add(
                egui::TextEdit::singleline(&mut code)
                    .desired_width(64.0)
                    .char_limit(2)
                    .hint_text("id"),
            )
            .on_hover_text(
                "ISO 3166-1 alpha-2 country code (e.g. id, es, jp). Cached at cache/flags/",
            );
        if resp.changed() {
            let trimmed = code.trim().to_ascii_lowercase();
            style.flag_code = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            };
            hatch_flags.discrete_changed = true;
        }
    });
    prop_row(ui, "Fill Image", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("Pick...")
                .on_hover_text("Select a local image/texture to mask inside this polygon")
                .clicked()
            {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("Image / SVG", &["png", "jpg", "jpeg", "webp", "svg"])
                    .pick_file()
                {
                    style.fill_image_path = Some(p);
                    hatch_flags.discrete_changed = true;
                }
            }
            if ui
                .add_enabled(
                    style.fill_image_path.is_some(),
                    egui::Button::new("Clear").small(),
                )
                .on_hover_text("Remove custom polygon fill image")
                .clicked()
            {
                style.fill_image_path = None;
                hatch_flags.discrete_changed = true;
            }
            if let Some(ref p) = style.fill_image_path {
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| p.to_string_lossy().to_string());
                ui.label(
                    egui::RichText::new(truncate_chars(&fname, 16))
                        .small()
                        .color(theme::TEXT_MUTED),
                )
                .on_hover_text(p.to_string_lossy().to_string());
            }
        });
    });
    if style.fill_image_path.is_some() || style.flag_code.is_some() {
        prop_row(ui, "Image Opacity", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.fill_image_opacity, 0.0..=1.0)
                        .fixed_decimals(2)
                        .show_value(true),
                )
                .on_hover_text("Opacity of the masked flag or image fill");
            hatch_flags.record_slider(&r);
        });
        prop_row(ui, "Image Scale", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.fill_image_scale, 0.15..=3.0)
                        .fixed_decimals(2)
                        .show_value(true),
                )
                .on_hover_text("Scale relative to cover-fit inside polygon bounds");
            hatch_flags.record_slider(&r);
        });
        let can_reset = (style.fill_image_scale - 1.0).abs() > 1e-4
            || style.fill_image_offset_x.abs() > 1e-4
            || style.fill_image_offset_y.abs() > 1e-4;
        prop_row(ui, "Image Offset", |ui| {
            ui.horizontal(|ui| {
                let rx = ui
                    .add(
                        egui::DragValue::new(&mut style.fill_image_offset_x)
                            .speed(0.01)
                            .range(-1.0..=1.0)
                            .fixed_decimals(2)
                            .prefix("X "),
                    )
                    .on_hover_text("Horizontal image shift (+ shifts right)");
                hatch_flags.record_slider(&rx);
                let ry = ui
                    .add(
                        egui::DragValue::new(&mut style.fill_image_offset_y)
                            .speed(0.01)
                            .range(-1.0..=1.0)
                            .fixed_decimals(2)
                            .prefix("Y "),
                    )
                    .on_hover_text("Vertical image shift (+ shifts down)");
                hatch_flags.record_slider(&ry);
                if can_reset
                    && ui
                        .small_button("Reset")
                        .on_hover_text("Reset image scale to 1.00 and offset to 0.00")
                        .clicked()
                {
                    style.fill_image_scale = 1.0;
                    style.fill_image_offset_x = 0.0;
                    style.fill_image_offset_y = 0.0;
                    hatch_flags.discrete_changed = true;
                }
            });
        });
        prop_row(ui, "Extend Edge", |ui| {
            if ui
                .checkbox(&mut style.fill_image_edge_extend, "Clamp border color")
                .on_hover_text(
                    "Extend edge pixels across the polygon when scaled down. Uncheck to reveal polygon Fill color outside image bounds.",
                )
                .changed()
            {
                hatch_flags.discrete_changed = true;
            }
        });
    }
    prop_row(ui, "3D Lift", |ui| {
        let r = ui
            .add(
                egui::Slider::new(&mut style.lift_px, 0.0..=36.0)
                    .fixed_decimals(0)
                    .suffix("px")
                    .show_value(true),
            )
            .on_hover_text("Extrude this polygon upward with side walls and drop shadow");
        hatch_flags.record_slider(&r);
    });
    if style.lift_px > 0.1 {
        prop_row(ui, "Side Color", |ui| {
            if ui
                .color_edit_button_srgba_unmultiplied(&mut style.lift_side_color)
                .on_hover_text("Extruded side wall RGBA color")
                .changed()
            {
                hatch_flags.discrete_changed = true;
            }
        });
        prop_row(ui, "Lift Shadow", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.lift_shadow, 0.0..=1.0)
                        .fixed_decimals(2)
                        .show_value(true),
                )
                .on_hover_text("Drop shadow darkness underneath the lifted polygon");
            hatch_flags.record_slider(&r);
        });
    }
    prop_row(ui, "Diagonal Hatch", |ui| {
        if ui
            .checkbox(&mut style.hatch_enabled, "Enable")
            .on_hover_text("Fill polygon with clipped diagonal stripes (e.g. disputed zones)")
            .changed()
        {
            hatch_flags.discrete_changed = true;
        }
    });
    if style.hatch_enabled {
        prop_row(ui, "Hatch Color", |ui| {
            if ui
                .color_edit_button_srgba_unmultiplied(&mut style.hatch_color)
                .on_hover_text("Diagonal hatch stripe RGBA color")
                .changed()
            {
                hatch_flags.discrete_changed = true;
            }
        });
        prop_row(ui, "Angle", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.hatch_angle_deg, 0.0..=180.0)
                        .fixed_decimals(0)
                        .suffix("°")
                        .show_value(true),
                )
                .on_hover_text("Stripe angle in degrees");
            hatch_flags.record_slider(&r);
        });
        prop_row(ui, "Spacing", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.hatch_spacing_px, 4.0..=64.0)
                        .fixed_decimals(1)
                        .suffix("px")
                        .show_value(true),
                )
                .on_hover_text("Distance between stripe centers");
            hatch_flags.record_slider(&r);
        });
        prop_row(ui, "Width", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.hatch_width_px, 0.5..=12.0)
                        .fixed_decimals(1)
                        .suffix("px")
                        .show_value(true),
                )
                .on_hover_text("Diagonal stripe thickness");
            hatch_flags.record_slider(&r);
        });
    }
    prop_row(ui, "Islands", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let is_all = !style.mainland_only && style.min_island_ratio <= 0.0001;
            let is_major = !style.mainland_only && (style.min_island_ratio - 0.03).abs() < 0.001;
            let is_mainland = style.mainland_only;
            let old = (style.mainland_only, style.min_island_ratio);
            if ui
                .selectable_label(is_all, "All")
                .on_hover_text("Show all polygon rings")
                .clicked()
                && !is_all
            {
                style.mainland_only = false;
                style.min_island_ratio = 0.0;
                preset_prev = Some(old);
            }
            if ui
                .selectable_label(is_major, "Major")
                .on_hover_text("Hide islands smaller than 3% of the largest ring")
                .clicked()
                && !is_major
            {
                style.mainland_only = false;
                style.min_island_ratio = 0.03;
                preset_prev = Some(old);
            }
            if ui
                .selectable_label(is_mainland, "Mainland")
                .on_hover_text("Show only the single largest ring")
                .clicked()
                && !is_mainland
            {
                style.mainland_only = true;
                preset_prev = Some(old);
            }
        });
    });
    prop_row(ui, "Min Island %", |ui| {
        let mut min_pct = (style.min_island_ratio.clamp(0.0, 1.0) * 100.0).clamp(0.0, 100.0);
        if ui
            .add(
                egui::Slider::new(&mut min_pct, 0.0..=100.0)
                    .fixed_decimals(1)
                    .suffix("%")
                    .show_value(true),
            )
            .on_hover_text("Minimum ring area relative to the largest ring (0% = show all)")
            .changed()
        {
            style.min_island_ratio = (min_pct / 100.0).clamp(0.0, 1.0);
            if style.mainland_only {
                style.mainland_only = false;
            }
        }
    });
    prop_row(ui, "Draw-On", |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut anim = draw_on_s.is_some();
            if ui.checkbox(&mut anim, "Animate").changed() {
                if anim {
                    *draw_on_s = Some((in_s, (in_s + 2.5).min(out_s.max(in_s + 0.2))));
                } else {
                    *draw_on_s = None;
                }
            }
            if let Some((ref mut ds, ref mut de)) = draw_on_s {
                ui.add(egui::DragValue::new(ds).speed(0.1).prefix("In: ").suffix("s"));
                ui.add(egui::DragValue::new(de).speed(0.1).prefix("Out: ").suffix("s"));
            }
        });
    });
    (preset_prev, (old_hatch, hatch_flags))
}

fn edit_route_style(
    ui: &mut egui::Ui,
    style: &mut RouteStyle,
    draw_on_s: &mut Option<(f64, f64)>,
    in_s: f64,
    out_s: f64,
    curved_arc: &mut bool,
) -> (RouteAniState, EffectUndoFlags) {
    let old = RouteAniState::from_style(style);
    let mut flags = EffectUndoFlags::default();

    prop_row(ui, "Color", |ui| {
        ui.color_edit_button_srgba_unmultiplied(&mut style.color);
    });
    prop_row(ui, "Width", |ui| {
        ui.add(egui::Slider::new(&mut style.width, 1.0..=16.0).show_value(true));
    });
    prop_row(ui, "Casing", |ui| {
        ui.horizontal(|ui| {
            if ui
                .color_edit_button_srgba_unmultiplied(&mut style.casing_color)
                .on_hover_text("Contrasting stroke drawn underneath the route")
                .changed()
            {
                flags.discrete_changed = true;
            }
            let r = ui
                .add(
                    egui::Slider::new(&mut style.casing_width, 0.0..=12.0)
                        .fixed_decimals(1)
                        .suffix("px")
                        .show_value(true),
                )
                .on_hover_text("Outer casing stroke width per side (0 = off)");
            flags.record_slider(&r);
        });
    });
    prop_row(ui, "Glow", |ui| {
        let r = ui
            .add(
                egui::Slider::new(&mut style.glow, 0.0..=28.0)
                    .fixed_decimals(1)
                    .show_value(true),
            )
            .on_hover_text("Soft outer glow around the route");
        flags.record_slider(&r);
    });
    prop_row(ui, "Style", |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut style.dashed, "Dashed").changed() {
                flags.discrete_changed = true;
            }
            ui.checkbox(&mut style.arrow_head, "Arrow");
            ui.checkbox(curved_arc, "Curved");
        });
    });
    if style.dashed {
        prop_row(ui, "Dash Speed", |ui| {
            let r = ui
                .add(
                    egui::Slider::new(&mut style.dash_speed_px_s, -160.0..=160.0)
                        .fixed_decimals(0)
                        .suffix("px/s")
                        .show_value(true),
                )
                .on_hover_text("Animated marching-ants speed (+ start->end, - reverses)");
            flags.record_slider(&r);
        });
    }
    prop_row(ui, "Chevrons", |ui| {
        if ui
            .checkbox(&mut style.chevron_enabled, "Enable")
            .on_hover_text("Draw marching directional chevrons along the route")
            .changed()
        {
            flags.discrete_changed = true;
        }
    });
    if style.chevron_enabled {
        prop_row(ui, "Spacing", |ui| {
            let r = ui.add(
                egui::Slider::new(&mut style.chevron_spacing_px, 12.0..=160.0)
                    .fixed_decimals(0)
                    .suffix("px")
                    .show_value(true),
            );
            flags.record_slider(&r);
        });
        prop_row(ui, "Speed", |ui| {
            let r = ui.add(
                egui::Slider::new(&mut style.chevron_speed_px_s, -160.0..=160.0)
                    .fixed_decimals(0)
                    .suffix("px/s")
                    .show_value(true),
            );
            flags.record_slider(&r);
        });
    }
    prop_row(ui, "Comet Pulse", |ui| {
        ui.horizontal(|ui| {
            if ui
                .checkbox(&mut style.comet_enabled, "Enable")
                .on_hover_text("Send a looping bright light pulse along the route")
                .changed()
            {
                flags.discrete_changed = true;
            }
            if style.comet_enabled
                && ui
                    .color_edit_button_srgba_unmultiplied(&mut style.comet_color)
                    .on_hover_text("Comet pulse color")
                    .changed()
            {
                flags.discrete_changed = true;
            }
        });
    });
    if style.comet_enabled {
        prop_row(ui, "Period (s)", |ui| {
            let r = ui.add(
                egui::Slider::new(&mut style.comet_period_s, 0.3..=12.0)
                    .fixed_decimals(2)
                    .suffix("s")
                    .show_value(true),
            );
            flags.record_slider(&r);
        });
    }
    prop_row(ui, "Draw-On", |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut anim = draw_on_s.is_some();
            if ui.checkbox(&mut anim, "Animate").changed() {
                if anim {
                    *draw_on_s = Some((in_s, (in_s + 2.5).min(out_s.max(in_s + 0.2))));
                } else {
                    *draw_on_s = None;
                }
            }
            if let Some((ref mut ds, ref mut de)) = draw_on_s {
                ui.add(egui::DragValue::new(ds).speed(0.1).prefix("In: ").suffix("s"));
                ui.add(egui::DragValue::new(de).speed(0.1).prefix("Out: ").suffix("s"));
            }
        });
    });

    (old, flags)
}

fn edit_anchor(ui: &mut egui::Ui, anchor: &mut Anchor, cam_zoom: f64) {
    prop_row(ui, "Orientation", |ui| {
        let orient_label = match anchor.orientation {
            OrientationMode::Billboard => "Billboard",
            OrientationMode::FlatOnMap => "Flat on Map",
            OrientationMode::FollowPath => "Follow Path",
            OrientationMode::Standing3D => "Standing 3D",
        };
        egui::ComboBox::from_id_salt("orient_combo")
            .selected_text(orient_label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut anchor.orientation, OrientationMode::Billboard, "Billboard");
                ui.selectable_value(
                    &mut anchor.orientation,
                    OrientationMode::FlatOnMap,
                    "Flat on Map",
                );
                ui.selectable_value(
                    &mut anchor.orientation,
                    OrientationMode::FollowPath,
                    "Follow Path",
                );
                ui.selectable_value(
                    &mut anchor.orientation,
                    OrientationMode::Standing3D,
                    "Standing 3D",
                );
            });
    });
    prop_row(ui, "Depth FX", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut anchor.show_shadow, "Ground Shadow")
                .on_hover_text("Draw a soft drop shadow flat on the ground plane (z = 0)");
            ui.checkbox(&mut anchor.show_stem, "Elevation Line")
                .on_hover_text("Draw a vertical stem line down to the map when Height > 0");
        });
    });
    prop_row(ui, "Scale", |ui| {
        ui.vertical(|ui| {
            ui.checkbox(&mut anchor.scale_with_zoom, "Scale with Zoom")
                .on_hover_text("Shrinks when zooming out and grows when zooming in like After Effects");
            if anchor.scale_with_zoom {
                let mut rz = anchor.ref_zoom.unwrap_or(cam_zoom);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::DragValue::new(&mut rz)
                                .speed(0.1)
                                .range(0.5..=20.0)
                                .prefix("Ref: "),
                        )
                        .changed()
                    {
                        anchor.ref_zoom = Some(rz);
                    }
                    if ui.small_button("Use Current").clicked() {
                        anchor.ref_zoom = Some(cam_zoom);
                    }
                });
            }
        });
    });
}

const EXPORT_MODAL_WIDTH: f32 = 430.0;

fn draw_readonly_path_row(
    ui: &mut egui::Ui,
    label: &str,
    path: &str,
    choose_enabled: bool,
    choose_tooltip: &str,
    row_width: f32,
) -> bool {
    const LABEL_W: f32 = 54.0;
    const CHOOSE_W: f32 = 72.0;
    const FRAME_PAD_H: f32 = 16.0; // Margin::symmetric(8, 4)
    const FRAME_STROKE_H: f32 = 2.0; // Stroke::new(1.0, ...)

    let mut choose_clicked = false;
    ui.horizontal(|ui| {
        ui.add_sized([LABEL_W, 22.0], egui::Label::new(label));
        let spacing = ui.spacing().item_spacing.x;
        let box_outer_w = (row_width - LABEL_W - CHOOSE_W - spacing * 2.0).max(80.0);
        let box_inner_w = (box_outer_w - FRAME_PAD_H - FRAME_STROKE_H).max(60.0);
        let max_chars = ((box_inner_w / 6.7).floor() as usize).max(12);
        let shown = crate::app::compact_path_label(path, max_chars);
        let text_color = if path.trim().is_empty() {
            theme::TEXT_MUTED
        } else {
            theme::TEXT_PRIMARY
        };
        let box_resp = egui::Frame::NONE
            .fill(theme::SURFACE_INPUT)
            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(theme::ROUNDING))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.set_min_width(box_inner_w);
                ui.set_max_width(box_inner_w);
                ui.add(
                    egui::Label::new(egui::RichText::new(shown).color(text_color))
                        .truncate()
                        .selectable(false),
                );
            })
            .response;
        if !path.trim().is_empty() {
            box_resp.on_hover_text(path);
        }
        if ui
            .add_enabled(
                choose_enabled,
                egui::Button::new("Choose...").min_size(egui::vec2(CHOOSE_W, 22.0)),
            )
            .on_hover_text(choose_tooltip)
            .clicked()
        {
            choose_clicked = true;
        }
    });
    choose_clicked
}

pub fn draw_export_modal(app: &mut TerraCraftApp, ctx: &egui::Context) {
    if !app.export.open_dialog {
        return;
    }
    let colab_running = app.export.colab_running.load(Ordering::Relaxed);
    if !app.export.running && !colab_running && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        app.export.open_dialog = false;
        return;
    }
    egui::Window::new("Export MP4 (H.264)")
        .collapsible(false)
        .resizable(false)
        .default_width(EXPORT_MODAL_WIDTH)
        .min_width(EXPORT_MODAL_WIDTH)
        .max_width(EXPORT_MODAL_WIDTH)
        .show(ctx, |ui| {
            ui.set_width(EXPORT_MODAL_WIDTH);
            if draw_readonly_path_row(
                ui,
                "Output:",
                &app.export.output_path,
                !app.export.running,
                "Choose destination file for MP4 export",
                EXPORT_MODAL_WIDTH,
            ) {
                let suggested = crate::app::suggested_export_filename(
                    app.loaded_bundle_stem.as_deref(),
                    &app.project.meta.title,
                    "mp4",
                    "terracraft_export",
                );
                let mut dialog = rfd::FileDialog::new()
                    .add_filter("MP4 Video", &["mp4"])
                    .set_file_name(suggested);
                if let Some(dir) = crate::app::dialog_start_dir(
                    app.export.last_mp4_dir.as_deref(),
                    &app.export.output_path,
                ) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(chosen) = dialog.save_file() {
                    if let Some(parent) = chosen.parent() {
                        if !parent.as_os_str().is_empty() {
                            app.export.last_mp4_dir = Some(parent.to_path_buf());
                        }
                    }
                    app.export.output_path = chosen.to_string_lossy().to_string();
                }
            }
            ui.add_space(4.0);
            ui.add(egui::Slider::new(&mut app.export.crf, 14..=28).text("CRF (lower = sharper)"));
            ui.label(format!(
                "Resolution: {}x{} @ {} fps ({:.1}s)",
                app.project.meta.width,
                app.project.meta.height,
                app.project.meta.fps,
                app.project.total_duration_s()
            ));

            if app.export.running {
                if let Some(ref p) = *app.export.progress.lock().unwrap() {
                    let frac = p.current_frame as f32 / p.total_frames.max(1) as f32;
                    ui.add(egui::ProgressBar::new(frac).text(format!(
                        "{}: {}/{}",
                        p.scene_name, p.current_frame, p.total_frames
                    )));
                }
                if ui.button("Cancel Export").clicked() {
                    app.export.cancel.store(true, Ordering::Relaxed);
                }
            } else {
                let st = app.export.status.lock().unwrap().clone();
                if !st.is_empty() {
                    ui.add(egui::Label::new(&st).wrap());
                }
                ui.horizontal(|ui| {
                    let can_export = !app.export.output_path.trim().is_empty();
                    if ui
                        .add_enabled(can_export, primary_cta_button("Start Export"))
                        .clicked()
                    {
                        app.start_export();
                    }
                    if ui
                        .add_enabled(!colab_running, egui::Button::new("Close"))
                        .clicked()
                    {
                        app.export.open_dialog = false;
                    }
                });
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            ui.label(
                egui::RichText::new("Project Bundle (.zip)")
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Packages project.json, assets/, audio/, and cache/ into a self-contained .zip archive.",
                    )
                    .small()
                    .color(theme::TEXT_MUTED),
                )
                .wrap(),
            );
            ui.add_space(4.0);
            if draw_readonly_path_row(
                ui,
                "Bundle:",
                &app.export.colab_output_path,
                !colab_running,
                "Choose destination file for project bundle (.zip)",
                EXPORT_MODAL_WIDTH,
            ) {
                let suggested = crate::app::suggested_export_filename(
                    app.loaded_bundle_stem.as_deref(),
                    &app.project.meta.title,
                    "zip",
                    "terracraft_bundle",
                );
                let mut dialog = rfd::FileDialog::new()
                    .add_filter("Project Bundle", &["zip"])
                    .set_file_name(suggested);
                if let Some(dir) = crate::app::dialog_start_dir(
                    app.export.last_bundle_dir.as_deref(),
                    &app.export.colab_output_path,
                ) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(chosen) = dialog.save_file() {
                    if let Some(parent) = chosen.parent() {
                        if !parent.as_os_str().is_empty() {
                            app.export.last_bundle_dir = Some(parent.to_path_buf());
                        }
                    }
                    app.export.colab_output_path = chosen.to_string_lossy().to_string();
                    if app
                        .loaded_zip_source_path
                        .as_deref()
                        .is_some_and(|src| crate::app::paths_refer_to_same_file(src, &chosen))
                    {
                        *app.export.colab_is_warning.lock().unwrap() = false;
                        *app.export.colab_is_error.lock().unwrap() = true;
                        *app.export.colab_status.lock().unwrap() =
                            crate::app::SOURCE_ZIP_OVERWRITE_ERR.to_string();
                    } else if *app.export.colab_status.lock().unwrap()
                        == crate::app::SOURCE_ZIP_OVERWRITE_ERR
                    {
                        app.export.colab_status.lock().unwrap().clear();
                        *app.export.colab_is_error.lock().unwrap() = false;
                    }
                }
            }
            ui.add_space(4.0);
            ui.checkbox(&mut app.export.colab_include_tiles, "Include cached tiles")
                .on_hover_text(
                    "Packs cache/tiles/ into the archive for offline rendering. Leave unchecked for smaller files when tiles can be downloaded online.",
                );

            let matches_source_zip = !app.export.colab_output_path.trim().is_empty()
                && app.loaded_zip_source_path.as_deref().is_some_and(|src| {
                    crate::app::paths_refer_to_same_file(
                        src,
                        std::path::Path::new(app.export.colab_output_path.trim()),
                    )
                });
            let can_bundle = !colab_running
                && !app.export.colab_output_path.trim().is_empty()
                && !matches_source_zip;
            let bundle_label = if colab_running {
                "Bundling..."
            } else {
                "Export Bundle (.zip)"
            };
            if ui
                .add_enabled(can_bundle, egui::Button::new(bundle_label))
                .clicked()
            {
                app.start_colab_bundle_export();
            }

            let colab_st = app.export.colab_status.lock().unwrap().clone();
            let (display_st, is_err) = if matches_source_zip && !colab_running {
                (crate::app::SOURCE_ZIP_OVERWRITE_ERR.to_string(), true)
            } else {
                (colab_st, *app.export.colab_is_error.lock().unwrap())
            };
            if !display_st.is_empty() {
                let is_warn = *app.export.colab_is_warning.lock().unwrap();
                let color = if is_err {
                    egui::Color32::from_rgb(240, 110, 110)
                } else if is_warn {
                    theme::ACCENT_AMBER
                } else {
                    theme::TEXT_MUTED
                };
                ui.add(egui::Label::new(egui::RichText::new(display_st).small().color(color)).wrap());
            }
        });
}

pub fn draw_autosave_recovery_modal(app: &mut TerraCraftApp, ctx: &egui::Context) {
    let Some((orig_path, autosave_path)) = app.pending_autosave_recovery.clone() else {
        return;
    };
    let mut action: Option<bool> = None; // true = restore, false = keep saved
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        action = Some(false);
    }
    egui::Window::new("Newer Auto-Save Found")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            let file_name = orig_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| orig_path.to_string_lossy().to_string());
            ui.label(format!(
                "A newer auto-save file was found for '{file_name}'."
            ));
            ui.label(
                egui::RichText::new("Restore the auto-save or keep the last saved file?")
                    .small()
                    .color(theme::TEXT_MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.add(primary_cta_button("Restore Auto-Save")).clicked() {
                    action = Some(true);
                }
                if ui.button("Keep Saved File").clicked() {
                    action = Some(false);
                }
            });
        });

    if let Some(restore) = action {
        app.pending_autosave_recovery = None;
        let (source, status) = resolve_autosave_choice(&orig_path, &autosave_path, restore);
        app.load_project_from_path(orig_path.clone(), source, status);
    }
}

pub(crate) fn background_asset_exists(
    path: &std::path::Path,
    asset_base_dir: Option<&std::path::Path>,
) -> bool {
    tc_export::mp4::resolve_asset_path(path, asset_base_dir).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn selectable_easings_cover_five_ui_modes_and_labels() {
        assert_eq!(SELECTABLE_EASINGS.len(), 5);
        assert_eq!(easing_label(EasingKind::Linear), "Linear");
        assert_eq!(easing_label(EasingKind::EaseIn), "EaseIn");
        assert_eq!(easing_label(EasingKind::EaseOut), "EaseOut");
        assert_eq!(easing_label(EasingKind::EaseInOut), "EaseInOut");
        assert_eq!(easing_label(EasingKind::SmoothFlyTo), "SmoothFlyTo");
        assert_eq!(
            easing_label(EasingKind::CubicBezier([0.4, 0.0, 0.2, 1.0])),
            "Custom Bezier"
        );
    }

    #[test]
    fn batch_easing_change_and_mixed_detection() {
        let mut scene = Scene::default_indonesia("Test");
        let base_kf = scene.camera_keyframes[0].clone();
        scene.camera_keyframes = vec![
            tc_core::project::CameraKeyframe {
                t: 0.0,
                ease: EasingKind::Linear,
                ..base_kf.clone()
            },
            tc_core::project::CameraKeyframe {
                t: 2.0,
                ease: EasingKind::EaseIn,
                ..base_kf.clone()
            },
            tc_core::project::CameraKeyframe {
                t: 5.0,
                ease: EasingKind::Linear,
                ..base_kf
            },
        ];

        let mut sel = std::collections::BTreeSet::new();
        assert_eq!(common_camera_kf_easing(&scene.camera_keyframes, &sel), (None, "None"));

        sel.insert(0);
        sel.insert(2);
        assert_eq!(
            common_camera_kf_easing(&scene.camera_keyframes, &sel),
            (Some(EasingKind::Linear), "Linear")
        );
        assert!(!batch_apply_camera_kf_easing(&mut scene, &sel, EasingKind::Linear));

        sel.insert(1);
        assert_eq!(
            common_camera_kf_easing(&scene.camera_keyframes, &sel),
            (None, "Mixed")
        );

        let mut sel_with_oob = sel.clone();
        sel_with_oob.insert(99);
        assert!(batch_apply_camera_kf_easing(
            &mut scene,
            &sel_with_oob,
            EasingKind::EaseInOut
        ));
        assert_eq!(scene.camera_keyframes[0].ease, EasingKind::EaseInOut);
        assert_eq!(scene.camera_keyframes[1].ease, EasingKind::EaseInOut);
        assert_eq!(scene.camera_keyframes[2].ease, EasingKind::EaseInOut);
        assert_eq!(
            common_camera_kf_easing(&scene.camera_keyframes, &sel),
            (Some(EasingKind::EaseInOut), "EaseInOut")
        );
    }

    #[test]
    fn batch_projection_override_and_mixed_detection() {
        let mut scene = Scene::default_indonesia("Proj Test");
        let base_kf = scene.camera_keyframes[0];
        scene.camera_keyframes = vec![
            tc_core::project::CameraKeyframe {
                t: 0.0,
                projection: Some(ProjectionMode::Globe),
                projection_blend_s: 0.5,
                ..base_kf
            },
            tc_core::project::CameraKeyframe {
                t: 2.0,
                projection: None,
                projection_blend_s: 0.5,
                ..base_kf
            },
            tc_core::project::CameraKeyframe {
                t: 5.0,
                projection: Some(ProjectionMode::Globe),
                projection_blend_s: 0.5,
                ..base_kf
            },
        ];

        let mut sel = std::collections::BTreeSet::new();
        sel.insert(0);
        sel.insert(2);
        assert_eq!(
            common_camera_kf_projection(&scene.camera_keyframes, &sel),
            (Some(Some(ProjectionMode::Globe)), "3D Globe")
        );
        sel.insert(1);
        assert_eq!(
            common_camera_kf_projection(&scene.camera_keyframes, &sel),
            (None, "Mixed")
        );
        assert!(batch_apply_camera_kf_blend_s(&mut scene, &sel, 1.25));
        assert!((scene.camera_keyframes[0].projection_blend_s - 1.25).abs() < 1e-6);
        assert!((scene.camera_keyframes[1].projection_blend_s - 0.5).abs() < 1e-6);
        assert!((scene.camera_keyframes[2].projection_blend_s - 1.25).abs() < 1e-6);
        assert!(batch_apply_camera_kf_projection(
            &mut scene,
            &sel,
            Some(ProjectionMode::Mercator)
        ));
        assert_eq!(
            common_camera_kf_projection(&scene.camera_keyframes, &sel),
            (Some(Some(ProjectionMode::Mercator)), "Flat")
        );
    }

    #[test]
    fn apply_image_follow_route_switches_orientation_and_returns_undo_state() {
        let mut path_id: Option<String> = None;
        let mut anchor = Anchor {
            lon: 106.8,
            lat: -6.2,
            height: 0.0,
            orientation: OrientationMode::Billboard,
            ref_zoom: None,
            scale_with_zoom: false,
            show_shadow: false,
            show_stem: false,
        };

        assert_eq!(apply_image_follow_route(&mut path_id, &mut anchor, None), None);
        let prev = apply_image_follow_route(&mut path_id, &mut anchor, Some("route-1"));
        assert_eq!(prev, Some((None, OrientationMode::Billboard)));
        assert_eq!(path_id.as_deref(), Some("route-1"));
        assert_eq!(anchor.orientation, OrientationMode::FollowPath);

        assert_eq!(
            apply_image_follow_route(&mut path_id, &mut anchor, Some("route-1")),
            None
        );
        let prev_clear = apply_image_follow_route(&mut path_id, &mut anchor, None);
        assert_eq!(
            prev_clear,
            Some((Some("route-1".into()), OrientationMode::FollowPath))
        );
        assert_eq!(path_id, None);
    }

    #[test]
    fn resolve_autosave_choice_selects_source_and_status() {
        let orig = Path::new("demo.terracraft.json");
        let auto = Path::new("demo.terracraft.json.autosave.json");
        let (src, status) = resolve_autosave_choice(orig, auto, true);
        assert_eq!(src, auto);
        assert_eq!(status, "Restored from auto-save");

        let (src2, status2) = resolve_autosave_choice(orig, auto, false);
        assert_eq!(src2, orig);
        assert_eq!(status2, "Opened demo.terracraft.json");
    }

    #[test]
    fn audio_role_labels_match_ui_spec() {
        assert_eq!(audio_role_label(AudioRole::Voiceover), "Voiceover");
        assert_eq!(audio_role_label(AudioRole::Bgm), "Bgm");
        assert_eq!(audio_role_label(AudioRole::Sfx), "Sfx");
    }

    #[test]
    fn background_asset_exists_resolves_relative_path_against_project_dir() {
        let dir = std::env::temp_dir().join(format!(
            "tc_panel_bg_rel_{}",
            std::process::id()
        ));
        let assets = dir.join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        let img = assets.join("bg_test.png");
        std::fs::write(&img, b"PNG").unwrap();

        assert!(background_asset_exists(
            Path::new("assets/bg_test.png"),
            Some(&dir)
        ));
        assert!(!background_asset_exists(
            Path::new("assets/missing.png"),
            Some(&dir)
        ));
        assert!(background_asset_exists(&img, None));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_screen_card_is_compact_vertical_and_centered() {
        for err in [None, Some("Open zip failed: missing project.json in archive")] {
            let ctx = egui::Context::default();
            ctx.set_visuals(theme::build_visuals());
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1280.0, 720.0),
                )),
                ..Default::default()
            };
            let mut panel_rect = egui::Rect::NOTHING;
            let mut card_rect = egui::Rect::NOTHING;
            let _ = ctx.run(raw_input, |ctx| {
                let (_, p, c) = render_start_screen_panel(ctx, false, err);
                panel_rect = p;
                card_rect = c;
            });

            assert!(
                (card_rect.width() - 400.0).abs() <= 4.0,
                "expected compact ~400px card width, got {} ({card_rect:?})",
                card_rect.width()
            );
            assert!(
                card_rect.height() >= 180.0 && card_rect.height() <= 340.0,
                "expected stacked vertical card height, got {} ({card_rect:?})",
                card_rect.height()
            );
            assert!(
                (card_rect.center().x - panel_rect.center().x).abs() <= 4.0,
                "expected card horizontally centered: card={} panel={}",
                card_rect.center().x,
                panel_rect.center().x
            );
            assert!(
                card_rect.left() > panel_rect.left() && card_rect.right() < panel_rect.right(),
                "card clipped outside panel: card={card_rect:?} panel={panel_rect:?}"
            );
        }
    }
}
