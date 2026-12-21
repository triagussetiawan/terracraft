use crate::app::TerraCraftApp;
use crate::viewport::DrawTool;
use eframe::egui;
use std::sync::atomic::Ordering;
use tc_core::project::{
    Anchor, AudioRole, AudioTrack, Layer, LayerKind, OrientationMode, PolygonStyle, Project,
    RouteStyle, Scene, TextStyle,
};
use tc_tiles::basemap::BASEMAPS;
use uuid::Uuid;

pub fn draw_top_bar(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.strong("TerraCraft");
            ui.separator();
            if ui.button("New 9:16").clicked() {
                app.project = Project::default_portrait("Untitled Short");
                app.project_path = None;
                app.active_scene_idx = 0;
            }
            if ui.button("New 16:9").clicked() {
                app.project = Project::default_landscape("Untitled Long");
                app.project_path = None;
                app.active_scene_idx = 0;
            }
            if ui.button("Open").clicked() {
                app.open_project();
            }
            if ui.button("Save").clicked() {
                app.save_project(false);
            }
            ui.separator();
            if ui
                .add_enabled(app.history.can_undo(), egui::Button::new("Undo"))
                .clicked()
            {
                if let Some(prev) = app.history.undo(app.project.clone()) {
                    app.project = prev;
                }
            }
            if ui
                .add_enabled(app.history.can_redo(), egui::Button::new("Redo"))
                .clicked()
            {
                if let Some(next) = app.history.redo(app.project.clone()) {
                    app.project = next;
                }
            }
            ui.separator();
            ui.checkbox(&mut app.project.settings.draft_preview, "Draft FX");
            ui.separator();

            // Search bar
            ui.label("Search:");
            let resp = ui.add(egui::TextEdit::singleline(&mut app.search_query).desired_width(180.0));
            if (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui.button("Go").clicked()
            {
                app.trigger_search();
            }
            if ui
                .button("+ Border")
                .on_hover_text("Fetch polygon border from OpenStreetMap for the search query")
                .clicked()
            {
                let q = app.search_query.clone();
                app.trigger_highlight_boundary(q);
            }

            ui.separator();
            if ui.button("Export MP4").clicked() {
                app.export.open_dialog = true;
            }
            ui.label(egui::RichText::new(&app.status_msg).small().weak());
        });

        // Search results: clean vertical list with category tag & distinct region names
        let mut results = app.search_results.lock().unwrap().clone();
        if !results.is_empty() {
            results.sort_by_key(|r| match r.category.as_str() {
                "country" => 0,
                "sea" | "ocean" | "strait" | "bay" => 1,
                "island" | "archipelago" | "state" | "region" | "province" => 2,
                "administrative" | "city" => 3,
                "town" | "village" | "county" => 4,
                _ => 5,
            });
            results.dedup_by(|a, b| a.display_name == b.display_name && a.category == b.category);

            // If there is an exact country match for the query, show it first and hide noisy small towns
            let q_low = app.search_query.trim().to_ascii_lowercase();
            let has_exact_country = results
                .iter()
                .any(|r| r.category == "country" && r.display_name.to_ascii_lowercase().starts_with(&q_low));
            if has_exact_country {
                results.retain(|r| {
                    matches!(
                        r.category.as_str(),
                        "country" | "sea" | "ocean" | "strait" | "island" | "state" | "province"
                    )
                });
            }

            ui.separator();
            egui::Frame::NONE
                .fill(egui::Color32::from_rgb(30, 33, 40))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("Search Results ({})", results.len().min(5)))
                                .small()
                                .strong(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Close").clicked() {
                                app.search_results.lock().unwrap().clear();
                            }
                        });
                    });

                    let mut hovered_query: Option<String> = None;
                    for r in results.iter().take(5) {
                        ui.horizontal(|ui| {
                            let tag = friendly_category(&r.category);
                            ui.label(
                                egui::RichText::new(format!("[{tag}]"))
                                    .small()
                                    .monospace()
                                    .color(egui::Color32::from_rgb(125, 200, 245)),
                            );
                            let name_resp = ui
                                .button(&r.display_name)
                                .on_hover_text("Hover to preview border | Click to fly camera here");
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
                                app.search_results.lock().unwrap().clear();
                                app.set_hover_preview(None);
                            }
                            let border_resp = ui
                                .small_button("+ Border")
                                .on_hover_text("Add highlight polygon border for this place");
                            if border_resp.hovered() {
                                hovered_query = Some(r.display_name.clone());
                            }
                            if border_resp.clicked() {
                                app.trigger_highlight_boundary(r.display_name.clone());
                                app.set_hover_preview(None);
                            }
                            let label_resp = ui
                                .small_button("+ Label")
                                .on_hover_text("Add a map-locked text label with this place's name");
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
                                        },
                                        style: TextStyle::default(),
                                    },
                                ));
                                let new_idx = app.active_scene().layers.len() - 1;
                                app.selected_layer_idx = Some(new_idx);
                                app.record_snapshot(prev);
                                app.status_msg = format!("Added label '{short_label}'");
                                app.set_hover_preview(None);
                            }
                        });
                    }
                    app.set_hover_preview(hovered_query);
                });
        } else {
            app.set_hover_preview(None);
        }
    });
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

pub fn draw_left_layers(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::SidePanel::left("layers_panel")
        .default_width(240.0)
        .show(ctx, |ui| {
            ui.heading("Scenes");
            ui.horizontal_wrapped(|ui| {
                for i in 0..app.project.scenes.len() {
                    let name = app.project.scenes[i].name.clone();
                    if ui
                        .selectable_label(app.active_scene_idx == i, name)
                        .clicked()
                    {
                        app.active_scene_idx = i;
                        app.selected_layer_idx = None;
                        app.playhead_s = 0.0;
                        app.camera_override = None;
                    }
                }
                if ui.small_button("+ Scene").clicked() {
                    let n = app.project.scenes.len() + 1;
                    app.project
                        .scenes
                        .push(Scene::default_indonesia(format!("Scene {n}")));
                    app.active_scene_idx = app.project.scenes.len() - 1;
                }
            });

            ui.separator();
            ui.heading("Tools");
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut app.tool, DrawTool::Navigate, "Pan");
                ui.selectable_value(&mut app.tool, DrawTool::MoveLayer, "Move")
                    .on_hover_text("Drag selected Pin/Text/Image on the map with the mouse");
                ui.selectable_value(&mut app.tool, DrawTool::DrawPolygon, "Poly");
                ui.selectable_value(&mut app.tool, DrawTool::DrawRoute, "Route");
            });
            if app.tool == DrawTool::MoveLayer {
                ui.small("Drag the map to reposition the selected layer.");
            }
            if matches!(app.tool, DrawTool::DrawPolygon | DrawTool::DrawRoute) {
                ui.horizontal(|ui| {
                    ui.label(format!("{} pts", app.draft_points.len()));
                    if ui.small_button("Finish").clicked() {
                        app.finish_draft_shape();
                    }
                    if ui.small_button("Cancel").clicked() {
                        app.draft_points.clear();
                        app.tool = DrawTool::Navigate;
                    }
                });
            }

            ui.separator();
            ui.heading("Add Layer");
            ui.horizontal_wrapped(|ui| {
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
                            },
                            color: [255, 118, 128, 255],
                            radius_px: 10.0,
                        },
                    ));
                    app.record_snapshot(prev);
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
                            },
                            style: TextStyle::default(),
                        },
                    ));
                    app.record_snapshot(prev);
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
                                },
                                width_px: 96.0,
                                height_px: 96.0,
                                path_layer_id: None,
                            },
                        ));
                        app.record_snapshot(prev);
                    }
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
                    }
                }
            });

            ui.separator();
            ui.small("Manage layers, order, visibility, duration, and keyframes directly in the Timeline below.");
        });
}

pub fn draw_right_inspector(app: &mut TerraCraftApp, ctx: &egui::Context) {
    egui::SidePanel::right("inspector_panel")
        .default_width(260.0)
        .show(ctx, |ui| {
            ui.heading("Basemap");
            egui::ComboBox::from_id_salt("basemap_combo")
                .selected_text(
                    BASEMAPS
                        .iter()
                        .find(|b| b.id == app.project.settings.basemap_id)
                        .map(|b| b.name)
                        .unwrap_or("Esri Satellite"),
                )
                .show_ui(ui, |ui| {
                    for bm in BASEMAPS {
                        ui.selectable_value(
                            &mut app.project.settings.basemap_id,
                            bm.id.to_string(),
                            bm.name,
                        );
                    }
                });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(format!("Cache: {:.1} MB", app.cached_tile_mb)).small().weak());
                if ui.small_button("Clear Cache").clicked() {
                    match app.tiles.clear_cache() {
                        Ok(freed) => {
                            let freed_mb = freed as f64 / (1024.0 * 1024.0);
                            app.cached_tile_mb = 0.0;
                            app.status_msg = format!("Cleared {freed_mb:.1} MB tile cache");
                        }
                        Err(e) => app.status_msg = format!("Clear cache failed: {e}"),
                    }
                }
            });

            ui.separator();
            ui.heading("Camera");
            let mut cam = app.current_camera();
            let mut cam_changed = false;
            cam_changed |= ui.add(egui::DragValue::new(&mut cam.lon).speed(0.1).prefix("Lon: ")).changed();
            cam_changed |= ui.add(egui::DragValue::new(&mut cam.lat).speed(0.1).prefix("Lat: ")).changed();
            cam_changed |= ui.add(egui::Slider::new(&mut cam.zoom, 1.0..=18.0).text("Zoom")).changed();
            cam_changed |= ui.add(egui::Slider::new(&mut cam.pitch, 0.0..=75.0).text("Pitch")).changed();
            cam_changed |= ui.add(egui::Slider::new(&mut cam.bearing, 0.0..=360.0).text("Bearing")).changed();
            cam_changed |= ui.add(egui::Slider::new(&mut cam.fov, 20.0..=80.0).text("FOV")).changed();
            if cam_changed {
                app.camera_override = Some(cam);
            }

            if let Some(idx) = app.selected_layer_idx {
                let mut wants_layer_kf = false;
                if let Some(layer) = app.active_scene_mut().layers.get_mut(idx) {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.heading("Selected Layer");
                        if layer.anchor().is_some() && ui.small_button("+ Layer KF").clicked() {
                            wants_layer_kf = true;
                        }
                    });
                    ui.text_edit_singleline(&mut layer.name);
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut layer.in_s).speed(0.1).prefix("In: "));
                        ui.add(egui::DragValue::new(&mut layer.out_s).speed(0.1).prefix("Out: "));
                    });

                    match &mut layer.kind {
                        LayerKind::Polygon {
                            style, draw_on_s, ..
                        } => {
                            edit_polygon_style(ui, style, draw_on_s, layer.in_s, layer.out_s);
                        }
                        LayerKind::Route {
                            style, curved_arc, ..
                        } => {
                            edit_route_style(ui, style, curved_arc);
                        }
                        LayerKind::Text { text, anchor, style } => {
                            ui.text_edit_singleline(text);
                            ui.horizontal(|ui| {
                                ui.label("Color:");
                                ui.color_edit_button_srgba_unmultiplied(&mut style.color);
                            });
                            ui.add(egui::Slider::new(&mut style.font_size, 8.0..=400.0).text("Size"));
                            edit_anchor(ui, anchor, cam.zoom);
                        }
                        LayerKind::Pin {
                            label,
                            anchor,
                            color,
                            radius_px,
                        } => {
                            ui.text_edit_singleline(label);
                            ui.horizontal(|ui| {
                                ui.label("Color:");
                                ui.color_edit_button_srgba_unmultiplied(color);
                            });
                            ui.add(egui::Slider::new(radius_px, 4.0..=32.0).text("Radius"));
                            edit_anchor(ui, anchor, cam.zoom);
                        }
                        LayerKind::Image {
                            anchor,
                            width_px,
                            height_px,
                            ..
                        } => {
                            ui.add(egui::DragValue::new(width_px).prefix("W: "));
                            ui.add(egui::DragValue::new(height_px).prefix("H: "));
                            edit_anchor(ui, anchor, cam.zoom);
                        }
                    }
                }
                if wants_layer_kf {
                    app.add_layer_keyframe();
                }
            }
        });
}

fn edit_polygon_style(
    ui: &mut egui::Ui,
    style: &mut PolygonStyle,
    draw_on_s: &mut Option<(f64, f64)>,
    in_s: f64,
    out_s: f64,
) {
    ui.horizontal(|ui| {
        ui.label("Fill Color:");
        ui.color_edit_button_srgba_unmultiplied(&mut style.fill);
        ui.separator();
        ui.label("Border:");
        ui.color_edit_button_srgba_unmultiplied(&mut style.stroke);
    });
    ui.add(egui::Slider::new(&mut style.stroke_width, 1.0..=14.0).text("Stroke W"));
    ui.add(egui::Slider::new(&mut style.glow, 0.0..=28.0).text("Glow"));
    ui.add(egui::Slider::new(&mut style.dim_outside, 0.0..=0.85).text("Dim Outside"));
    let mut anim = draw_on_s.is_some();
    if ui.checkbox(&mut anim, "Animate Draw-On").changed() {
        if anim {
            *draw_on_s = Some((in_s, (in_s + 2.5).min(out_s.max(in_s + 0.2))));
        } else {
            *draw_on_s = None;
        }
    }
    if let Some((ref mut ds, ref mut de)) = draw_on_s {
        ui.horizontal(|ui| {
            ui.add(egui::DragValue::new(ds).speed(0.1).prefix("Draw In: "));
            ui.add(egui::DragValue::new(de).speed(0.1).prefix("Out: "));
        });
    }
}

fn edit_route_style(ui: &mut egui::Ui, style: &mut RouteStyle, curved_arc: &mut bool) {
    ui.horizontal(|ui| {
        ui.label("Route Color:");
        ui.color_edit_button_srgba_unmultiplied(&mut style.color);
    });
    ui.add(egui::Slider::new(&mut style.width, 1.0..=16.0).text("Width"));
    ui.checkbox(&mut style.dashed, "Dashed");
    ui.checkbox(&mut style.arrow_head, "Arrow Head");
    ui.checkbox(curved_arc, "Curved Arc");
}

fn edit_anchor(ui: &mut egui::Ui, anchor: &mut Anchor, cam_zoom: f64) {
    ui.add(egui::DragValue::new(&mut anchor.lon).speed(0.05).prefix("Lon: "));
    ui.add(egui::DragValue::new(&mut anchor.lat).speed(0.05).prefix("Lat: "));
    ui.add(egui::DragValue::new(&mut anchor.height).speed(1.0).prefix("Height: "));
    egui::ComboBox::from_id_salt("orient_combo")
        .selected_text(format!("{:?}", anchor.orientation))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut anchor.orientation, OrientationMode::Billboard, "Billboard");
            ui.selectable_value(&mut anchor.orientation, OrientationMode::FlatOnMap, "Flat on Map");
            ui.selectable_value(&mut anchor.orientation, OrientationMode::FollowPath, "Follow Path");
        });
    ui.checkbox(&mut anchor.scale_with_zoom, "Scale with Zoom (stick to map)")
        .on_hover_text("Shrinks when zooming out and grows when zooming in like After Effects");
    if anchor.scale_with_zoom {
        let mut rz = anchor.ref_zoom.unwrap_or(cam_zoom);
        ui.horizontal(|ui| {
            if ui
                .add(egui::DragValue::new(&mut rz).speed(0.1).range(0.5..=20.0).prefix("Ref Zoom: "))
                .changed()
            {
                anchor.ref_zoom = Some(rz);
            }
            if ui.small_button("Use Current").clicked() {
                anchor.ref_zoom = Some(cam_zoom);
            }
        });
    }
}

pub fn draw_export_modal(app: &mut TerraCraftApp, ctx: &egui::Context) {
    if !app.export.open_dialog {
        return;
    }
    egui::Window::new("Export MP4 (H.264)")
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Output:");
                ui.text_edit_singleline(&mut app.export.output_path);
            });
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
                        "{} — {}/{}",
                        p.scene_name, p.current_frame, p.total_frames
                    )));
                }
                if ui.button("Cancel Export").clicked() {
                    app.export.cancel.store(true, Ordering::Relaxed);
                }
            } else {
                let st = app.export.status.lock().unwrap().clone();
                if !st.is_empty() {
                    ui.label(&st);
                }
                ui.horizontal(|ui| {
                    if ui.button("Start Export").clicked() {
                        app.start_export();
                    }
                    if ui.button("Close").clicked() {
                        app.export.open_dialog = false;
                    }
                });
            }
        });
}
