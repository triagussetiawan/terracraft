use crate::app::{clamp_batch_move_dt, sort_camera_kfs_preserving_selection, TerraCraftApp};
use crate::panels::easing_label;
use crate::theme::{self, truncate_chars};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::BTreeSet;
use tc_core::project::{EasingKind, LayerKind};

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
                        !app.active_scene().camera_keyframes.is_empty(),
                        egui::Button::new("Select All KF"),
                    )
                    .on_hover_text("Select all camera keyframes in this scene (Ctrl+A)")
                    .clicked()
                {
                    app.select_all_camera_kfs();
                }
                if ui
                    .add_enabled(
                        !app.selected_cam_kfs.is_empty(),
                        egui::Button::new("Delete KF"),
                    )
                    .on_hover_text("Delete selected camera keyframe(s) (Delete)")
                    .clicked()
                {
                    app.delete_selected_camera_kfs();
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
                        "Drag ruler to scrub | Drag empty lane to box-select | Shift+Click multi-select | Drag KF to move (right-click to delete)",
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

                    // Camera lane background interaction (marquee box-select / click to clear)
                    // Registered before keyframe icons so individual keyframes take priority.
                    let cam_row_resp = ui.interact(
                        cam_row_rect,
                        ui.make_persistent_id("cam_kf_lane_bg"),
                        Sense::click_and_drag(),
                    );
                    let (shift_held, primary_down, press_origin) = ctx.input(|i| {
                        (
                            i.modifiers.shift,
                            i.pointer.primary_down(),
                            i.pointer.press_origin(),
                        )
                    });
                    if cam_row_resp.drag_started() {
                        let start = press_origin
                            .or_else(|| cam_row_resp.interact_pointer_pos())
                            .unwrap_or(cam_row_rect.center());
                        app.kf_marquee_start = Some(start);
                        app.kf_marquee_additive = shift_held;
                        app.kf_marquee_base_sel = if shift_held {
                            app.selected_cam_kfs.clone()
                        } else {
                            BTreeSet::new()
                        };
                        app.select_camera();
                    }
                    let mut active_marquee_rect: Option<Rect> = None;
                    if cam_row_resp.dragged() {
                        if let (Some(start), Some(cur)) =
                            (app.kf_marquee_start, cam_row_resp.interact_pointer_pos())
                        {
                            let x_min = start.x.min(cur.x).clamp(cam_row_rect.left(), cam_row_rect.right());
                            let x_max = start.x.max(cur.x).clamp(cam_row_rect.left(), cam_row_rect.right());
                            let mrect = Rect::from_min_max(
                                Pos2::new(x_min, cam_row_rect.top() + 2.0),
                                Pos2::new(x_max, cam_row_rect.bottom() - 2.0),
                            );
                            active_marquee_rect = Some(mrect);
                            let mut next_sel = if app.kf_marquee_additive {
                                app.kf_marquee_base_sel.clone()
                            } else {
                                BTreeSet::new()
                            };
                            for (i, kf) in app.active_scene().camera_keyframes.iter().enumerate() {
                                let center = Pos2::new(time_to_x(kf.t), cam_y + ROW_H * 0.5);
                                if mrect.contains(center) {
                                    next_sel.insert(i);
                                }
                            }
                            app.selected_cam_kfs = next_sel;
                        }
                    }
                    if cam_row_resp.drag_stopped() {
                        app.kf_marquee_start = None;
                        app.kf_marquee_additive = false;
                        app.kf_marquee_base_sel.clear();
                    } else if cam_row_resp.clicked() {
                        app.selected_cam_kfs.clear();
                        app.select_camera();
                    } else if !primary_down && app.kf_marquee_start.is_some() {
                        app.kf_marquee_start = None;
                        app.kf_marquee_additive = false;
                        app.kf_marquee_base_sel.clear();
                    }

                    // Draw & interact with camera keyframe easing icons
                    let kf_len = app.active_scene().camera_keyframes.len();
                    let mut kf_to_delete = None;
                    let mut kf_sort_needed = false;
                    let mut any_kf_drag_active = false;
                    for i in 0..kf_len {
                        let (kf_t, kf_ease) = {
                            let kf = &app.active_scene().camera_keyframes[i];
                            (kf.t, kf.ease)
                        };
                        let kx = time_to_x(kf_t);
                        let ky = cam_y + ROW_H * 0.5;
                        let hit = Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(16.0, 20.0));
                        let resp = ui
                            .interact(
                                hit,
                                ui.make_persistent_id(("cam_kf", i)),
                                Sense::click_and_drag(),
                            )
                            .on_hover_text(format!(
                                "t = {:.2}s · {}",
                                kf_t,
                                easing_label(kf_ease)
                            ));

                        if resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::Grab);
                        }
                        if resp.clicked() {
                            if shift_held {
                                let was_selected = app.selected_cam_kfs.contains(&i);
                                app.toggle_camera_kf(i);
                                if !was_selected {
                                    app.playhead_s = kf_t;
                                    app.camera_override = None;
                                }
                            } else {
                                if !app.selected_cam_kfs.contains(&i) {
                                    app.select_camera_kf(i);
                                } else {
                                    app.select_camera();
                                }
                                app.playhead_s = kf_t;
                                app.camera_override = None;
                            }
                        }
                        if resp.secondary_clicked() {
                            kf_to_delete = Some(i);
                        }
                        if resp.drag_started() {
                            if !app.selected_cam_kfs.contains(&i) {
                                if shift_held {
                                    app.selected_cam_kfs.insert(i);
                                    app.select_camera();
                                } else {
                                    app.select_camera_kf(i);
                                }
                            } else {
                                app.select_camera();
                            }
                            app.kf_drag_undo_snapshot = Some(app.project.clone());
                            app.kf_drag_anchor_t = Some(kf_t);
                            app.kf_drag_initial_ts = app
                                .selected_cam_kfs
                                .iter()
                                .filter_map(|&idx| {
                                    app.active_scene()
                                        .camera_keyframes
                                        .get(idx)
                                        .map(|k| (idx, k.t))
                                })
                                .collect();
                        }
                        if resp.dragged() {
                            any_kf_drag_active = true;
                            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                            if let (Some(pos), Some(anchor_t)) =
                                (resp.interact_pointer_pos(), app.kf_drag_anchor_t)
                            {
                                let raw_dt = x_to_time(pos.x) - anchor_t;
                                let clamped_dt =
                                    clamp_batch_move_dt(&app.kf_drag_initial_ts, raw_dt, dur);
                                let mut anchor_new_t = None;
                                let initial_ts = app.kf_drag_initial_ts.clone();
                                let scene = app.active_scene_mut();
                                for &(idx, init_t) in &initial_ts {
                                    if let Some(kf) = scene.camera_keyframes.get_mut(idx) {
                                        let nt = (init_t + clamped_dt).clamp(0.0, dur);
                                        kf.t = nt;
                                        if idx == i {
                                            anchor_new_t = Some(nt);
                                        }
                                    }
                                }
                                if let Some(nt) = anchor_new_t {
                                    app.playhead_s = nt;
                                    app.camera_override = None;
                                }
                            }
                        }
                        if resp.drag_stopped() {
                            kf_sort_needed = true;
                        }

                        let selected = app.selected_cam_kfs.contains(&i);
                        paint_camera_kf_icon(
                            &painter,
                            Pos2::new(kx, ky),
                            kf_ease,
                            selected,
                            resp.hovered(),
                        );
                    }
                    if let Some(mrect) = active_marquee_rect {
                        painter.rect_filled(
                            mrect,
                            1.0,
                            Color32::from_rgba_unmultiplied(229, 160, 77, 45),
                        );
                        painter.rect_stroke(
                            mrect,
                            1.0,
                            Stroke::new(1.0_f32, theme::ACCENT_AMBER),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if let Some(i) = kf_to_delete {
                        let prev = app.project.clone();
                        app.active_scene_mut().camera_keyframes.remove(i);
                        app.selected_cam_kfs = app
                            .selected_cam_kfs
                            .iter()
                            .filter_map(|&idx| {
                                if idx == i {
                                    None
                                } else if idx > i {
                                    Some(idx - 1)
                                } else {
                                    Some(idx)
                                }
                            })
                            .collect();
                        app.clear_cam_kf_interaction();
                        app.record_snapshot(prev);
                        app.status_msg = "Deleted 1 keyframe(s)".into();
                    } else if kf_sort_needed {
                        let prev_sel = app.selected_cam_kfs.clone();
                        let new_sel = sort_camera_kfs_preserving_selection(
                            &mut app.active_scene_mut().camera_keyframes,
                            &prev_sel,
                        );
                        app.selected_cam_kfs = new_sel;
                        if let Some(prev) = app.kf_drag_undo_snapshot.take() {
                            app.record_snapshot(prev);
                        }
                        app.kf_drag_initial_ts.clear();
                        app.kf_drag_anchor_t = None;
                    } else if !primary_down && !any_kf_drag_active && app.kf_drag_anchor_t.is_some() {
                        app.kf_drag_initial_ts.clear();
                        app.kf_drag_anchor_t = None;
                        app.kf_drag_undo_snapshot = None;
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

fn paint_camera_kf_icon(
    painter: &egui::Painter,
    center: Pos2,
    ease: EasingKind,
    selected: bool,
    hovered: bool,
) {
    let r = if selected {
        7.4
    } else if hovered {
        6.8
    } else {
        6.2
    };
    let fill = if selected {
        theme::ACCENT_AMBER
    } else if hovered {
        Color32::from_rgb(232, 208, 158)
    } else {
        Color32::from_rgb(194, 180, 150)
    };
    let stroke = if selected {
        Stroke::new(1.5_f32, Color32::from_rgb(248, 250, 252))
    } else {
        Stroke::new(1.0_f32, Color32::from_rgb(18, 22, 28))
    };
    let cx = center.x;
    let cy = center.y;

    match ease {
        EasingKind::Linear => {
            let pts = vec![
                Pos2::new(cx, cy - r),
                Pos2::new(cx + r, cy),
                Pos2::new(cx, cy + r),
                Pos2::new(cx - r, cy),
            ];
            painter.add(egui::Shape::convex_polygon(pts, fill, stroke));
        }
        EasingKind::EaseIn => {
            // Left-pointing ease wedge with concave right edge.
            let tip = Pos2::new(cx - r * 1.05, cy);
            let top_r = Pos2::new(cx + r * 0.85, cy - r * 0.92);
            let notch = Pos2::new(cx + r * 0.35, cy);
            let bot_r = Pos2::new(cx + r * 0.85, cy + r * 0.92);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(tip, fill);
            mesh.colored_vertex(top_r, fill);
            mesh.colored_vertex(notch, fill);
            mesh.colored_vertex(bot_r, fill);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            painter.add(egui::Shape::mesh(mesh));
            painter.add(egui::Shape::closed_line(vec![tip, top_r, notch, bot_r], stroke));
        }
        EasingKind::EaseOut => {
            // Right-pointing ease wedge with concave left edge.
            let tip = Pos2::new(cx + r * 1.05, cy);
            let top_l = Pos2::new(cx - r * 0.85, cy - r * 0.92);
            let notch = Pos2::new(cx - r * 0.35, cy);
            let bot_l = Pos2::new(cx - r * 0.85, cy + r * 0.92);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(tip, fill);
            mesh.colored_vertex(notch, fill);
            mesh.colored_vertex(top_l, fill);
            mesh.colored_vertex(bot_l, fill);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 3, 1);
            painter.add(egui::Shape::mesh(mesh));
            painter.add(egui::Shape::closed_line(vec![top_l, tip, bot_l, notch], stroke));
        }
        EasingKind::EaseInOut | EasingKind::CubicBezier(_) => {
            // Easy Ease hourglass built as a mesh so the concave waist has no inner seam.
            let tl = Pos2::new(cx - r * 0.85, cy - r * 0.92);
            let tr = Pos2::new(cx + r * 0.85, cy - r * 0.92);
            let wr = Pos2::new(cx + r * 0.28, cy);
            let br = Pos2::new(cx + r * 0.85, cy + r * 0.92);
            let bl = Pos2::new(cx - r * 0.85, cy + r * 0.92);
            let wl = Pos2::new(cx - r * 0.28, cy);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(tl, fill); // 0
            mesh.colored_vertex(tr, fill); // 1
            mesh.colored_vertex(wr, fill); // 2
            mesh.colored_vertex(br, fill); // 3
            mesh.colored_vertex(bl, fill); // 4
            mesh.colored_vertex(wl, fill); // 5
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 5);
            mesh.add_triangle(5, 2, 3);
            mesh.add_triangle(5, 3, 4);
            painter.add(egui::Shape::mesh(mesh));
            painter.add(egui::Shape::closed_line(vec![tl, tr, wr, br, bl, wl], stroke));
        }
        EasingKind::SmoothFlyTo => {
            painter.circle(center, r * 0.86, fill, stroke);
        }
    }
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
