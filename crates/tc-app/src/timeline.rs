use crate::app::TerraCraftApp;
use crate::theme::{self, truncate_chars};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use tc_core::project::LayerKind;

const HEADER_W: f32 = 228.0;
const RULER_H: f32 = 24.0;
const ROW_H: f32 = 26.0;
const HANDLE_W: f32 = 7.0;

pub fn draw_bottom_timeline(app: &mut TerraCraftApp, ctx: &egui::Context) {
    let default_h = 250.0;
    egui::TopBottomPanel::bottom("timeline_panel")
        .resizable(true)
        .default_height(default_h)
        .min_height(150.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::PANEL_FILL)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                .inner_margin(egui::Margin::symmetric(8, 6)),
        )
        .show(ctx, |ui| {
            let dur = app.active_scene().duration_s.max(0.5);

            // Top transport bar
            ui.horizontal(|ui| {
                let play_label = if app.playing { "Pause" } else { "Play" };
                if ui.button(play_label).clicked() {
                    app.playing = !app.playing;
                    if app.playing {
                        app.camera_override = None;
                        app.audio.play_from(&app.project.audio_tracks, app.playhead_s);
                    } else {
                        app.audio.stop();
                    }
                }
                ui.label(
                    egui::RichText::new(format!("{:.2}s / {:.2}s", app.playhead_s, dur))
                        .monospace(),
                );
                ui.separator();
                if ui.button("+ Cam KF (K)").clicked() {
                    app.add_camera_keyframe();
                }
                if ui
                    .add_enabled(
                        app.selected_layer_idx.is_some(),
                        egui::Button::new("+ Layer KF"),
                    )
                    .on_hover_text("Add position/height/scale keyframe for the selected Pin, Text, or Image")
                    .clicked()
                {
                    app.add_layer_keyframe();
                }
                if ui
                    .add_enabled(
                        app.selected_kf_idx.is_some(),
                        egui::Button::new("Delete KF"),
                    )
                    .clicked()
                {
                    if let Some(idx) = app.selected_kf_idx.take() {
                        let scene = app.active_scene_mut();
                        if idx < scene.camera_keyframes.len() {
                            let prev = app.project.clone();
                            app.active_scene_mut().camera_keyframes.remove(idx);
                            app.record_snapshot(prev);
                        }
                    }
                }
                ui.separator();
                let mut scene_dur = app.active_scene().duration_s;
                if ui
                    .add(
                        egui::DragValue::new(&mut scene_dur)
                            .speed(0.25)
                            .range(0.5..=900.0)
                            .prefix("Dur: ")
                            .suffix("s"),
                    )
                    .changed()
                {
                    app.active_scene_mut().duration_s = scene_dur;
                    app.playhead_s = app.playhead_s.clamp(0.0, scene_dur);
                }
                ui.separator();
                ui.label(
                    egui::RichText::new(
                        "Drag ruler to scrub | Drag diamond to move KF (right-click to delete) | Drag bar edges to trim layer",
                    )
                    .small()
                    .weak(),
                );
            });

            ui.separator();

            let dur = app.active_scene().duration_s.max(0.5);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let total_w = ui.available_width().max(HEADER_W + 200.0);
                    let track_w = (total_w - HEADER_W - 8.0).max(160.0);
                    let layer_count = app.active_scene().layers.len();
                    let audio_count = app.project.audio_tracks.len();
                    let rows_after_cam = layer_count.max(1) + audio_count;
                    let total_h = RULER_H + (1 + rows_after_cam) as f32 * ROW_H + 6.0;

                    let (area_rect, _) =
                        ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());
                    let painter = ui.painter_at(area_rect);
                    let track_x0 = area_rect.left() + HEADER_W;
                    let time_to_x = |t: f64| -> f32 {
                        track_x0 + ((t / dur).clamp(0.0, 1.0) as f32) * track_w
                    };
                    let x_to_time = |x: f32| -> f64 {
                        (((x - track_x0) / track_w).clamp(0.0, 1.0) as f64) * dur
                    };

                    // Backgrounds
                    painter.rect_filled(area_rect, 0.0, Color32::from_rgb(24, 26, 30));
                    let header_bg = Rect::from_min_max(
                        area_rect.min,
                        Pos2::new(track_x0, area_rect.bottom()),
                    );
                    painter.rect_filled(header_bg, 0.0, Color32::from_rgb(30, 33, 38));
                    painter.line_segment(
                        [Pos2::new(track_x0, area_rect.top()), Pos2::new(track_x0, area_rect.bottom())],
                        Stroke::new(1.0_f32, Color32::from_rgb(55, 60, 70)),
                    );

                    // Time Ruler (interactive scrub)
                    let ruler_rect = Rect::from_min_size(
                        Pos2::new(track_x0, area_rect.top()),
                        Vec2::new(track_w, RULER_H),
                    );
                    painter.rect_filled(ruler_rect, 0.0, Color32::from_rgb(34, 37, 44));
                    painter.text(
                        Pos2::new(area_rect.left() + 8.0, area_rect.top() + RULER_H * 0.5),
                        egui::Align2::LEFT_CENTER,
                        "Time",
                        egui::FontId::proportional(12.0),
                        Color32::from_rgb(170, 178, 192),
                    );

                    let tick_step = choose_tick_step(dur, track_w);
                    let mut tick_t = 0.0;
                    while tick_t <= dur + 0.001 {
                        let tx = time_to_x(tick_t);
                        painter.line_segment(
                            [Pos2::new(tx, ruler_rect.top() + 10.0), Pos2::new(tx, ruler_rect.bottom())],
                            Stroke::new(1.0_f32, Color32::from_rgb(100, 108, 122)),
                        );
                        painter.text(
                            Pos2::new(tx + 3.0, ruler_rect.top() + 3.0),
                            egui::Align2::LEFT_TOP,
                            format_tick(tick_t),
                            egui::FontId::monospace(10.0),
                            Color32::from_rgb(190, 198, 212),
                        );
                        // Faint vertical guide line across tracks
                        painter.line_segment(
                            [Pos2::new(tx, ruler_rect.bottom()), Pos2::new(tx, area_rect.bottom())],
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 10)),
                        );
                        tick_t += tick_step;
                    }

                    let ruler_resp = ui.interact(
                        ruler_rect,
                        ui.make_persistent_id("timeline_ruler"),
                        Sense::click_and_drag(),
                    );
                    if ruler_resp.clicked() || ruler_resp.dragged() {
                        if let Some(pos) = ruler_resp.interact_pointer_pos() {
                            app.playhead_s = x_to_time(pos.x);
                            app.camera_override = None;
                        }
                    }

                    // --- ROW 0: Camera Keyframes ---
                    let cam_y = area_rect.top() + RULER_H;
                    let cam_selected =
                        app.selected_layer_idx.is_none() && app.selected_audio_idx.is_none();
                    let cam_hdr_rect = Rect::from_min_size(
                        Pos2::new(area_rect.left(), cam_y),
                        Vec2::new(HEADER_W, ROW_H),
                    );
                    let cam_row_rect =
                        Rect::from_min_size(Pos2::new(track_x0, cam_y), Vec2::new(track_w, ROW_H));
                    if cam_selected {
                        painter.rect_filled(
                            Rect::from_min_size(
                                Pos2::new(area_rect.left(), cam_y),
                                Vec2::new(total_w, ROW_H),
                            ),
                            0.0,
                            theme::accent_amber_soft(),
                        );
                    }
                    let cam_hdr_resp = ui
                        .interact(
                            cam_hdr_rect,
                            ui.make_persistent_id("camera_row_header"),
                            Sense::click(),
                        )
                        .on_hover_text("Click to inspect Camera properties");
                    if cam_hdr_resp.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if cam_hdr_resp.clicked() {
                        app.select_camera();
                    }
                    painter.line_segment(
                        [Pos2::new(area_rect.left(), cam_y + ROW_H), Pos2::new(area_rect.right(), cam_y + ROW_H)],
                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                    );
                    painter.text(
                        Pos2::new(area_rect.left() + 8.0, cam_y + ROW_H * 0.5),
                        egui::Align2::LEFT_CENTER,
                        "Camera",
                        egui::FontId::proportional(12.5),
                        if cam_selected {
                            theme::ACCENT_AMBER
                        } else {
                            Color32::from_rgb(230, 194, 128)
                        },
                    );
                    painter.rect_filled(
                        cam_row_rect.shrink2(Vec2::new(0.0, 5.0)),
                        2.0,
                        Color32::from_rgb(38, 42, 50),
                    );
                    if cam_selected {
                        painter.rect_stroke(
                            cam_row_rect.shrink2(Vec2::new(0.0, 5.0)),
                            2.0,
                            Stroke::new(1.0_f32, theme::ACCENT_AMBER),
                            egui::StrokeKind::Inside,
                        );
                    }

                    // Draw & drag camera keyframe diamonds
                    let kf_len = app.active_scene().camera_keyframes.len();
                    let mut kf_to_delete = None;
                    let mut kf_sort_needed = false;
                    for i in 0..kf_len {
                        let kf_t = app.active_scene().camera_keyframes[i].t;
                        let kx = time_to_x(kf_t);
                        let ky = cam_y + ROW_H * 0.5;
                        let hit = Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(16.0, 20.0));
                        let resp = ui.interact(
                            hit,
                            ui.make_persistent_id(("cam_kf", i)),
                            Sense::click_and_drag(),
                        );

                        if resp.clicked() {
                            app.select_camera_kf(i);
                            app.playhead_s = kf_t;
                            app.camera_override = None;
                        }
                        if resp.secondary_clicked() {
                            kf_to_delete = Some(i);
                        }
                        if resp.dragged() {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                let new_t = x_to_time(pos.x);
                                app.active_scene_mut().camera_keyframes[i].t = new_t;
                                app.select_camera_kf(i);
                                app.playhead_s = new_t;
                                app.camera_override = None;
                            }
                        }
                        if resp.drag_stopped() {
                            kf_sort_needed = true;
                        }

                        let selected = app.selected_kf_idx == Some(i);
                        let r = if selected { 7.5 } else { 6.0 };
                        let fill = if selected {
                            Color32::from_rgb(255, 240, 150)
                        } else if resp.hovered() {
                            Color32::from_rgb(255, 210, 80)
                        } else {
                            Color32::from_rgb(245, 178, 52)
                        };
                        let diamond = vec![
                            Pos2::new(kx, ky - r),
                            Pos2::new(kx + r, ky),
                            Pos2::new(kx, ky + r),
                            Pos2::new(kx - r, ky),
                        ];
                        painter.add(egui::Shape::convex_polygon(
                            diamond,
                            fill,
                            Stroke::new(1.0_f32, Color32::from_rgb(20, 20, 20)),
                        ));
                    }
                    if let Some(i) = kf_to_delete {
                        let prev = app.project.clone();
                        app.active_scene_mut().camera_keyframes.remove(i);
                        app.selected_kf_idx = None;
                        app.record_snapshot(prev);
                    } else if kf_sort_needed {
                        app.active_scene_mut()
                            .camera_keyframes
                            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
                    }

                    // --- LAYER ROWS ---
                    let layers_y0 = cam_y + ROW_H;
                    if layer_count == 0 {
                        let row_rect = Rect::from_min_size(
                            Pos2::new(track_x0, layers_y0),
                            Vec2::new(track_w, ROW_H),
                        );
                        painter.text(
                            Pos2::new(row_rect.left() + 10.0, row_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "No layers yet. Add + Pin, + Text, + Image, or +Border.",
                            egui::FontId::proportional(11.5),
                            Color32::from_rgb(130, 138, 152),
                        );
                    } else {
                        let mut to_delete: Option<usize> = None;
                        let mut swap_pair: Option<(usize, usize)> = None;
                        for i in 0..layer_count {
                            let ry = layers_y0 + i as f32 * ROW_H;
                            let is_sel = app.selected_layer_idx == Some(i);
                            if is_sel {
                                painter.rect_filled(
                                    Rect::from_min_size(
                                        Pos2::new(area_rect.left(), ry),
                                        Vec2::new(total_w, ROW_H),
                                    ),
                                    0.0,
                                    theme::accent_amber_soft(),
                                );
                            }
                            painter.line_segment(
                                [Pos2::new(area_rect.left(), ry + ROW_H), Pos2::new(area_rect.right(), ry + ROW_H)],
                                Stroke::new(1.0_f32, Color32::from_rgb(42, 46, 54)),
                            );

                            let (name, in_s, out_s, visible, bar_color, draw_on) = {
                                let l = &app.active_scene().layers[i];
                                let (col, d_on) = match &l.kind {
                                    LayerKind::Polygon { draw_on_s, .. } => {
                                        (Color32::from_rgb(205, 86, 98), *draw_on_s)
                                    }
                                    LayerKind::Route { draw_on_s, .. } => {
                                        (Color32::from_rgb(205, 168, 56), *draw_on_s)
                                    }
                                    LayerKind::Pin { .. } => (Color32::from_rgb(76, 158, 202), None),
                                    LayerKind::Text { .. } => (Color32::from_rgb(84, 174, 148), None),
                                    LayerKind::Image { .. } => (Color32::from_rgb(138, 118, 206), None),
                                };
                                (l.name.clone(), l.in_s, l.out_s, l.visible, col, d_on)
                            };

                            // Integrated After Effects-style left header: [Eye] [Name] [^] [v] [X]
                            let hdr_rect = Rect::from_min_size(
                                Pos2::new(area_rect.left(), ry),
                                Vec2::new(HEADER_W, ROW_H),
                            );
                            let vis_rect = Rect::from_center_size(
                                Pos2::new(hdr_rect.left() + 14.0, hdr_rect.center().y),
                                Vec2::new(16.0, 16.0),
                            );
                            let vis_resp = ui.interact(
                                vis_rect,
                                ui.make_persistent_id(("layer_vis", i)),
                                Sense::click(),
                            );
                            if vis_resp.clicked() {
                                app.active_scene_mut().layers[i].visible = !visible;
                            }
                            painter.rect_filled(
                                vis_rect,
                                2.0,
                                if visible {
                                    bar_color
                                } else {
                                    Color32::from_rgb(52, 56, 64)
                                },
                            );
                            if visible {
                                painter.text(
                                    vis_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "v",
                                    egui::FontId::monospace(10.0),
                                    Color32::from_rgb(16, 18, 22),
                                );
                            }

                            // Up / Down / Delete mini buttons on right edge of header
                            let del_rect = Rect::from_center_size(
                                Pos2::new(hdr_rect.right() - 13.0, hdr_rect.center().y),
                                Vec2::new(18.0, 18.0),
                            );
                            let dn_rect = Rect::from_center_size(
                                Pos2::new(hdr_rect.right() - 33.0, hdr_rect.center().y),
                                Vec2::new(18.0, 18.0),
                            );
                            let up_rect = Rect::from_center_size(
                                Pos2::new(hdr_rect.right() - 53.0, hdr_rect.center().y),
                                Vec2::new(18.0, 18.0),
                            );
                            let draw_btn = |r: Rect, label: &str, enabled: bool, id_tag: (&str, usize)| -> bool {
                                let resp = ui.interact(
                                    r,
                                    ui.make_persistent_id(id_tag),
                                    Sense::click(),
                                );
                                let bg = if enabled && resp.hovered() {
                                    Color32::from_rgb(72, 78, 92)
                                } else {
                                    Color32::from_rgb(40, 44, 52)
                                };
                                painter.rect_filled(r, 2.0, bg);
                                painter.text(
                                    r.center(),
                                    egui::Align2::CENTER_CENTER,
                                    label,
                                    egui::FontId::monospace(10.5),
                                    if enabled {
                                        Color32::from_rgb(220, 226, 236)
                                    } else {
                                        Color32::from_rgb(90, 96, 108)
                                    },
                                );
                                enabled && resp.clicked()
                            };

                            if draw_btn(up_rect, "^", i > 0, ("layer_up", i)) {
                                swap_pair = Some((i, i - 1));
                            }
                            if draw_btn(dn_rect, "v", i + 1 < layer_count, ("layer_dn", i)) {
                                swap_pair = Some((i, i + 1));
                            }
                            if draw_btn(del_rect, "X", true, ("layer_del", i)) {
                                to_delete = Some(i);
                            }

                            // Clickable layer name between checkbox and action buttons
                            let name_rect = Rect::from_min_max(
                                Pos2::new(hdr_rect.left() + 28.0, hdr_rect.top()),
                                Pos2::new(up_rect.left() - 4.0, hdr_rect.bottom()),
                            );
                            let name_resp = ui.interact(
                                name_rect,
                                ui.make_persistent_id(("layer_hdr", i)),
                                Sense::click(),
                            );
                            if name_resp.clicked() {
                                app.select_layer(i);
                            }
                            let label_col = if visible {
                                Color32::from_rgb(220, 226, 236)
                            } else {
                                Color32::from_rgb(115, 122, 134)
                            };
                            painter.text(
                                Pos2::new(name_rect.left(), name_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                truncate_chars(&name, 16),
                                egui::FontId::proportional(12.0),
                                label_col,
                            );

                            // Clip bar [in_s .. out_s]
                            let x0 = time_to_x(in_s);
                            let x1 = time_to_x(out_s).max(x0 + 16.0);
                            let bar_rect = Rect::from_min_max(
                                Pos2::new(x0, ry + 4.0),
                                Pos2::new(x1, ry + ROW_H - 4.0),
                            );
                            let draw_col = if visible {
                                bar_color
                            } else {
                                Color32::from_rgb(70, 74, 82)
                            };
                            painter.rect_filled(bar_rect, 3.0, draw_col);

                            // Draw-on progress stripe inside polygon/route bar
                            if let Some((ds, de)) = draw_on {
                                let dx0 = time_to_x(ds).max(x0);
                                let dx1 = time_to_x(de).min(x1);
                                if dx1 > dx0 + 2.0 {
                                    painter.rect_filled(
                                        Rect::from_min_max(
                                            Pos2::new(dx0, bar_rect.bottom() - 4.0),
                                            Pos2::new(dx1, bar_rect.bottom()),
                                        ),
                                        0.0,
                                        Color32::from_rgba_unmultiplied(255, 255, 255, 165),
                                    );
                                }
                            }

                            if is_sel {
                                painter.rect_stroke(
                                    bar_rect,
                                    3.0,
                                    Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            painter.text(
                                Pos2::new(bar_rect.left() + 8.0, bar_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("{:.1}s - {:.1}s", in_s, out_s),
                                egui::FontId::monospace(10.0),
                                Color32::from_rgb(20, 22, 26),
                            );

                            // Interactive trim handles (left = in_s, right = out_s, middle = slide)
                            let left_handle = Rect::from_min_max(
                                bar_rect.min,
                                Pos2::new(bar_rect.left() + HANDLE_W, bar_rect.bottom()),
                            );
                            let right_handle = Rect::from_min_max(
                                Pos2::new(bar_rect.right() - HANDLE_W, bar_rect.top()),
                                bar_rect.max,
                            );
                            let mid_rect = Rect::from_min_max(
                                Pos2::new(left_handle.right(), bar_rect.top()),
                                Pos2::new(right_handle.left().max(left_handle.right()), bar_rect.bottom()),
                            );

                            let l_resp = ui.interact(
                                left_handle,
                                ui.make_persistent_id(("layer_in", i)),
                                Sense::click_and_drag(),
                            );
                            let r_resp = ui.interact(
                                right_handle,
                                ui.make_persistent_id(("layer_out", i)),
                                Sense::click_and_drag(),
                            );
                            let m_resp = ui.interact(
                                mid_rect,
                                ui.make_persistent_id(("layer_move", i)),
                                Sense::click_and_drag(),
                            );

                            if l_resp.hovered() || r_resp.hovered() {
                                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                            }
                            if l_resp.dragged() {
                                let dt = (l_resp.drag_delta().x as f64 / track_w as f64) * dur;
                                let l = &mut app.active_scene_mut().layers[i];
                                l.in_s = (l.in_s + dt).clamp(0.0, (l.out_s - 0.1).max(0.0));
                                app.select_layer(i);
                            }
                            if r_resp.dragged() {
                                let dt = (r_resp.drag_delta().x as f64 / track_w as f64) * dur;
                                let l = &mut app.active_scene_mut().layers[i];
                                l.out_s = (l.out_s + dt).clamp((l.in_s + 0.1).min(dur), dur);
                                app.select_layer(i);
                            }
                            if m_resp.clicked() {
                                app.select_layer(i);
                            }
                            if m_resp.dragged() {
                                let dt = (m_resp.drag_delta().x as f64 / track_w as f64) * dur;
                                let l = &mut app.active_scene_mut().layers[i];
                                let len_s = (l.out_s - l.in_s).max(0.1);
                                let new_in = (l.in_s + dt).clamp(0.0, (dur - len_s).max(0.0));
                                l.in_s = new_in;
                                l.out_s = (new_in + len_s).min(dur);
                                app.select_layer(i);
                            }

                            // Draw & drag layer keyframe diamonds (cyan)
                            let lkf_len = app.active_scene().layers[i].keyframes.len();
                            let mut lkf_del = None;
                            let mut lkf_sort = false;
                            for k in 0..lkf_len {
                                let kt = app.active_scene().layers[i].keyframes[k].t;
                                let kx = time_to_x(kt);
                                let ky = ry + ROW_H * 0.5;
                                let hit = Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(12.0, 16.0));
                                let kresp = ui.interact(
                                    hit,
                                    ui.make_persistent_id(("layer_kf", i, k)),
                                    Sense::click_and_drag(),
                                );
                                if kresp.clicked() {
                                    app.select_layer(i);
                                    app.playhead_s = kt;
                                    app.camera_override = None;
                                }
                                if kresp.secondary_clicked() {
                                    lkf_del = Some(k);
                                }
                                if kresp.dragged() {
                                    if let Some(pos) = kresp.interact_pointer_pos() {
                                        let new_t = x_to_time(pos.x);
                                        app.active_scene_mut().layers[i].keyframes[k].t = new_t;
                                        app.playhead_s = new_t;
                                        app.camera_override = None;
                                    }
                                }
                                if kresp.drag_stopped() {
                                    lkf_sort = true;
                                }
                                let r = if kresp.hovered() { 6.0 } else { 4.8 };
                                let diamond = vec![
                                    Pos2::new(kx, ky - r),
                                    Pos2::new(kx + r, ky),
                                    Pos2::new(kx, ky + r),
                                    Pos2::new(kx - r, ky),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    diamond,
                                    Color32::from_rgb(95, 225, 255),
                                    Stroke::new(1.0_f32, Color32::from_rgb(15, 20, 26)),
                                ));
                            }
                            if let Some(k) = lkf_del {
                                let prev = app.project.clone();
                                app.active_scene_mut().layers[i].keyframes.remove(k);
                                app.record_snapshot(prev);
                            } else if lkf_sort {
                                app.active_scene_mut().layers[i]
                                    .keyframes
                                    .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
                            }
                        }
                        if let Some((a, b)) = swap_pair {
                            let prev = app.project.clone();
                            app.active_scene_mut().layers.swap(a, b);
                            if app.selected_layer_idx == Some(a) {
                                app.selected_layer_idx = Some(b);
                            } else if app.selected_layer_idx == Some(b) {
                                app.selected_layer_idx = Some(a);
                            }
                            app.record_snapshot(prev);
                        } else if let Some(i) = to_delete {
                            let prev = app.project.clone();
                            app.active_scene_mut().layers.remove(i);
                            app.selected_layer_idx = None;
                            app.record_snapshot(prev);
                        }
                    }

                    // --- AUDIO TRACK ROWS ---
                    let audio_y0 = layers_y0 + layer_count.max(1) as f32 * ROW_H;
                    for a in 0..audio_count {
                        let ry = audio_y0 + a as f32 * ROW_H;
                        let is_audio_sel = app.selected_audio_idx == Some(a);
                        if is_audio_sel {
                            painter.rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(area_rect.left(), ry),
                                    Vec2::new(total_w, ROW_H),
                                ),
                                0.0,
                                theme::accent_amber_soft(),
                            );
                        }
                        painter.line_segment(
                            [Pos2::new(area_rect.left(), ry + ROW_H), Pos2::new(area_rect.right(), ry + ROW_H)],
                            Stroke::new(1.0_f32, Color32::from_rgb(42, 46, 54)),
                        );

                        let (name, start_s) = {
                            let t = &app.project.audio_tracks[a];
                            (t.name.clone(), t.start_s)
                        };
                        let audio_hdr_rect = Rect::from_min_size(
                            Pos2::new(area_rect.left(), ry),
                            Vec2::new(HEADER_W, ROW_H),
                        );
                        let audio_hdr_resp = ui
                            .interact(
                                audio_hdr_rect,
                                ui.make_persistent_id(("audio_hdr", a)),
                                Sense::click(),
                            )
                            .on_hover_text("Click to inspect Audio track properties");
                        if audio_hdr_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if audio_hdr_resp.clicked() {
                            app.select_audio(a);
                        }
                        painter.text(
                            Pos2::new(area_rect.left() + 8.0, ry + ROW_H * 0.5),
                            egui::Align2::LEFT_CENTER,
                            truncate_chars(&format!("Audio: {name}"), 19),
                            egui::FontId::proportional(11.5),
                            if is_audio_sel {
                                theme::ACCENT_AMBER
                            } else {
                                Color32::from_rgb(138, 212, 168)
                            },
                        );
                        let ax0 = time_to_x(start_s);
                        let audio_bar = Rect::from_min_max(
                            Pos2::new(ax0, ry + 5.0),
                            Pos2::new((track_x0 + track_w).max(ax0 + 24.0), ry + ROW_H - 5.0),
                        );
                        painter.rect_filled(audio_bar, 3.0, Color32::from_rgb(56, 128, 92));
                        if is_audio_sel {
                            painter.rect_stroke(
                                audio_bar,
                                3.0,
                                Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let a_resp = ui.interact(
                            audio_bar,
                            ui.make_persistent_id(("audio_move", a)),
                            Sense::click_and_drag(),
                        );
                        if a_resp.clicked() {
                            app.select_audio(a);
                        }
                        if a_resp.dragged() {
                            let dt = (a_resp.drag_delta().x as f64 / track_w as f64) * dur;
                            let t = &mut app.project.audio_tracks[a];
                            t.start_s = (t.start_s + dt).clamp(0.0, dur);
                            app.select_audio(a);
                        }
                    }

                    // Vertical Playhead line across all tracks
                    let ph_x = time_to_x(app.playhead_s);
                    painter.line_segment(
                        [Pos2::new(ph_x, area_rect.top()), Pos2::new(ph_x, area_rect.bottom())],
                        Stroke::new(2.0_f32, Color32::from_rgb(255, 86, 86)),
                    );
                    let ph_head = vec![
                        Pos2::new(ph_x - 6.0, area_rect.top()),
                        Pos2::new(ph_x + 6.0, area_rect.top()),
                        Pos2::new(ph_x, area_rect.top() + 9.0),
                    ];
                    painter.add(egui::Shape::convex_polygon(
                        ph_head,
                        Color32::from_rgb(255, 86, 86),
                        Stroke::NONE,
                    ));
                });
        });
}

fn choose_tick_step(duration_s: f64, width_px: f32) -> f64 {
    let target_ticks = (width_px / 80.0).max(2.0) as f64;
    let raw = duration_s / target_ticks;
    for step in [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0] {
        if raw <= step {
            return step;
        }
    }
    120.0
}

fn format_tick(t: f64) -> String {
    if t >= 60.0 {
        let m = (t / 60.0).floor() as u32;
        let s = (t % 60.0).round() as u32;
        format!("{m}:{s:02}")
    } else if (t.fract()).abs() > 0.01 {
        format!("{t:.1}s")
    } else {
        format!("{t:.0}s")
    }
}
