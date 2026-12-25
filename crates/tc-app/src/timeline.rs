use crate::app::{clamp_batch_move_dt, sort_camera_kfs_preserving_selection, TerraCraftApp};
use crate::panels::easing_label;
use crate::theme::{self, truncate_chars};
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use std::collections::BTreeSet;
use tc_core::project::{EasingKind, LayerKind, OrientationMode};

const HEADER_W: f32 = 368.0;
const TRANSPORT_H: f32 = 30.0;
const COL_VIS_END: f32 = 44.0;
const COL_NAME_END: f32 = 196.0;
const COL_3D_END: f32 = 254.0;
const COL_PARENT_END: f32 = 344.0;
const RULER_H: f32 = 24.0;
const ROW_H: f32 = 26.0;
const SUB_ROW_H: f32 = 22.0;
const HANDLE_W: f32 = 7.0;
const SCROLLBAR_H: f32 = 12.0;

pub const MIN_TIMELINE_ZOOM: f32 = 1.0;
pub const MAX_TIMELINE_ZOOM: f32 = 20.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineView {
    pub duration_s: f64,
    pub zoom: f32,
    pub scroll_s: f64,
    pub track_x0: f32,
    pub track_w: f32,
}

impl TimelineView {
    pub fn new(duration_s: f64, zoom: f32, scroll_s: f64, track_x0: f32, track_w: f32) -> Self {
        let dur = duration_s.max(0.5);
        let z = zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
        let vis = dur / z as f64;
        let max_scroll = (dur - vis).max(0.0);
        Self {
            duration_s: dur,
            zoom: z,
            scroll_s: scroll_s.clamp(0.0, max_scroll),
            track_x0,
            track_w: track_w.max(1.0),
        }
    }

    pub fn visible_duration_s(&self) -> f64 {
        self.duration_s / self.zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM) as f64
    }

    pub fn max_scroll_s(&self) -> f64 {
        (self.duration_s - self.visible_duration_s()).max(0.0)
    }

    pub fn time_to_x(&self, t: f64) -> f32 {
        let vis = self.visible_duration_s().max(1e-6);
        self.track_x0 + (((t - self.scroll_s) / vis) as f32) * self.track_w
    }

    pub fn x_to_time(&self, x: f32) -> f64 {
        let vis = self.visible_duration_s();
        let frac = ((x - self.track_x0) / self.track_w.max(1.0)) as f64;
        (self.scroll_s + frac * vis).clamp(0.0, self.duration_s)
    }

    pub fn zoom_anchored_at(&self, new_zoom: f32, anchor_x: f32) -> (f32, f64) {
        let z = new_zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
        let frac = ((anchor_x - self.track_x0) / self.track_w.max(1.0)).clamp(0.0, 1.0) as f64;
        let anchor_t = self.scroll_s + frac * self.visible_duration_s();
        let new_vis = self.duration_s / z as f64;
        let max_scroll = (self.duration_s - new_vis).max(0.0);
        let new_scroll = (anchor_t - frac * new_vis).clamp(0.0, max_scroll);
        (z, new_scroll)
    }

    /// Zoom anchored at `playhead_s` when visible, or track center when off-screen.
    pub fn zoom_anchored_at_playhead(&self, new_zoom: f32, playhead_s: f64) -> (f32, f64) {
        let anchor_x = if playhead_s >= self.scroll_s
            && playhead_s <= self.scroll_s + self.visible_duration_s()
        {
            self.time_to_x(playhead_s)
        } else {
            self.track_x0 + self.track_w * 0.5
        };
        self.zoom_anchored_at(new_zoom, anchor_x)
    }

    /// Zoom from a `Ctrl + Scroll` delta, anchored at cursor time over tracks or playhead over header.
    pub fn zoom_with_scroll(&self, scroll_y: f32, pointer_x: f32, playhead_s: f64) -> (f32, f64) {
        let target_zoom =
            (self.zoom * ctrl_scroll_zoom_factor(scroll_y)).clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
        if pointer_x >= self.track_x0 {
            self.zoom_anchored_at(target_zoom, pointer_x)
        } else {
            self.zoom_anchored_at_playhead(target_zoom, playhead_s)
        }
    }

    pub fn scroll_by(&self, delta_s: f64) -> f64 {
        (self.scroll_s + delta_s).clamp(0.0, self.max_scroll_s())
    }
}

/// Smooth exponential zoom multiplier for a `Ctrl + Scroll` wheel delta.
pub fn ctrl_scroll_zoom_factor(scroll_y: f32) -> f32 {
    if !scroll_y.is_finite() || scroll_y.abs() <= 0.01 {
        return 1.0;
    }
    1.15_f32.powf((scroll_y / 45.0).clamp(-6.0, 6.0))
}

/// Compute horizontal span `(left, right)` for the centered playback zone without overlapping the right zone.
pub fn compute_transport_center_span(
    track_left: f32,
    track_right: f32,
    center_w: f32,
    right_content_left: f32,
) -> (f32, f32) {
    let mid = (track_left + track_right) * 0.5;
    let ideal_left = mid - center_w * 0.5;
    let min_left = track_left + 8.0;
    let max_left = (right_content_left - 10.0 - center_w).max(min_left);
    let left = ideal_left.clamp(min_left, max_left);
    let right = (left + center_w).min((right_content_left - 6.0).max(left));
    (left, right)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SubRowKind {
    Position,
    Height,
    Animation,
    DrawOn,
    Fade,
}

enum TimelineRow {
    Group(usize),
    Layer {
        idx: usize,
        indented: bool,
        expanded: bool,
    },
    SubRow {
        layer_idx: usize,
        kind: SubRowKind,
        indented: bool,
    },
}

impl TimelineRow {
    fn height(&self) -> f32 {
        match self {
            TimelineRow::SubRow { .. } => SUB_ROW_H,
            TimelineRow::Group(_) | TimelineRow::Layer { .. } => ROW_H,
        }
    }
}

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
            app.timeline_zoom = app.timeline_zoom.clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
            let max_scroll_init = (dur - dur / app.timeline_zoom as f64).max(0.0);
            app.timeline_scroll_s = app.timeline_scroll_s.clamp(0.0, max_scroll_init);

            // Intercept Ctrl+Scroll (zoom) and Shift+Scroll / horizontal scroll anywhere inside
            // timeline_panel BEFORE ScrollArea::vertical() can consume wheel input.
            let panel_inner_rect = ui.max_rect();
            let panel_hit_rect = panel_inner_rect.expand2(Vec2::new(8.0, 6.0));
            let track_span_id = egui::Id::new("timeline_last_track_span");
            let fallback_x0 = panel_inner_rect.left() + HEADER_W;
            let fallback_w =
                (panel_inner_rect.width().max(HEADER_W + 200.0) - HEADER_W - 8.0).max(160.0);
            let (track_x0_hit, track_w_hit) = ctx
                .data(|d| d.get_temp::<(f32, f32)>(track_span_id))
                .unwrap_or((fallback_x0, fallback_w));

            let (panel_hover_pos, ctrl_held, shift_held, raw_scroll, smooth_scroll) =
                ctx.input(|i| {
                    (
                        i.pointer.hover_pos(),
                        i.modifiers.ctrl || i.modifiers.command,
                        i.modifiers.shift,
                        i.raw_scroll_delta,
                        i.smooth_scroll_delta,
                    )
                });
            let pointer_in_panel = panel_hover_pos
                .map(|p| panel_hit_rect.contains(p))
                .unwrap_or(false);

            if pointer_in_panel && ctrl_held {
                let scroll_y = if raw_scroll.y.abs() > 0.01 {
                    raw_scroll.y
                } else if smooth_scroll.y.abs() > 0.01 {
                    smooth_scroll.y
                } else {
                    0.0
                };
                if scroll_y.abs() > 0.01 {
                    let hover_x = panel_hover_pos.map(|p| p.x).unwrap_or(track_x0_hit - 1.0);
                    let view = TimelineView::new(
                        dur,
                        app.timeline_zoom,
                        app.timeline_scroll_s,
                        track_x0_hit,
                        track_w_hit,
                    );
                    let (new_z, new_s) = view.zoom_with_scroll(scroll_y, hover_x, app.playhead_s);
                    app.timeline_zoom = new_z;
                    app.timeline_scroll_s = new_s;
                    ctx.input_mut(|i| {
                        i.raw_scroll_delta = Vec2::ZERO;
                        i.smooth_scroll_delta = Vec2::ZERO;
                    });
                }
            } else if pointer_in_panel && app.timeline_zoom > 1.001 {
                // egui remaps Shift+MouseWheel delta.y into delta.x; keep raw_scroll.y as fallback.
                let scroll_x = if smooth_scroll.x.abs() > 0.01 {
                    smooth_scroll.x
                } else if raw_scroll.x.abs() > 0.01 {
                    raw_scroll.x
                } else if shift_held && raw_scroll.y.abs() > 0.01 {
                    raw_scroll.y
                } else {
                    0.0
                };
                if scroll_x.abs() > 0.01 {
                    let view = TimelineView::new(
                        dur,
                        app.timeline_zoom,
                        app.timeline_scroll_s,
                        track_x0_hit,
                        track_w_hit,
                    );
                    let dt_s = -(scroll_x as f64 / track_w_hit as f64)
                        * view.visible_duration_s()
                        * 1.6;
                    app.timeline_scroll_s = view.scroll_by(dt_s);
                    ctx.input_mut(|i| {
                        i.smooth_scroll_delta.x = 0.0;
                        i.raw_scroll_delta.x = 0.0;
                    });
                }
            }

            // Top transport bar: 3 aligned zones (Left = Layer Group | Center = Playback | Right = Zoom)
            let bar_w = ui.available_width().max(HEADER_W + 200.0);
            let (bar_rect, _) =
                ui.allocate_exact_size(Vec2::new(bar_w, TRANSPORT_H), Sense::hover());
            let divider_x = bar_rect.left() + HEADER_W;
            let bar_painter = ui.painter_at(bar_rect);
            bar_painter.rect_filled(
                bar_rect,
                0.0,
                Color32::from_rgb(24, 28, 35),
            );
            // Vertical divider aligned with the header / 0s track border below
            bar_painter.line_segment(
                [
                    Pos2::new(divider_x, bar_rect.top()),
                    Pos2::new(divider_x, bar_rect.bottom()),
                ],
                Stroke::new(1.0_f32, Color32::from_rgb(55, 60, 70)),
            );
            bar_painter.line_segment(
                [
                    Pos2::new(bar_rect.left(), bar_rect.bottom() - 0.5),
                    Pos2::new(bar_rect.right(), bar_rect.bottom() - 0.5),
                ],
                Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
            );

            // Zone 1 (Left, aligned to HEADER_W): Layers count + "+ Group"
            let left_zone_rect = Rect::from_min_max(
                Pos2::new(bar_rect.left() + 6.0, bar_rect.top() + 2.0),
                Pos2::new(divider_x - 8.0, bar_rect.bottom() - 2.0),
            );
            let layer_count_hdr = app.active_scene().layers.len();
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(left_zone_rect),
                |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.spacing_mut().button_padding = Vec2::new(7.0, 2.0);
                        ui.label(
                            egui::RichText::new(format!("Layers ({layer_count_hdr})"))
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .button("+ Group")
                                .on_hover_text(
                                    "Create a collapsible layer group (assigns selected layer if any)",
                                )
                                .clicked()
                            {
                                app.create_layer_group();
                            }
                        });
                    });
                },
            );

            // Zone 3 (Right, above time tracks): Zoom controls only
            let right_zone_rect = Rect::from_min_max(
                Pos2::new(divider_x + 8.0, bar_rect.top() + 2.0),
                Pos2::new(bar_rect.right() - 2.0, bar_rect.bottom() - 2.0),
            );
            let right_zone_out = ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(right_zone_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.spacing_mut().button_padding = Vec2::new(5.5, 2.0);
                    ui.spacing_mut().slider_width = 72.0;

                    if ui
                        .small_button("Fit")
                        .on_hover_text("Reset timeline zoom to 100% (show full duration)")
                        .clicked()
                    {
                        app.timeline_zoom = 1.0;
                        app.timeline_scroll_s = 0.0;
                    }
                    let apply_playhead_zoom = |app: &mut TerraCraftApp, new_z: f32| {
                        let tmp = TimelineView::new(
                            dur,
                            app.timeline_zoom,
                            app.timeline_scroll_s,
                            0.0,
                            100.0,
                        );
                        let (z, s) = tmp.zoom_anchored_at_playhead(new_z, app.playhead_s);
                        app.timeline_zoom = z;
                        app.timeline_scroll_s = s;
                    };
                    if ui
                        .small_button("+")
                        .on_hover_text("Zoom timeline in (Ctrl+Scroll)")
                        .clicked()
                    {
                        let target = (app.timeline_zoom * 1.25)
                            .clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
                        apply_playhead_zoom(app, target);
                    }
                    let mut z_edit = app.timeline_zoom;
                    if ui
                        .add(
                            egui::Slider::new(&mut z_edit, MIN_TIMELINE_ZOOM..=MAX_TIMELINE_ZOOM)
                                .logarithmic(true)
                                .show_value(false),
                        )
                        .on_hover_text("Timeline horizontal zoom (Ctrl+Scroll)")
                        .changed()
                    {
                        apply_playhead_zoom(app, z_edit);
                    }
                    ui.add_sized(
                        [36.0, 18.0],
                        egui::Label::new(
                            egui::RichText::new(format!("{:.0}%", app.timeline_zoom * 100.0))
                                .small()
                                .monospace()
                                .color(theme::TEXT_PRIMARY),
                        ),
                    );
                    if ui
                        .small_button("-")
                        .on_hover_text("Zoom timeline out (Ctrl+Scroll)")
                        .clicked()
                    {
                        let target = (app.timeline_zoom / 1.25)
                            .clamp(MIN_TIMELINE_ZOOM, MAX_TIMELINE_ZOOM);
                        apply_playhead_zoom(app, target);
                    }
                    ui.label(
                        egui::RichText::new("Zoom")
                            .small()
                            .color(theme::TEXT_MUTED),
                    );

                    ui.min_rect().left()
                },
            );
            let right_content_left = right_zone_out
                .inner
                .clamp(divider_x + 120.0, bar_rect.right());

            // Zone 2 (Center, horizontally centered in the track area, clamped away from Zone 3)
            let center_w_id = egui::Id::new("timeline_transport_center_w");
            let est_center_w = ctx
                .data(|d| d.get_temp::<f32>(center_w_id))
                .unwrap_or(236.0)
                .clamp(120.0, 340.0);
            let (center_left, _center_right) = compute_transport_center_span(
                divider_x,
                bar_rect.right(),
                est_center_w,
                right_content_left,
            );
            let center_max_right = (right_content_left - 6.0).max(center_left + 40.0);
            let center_rect = Rect::from_min_max(
                Pos2::new(center_left, bar_rect.top() + 2.0),
                Pos2::new(center_max_right, bar_rect.bottom() - 2.0),
            );
            let center_out = ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(center_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    ui.spacing_mut().button_padding = Vec2::new(8.0, 2.0);
                    let play_label = if app.playing { "Pause" } else { "Play" };
                    if ui
                        .add_sized([52.0, 21.0], egui::Button::new(play_label))
                        .clicked()
                    {
                        app.playing = !app.playing;
                        if app.playing {
                            app.last_tick = std::time::Instant::now();
                            app.camera_override = None;
                            let base_dir = app.project_asset_base_dir().map(std::path::PathBuf::from);
                            app.audio.play_from(
                                &app.project.audio_tracks,
                                app.playhead_s,
                                base_dir.as_deref(),
                            );
                        } else {
                            app.audio.stop();
                        }
                    }

                    // Compact Auto-KF toggle with solid red recording dot when active (no glow/pulse)
                    let auto_active = app.auto_keyframe;
                    let (auto_rect, auto_resp) =
                        ui.allocate_exact_size(Vec2::new(66.0, 21.0), Sense::click());
                    let auto_resp = auto_resp.on_hover_text(
                        "Auto-Keyframe: automatically record camera and layer keyframes at playhead",
                    );
                    if auto_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if auto_resp.clicked() {
                        app.auto_keyframe = !app.auto_keyframe;
                        if !app.auto_keyframe {
                            app.auto_kf_camera_dirty = false;
                        }
                        app.status_msg = if app.auto_keyframe {
                            "Auto-Keyframe enabled".into()
                        } else {
                            "Auto-Keyframe disabled".into()
                        };
                    }
                    let auto_bg = if auto_active {
                        Color32::from_rgb(56, 26, 28)
                    } else if auto_resp.hovered() {
                        Color32::from_rgb(36, 43, 55)
                    } else {
                        theme::SURFACE_INPUT
                    };
                    let auto_border = if auto_active {
                        Color32::from_rgb(208, 72, 72)
                    } else if auto_resp.hovered() {
                        theme::BORDER_HOVER
                    } else {
                        theme::BORDER_SUBTLE
                    };
                    let auto_painter = ui.painter_at(auto_rect);
                    auto_painter.rect_filled(auto_rect, 4.0, auto_bg);
                    auto_painter.rect_stroke(
                        auto_rect,
                        4.0,
                        Stroke::new(1.0_f32, auto_border),
                        egui::StrokeKind::Inside,
                    );
                    let dot_col = if auto_active {
                        Color32::from_rgb(228, 72, 72)
                    } else {
                        Color32::from_rgb(106, 116, 132)
                    };
                    auto_painter.circle_filled(
                        Pos2::new(auto_rect.left() + 10.0, auto_rect.center().y),
                        3.5,
                        dot_col,
                    );
                    auto_painter.text(
                        Pos2::new(auto_rect.left() + 18.0, auto_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Auto-KF",
                        egui::FontId::proportional(11.0),
                        if auto_active {
                            Color32::from_rgb(245, 224, 224)
                        } else {
                            theme::TEXT_MUTED
                        },
                    );

                    ui.label(
                        egui::RichText::new(format!("{:.2}s /", app.playhead_s))
                            .monospace()
                            .small(),
                    );
                    let mut scene_dur = app.active_scene().duration_s;
                    if ui
                        .add(
                            egui::DragValue::new(&mut scene_dur)
                                .speed(0.25)
                                .range(0.5..=900.0)
                                .fixed_decimals(1)
                                .suffix("s"),
                        )
                        .on_hover_text("Scene duration (drag or click to edit)")
                        .changed()
                    {
                        app.active_scene_mut().duration_s = scene_dur;
                        app.playhead_s = app.playhead_s.clamp(0.0, scene_dur);
                    }
                    ui.min_rect().width()
                },
            );
            ctx.data_mut(|d| d.insert_temp(center_w_id, center_out.inner));

            ui.add_space(2.0);

            let dur = app.active_scene().duration_s.max(0.5);
            let show_h_scroll = app.timeline_zoom > 1.001;
            let reserve_sb_h = if show_h_scroll { SCROLLBAR_H + 4.0 } else { 0.0 };

            // Build visible display row order: groups (with expanded members indented), then ungrouped layers.
            // Each expanded layer inserts its Transform & Timing sub-rows directly underneath.
            let display_rows: Vec<(TimelineRow, f32)> = {
                let scene = app.active_scene();
                let mut rows: Vec<(TimelineRow, f32)> =
                    Vec::with_capacity(scene.groups.len() + scene.layers.len() * 2);
                let mut cur_y = 0.0_f32;
                let push_layer = |rows: &mut Vec<(TimelineRow, f32)>,
                                  cur_y: &mut f32,
                                  li: usize,
                                  indented: bool| {
                    let layer = &scene.layers[li];
                    let expanded = app.expanded_layers.contains(&layer.id);
                    let row = TimelineRow::Layer {
                        idx: li,
                        indented,
                        expanded,
                    };
                    let h = row.height();
                    rows.push((row, *cur_y));
                    *cur_y += h;
                    if expanded {
                        let kinds: &[SubRowKind] = if layer.anchor().is_some() {
                            &[SubRowKind::Position, SubRowKind::Height, SubRowKind::Animation]
                        } else {
                            &[SubRowKind::DrawOn, SubRowKind::Fade]
                        };
                        for &kind in kinds {
                            let srow = TimelineRow::SubRow {
                                layer_idx: li,
                                kind,
                                indented,
                            };
                            let sh = srow.height();
                            rows.push((srow, *cur_y));
                            *cur_y += sh;
                        }
                    }
                };
                for (gi, group) in scene.groups.iter().enumerate() {
                    let grow = TimelineRow::Group(gi);
                    let gh = grow.height();
                    rows.push((grow, cur_y));
                    cur_y += gh;
                    if !group.collapsed {
                        for (li, layer) in scene.layers.iter().enumerate() {
                            if layer.group_id.as_deref() == Some(group.id.as_str()) {
                                push_layer(&mut rows, &mut cur_y, li, true);
                            }
                        }
                    }
                }
                for (li, layer) in scene.layers.iter().enumerate() {
                    let has_valid_group = layer
                        .group_id
                        .as_deref()
                        .map(|gid| scene.groups.iter().any(|g| g.id == gid))
                        .unwrap_or(false);
                    if !has_valid_group {
                        push_layer(&mut rows, &mut cur_y, li, false);
                    }
                }
                rows
            };

            let middle_rows_h: f32 = display_rows
                .last()
                .map(|(r, y)| y + r.height())
                .unwrap_or(0.0);

            let scroll_max_h = (ui.available_height() - reserve_sb_h).max(80.0);
            let mut sb_track_x0 = 0.0_f32;
            let mut sb_track_w = 160.0_f32;

            egui::ScrollArea::vertical()
                .max_height(scroll_max_h)
                .auto_shrink([false, false])
                .enable_scrolling(!(pointer_in_panel && ctrl_held))
                .show(ui, |ui| {
                    let total_w = ui.available_width().max(HEADER_W + 200.0);
                    let track_w = (total_w - HEADER_W - 8.0).max(160.0);
                    let layer_count = app.active_scene().layers.len();
                    let group_count = app.active_scene().groups.len();
                    let audio_count = app.project.audio_tracks.len();
                    let show_subtitles_row = !app.project.subtitles.is_empty()
                        || app.selected_subtitle_idx.is_some();
                    let effective_middle_h = if layer_count == 0 && group_count == 0 {
                        ROW_H
                    } else {
                        middle_rows_h
                    };
                    let total_h = RULER_H
                        + ROW_H
                        + effective_middle_h
                        + (audio_count + usize::from(show_subtitles_row)) as f32 * ROW_H
                        + 6.0;

                    let (area_rect, _) =
                        ui.allocate_exact_size(Vec2::new(total_w, total_h), Sense::hover());
                    let track_x0 = area_rect.left() + HEADER_W;
                    sb_track_x0 = track_x0;
                    sb_track_w = track_w;
                    ctx.data_mut(|d| d.insert_temp(track_span_id, (track_x0, track_w)));

                    let view = TimelineView::new(
                        dur,
                        app.timeline_zoom,
                        app.timeline_scroll_s,
                        track_x0,
                        track_w,
                    );
                    app.timeline_zoom = view.zoom;
                    app.timeline_scroll_s = view.scroll_s;
                    let time_to_x = |t: f64| view.time_to_x(t);
                    let x_to_time = |x: f32| view.x_to_time(x);
                    let vis_dur = view.visible_duration_s();

                    let painter = ui.painter_at(area_rect);
                    let lane_clip = Rect::from_min_max(
                        Pos2::new(track_x0, area_rect.top()),
                        Pos2::new(track_x0 + track_w, area_rect.bottom()),
                    );
                    let lane_painter = ui.painter_at(lane_clip);

                    // Backgrounds
                    painter.rect_filled(area_rect, 0.0, Color32::from_rgb(24, 26, 30));
                    let header_bg = Rect::from_min_max(
                        area_rect.min,
                        Pos2::new(track_x0, area_rect.bottom()),
                    );
                    painter.rect_filled(header_bg, 0.0, Color32::from_rgb(30, 33, 38));
                    painter.line_segment(
                        [
                            Pos2::new(track_x0, area_rect.top()),
                            Pos2::new(track_x0, area_rect.bottom()),
                        ],
                        Stroke::new(1.0_f32, Color32::from_rgb(55, 60, 70)),
                    );

                    // Time Ruler & AE Column Header Bar (Vis | Layer Name | 3D | Parent & Link | Time Ruler)
                    let header_top_rect = Rect::from_min_size(
                        area_rect.min,
                        Vec2::new(HEADER_W, RULER_H),
                    );
                    painter.rect_filled(header_top_rect, 0.0, Color32::from_rgb(34, 37, 44));
                    painter.line_segment(
                        [
                            Pos2::new(area_rect.left(), area_rect.top() + RULER_H),
                            Pos2::new(area_rect.right(), area_rect.top() + RULER_H),
                        ],
                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                    );
                    let col_lbl_col = Color32::from_rgb(170, 178, 192);
                    let col_lbl_font = egui::FontId::proportional(11.0);
                    let hdr_mid_y = area_rect.top() + RULER_H * 0.5;
                    painter.text(
                        Pos2::new(area_rect.left() + COL_VIS_END * 0.5, hdr_mid_y),
                        egui::Align2::CENTER_CENTER,
                        "Vis",
                        col_lbl_font.clone(),
                        col_lbl_col,
                    );
                    painter.text(
                        Pos2::new(area_rect.left() + COL_VIS_END + 6.0, hdr_mid_y),
                        egui::Align2::LEFT_CENTER,
                        "Layer Name",
                        col_lbl_font.clone(),
                        col_lbl_col,
                    );
                    painter.text(
                        Pos2::new(area_rect.left() + (COL_NAME_END + COL_3D_END) * 0.5, hdr_mid_y),
                        egui::Align2::CENTER_CENTER,
                        "3D · MB",
                        col_lbl_font.clone(),
                        col_lbl_col,
                    );
                    painter.text(
                        Pos2::new(area_rect.left() + COL_3D_END + 4.0, hdr_mid_y),
                        egui::Align2::LEFT_CENTER,
                        "Parent & Link",
                        col_lbl_font,
                        col_lbl_col,
                    );
                    for col_x in [COL_VIS_END, COL_NAME_END, COL_3D_END, COL_PARENT_END] {
                        let cx = area_rect.left() + col_x;
                        painter.line_segment(
                            [Pos2::new(cx, area_rect.top() + 3.0), Pos2::new(cx, area_rect.top() + RULER_H - 3.0)],
                            Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 70)),
                        );
                    }

                    let ruler_rect = Rect::from_min_size(
                        Pos2::new(track_x0, area_rect.top()),
                        Vec2::new(track_w, RULER_H),
                    );
                    painter.rect_filled(ruler_rect, 0.0, Color32::from_rgb(34, 37, 44));

                    let tick_step = choose_tick_step(vis_dur, track_w);
                    let first_tick = (view.scroll_s / tick_step).floor() * tick_step;
                    let last_tick = (view.scroll_s + vis_dur).min(dur) + tick_step * 0.5;
                    let mut tick_t = first_tick.max(0.0);
                    while tick_t <= last_tick && tick_t <= dur + 0.001 {
                        let tx = time_to_x(tick_t);
                        lane_painter.line_segment(
                            [
                                Pos2::new(tx, ruler_rect.top() + 10.0),
                                Pos2::new(tx, ruler_rect.bottom()),
                            ],
                            Stroke::new(1.0_f32, Color32::from_rgb(100, 108, 122)),
                        );
                        lane_painter.text(
                            Pos2::new(tx + 3.0, ruler_rect.top() + 3.0),
                            egui::Align2::LEFT_TOP,
                            format_tick(tick_t, tick_step),
                            egui::FontId::monospace(10.0),
                            Color32::from_rgb(190, 198, 212),
                        );
                        lane_painter.line_segment(
                            [
                                Pos2::new(tx, ruler_rect.bottom()),
                                Pos2::new(tx, area_rect.bottom()),
                            ],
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
                    painter.line_segment(
                        [
                            Pos2::new(area_rect.left(), cam_y + ROW_H),
                            Pos2::new(area_rect.right(), cam_y + ROW_H),
                        ],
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
                    // Inline Camera keyframe controls (right-aligned inside header, before 0s divider)
                    let cam_btns_rect = Rect::from_min_max(
                        Pos2::new(cam_hdr_rect.left() + 72.0, cam_hdr_rect.top() + 2.0),
                        Pos2::new(cam_hdr_rect.right() - 8.0, cam_hdr_rect.bottom() - 2.0),
                    );
                    let has_cam_kfs = !app.active_scene().camera_keyframes.is_empty();
                    let has_sel_cam_kfs = !app.selected_cam_kfs.is_empty();
                    let cam_btns_out = ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(cam_btns_rect)
                            .layout(egui::Layout::right_to_left(egui::Align::Center)),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 3.0;
                            ui.spacing_mut().button_padding = Vec2::new(5.5, 1.5);
                            if ui
                                .add_enabled(
                                    has_sel_cam_kfs,
                                    egui::Button::new(egui::RichText::new("Del").small()),
                                )
                                .on_hover_text("Delete Selected Keyframes (Delete)")
                                .clicked()
                            {
                                app.delete_selected_camera_kfs();
                            }
                            if ui
                                .add_enabled(
                                    has_cam_kfs,
                                    egui::Button::new(egui::RichText::new("All").small()),
                                )
                                .on_hover_text("Select All Camera Keyframes (Ctrl+A)")
                                .clicked()
                            {
                                app.select_all_camera_kfs();
                            }
                            if ui
                                .add(egui::Button::new(egui::RichText::new("+ KF").small()))
                                .on_hover_text("Add Camera Keyframe (K)")
                                .clicked()
                            {
                                app.add_camera_keyframe();
                            }
                            ui.min_rect().left()
                        },
                    );
                    let cam_hdr_click_rect = Rect::from_min_max(
                        cam_hdr_rect.min,
                        Pos2::new(
                            (cam_btns_out.inner - 4.0).max(cam_hdr_rect.left() + 64.0),
                            cam_hdr_rect.max.y,
                        ),
                    );
                    let cam_hdr_resp = ui
                        .interact(
                            cam_hdr_click_rect,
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
                    let cam_row_resp = ui.interact(
                        cam_row_rect,
                        ui.make_persistent_id("cam_kf_lane_bg"),
                        Sense::click_and_drag(),
                    );
                    let (shift_held, primary_down, press_origin, hover_pos) = ctx.input(|i| {
                        (
                            i.modifiers.shift,
                            i.pointer.primary_down(),
                            i.pointer.press_origin(),
                            i.pointer.hover_pos(),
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
                            let x_min = start
                                .x
                                .min(cur.x)
                                .clamp(cam_row_rect.left(), cam_row_rect.right());
                            let x_max = start
                                .x
                                .max(cur.x)
                                .clamp(cam_row_rect.left(), cam_row_rect.right());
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
                        let (kf_t, kf_ease, kf_proj) = {
                            let kf = &app.active_scene().camera_keyframes[i];
                            (kf.t, kf.ease, kf.projection)
                        };
                        let proj_tag = match kf_proj {
                            Some(tc_core::project::ProjectionMode::Globe) => " · Globe",
                            Some(tc_core::project::ProjectionMode::Mercator) => " · Flat",
                            None => "",
                        };
                        let kx = time_to_x(kf_t);
                        let is_dragging_this =
                            app.kf_drag_anchor_t.is_some() && app.selected_cam_kfs.contains(&i);
                        if !is_dragging_this
                            && (kx < lane_clip.left() - 10.0 || kx > lane_clip.right() + 10.0)
                        {
                            continue;
                        }
                        let ky = cam_y + ROW_H * 0.5;
                        let hit = Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(16.0, 20.0))
                            .intersect(lane_clip);
                        let resp = ui
                            .interact(
                                hit,
                                ui.make_persistent_id(("cam_kf", i)),
                                Sense::click_and_drag(),
                            )
                            .on_hover_text(format!(
                                "t = {:.2}s · {}{}",
                                kf_t,
                                easing_label(kf_ease),
                                proj_tag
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
                            &lane_painter,
                            Pos2::new(kx, ky),
                            kf_ease,
                            selected,
                            resp.hovered(),
                        );
                    }
                    if let Some(mrect) = active_marquee_rect {
                        lane_painter.rect_filled(
                            mrect,
                            1.0,
                            Color32::from_rgba_unmultiplied(229, 160, 77, 45),
                        );
                        lane_painter.rect_stroke(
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
                    } else if !primary_down && !any_kf_drag_active && app.kf_drag_anchor_t.is_some()
                    {
                        app.kf_drag_initial_ts.clear();
                        app.kf_drag_anchor_t = None;
                        app.kf_drag_undo_snapshot = None;
                    }

                    // --- GROUP, LAYER & SUB-ROW TRACKS ---
                    let layers_y0 = cam_y + ROW_H;
                    let mut group_to_delete: Option<String> = None;
                    let mut layer_to_delete: Option<usize> = None;
                    let mut group_toggle_vis: Option<usize> = None;
                    let mut group_toggle_lock: Option<usize> = None;
                    let mut layer_toggle_vis: Option<usize> = None;
                    let mut layer_toggle_lock: Option<usize> = None;
                    let mut layer_toggle_expand: Option<String> = None;
                    let mut layer_toggle_3d: Option<usize> = None;
                    let mut layer_toggle_mb: Option<usize> = None;
                    let mut layer_parent_change: Option<(usize, Option<String>)> = None;
                    let mut layer_add_kf: Option<usize> = None;
                    let mut layer_toggle_draw_on: Option<(usize, bool)> = None;
                    let mut drop_indicator_y: Option<f32> = None;
                    let mut drop_action: Option<(usize, usize, Option<Option<String>>)> = None;

                    if layer_count == 0 && group_count == 0 {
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
                        let dragging_from = app.timeline_drag_layer_idx;
                        let mut best_drop: Option<(f32, f32, usize, Option<Option<String>>)> = None;
                        // Tuple: (abs_dist_y, indicator_y, insert_before_idx, new_group_id_opt)

                        for (row, rel_y) in &display_rows {
                            let ry = layers_y0 + *rel_y;
                            let rh = row.height();
                            let hdr_rect = Rect::from_min_size(
                                Pos2::new(area_rect.left(), ry),
                                Vec2::new(HEADER_W, rh),
                            );
                            match *row {
                                TimelineRow::Group(gi) => {
                                    let (gid, gname, gvis, glock, gcol, member_span, member_count) = {
                                        let scene = app.active_scene();
                                        let g = &scene.groups[gi];
                                        let mut min_in = f64::INFINITY;
                                        let mut max_out = f64::NEG_INFINITY;
                                        let mut cnt = 0usize;
                                        for l in &scene.layers {
                                            if l.group_id.as_deref() == Some(g.id.as_str()) {
                                                min_in = min_in.min(l.in_s);
                                                max_out = max_out.max(l.out_s);
                                                cnt += 1;
                                            }
                                        }
                                        let span = if cnt > 0 {
                                            Some((min_in, max_out))
                                        } else {
                                            None
                                        };
                                        (
                                            g.id.clone(),
                                            g.name.clone(),
                                            g.visible,
                                            g.locked,
                                            g.collapsed,
                                            span,
                                            cnt,
                                        )
                                    };

                                    painter.rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(area_rect.left(), ry),
                                            Vec2::new(total_w, ROW_H),
                                        ),
                                        0.0,
                                        Color32::from_rgb(35, 39, 48),
                                    );
                                    painter.line_segment(
                                        [
                                            Pos2::new(area_rect.left(), ry + ROW_H),
                                            Pos2::new(area_rect.right(), ry + ROW_H),
                                        ],
                                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                                    );

                                    // Eye icon (aligned inside Vis column)
                                    let vis_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.left() + 14.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let vis_resp = ui
                                        .interact(
                                            vis_rect,
                                            ui.make_persistent_id(("grp_vis", &gid)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if gvis {
                                            "Hide group"
                                        } else {
                                            "Show group"
                                        });
                                    if vis_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_eye_icon(&painter, vis_rect.center(), gvis, vis_resp.hovered());
                                    if vis_resp.clicked() {
                                        group_toggle_vis = Some(gi);
                                    }

                                    // Lock icon (aligned inside Vis column)
                                    let lock_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.left() + 32.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let lock_resp = ui
                                        .interact(
                                            lock_rect,
                                            ui.make_persistent_id(("grp_lock", &gid)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if glock {
                                            "Unlock group"
                                        } else {
                                            "Lock group"
                                        });
                                    if lock_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_lock_icon(
                                        &painter,
                                        lock_rect.center(),
                                        glock,
                                        lock_resp.hovered(),
                                    );
                                    if lock_resp.clicked() {
                                        group_toggle_lock = Some(gi);
                                    }

                                    // Collapse triangle (aligned inside Layer Name column)
                                    let tri_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.left() + COL_VIS_END + 10.0, hdr_rect.center().y),
                                        Vec2::new(16.0, 18.0),
                                    );
                                    let tri_resp = ui
                                        .interact(
                                            tri_rect,
                                            ui.make_persistent_id(("grp_col", &gid)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if gcol {
                                            "Expand group"
                                        } else {
                                            "Collapse group"
                                        });
                                    if tri_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_collapse_triangle(
                                        &painter,
                                        tri_rect.center(),
                                        gcol,
                                        if tri_resp.hovered() {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::TEXT_MUTED
                                        },
                                    );
                                    if tri_resp.clicked() {
                                        app.active_scene_mut().groups[gi].collapsed = !gcol;
                                    }

                                    // Ungroup / Delete button
                                    let del_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.right() - 12.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let del_resp = ui
                                        .interact(
                                            del_rect,
                                            ui.make_persistent_id(("grp_del", &gid)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(
                                            "Remove group (keeps member layers ungrouped)",
                                        );
                                    painter.rect_filled(
                                        del_rect,
                                        2.0,
                                        if del_resp.hovered() {
                                            Color32::from_rgb(76, 82, 96)
                                        } else {
                                            Color32::from_rgb(44, 48, 58)
                                        },
                                    );
                                    painter.text(
                                        del_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "X",
                                        egui::FontId::monospace(10.5),
                                        theme::TEXT_PRIMARY,
                                    );
                                    if del_resp.clicked() {
                                        group_to_delete = Some(gid.clone());
                                    }

                                    // Group name (clicking also toggles collapse)
                                    let name_rect = Rect::from_min_max(
                                        Pos2::new(tri_rect.right() + 2.0, hdr_rect.top()),
                                        Pos2::new(del_rect.left() - 6.0, hdr_rect.bottom()),
                                    );
                                    let name_resp = ui
                                        .interact(
                                            name_rect,
                                            ui.make_persistent_id(("grp_name", &gid)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(format!(
                                            "{gname} ({member_count} layer(s))\nClick to {}",
                                            if gcol { "expand" } else { "collapse" }
                                        ));
                                    if name_resp.clicked() {
                                        app.active_scene_mut().groups[gi].collapsed = !gcol;
                                    }
                                    painter.text(
                                        Pos2::new(name_rect.left(), name_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        truncate_chars(&format!("{gname} ({member_count})"), 28),
                                        egui::FontId::proportional(12.0),
                                        if gvis {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::TEXT_MUTED
                                        },
                                    );

                                    // Subtle group span bracket inside track lane
                                    if let Some((min_in, max_out)) = member_span {
                                        let gx0 = time_to_x(min_in);
                                        let gx1 = time_to_x(max_out).max(gx0 + 6.0);
                                        let span_rect = Rect::from_min_max(
                                            Pos2::new(gx0, ry + 8.0),
                                            Pos2::new(gx1, ry + ROW_H - 8.0),
                                        );
                                        lane_painter.rect_filled(
                                            span_rect,
                                            2.0,
                                            if gvis {
                                                Color32::from_rgba_unmultiplied(154, 165, 181, 60)
                                            } else {
                                                Color32::from_rgba_unmultiplied(90, 96, 108, 35)
                                            },
                                        );
                                    }

                                    // Drag target: dropping onto a group header assigns the dragged layer into this group
                                    if let (Some(from_i), Some(hp)) = (dragging_from, hover_pos) {
                                        if hp.y >= ry && hp.y <= ry + ROW_H {
                                            let dist = (hp.y - (ry + ROW_H)).abs();
                                            let insert_idx = app
                                                .active_scene()
                                                .layers
                                                .iter()
                                                .position(|l| {
                                                    l.group_id.as_deref() == Some(gid.as_str())
                                                })
                                                .unwrap_or(from_i);
                                            if best_drop
                                                .as_ref()
                                                .map(|(bd, _, _, _)| dist < *bd)
                                                .unwrap_or(true)
                                            {
                                                best_drop = Some((
                                                    dist,
                                                    ry + ROW_H,
                                                    insert_idx,
                                                    Some(Some(gid.clone())),
                                                ));
                                            }
                                        }
                                    }
                                }
                                TimelineRow::Layer {
                                    idx: i,
                                    indented,
                                    expanded,
                                } => {
                                    let is_sel = app.selected_layer_idx == Some(i);
                                    let is_being_dragged = dragging_from == Some(i);
                                    if is_sel {
                                        painter.rect_filled(
                                            Rect::from_min_size(
                                                Pos2::new(area_rect.left(), ry),
                                                Vec2::new(total_w, ROW_H),
                                            ),
                                            0.0,
                                            theme::accent_amber_soft(),
                                        );
                                    } else if is_being_dragged {
                                        painter.rect_filled(
                                            Rect::from_min_size(
                                                Pos2::new(area_rect.left(), ry),
                                                Vec2::new(total_w, ROW_H),
                                            ),
                                            0.0,
                                            Color32::from_rgba_unmultiplied(229, 160, 77, 18),
                                        );
                                    }
                                    painter.line_segment(
                                        [
                                            Pos2::new(area_rect.left(), ry + ROW_H),
                                            Pos2::new(area_rect.right(), ry + ROW_H),
                                        ],
                                        Stroke::new(1.0_f32, Color32::from_rgb(42, 46, 54)),
                                    );
                                    for col_x in [COL_VIS_END, COL_NAME_END, COL_3D_END, COL_PARENT_END] {
                                        let cx = area_rect.left() + col_x;
                                        painter.line_segment(
                                            [Pos2::new(cx, ry), Pos2::new(cx, ry + ROW_H)],
                                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 10)),
                                        );
                                    }

                                    let (
                                        layer_id,
                                        name,
                                        in_s,
                                        out_s,
                                        eff_visible,
                                        eff_locked,
                                        own_visible,
                                        own_locked,
                                        bar_color,
                                        draw_on,
                                        parent_name,
                                        group_id_copy,
                                        has_anchor,
                                        is_3d,
                                        is_mb,
                                        cur_parent_id,
                                        parent_options,
                                    ) = {
                                        let scene = app.active_scene();
                                        let l = &scene.layers[i];
                                        let (col, d_on) = match &l.kind {
                                            LayerKind::Polygon { draw_on_s, .. } => {
                                                (Color32::from_rgb(205, 86, 98), *draw_on_s)
                                            }
                                            LayerKind::Route { draw_on_s, .. } => {
                                                (Color32::from_rgb(205, 168, 56), *draw_on_s)
                                            }
                                            LayerKind::Pin { .. } => {
                                                (Color32::from_rgb(76, 158, 202), None)
                                            }
                                            LayerKind::Text { .. } => {
                                                (Color32::from_rgb(84, 174, 148), None)
                                            }
                                            LayerKind::Image { .. } => {
                                                (Color32::from_rgb(138, 118, 206), None)
                                            }
                                            LayerKind::Callout { .. } => {
                                                (Color32::from_rgb(198, 152, 74), None)
                                            }
                                            LayerKind::Overlay2D { .. } => {
                                                (Color32::from_rgb(122, 108, 178), None)
                                            }
                                        };
                                        let p_name = l.parent_id.as_deref().and_then(|pid| {
                                            scene
                                                .layers
                                                .iter()
                                                .find(|cand| cand.id == pid)
                                                .map(|cand| cand.name.clone())
                                        });
                                        let anc = l.anchor();
                                        let parents: Vec<(String, String)> = if anc.is_some() {
                                            scene
                                                .layers
                                                .iter()
                                                .filter(|cand| {
                                                    cand.anchor().is_some()
                                                        && !scene.would_create_parent_cycle(
                                                            &l.id, &cand.id,
                                                        )
                                                })
                                                .map(|cand| (cand.id.clone(), cand.name.clone()))
                                                .collect()
                                        } else {
                                            Vec::new()
                                        };
                                        (
                                            l.id.clone(),
                                            l.name.clone(),
                                            l.in_s,
                                            l.out_s,
                                            scene.is_layer_effectively_visible(l),
                                            scene.is_layer_effectively_locked(l),
                                            l.visible,
                                            l.locked,
                                            col,
                                            d_on,
                                            p_name,
                                            l.group_id.clone(),
                                            anc.is_some(),
                                            anc.map(|a| a.orientation == OrientationMode::Standing3D)
                                                .unwrap_or(false),
                                            l.motion_blur,
                                            l.parent_id.clone(),
                                            parents,
                                        )
                                    };

                                    if indented {
                                        painter.line_segment(
                                            [
                                                Pos2::new(hdr_rect.left() + COL_VIS_END + 4.0, ry),
                                                Pos2::new(
                                                    hdr_rect.left() + COL_VIS_END + 4.0,
                                                    ry + ROW_H,
                                                ),
                                            ],
                                            Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                                        );
                                    }

                                    // Vector Eye icon (aligned inside Vis column)
                                    let vis_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.left() + 14.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let vis_resp = ui
                                        .interact(
                                            vis_rect,
                                            ui.make_persistent_id(("layer_vis", &layer_id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if own_visible {
                                            "Hide layer"
                                        } else {
                                            "Show layer"
                                        });
                                    if vis_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_eye_icon(
                                        &painter,
                                        vis_rect.center(),
                                        eff_visible,
                                        vis_resp.hovered(),
                                    );
                                    if vis_resp.clicked() {
                                        layer_toggle_vis = Some(i);
                                    }

                                    // Vector Lock icon (aligned inside Vis column)
                                    let lock_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.left() + 32.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let lock_resp = ui
                                        .interact(
                                            lock_rect,
                                            ui.make_persistent_id(("layer_lock", &layer_id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if own_locked {
                                            "Unlock layer"
                                        } else {
                                            "Lock layer"
                                        });
                                    if lock_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_lock_icon(
                                        &painter,
                                        lock_rect.center(),
                                        eff_locked,
                                        lock_resp.hovered(),
                                    );
                                    if lock_resp.clicked() {
                                        layer_toggle_lock = Some(i);
                                    }

                                    // Twirl-down chevron (> / v) inside Layer Name column
                                    let indent_px = if indented { 10.0 } else { 0.0 };
                                    let chev_rect = Rect::from_center_size(
                                        Pos2::new(
                                            hdr_rect.left() + COL_VIS_END + 10.0 + indent_px,
                                            hdr_rect.center().y,
                                        ),
                                        Vec2::new(16.0, 18.0),
                                    );
                                    let chev_resp = ui
                                        .interact(
                                            chev_rect,
                                            ui.make_persistent_id(("layer_expand", &layer_id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if expanded {
                                            "Collapse transform & timing properties"
                                        } else {
                                            "Expand transform & timing properties"
                                        });
                                    if chev_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    paint_collapse_triangle(
                                        &painter,
                                        chev_rect.center(),
                                        !expanded,
                                        if chev_resp.hovered() || expanded {
                                            theme::TEXT_PRIMARY
                                        } else {
                                            theme::TEXT_MUTED
                                        },
                                    );
                                    if chev_resp.clicked() {
                                        layer_toggle_expand = Some(layer_id.clone());
                                    }

                                    // Layer name (click to select, drag vertically to reorder)
                                    let name_rect = Rect::from_min_max(
                                        Pos2::new(chev_rect.right() + 2.0, hdr_rect.top()),
                                        Pos2::new(hdr_rect.left() + COL_NAME_END - 4.0, hdr_rect.bottom()),
                                    );
                                    let mut tooltip = name.clone();
                                    if let Some(ref pn) = parent_name {
                                        tooltip.push_str(&format!("\nParent -> {pn}"));
                                    }
                                    if eff_locked {
                                        tooltip.push_str("\n(Locked)");
                                    } else {
                                        tooltip.push_str("\nDrag vertically to reorder");
                                    }
                                    let name_resp = ui
                                        .interact(
                                            name_rect,
                                            ui.make_persistent_id(("layer_hdr", &layer_id)),
                                            Sense::click_and_drag(),
                                        )
                                        .on_hover_text(tooltip);
                                    if name_resp.hovered() && !eff_locked {
                                        ctx.set_cursor_icon(egui::CursorIcon::Grab);
                                    }
                                    if name_resp.clicked() {
                                        app.select_layer(i);
                                    }
                                    if name_resp.drag_started() && !eff_locked {
                                        app.select_layer(i);
                                        app.timeline_drag_layer_idx = Some(i);
                                    }
                                    if is_being_dragged {
                                        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                                    }

                                    let max_name_chars = if indented { 15 } else { 17 };
                                    let label_col = if eff_visible {
                                        Color32::from_rgb(220, 226, 236)
                                    } else {
                                        Color32::from_rgb(115, 122, 134)
                                    };
                                    painter.text(
                                        Pos2::new(name_rect.left(), name_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        truncate_chars(&name, max_name_chars),
                                        egui::FontId::proportional(12.0),
                                        label_col,
                                    );

                                    // 3D · MB switch column
                                    let sw_mid_x =
                                        hdr_rect.left() + (COL_NAME_END + COL_3D_END) * 0.5;
                                    let d3_rect = Rect::from_center_size(
                                        Pos2::new(sw_mid_x - 13.5, hdr_rect.center().y),
                                        Vec2::new(23.0, 18.0),
                                    );
                                    if has_anchor {
                                        let d3_resp = ui
                                            .interact(
                                                d3_rect,
                                                ui.make_persistent_id(("layer_3d", &layer_id)),
                                                Sense::click(),
                                            )
                                            .on_hover_text(if is_3d {
                                                "Standing 3D (click for Flat on Map)"
                                            } else {
                                                "Flat/Billboard (click for Standing 3D)"
                                            });
                                        if d3_resp.hovered() && !eff_locked {
                                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        let bg = if is_3d {
                                            theme::ACCENT_AMBER
                                        } else if d3_resp.hovered() && !eff_locked {
                                            Color32::from_rgb(56, 64, 78)
                                        } else {
                                            Color32::from_rgb(38, 44, 54)
                                        };
                                        let fg = if is_3d {
                                            theme::ACCENT_DARK_TEXT
                                        } else if eff_locked {
                                            Color32::from_rgb(90, 96, 108)
                                        } else {
                                            theme::TEXT_MUTED
                                        };
                                        painter.rect_filled(d3_rect, 2.0, bg);
                                        painter.text(
                                            d3_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "3D",
                                            egui::FontId::monospace(10.0),
                                            fg,
                                        );
                                        if !eff_locked && d3_resp.clicked() {
                                            layer_toggle_3d = Some(i);
                                        }
                                    } else {
                                        painter.text(
                                            d3_rect.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "-",
                                            egui::FontId::monospace(11.0),
                                            Color32::from_rgb(80, 88, 100),
                                        );
                                    }

                                    let mb_rect = Rect::from_center_size(
                                        Pos2::new(sw_mid_x + 13.5, hdr_rect.center().y),
                                        Vec2::new(23.0, 18.0),
                                    );
                                    let mb_resp = ui
                                        .interact(
                                            mb_rect,
                                            ui.make_persistent_id(("layer_mb", &layer_id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text(if is_mb {
                                            "Motion Blur ON during MP4 export (click to disable)"
                                        } else {
                                            "Motion Blur OFF (click to enable for MP4 export)"
                                        });
                                    if mb_resp.hovered() && !eff_locked {
                                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                                    }
                                    let mb_bg = if is_mb {
                                        theme::ACCENT_AMBER
                                    } else if mb_resp.hovered() && !eff_locked {
                                        Color32::from_rgb(56, 64, 78)
                                    } else {
                                        Color32::from_rgb(38, 44, 54)
                                    };
                                    let mb_fg = if is_mb {
                                        theme::ACCENT_DARK_TEXT
                                    } else if eff_locked {
                                        Color32::from_rgb(90, 96, 108)
                                    } else {
                                        theme::TEXT_MUTED
                                    };
                                    painter.rect_filled(mb_rect, 2.0, mb_bg);
                                    painter.text(
                                        mb_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "MB",
                                        egui::FontId::monospace(9.5),
                                        mb_fg,
                                    );
                                    if !eff_locked && mb_resp.clicked() {
                                        layer_toggle_mb = Some(i);
                                    }

                                    // Parent & Link column (compact ComboBox for anchored layers)
                                    let parent_cell = Rect::from_min_max(
                                        Pos2::new(
                                            hdr_rect.left() + COL_3D_END + 4.0,
                                            hdr_rect.top() + 3.0,
                                        ),
                                        Pos2::new(
                                            hdr_rect.left() + COL_PARENT_END - 4.0,
                                            hdr_rect.bottom() - 3.0,
                                        ),
                                    );
                                    if has_anchor {
                                        let current_parent_label = match cur_parent_id.as_deref() {
                                            None => "None",
                                            Some(id) => parent_options
                                                .iter()
                                                .find(|(pid, _)| pid == id)
                                                .map(|(_, pname)| pname.as_str())
                                                .unwrap_or("Missing"),
                                        };
                                        let combo_w = parent_cell.width().max(40.0);
                                        ui.scope_builder(
                                            egui::UiBuilder::new().max_rect(parent_cell),
                                            |ui| {
                                                ui.add_enabled_ui(!eff_locked, |ui| {
                                                    ui.spacing_mut().button_padding =
                                                        Vec2::new(4.0, 1.0);
                                                    egui::ComboBox::from_id_salt((
                                                        "tl_parent_combo",
                                                        &layer_id,
                                                    ))
                                                    .selected_text(
                                                        egui::RichText::new(truncate_chars(
                                                            current_parent_label,
                                                            9,
                                                        ))
                                                        .small(),
                                                    )
                                                    .width(combo_w)
                                                    .show_ui(ui, |ui| {
                                                        if ui
                                                            .selectable_label(
                                                                cur_parent_id.is_none(),
                                                                "None",
                                                            )
                                                            .clicked()
                                                            && cur_parent_id.is_some()
                                                        {
                                                            layer_parent_change = Some((i, None));
                                                        }
                                                        for (pid, pname) in &parent_options {
                                                            let selected = cur_parent_id
                                                                .as_deref()
                                                                == Some(pid.as_str());
                                                            if ui
                                                                .selectable_label(selected, pname)
                                                                .clicked()
                                                                && !selected
                                                            {
                                                                layer_parent_change =
                                                                    Some((i, Some(pid.clone())));
                                                            }
                                                        }
                                                    });
                                                });
                                            },
                                        );
                                    } else {
                                        painter.text(
                                            parent_cell.center(),
                                            egui::Align2::CENTER_CENTER,
                                            "-",
                                            egui::FontId::monospace(11.0),
                                            Color32::from_rgb(80, 88, 100),
                                        );
                                    }

                                    // Delete button (far right of header)
                                    let del_rect = Rect::from_center_size(
                                        Pos2::new(hdr_rect.right() - 12.0, hdr_rect.center().y),
                                        Vec2::new(18.0, 18.0),
                                    );
                                    let del_resp = ui
                                        .interact(
                                            del_rect,
                                            ui.make_persistent_id(("layer_del", &layer_id)),
                                            Sense::click(),
                                        )
                                        .on_hover_text("Delete layer");
                                    painter.rect_filled(
                                        del_rect,
                                        2.0,
                                        if !eff_locked && del_resp.hovered() {
                                            Color32::from_rgb(72, 78, 92)
                                        } else {
                                            Color32::from_rgb(40, 44, 52)
                                        },
                                    );
                                    painter.text(
                                        del_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "X",
                                        egui::FontId::monospace(10.5),
                                        if !eff_locked {
                                            Color32::from_rgb(220, 226, 236)
                                        } else {
                                            Color32::from_rgb(90, 96, 108)
                                        },
                                    );
                                    if !eff_locked && del_resp.clicked() {
                                        layer_to_delete = Some(i);
                                    }

                                    // Reorder drop target calculation (top half = before i, bottom half = after i)
                                    if let (Some(_from_i), Some(hp)) = (dragging_from, hover_pos) {
                                        if hp.y >= ry && hp.y <= ry + ROW_H {
                                            let mid_y = ry + ROW_H * 0.5;
                                            let (ind_y, ins_idx) = if hp.y < mid_y {
                                                (ry, i)
                                            } else {
                                                (ry + ROW_H, i + 1)
                                            };
                                            let dist = (hp.y - ind_y).abs();
                                            if best_drop
                                                .as_ref()
                                                .map(|(bd, _, _, _)| dist < *bd)
                                                .unwrap_or(true)
                                            {
                                                best_drop = Some((
                                                    dist,
                                                    ind_y,
                                                    ins_idx,
                                                    Some(group_id_copy.clone()),
                                                ));
                                            }
                                        }
                                    }

                                    // Clip bar [in_s .. out_s]
                                    let x0 = time_to_x(in_s);
                                    let x1 = time_to_x(out_s).max(x0 + 16.0);
                                    let raw_bar_rect = Rect::from_min_max(
                                        Pos2::new(x0, ry + 4.0),
                                        Pos2::new(x1, ry + ROW_H - 4.0),
                                    );
                                    let draw_col = if eff_visible {
                                        bar_color
                                    } else {
                                        Color32::from_rgb(70, 74, 82)
                                    };
                                    lane_painter.rect_filled(raw_bar_rect, 3.0, draw_col);

                                    if let Some((ds, de)) = draw_on {
                                        let dx0 = time_to_x(ds).max(x0);
                                        let dx1 = time_to_x(de).min(x1);
                                        if dx1 > dx0 + 2.0 {
                                            lane_painter.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(dx0, raw_bar_rect.bottom() - 4.0),
                                                    Pos2::new(dx1, raw_bar_rect.bottom()),
                                                ),
                                                0.0,
                                                Color32::from_rgba_unmultiplied(255, 255, 255, 165),
                                            );
                                        }
                                    }

                                    if is_sel {
                                        lane_painter.rect_stroke(
                                            raw_bar_rect,
                                            3.0,
                                            Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                                            egui::StrokeKind::Inside,
                                        );
                                    }
                                    lane_painter.text(
                                        Pos2::new(raw_bar_rect.left() + 8.0, raw_bar_rect.center().y),
                                        egui::Align2::LEFT_CENTER,
                                        format!("{:.1}s - {:.1}s", in_s, out_s),
                                        egui::FontId::monospace(10.0),
                                        Color32::from_rgb(20, 22, 26),
                                    );

                                    // Interactive trim handles clipped to visible lane
                                    let bar_visible = raw_bar_rect.intersect(lane_clip);
                                    if bar_visible.width() > 1.0 && !eff_locked {
                                        let left_handle = Rect::from_min_max(
                                            raw_bar_rect.min,
                                            Pos2::new(raw_bar_rect.left() + HANDLE_W, raw_bar_rect.bottom()),
                                        )
                                        .intersect(lane_clip);
                                        let right_handle = Rect::from_min_max(
                                            Pos2::new(raw_bar_rect.right() - HANDLE_W, raw_bar_rect.top()),
                                            raw_bar_rect.max,
                                        )
                                        .intersect(lane_clip);
                                        let mid_rect = Rect::from_min_max(
                                            Pos2::new(raw_bar_rect.left() + HANDLE_W, raw_bar_rect.top()),
                                            Pos2::new(
                                                (raw_bar_rect.right() - HANDLE_W)
                                                    .max(raw_bar_rect.left() + HANDLE_W),
                                                raw_bar_rect.bottom(),
                                            ),
                                        )
                                        .intersect(lane_clip);

                                        if left_handle.width() > 1.0 {
                                            let l_resp = ui.interact(
                                                left_handle,
                                                ui.make_persistent_id(("layer_in", i)),
                                                Sense::click_and_drag(),
                                            );
                                            if l_resp.hovered() {
                                                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                            }
                                            if l_resp.dragged() {
                                                let dt = (l_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                                let l = &mut app.active_scene_mut().layers[i];
                                                l.in_s = (l.in_s + dt).clamp(0.0, (l.out_s - 0.1).max(0.0));
                                                app.select_layer(i);
                                            }
                                        }
                                        if right_handle.width() > 1.0 {
                                            let r_resp = ui.interact(
                                                right_handle,
                                                ui.make_persistent_id(("layer_out", i)),
                                                Sense::click_and_drag(),
                                            );
                                            if r_resp.hovered() {
                                                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                            }
                                            if r_resp.dragged() {
                                                let dt = (r_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                                let l = &mut app.active_scene_mut().layers[i];
                                                l.out_s = (l.out_s + dt).clamp((l.in_s + 0.1).min(dur), dur);
                                                app.select_layer(i);
                                            }
                                        }
                                        if mid_rect.width() > 1.0 {
                                            let m_resp = ui.interact(
                                                mid_rect,
                                                ui.make_persistent_id(("layer_move", i)),
                                                Sense::click_and_drag(),
                                            );
                                            if m_resp.clicked() {
                                                app.select_layer(i);
                                            }
                                            if m_resp.dragged() {
                                                let dt = (m_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                                let l = &mut app.active_scene_mut().layers[i];
                                                let len_s = (l.out_s - l.in_s).max(0.1);
                                                let new_in = (l.in_s + dt).clamp(0.0, (dur - len_s).max(0.0));
                                                l.in_s = new_in;
                                                l.out_s = (new_in + len_s).min(dur);
                                                app.select_layer(i);
                                            }
                                        }
                                    } else if bar_visible.width() > 1.0 {
                                        let m_resp = ui.interact(
                                            bar_visible,
                                            ui.make_persistent_id(("layer_move_locked", i)),
                                            Sense::click(),
                                        );
                                        if m_resp.clicked() {
                                            app.select_layer(i);
                                        }
                                    }

                                    // Draw & drag layer keyframe diamonds (cyan) on main bar when collapsed
                                    if !expanded {
                                        draw_layer_kf_diamonds(
                                            app,
                                            ui,
                                            &lane_painter,
                                            lane_clip,
                                            i,
                                            ry + ROW_H * 0.5,
                                            eff_locked,
                                            &time_to_x,
                                            &x_to_time,
                                        );
                                    }
                                }
                                TimelineRow::SubRow {
                                    layer_idx: i,
                                    kind,
                                    indented,
                                } => {
                                    let (layer_id, eff_locked, in_s, out_s) = {
                                        let scene = app.active_scene();
                                        let l = &scene.layers[i];
                                        (
                                            l.id.clone(),
                                            scene.is_layer_effectively_locked(l),
                                            l.in_s,
                                            l.out_s,
                                        )
                                    };
                                    // Darker indented background for sub-row header & lane
                                    painter.rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(area_rect.left(), ry),
                                            Vec2::new(HEADER_W, SUB_ROW_H),
                                        ),
                                        0.0,
                                        Color32::from_rgb(21, 24, 30),
                                    );
                                    painter.rect_filled(
                                        Rect::from_min_size(
                                            Pos2::new(track_x0, ry),
                                            Vec2::new(track_w, SUB_ROW_H),
                                        ),
                                        0.0,
                                        Color32::from_rgb(19, 21, 25),
                                    );
                                    painter.line_segment(
                                        [
                                            Pos2::new(area_rect.left(), ry + SUB_ROW_H),
                                            Pos2::new(area_rect.right(), ry + SUB_ROW_H),
                                        ],
                                        Stroke::new(1.0_f32, Color32::from_rgb(33, 37, 45)),
                                    );
                                    // Indent vertical guide line
                                    let guide_x = area_rect.left()
                                        + COL_VIS_END
                                        + if indented { 14.0 } else { 8.0 };
                                    painter.line_segment(
                                        [
                                            Pos2::new(guide_x, ry),
                                            Pos2::new(guide_x, ry + SUB_ROW_H),
                                        ],
                                        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                                    );

                                    let sub_hdr = Rect::from_min_max(
                                        Pos2::new(guide_x + 8.0, ry + 1.0),
                                        Pos2::new(area_rect.left() + HEADER_W - 6.0, ry + SUB_ROW_H - 1.0),
                                    );
                                    ui.scope_builder(
                                        egui::UiBuilder::new().max_rect(sub_hdr),
                                        |ui| {
                                            ui.horizontal_centered(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                ui.spacing_mut().button_padding = Vec2::new(4.0, 1.0);
                                                let lbl = match kind {
                                                    SubRowKind::Position => "Position",
                                                    SubRowKind::Height => "Height",
                                                    SubRowKind::Animation => "Animation",
                                                    SubRowKind::DrawOn => "Draw-On",
                                                    SubRowKind::Fade => "Fade",
                                                };
                                                ui.add_sized(
                                                    [56.0, SUB_ROW_H - 4.0],
                                                    egui::Label::new(
                                                        egui::RichText::new(lbl)
                                                            .small()
                                                            .color(theme::TEXT_MUTED),
                                                    )
                                                    .truncate(),
                                                );
                                                ui.add_enabled_ui(!eff_locked, |ui| {
                                                    match kind {
                                                        SubRowKind::Position => {
                                                            if let Some(anchor) = app
                                                                .active_scene_mut()
                                                                .layers
                                                                .get_mut(i)
                                                                .and_then(|l| l.anchor_mut())
                                                            {
                                                                ui.add(
                                                                    egui::DragValue::new(&mut anchor.lon)
                                                                        .speed(0.05)
                                                                        .prefix("Lon ")
                                                                        .fixed_decimals(2),
                                                                );
                                                                ui.add(
                                                                    egui::DragValue::new(&mut anchor.lat)
                                                                        .speed(0.05)
                                                                        .prefix("Lat ")
                                                                        .fixed_decimals(2),
                                                                );
                                                            }
                                                            if ui
                                                                .small_button("+ KF")
                                                                .on_hover_text(
                                                                    "Add position/height/scale keyframe at playhead (K)",
                                                                )
                                                                .clicked()
                                                            {
                                                                layer_add_kf = Some(i);
                                                            }
                                                        }
                                                        SubRowKind::Height => {
                                                            if let Some(anchor) = app
                                                                .active_scene_mut()
                                                                .layers
                                                                .get_mut(i)
                                                                .and_then(|l| l.anchor_mut())
                                                            {
                                                                ui.add(
                                                                    egui::DragValue::new(&mut anchor.height)
                                                                        .speed(1.0)
                                                                        .fixed_decimals(1),
                                                                );
                                                            }
                                                        }
                                                        SubRowKind::Animation => {
                                                            if let Some(l) = app
                                                                .active_scene_mut()
                                                                .layers
                                                                .get_mut(i)
                                                            {
                                                                ui.add(
                                                                    egui::DragValue::new(&mut l.fade_in_s)
                                                                        .speed(0.05)
                                                                        .range(0.0..=10.0)
                                                                        .prefix("In ")
                                                                        .suffix("s")
                                                                        .fixed_decimals(2),
                                                                )
                                                                .on_hover_text("Fade In duration (seconds)");
                                                                ui.add(
                                                                    egui::DragValue::new(&mut l.fade_out_s)
                                                                        .speed(0.05)
                                                                        .range(0.0..=10.0)
                                                                        .prefix("Out ")
                                                                        .suffix("s")
                                                                        .fixed_decimals(2),
                                                                )
                                                                .on_hover_text("Fade Out duration (seconds)");
                                                                ui.add(
                                                                    egui::DragValue::new(&mut l.pop_in_s)
                                                                        .speed(0.05)
                                                                        .range(0.0..=3.0)
                                                                        .prefix("Pop ")
                                                                        .suffix("s")
                                                                        .fixed_decimals(2),
                                                                )
                                                                .on_hover_text("Pop-In overshoot duration (seconds)");
                                                            }
                                                        }
                                                        SubRowKind::DrawOn => {
                                                            if let Some(l) = app
                                                                .active_scene_mut()
                                                                .layers
                                                                .get_mut(i)
                                                            {
                                                                let draw_slot = match &mut l.kind {
                                                                    LayerKind::Polygon { draw_on_s, .. }
                                                                    | LayerKind::Route { draw_on_s, .. } => {
                                                                        Some(draw_on_s)
                                                                    }
                                                                    _ => None,
                                                                };
                                                                if let Some(draw_on_s) = draw_slot {
                                                                    let mut enabled = draw_on_s.is_some();
                                                                    if ui
                                                                        .checkbox(&mut enabled, "")
                                                                        .on_hover_text("Enable Draw-On animation")
                                                                        .changed()
                                                                    {
                                                                        layer_toggle_draw_on =
                                                                            Some((i, enabled));
                                                                    }
                                                                    if let Some((ds, de)) = draw_on_s {
                                                                        ui.add(
                                                                            egui::DragValue::new(ds)
                                                                                .speed(0.1)
                                                                                .range(0.0..=dur)
                                                                                .prefix("In ")
                                                                                .suffix("s")
                                                                                .fixed_decimals(1),
                                                                        );
                                                                        ui.add(
                                                                            egui::DragValue::new(de)
                                                                                .speed(0.1)
                                                                                .range(0.0..=dur)
                                                                                .prefix("Out ")
                                                                                .suffix("s")
                                                                                .fixed_decimals(1),
                                                                        );
                                                                    } else {
                                                                        ui.label(
                                                                            egui::RichText::new("Off")
                                                                                .small()
                                                                                .color(Color32::from_rgb(96, 104, 118)),
                                                                        );
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        SubRowKind::Fade => {
                                                            if let Some(l) = app
                                                                .active_scene_mut()
                                                                .layers
                                                                .get_mut(i)
                                                            {
                                                                ui.add(
                                                                    egui::DragValue::new(&mut l.fade_in_s)
                                                                        .speed(0.05)
                                                                        .range(0.0..=10.0)
                                                                        .prefix("In ")
                                                                        .suffix("s")
                                                                        .fixed_decimals(2),
                                                                )
                                                                .on_hover_text("Fade In duration (seconds)");
                                                                ui.add(
                                                                    egui::DragValue::new(&mut l.fade_out_s)
                                                                        .speed(0.05)
                                                                        .range(0.0..=10.0)
                                                                        .prefix("Out ")
                                                                        .suffix("s")
                                                                        .fixed_decimals(2),
                                                                )
                                                                .on_hover_text("Fade Out duration (seconds)");
                                                            }
                                                        }
                                                    }
                                                });
                                            });
                                        },
                                    );

                                    // Track lane visuals for sub-rows
                                    match kind {
                                        SubRowKind::Position => {
                                            // Subtle guide bar matching clip extent
                                            let sx0 = time_to_x(in_s);
                                            let sx1 = time_to_x(out_s).max(sx0 + 8.0);
                                            lane_painter.rect_filled(
                                                Rect::from_min_max(
                                                    Pos2::new(sx0, ry + 7.0),
                                                    Pos2::new(sx1, ry + SUB_ROW_H - 7.0),
                                                ),
                                                2.0,
                                                Color32::from_rgba_unmultiplied(95, 225, 255, 22),
                                            );
                                            // Layer keyframe diamonds render along Position sub-row lane when expanded
                                            draw_layer_kf_diamonds(
                                                app,
                                                ui,
                                                &lane_painter,
                                                lane_clip,
                                                i,
                                                ry + SUB_ROW_H * 0.5,
                                                eff_locked,
                                                &time_to_x,
                                                &x_to_time,
                                            );
                                        }
                                        SubRowKind::DrawOn => {
                                            let d_on = match &app.active_scene().layers[i].kind {
                                                LayerKind::Polygon { draw_on_s, .. }
                                                | LayerKind::Route { draw_on_s, .. } => *draw_on_s,
                                                _ => None,
                                            };
                                            if let Some((ds, de)) = d_on {
                                                let dx0 = time_to_x(ds);
                                                let dx1 = time_to_x(de).max(dx0 + 4.0);
                                                lane_painter.rect_filled(
                                                    Rect::from_min_max(
                                                        Pos2::new(dx0, ry + 7.0),
                                                        Pos2::new(dx1, ry + SUB_ROW_H - 7.0),
                                                    ),
                                                    2.0,
                                                    Color32::from_rgba_unmultiplied(229, 160, 77, 140),
                                                );
                                            }
                                        }
                                        _ => {}
                                    }
                                    let _ = layer_id;
                                }
                            }
                        }

                        if let Some(from_i) = dragging_from {
                            if let Some((_, ind_y, ins_idx, new_gid)) = best_drop {
                                drop_indicator_y = Some(ind_y);
                                if !primary_down {
                                    drop_action = Some((from_i, ins_idx, new_gid));
                                }
                            } else if !primary_down {
                                app.timeline_drag_layer_idx = None;
                            }
                        }
                    }

                    // Draw amber reorder insertion indicator bar
                    if let Some(iy) = drop_indicator_y {
                        painter.line_segment(
                            [Pos2::new(area_rect.left() + 4.0, iy), Pos2::new(area_rect.right(), iy)],
                            Stroke::new(2.0_f32, theme::ACCENT_AMBER),
                        );
                        painter.circle_filled(
                            Pos2::new(area_rect.left() + 8.0, iy),
                            3.5,
                            theme::ACCENT_AMBER,
                        );
                    }

                    // Apply deferred group/layer mutations (each records 1 undo snapshot)
                    if let Some(lid) = layer_toggle_expand {
                        app.toggle_layer_expanded(&lid);
                    } else if let Some(i) = layer_toggle_3d {
                        app.toggle_layer_3d_switch(i);
                    } else if let Some(i) = layer_toggle_mb {
                        app.toggle_layer_motion_blur(i);
                    } else if let Some((i, new_pid)) = layer_parent_change {
                        let prev = app.project.clone();
                        if let Some(l) = app.active_scene_mut().layers.get_mut(i) {
                            l.parent_id = new_pid;
                        }
                        app.record_snapshot(prev);
                    } else if let Some(i) = layer_add_kf {
                        app.select_layer(i);
                        app.add_layer_keyframe();
                    } else if let Some((i, enabled)) = layer_toggle_draw_on {
                        let prev = app.project.clone();
                        if let Some(l) = app.active_scene_mut().layers.get_mut(i) {
                            let default_span = (l.in_s, (l.in_s + 2.5).min(l.out_s.max(l.in_s + 0.2)));
                            match &mut l.kind {
                                LayerKind::Polygon { draw_on_s, .. }
                                | LayerKind::Route { draw_on_s, .. } => {
                                    *draw_on_s = if enabled { Some(default_span) } else { None };
                                }
                                _ => {}
                            }
                        }
                        app.record_snapshot(prev);
                    } else if let Some(gi) = group_toggle_vis {
                        let prev = app.project.clone();
                        if let Some(g) = app.active_scene_mut().groups.get_mut(gi) {
                            g.visible = !g.visible;
                        }
                        app.record_snapshot(prev);
                    } else if let Some(gi) = group_toggle_lock {
                        let prev = app.project.clone();
                        if let Some(g) = app.active_scene_mut().groups.get_mut(gi) {
                            g.locked = !g.locked;
                        }
                        app.record_snapshot(prev);
                    } else if let Some(i) = layer_toggle_vis {
                        let prev = app.project.clone();
                        if let Some(l) = app.active_scene_mut().layers.get_mut(i) {
                            l.visible = !l.visible;
                        }
                        app.record_snapshot(prev);
                    } else if let Some(i) = layer_toggle_lock {
                        let prev = app.project.clone();
                        if let Some(l) = app.active_scene_mut().layers.get_mut(i) {
                            l.locked = !l.locked;
                        }
                        app.record_snapshot(prev);
                    } else if let Some(gid) = group_to_delete {
                        app.delete_layer_group(&gid);
                    } else if let Some(i) = layer_to_delete {
                        let prev = app.project.clone();
                        let removed_id = app.active_scene_mut().layers.remove(i).id;
                        app.expanded_layers.remove(&removed_id);
                        app.selected_layer_idx = None;
                        app.record_snapshot(prev);
                    } else if let Some((from_i, ins_idx, new_gid)) = drop_action {
                        app.timeline_drag_layer_idx = None;
                        app.move_layer(from_i, ins_idx, new_gid);
                    }

                    // --- AUDIO TRACK ROWS ---
                    let audio_y0 = layers_y0 + effective_middle_h;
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
                            [
                                Pos2::new(area_rect.left(), ry + ROW_H),
                                Pos2::new(area_rect.right(), ry + ROW_H),
                            ],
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
                            truncate_chars(&format!("Audio: {name}"), 36),
                            egui::FontId::proportional(11.5),
                            if is_audio_sel {
                                theme::ACCENT_AMBER
                            } else {
                                Color32::from_rgb(138, 212, 168)
                            },
                        );
                        let ax0 = time_to_x(start_s);
                        let ax1 = time_to_x(dur).max(ax0 + 24.0);
                        let audio_bar = Rect::from_min_max(
                            Pos2::new(ax0, ry + 5.0),
                            Pos2::new(ax1, ry + ROW_H - 5.0),
                        );
                        lane_painter.rect_filled(audio_bar, 3.0, Color32::from_rgb(56, 128, 92));
                        if is_audio_sel {
                            lane_painter.rect_stroke(
                                audio_bar,
                                3.0,
                                Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                                egui::StrokeKind::Inside,
                            );
                        }
                        let audio_visible = audio_bar.intersect(lane_clip);
                        if audio_visible.width() > 1.0 {
                            let a_resp = ui.interact(
                                audio_visible,
                                ui.make_persistent_id(("audio_move", a)),
                                Sense::click_and_drag(),
                            );
                            if a_resp.clicked() {
                                app.select_audio(a);
                            }
                            if a_resp.dragged() {
                                let dt = (a_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                let t = &mut app.project.audio_tracks[a];
                                t.start_s = (t.start_s + dt).clamp(0.0, dur);
                                app.select_audio(a);
                            }
                        }
                    }

                    // Vertical Playhead line across all tracks (clipped to track lane)
                    if show_subtitles_row {
                        let ry = audio_y0 + audio_count as f32 * ROW_H;
                        let scene_start_s = app.active_scene_start_s();
                        let max_t = app.project.total_duration_s().max(dur);
                        let subs_enabled = app.project.subtitle_style.enabled;
                        let sub_selected = app.selected_subtitle_idx.is_some();
                        let sub_count = app.project.subtitles.len();

                        if sub_selected {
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
                            [
                                Pos2::new(area_rect.left(), ry + ROW_H),
                                Pos2::new(area_rect.right(), ry + ROW_H),
                            ],
                            Stroke::new(1.0_f32, Color32::from_rgb(42, 46, 54)),
                        );

                        // Eye toggle for global subtitle visibility
                        let sub_vis_rect = Rect::from_center_size(
                            Pos2::new(area_rect.left() + 14.0, ry + ROW_H * 0.5),
                            Vec2::new(18.0, 18.0),
                        );
                        let sub_vis_resp = ui
                            .interact(
                                sub_vis_rect,
                                ui.make_persistent_id("subtitles_vis_toggle"),
                                Sense::click(),
                            )
                            .on_hover_text(if subs_enabled {
                                "Hide subtitles"
                            } else {
                                "Show subtitles"
                            });
                        if sub_vis_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        paint_eye_icon(
                            &painter,
                            sub_vis_rect.center(),
                            subs_enabled,
                            sub_vis_resp.hovered(),
                        );
                        if sub_vis_resp.clicked() {
                            let prev = app.project.clone();
                            app.project.subtitle_style.enabled = !subs_enabled;
                            app.record_snapshot(prev);
                        }

                        let sub_hdr_rect = Rect::from_min_max(
                            Pos2::new(area_rect.left() + COL_VIS_END, ry),
                            Pos2::new(area_rect.left() + HEADER_W - 6.0, ry + ROW_H),
                        );
                        let sub_hdr_resp = ui
                            .interact(
                                sub_hdr_rect,
                                ui.make_persistent_id("subtitles_row_header"),
                                Sense::click(),
                            )
                            .on_hover_text("Click to inspect Subtitle cues & style");
                        if sub_hdr_resp.hovered() {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if sub_hdr_resp.clicked() && sub_count > 0 {
                            let target = app
                                .selected_subtitle_idx
                                .filter(|&i| i < sub_count)
                                .unwrap_or(0);
                            app.select_subtitle(target);
                        }
                        let hdr_label = if sub_count > 0 {
                            format!("Subtitles ({sub_count})")
                        } else {
                            "Subtitles".into()
                        };
                        painter.text(
                            Pos2::new(sub_hdr_rect.left() + 6.0, ry + ROW_H * 0.5),
                            egui::Align2::LEFT_CENTER,
                            hdr_label,
                            egui::FontId::proportional(11.5),
                            if sub_selected {
                                theme::ACCENT_AMBER
                            } else if subs_enabled {
                                Color32::from_rgb(154, 198, 224)
                            } else {
                                Color32::from_rgb(115, 122, 134)
                            },
                        );

                        let mut any_sub_drag_active = false;
                        let mut sub_drag_stopped = false;
                        for ci in 0..sub_count {
                            let (cue_id, c_start, c_end, c_text) = {
                                let c = &app.project.subtitles[ci];
                                (c.id.clone(), c.start_s, c.end_s, c.text.clone())
                            };
                            let local_start = c_start - scene_start_s;
                            let local_end = c_end - scene_start_s;
                            if local_end < 0.0 || local_start > dur {
                                continue;
                            }
                            let x0 = time_to_x(local_start.clamp(0.0, dur));
                            let x1 = time_to_x(local_end.clamp(0.0, dur)).max(x0 + 14.0);
                            let raw_bar = Rect::from_min_max(
                                Pos2::new(x0, ry + 4.0),
                                Pos2::new(x1, ry + ROW_H - 4.0),
                            );
                            let is_sel = app.selected_subtitle_idx == Some(ci);
                            let bar_col = if subs_enabled {
                                Color32::from_rgb(62, 114, 148)
                            } else {
                                Color32::from_rgb(64, 68, 76)
                            };
                            lane_painter.rect_filled(raw_bar, 3.0, bar_col);
                            if is_sel {
                                lane_painter.rect_stroke(
                                    raw_bar,
                                    3.0,
                                    Stroke::new(1.5_f32, theme::ACCENT_AMBER),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let bar_clip = raw_bar.intersect(lane_clip);
                            if bar_clip.width() > 26.0 {
                                let single_line = c_text.replace('\n', " ");
                                let max_chars = ((bar_clip.width() - 12.0) / 6.0).max(2.0) as usize;
                                let shown = truncate_chars(&single_line, max_chars);
                                let text_painter = lane_painter.with_clip_rect(bar_clip.shrink2(Vec2::new(4.0, 0.0)));
                                text_painter.text(
                                    Pos2::new(raw_bar.left() + 6.0, raw_bar.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    shown,
                                    egui::FontId::proportional(10.5),
                                    Color32::from_rgb(236, 240, 246),
                                );
                            }

                            if bar_clip.width() > 1.0 {
                                let left_handle = Rect::from_min_max(
                                    raw_bar.min,
                                    Pos2::new(raw_bar.left() + HANDLE_W, raw_bar.bottom()),
                                )
                                .intersect(lane_clip);
                                let right_handle = Rect::from_min_max(
                                    Pos2::new(raw_bar.right() - HANDLE_W, raw_bar.top()),
                                    raw_bar.max,
                                )
                                .intersect(lane_clip);
                                let mid_rect = Rect::from_min_max(
                                    Pos2::new(raw_bar.left() + HANDLE_W, raw_bar.top()),
                                    Pos2::new(
                                        (raw_bar.right() - HANDLE_W)
                                            .max(raw_bar.left() + HANDLE_W),
                                        raw_bar.bottom(),
                                    ),
                                )
                                .intersect(lane_clip);

                                if left_handle.width() > 1.0 {
                                    let l_resp = ui.interact(
                                        left_handle,
                                        ui.make_persistent_id(("sub_in", &cue_id)),
                                        Sense::click_and_drag(),
                                    );
                                    if l_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                    }
                                    if l_resp.drag_started() {
                                        app.select_subtitle(ci);
                                        app.subtitle_drag_undo_snapshot = Some(app.project.clone());
                                    }
                                    if l_resp.dragged() {
                                        any_sub_drag_active = true;
                                        let dt = (l_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                        let c = &mut app.project.subtitles[ci];
                                        c.start_s = (c.start_s + dt).clamp(0.0, (c.end_s - 0.1).max(0.0));
                                    }
                                    if l_resp.drag_stopped() {
                                        sub_drag_stopped = true;
                                    }
                                }
                                if right_handle.width() > 1.0 {
                                    let r_resp = ui.interact(
                                        right_handle,
                                        ui.make_persistent_id(("sub_out", &cue_id)),
                                        Sense::click_and_drag(),
                                    );
                                    if r_resp.hovered() {
                                        ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                                    }
                                    if r_resp.drag_started() {
                                        app.select_subtitle(ci);
                                        app.subtitle_drag_undo_snapshot = Some(app.project.clone());
                                    }
                                    if r_resp.dragged() {
                                        any_sub_drag_active = true;
                                        let dt = (r_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                        let c = &mut app.project.subtitles[ci];
                                        c.end_s = (c.end_s + dt).clamp((c.start_s + 0.1).min(max_t), max_t);
                                    }
                                    if r_resp.drag_stopped() {
                                        sub_drag_stopped = true;
                                    }
                                }
                                if mid_rect.width() > 1.0 {
                                    let m_resp = ui
                                        .interact(
                                            mid_rect,
                                            ui.make_persistent_id(("sub_move", &cue_id)),
                                            Sense::click_and_drag(),
                                        )
                                        .on_hover_text(format!(
                                            "{c_start:.2}s - {c_end:.2}s\n{}",
                                            c_text
                                        ));
                                    if m_resp.clicked() {
                                        app.select_subtitle(ci);
                                    }
                                    if m_resp.drag_started() {
                                        app.select_subtitle(ci);
                                        app.subtitle_drag_undo_snapshot = Some(app.project.clone());
                                    }
                                    if m_resp.dragged() {
                                        any_sub_drag_active = true;
                                        let dt = (m_resp.drag_delta().x as f64 / track_w as f64) * vis_dur;
                                        let c = &mut app.project.subtitles[ci];
                                        let len_s = (c.end_s - c.start_s).max(0.1);
                                        let new_start = (c.start_s + dt).clamp(0.0, (max_t - len_s).max(0.0));
                                        c.start_s = new_start;
                                        c.end_s = (new_start + len_s).min(max_t);
                                    }
                                    if m_resp.drag_stopped() {
                                        sub_drag_stopped = true;
                                    }
                                }
                            }
                        }

                        if sub_drag_stopped || (!primary_down && !any_sub_drag_active && app.subtitle_drag_undo_snapshot.is_some()) {
                            if let Some(prev) = app.subtitle_drag_undo_snapshot.take() {
                                if prev.subtitles != app.project.subtitles {
                                    app.record_snapshot(prev);
                                }
                            }
                        }
                    }

                    // Vertical Playhead line across all tracks (clipped to track lane)
                    let ph_x = time_to_x(app.playhead_s);
                    if ph_x >= lane_clip.left() - 6.0 && ph_x <= lane_clip.right() + 6.0 {
                        lane_painter.line_segment(
                            [
                                Pos2::new(ph_x, area_rect.top()),
                                Pos2::new(ph_x, area_rect.bottom()),
                            ],
                            Stroke::new(2.0_f32, Color32::from_rgb(255, 86, 86)),
                        );
                        let ph_head = vec![
                            Pos2::new(ph_x - 6.0, area_rect.top()),
                            Pos2::new(ph_x + 6.0, area_rect.top()),
                            Pos2::new(ph_x, area_rect.top() + 9.0),
                        ];
                        lane_painter.add(egui::Shape::convex_polygon(
                            ph_head,
                            Color32::from_rgb(255, 86, 86),
                            Stroke::NONE,
                        ));
                    }
                });

            // Horizontal Scrollbar (shown only when zoomed > 1.0x)
            if show_h_scroll {
                ui.add_space(3.0);
                let (sb_row_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), SCROLLBAR_H), Sense::hover());
                let track_rect = Rect::from_min_size(
                    Pos2::new(sb_track_x0.max(sb_row_rect.left()), sb_row_rect.top()),
                    Vec2::new(sb_track_w.min(sb_row_rect.width()), SCROLLBAR_H),
                );
                let sb_painter = ui.painter_at(sb_row_rect);
                sb_painter.rect_filled(track_rect, 4.0, Color32::from_rgb(28, 32, 40));
                sb_painter.rect_stroke(
                    track_rect,
                    4.0,
                    Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
                    egui::StrokeKind::Inside,
                );

                let view = TimelineView::new(
                    dur,
                    app.timeline_zoom,
                    app.timeline_scroll_s,
                    track_rect.left(),
                    track_rect.width(),
                );
                let vis_frac = (view.visible_duration_s() / view.duration_s).clamp(0.03, 1.0) as f32;
                let thumb_w = (track_rect.width() * vis_frac).max(28.0);
                let max_scroll = view.max_scroll_s().max(1e-6);
                let scroll_frac = (view.scroll_s / max_scroll).clamp(0.0, 1.0) as f32;
                let usable_w = (track_rect.width() - thumb_w).max(0.0);
                let thumb_x = track_rect.left() + scroll_frac * usable_w;
                let thumb_rect = Rect::from_min_size(
                    Pos2::new(thumb_x, track_rect.top() + 1.5),
                    Vec2::new(thumb_w, SCROLLBAR_H - 3.0),
                );

                let sb_resp = ui.interact(
                    track_rect,
                    ui.make_persistent_id("timeline_h_scrollbar"),
                    Sense::click_and_drag(),
                );
                let thumb_col = if sb_resp.hovered() || sb_resp.dragged() {
                    theme::ACCENT_AMBER
                } else {
                    Color32::from_rgb(94, 106, 126)
                };
                sb_painter.rect_filled(thumb_rect, 3.0, thumb_col);

                if sb_resp.dragged() {
                    let dx = sb_resp.drag_delta().x;
                    if usable_w > 1.0 {
                        let ds = (dx / usable_w) as f64 * view.max_scroll_s();
                        app.timeline_scroll_s = view.scroll_by(ds);
                    }
                } else if sb_resp.clicked() {
                    if let Some(pos) = sb_resp.interact_pointer_pos() {
                        let frac = ((pos.x - track_rect.left() - thumb_w * 0.5) / usable_w.max(1.0))
                            .clamp(0.0, 1.0) as f64;
                        app.timeline_scroll_s = (frac * view.max_scroll_s()).clamp(0.0, view.max_scroll_s());
                    }
                }
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn draw_layer_kf_diamonds(
    app: &mut TerraCraftApp,
    ui: &mut egui::Ui,
    lane_painter: &egui::Painter,
    lane_clip: Rect,
    layer_idx: usize,
    ky: f32,
    eff_locked: bool,
    time_to_x: &dyn Fn(f64) -> f32,
    x_to_time: &dyn Fn(f32) -> f64,
) {
    let lkf_len = app.active_scene().layers[layer_idx].keyframes.len();
    let mut lkf_del = None;
    let mut lkf_sort = false;
    for k in 0..lkf_len {
        let kt = app.active_scene().layers[layer_idx].keyframes[k].t;
        let kx = time_to_x(kt);
        if kx < lane_clip.left() - 8.0 || kx > lane_clip.right() + 8.0 {
            continue;
        }
        let hit = Rect::from_center_size(Pos2::new(kx, ky), Vec2::new(12.0, 16.0))
            .intersect(lane_clip);
        let kresp = ui
            .interact(
                hit,
                ui.make_persistent_id(("layer_kf", layer_idx, k)),
                if eff_locked {
                    Sense::click()
                } else {
                    Sense::click_and_drag()
                },
            )
            .on_hover_text(format!("Layer KF · t = {kt:.2}s"));
        if kresp.clicked() {
            app.select_layer(layer_idx);
            app.playhead_s = kt;
            app.camera_override = None;
        }
        if !eff_locked && kresp.secondary_clicked() {
            lkf_del = Some(k);
        }
        if !eff_locked && kresp.dragged() {
            if let Some(pos) = kresp.interact_pointer_pos() {
                let new_t = x_to_time(pos.x);
                app.active_scene_mut().layers[layer_idx].keyframes[k].t = new_t;
                app.playhead_s = new_t;
                app.camera_override = None;
            }
        }
        if !eff_locked && kresp.drag_stopped() {
            lkf_sort = true;
        }
        let r = if kresp.hovered() { 6.0 } else { 4.8 };
        let diamond = vec![
            Pos2::new(kx, ky - r),
            Pos2::new(kx + r, ky),
            Pos2::new(kx, ky + r),
            Pos2::new(kx - r, ky),
        ];
        lane_painter.add(egui::Shape::convex_polygon(
            diamond,
            Color32::from_rgb(125, 232, 255),
            Stroke::new(1.2_f32, Color32::from_rgb(12, 16, 22)),
        ));
    }
    if let Some(k) = lkf_del {
        let prev = app.project.clone();
        app.active_scene_mut().layers[layer_idx].keyframes.remove(k);
        app.record_snapshot(prev);
    } else if lkf_sort {
        app.active_scene_mut().layers[layer_idx]
            .keyframes
            .sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    }
}

fn paint_eye_icon(painter: &egui::Painter, center: Pos2, visible: bool, hovered: bool) {
    let col = if visible {
        if hovered {
            theme::TEXT_PRIMARY
        } else {
            Color32::from_rgb(196, 204, 218)
        }
    } else if hovered {
        Color32::from_rgb(154, 165, 181)
    } else {
        Color32::from_rgb(92, 100, 114)
    };
    let rx = 6.2_f32;
    let ry = 3.9_f32;
    let mut upper = Vec::with_capacity(9);
    let mut lower = Vec::with_capacity(9);
    for step in 0..=8 {
        let u = step as f32 / 8.0;
        let x = center.x - rx + u * 2.0 * rx;
        let arch = (std::f32::consts::PI * u).sin() * ry;
        upper.push(Pos2::new(x, center.y - arch));
        lower.push(Pos2::new(x, center.y + arch));
    }
    let stroke = Stroke::new(1.25_f32, col);
    painter.add(egui::Shape::line(upper, stroke));
    painter.add(egui::Shape::line(lower, stroke));
    if visible {
        painter.circle_filled(center, 2.0, col);
    } else {
        painter.circle_stroke(center, 1.8, Stroke::new(1.0_f32, col));
        painter.line_segment(
            [
                Pos2::new(center.x - 5.2, center.y + 4.4),
                Pos2::new(center.x + 5.2, center.y - 4.4),
            ],
            Stroke::new(1.4_f32, Color32::from_rgb(142, 150, 164)),
        );
    }
}

fn paint_lock_icon(painter: &egui::Painter, center: Pos2, locked: bool, hovered: bool) {
    let col = if locked {
        theme::ACCENT_AMBER
    } else if hovered {
        Color32::from_rgb(186, 194, 208)
    } else {
        Color32::from_rgb(104, 112, 126)
    };
    let body = Rect::from_center_size(Pos2::new(center.x, center.y + 2.1), Vec2::new(8.8, 6.4));
    if locked {
        painter.rect_filled(body, 1.5, col);
        painter.circle_filled(body.center(), 1.1, Color32::from_rgb(24, 26, 30));
        // Closed shackle
        let shackle = vec![
            Pos2::new(center.x - 2.6, body.top() + 0.5),
            Pos2::new(center.x - 2.6, center.y - 3.6),
            Pos2::new(center.x - 1.2, center.y - 5.0),
            Pos2::new(center.x + 1.2, center.y - 5.0),
            Pos2::new(center.x + 2.6, center.y - 3.6),
            Pos2::new(center.x + 2.6, body.top() + 0.5),
        ];
        painter.add(egui::Shape::line(shackle, Stroke::new(1.3_f32, col)));
    } else {
        painter.rect_stroke(body, 1.5, Stroke::new(1.2_f32, col), egui::StrokeKind::Inside);
        // Slightly raised/open shackle on right
        let shackle = vec![
            Pos2::new(center.x - 2.6, body.top() + 0.5),
            Pos2::new(center.x - 2.6, center.y - 3.8),
            Pos2::new(center.x - 1.2, center.y - 5.2),
            Pos2::new(center.x + 1.2, center.y - 5.2),
            Pos2::new(center.x + 2.6, center.y - 3.8),
        ];
        painter.add(egui::Shape::line(shackle, Stroke::new(1.2_f32, col)));
    }
}

fn paint_collapse_triangle(
    painter: &egui::Painter,
    center: Pos2,
    collapsed: bool,
    color: Color32,
) {
    let pts = if collapsed {
        vec![
            Pos2::new(center.x - 2.8, center.y - 4.0),
            Pos2::new(center.x + 3.4, center.y),
            Pos2::new(center.x - 2.8, center.y + 4.0),
        ]
    } else {
        vec![
            Pos2::new(center.x - 4.0, center.y - 2.6),
            Pos2::new(center.x + 4.0, center.y - 2.6),
            Pos2::new(center.x, center.y + 3.4),
        ]
    };
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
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
            let tl = Pos2::new(cx - r * 0.85, cy - r * 0.92);
            let tr = Pos2::new(cx + r * 0.85, cy - r * 0.92);
            let wr = Pos2::new(cx + r * 0.28, cy);
            let br = Pos2::new(cx + r * 0.85, cy + r * 0.92);
            let bl = Pos2::new(cx - r * 0.85, cy + r * 0.92);
            let wl = Pos2::new(cx - r * 0.28, cy);
            let mut mesh = egui::Mesh::default();
            mesh.colored_vertex(tl, fill);
            mesh.colored_vertex(tr, fill);
            mesh.colored_vertex(wr, fill);
            mesh.colored_vertex(br, fill);
            mesh.colored_vertex(bl, fill);
            mesh.colored_vertex(wl, fill);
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

fn choose_tick_step(visible_duration_s: f64, width_px: f32) -> f64 {
    let target_ticks = (width_px / 80.0).max(2.0) as f64;
    let raw = visible_duration_s / target_ticks;
    for step in [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0] {
        if raw <= step {
            return step;
        }
    }
    120.0
}

fn format_tick(t: f64, step: f64) -> String {
    if t >= 60.0 {
        let m = (t / 60.0).floor() as u32;
        let s = (t % 60.0).round() as u32;
        format!("{m}:{s:02}")
    } else if step < 0.2 {
        format!("{t:.2}s")
    } else if step < 1.0 || t.fract().abs() > 0.01 {
        format!("{t:.1}s")
    } else {
        format!("{t:.0}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_view_time_x_roundtrip_and_zoom_scroll_clamping() {
        let v = TimelineView::new(120.0, 4.0, 20.0, 240.0, 800.0);
        assert!((v.visible_duration_s() - 30.0).abs() < 1e-6);
        assert!((v.max_scroll_s() - 90.0).abs() < 1e-6);

        // Round-trip inside visible range
        for t in [20.0, 27.5, 35.0, 49.5] {
            let x = v.time_to_x(t);
            let t2 = v.x_to_time(x);
            assert!((t - t2).abs() < 1e-4, "expected {t}, got {t2}");
        }

        // Scroll clamping beyond duration
        let clamped_hi = TimelineView::new(120.0, 4.0, 500.0, 240.0, 800.0);
        assert!((clamped_hi.scroll_s - 90.0).abs() < 1e-6);
        let clamped_lo = TimelineView::new(120.0, 4.0, -25.0, 240.0, 800.0);
        assert_eq!(clamped_lo.scroll_s, 0.0);

        // Zoom clamped to [1.0, 20.0]
        let z_hi = TimelineView::new(100.0, 99.0, 0.0, 0.0, 500.0);
        assert_eq!(z_hi.zoom, MAX_TIMELINE_ZOOM);
        let z_lo = TimelineView::new(100.0, 0.2, 50.0, 0.0, 500.0);
        assert_eq!(z_lo.zoom, MIN_TIMELINE_ZOOM);
        assert_eq!(z_lo.scroll_s, 0.0);

        // Zoom anchored at cursor keeps time under cursor stationary
        let cursor_x = 240.0 + 200.0; // 25% across track
        let anchor_t_before = v.x_to_time(cursor_x);
        let (nz, ns) = v.zoom_anchored_at(8.0, cursor_x);
        let v_after = TimelineView::new(120.0, nz, ns, 240.0, 800.0);
        let anchor_t_after = v_after.x_to_time(cursor_x);
        assert!((anchor_t_before - anchor_t_after).abs() < 1e-4);

        // scroll_by clamps cleanly
        assert!((v.scroll_by(1000.0) - 90.0).abs() < 1e-6);
        assert_eq!(v.scroll_by(-1000.0), 0.0);
    }

    #[test]
    fn ctrl_scroll_zoom_step_and_cursor_or_playhead_anchoring() {
        assert_eq!(ctrl_scroll_zoom_factor(0.0), 1.0);
        assert_eq!(ctrl_scroll_zoom_factor(f32::NAN), 1.0);
        let up = ctrl_scroll_zoom_factor(45.0);
        let down = ctrl_scroll_zoom_factor(-45.0);
        assert!((up - 1.15).abs() < 1e-4, "expected ~1.15, got {up}");
        assert!((up * down - 1.0).abs() < 1e-4);
        assert!(ctrl_scroll_zoom_factor(10_000.0) < 3.0);
        assert!(ctrl_scroll_zoom_factor(-10_000.0) > 0.3);

        // Track hover anchors at cursor time
        let v = TimelineView::new(100.0, 2.0, 10.0, 340.0, 1000.0);
        let cursor_x = 340.0 + 600.0;
        let t_cursor_before = v.x_to_time(cursor_x);
        let (nz, ns) = v.zoom_with_scroll(90.0, cursor_x, 12.0);
        assert!(nz > 2.0 && nz <= MAX_TIMELINE_ZOOM);
        let v_after = TimelineView::new(100.0, nz, ns, 340.0, 1000.0);
        assert!((v_after.x_to_time(cursor_x) - t_cursor_before).abs() < 1e-3);

        // Left-header hover anchors at visible playhead
        let playhead = 35.0; // center of [10, 60]
        let ph_x_before = v.time_to_x(playhead);
        let (nz_hdr, ns_hdr) = v.zoom_with_scroll(90.0, 100.0, playhead);
        let v_hdr_after = TimelineView::new(100.0, nz_hdr, ns_hdr, 340.0, 1000.0);
        assert!((v_hdr_after.time_to_x(playhead) - ph_x_before).abs() < 0.5);

        // Left-header hover with off-screen playhead anchors at track center
        let center_t_before = v.x_to_time(340.0 + 500.0);
        let (nz_off, ns_off) = v.zoom_with_scroll(90.0, 100.0, 95.0);
        let v_off_after = TimelineView::new(100.0, nz_off, ns_off, 340.0, 1000.0);
        assert!((v_off_after.x_to_time(340.0 + 500.0) - center_t_before).abs() < 1e-3);

        // Extreme scroll up/down clamps zoom to [1.0, 20.0] and scroll to valid bounds
        let (z_max, s_max) = v.zoom_with_scroll(5000.0, cursor_x, playhead);
        assert!(z_max <= MAX_TIMELINE_ZOOM);
        assert!(s_max >= 0.0 && s_max <= 100.0 - 100.0 / z_max as f64 + 1e-6);
        let (z_min, s_min) = v.zoom_with_scroll(-5000.0, cursor_x, playhead);
        assert_eq!(z_min, MIN_TIMELINE_ZOOM);
        assert_eq!(s_min, 0.0);
    }

    #[test]
    fn transport_center_span_centers_on_1080p_and_avoids_overlap_when_narrow() {
        // 1080p: track area [348, 1912], center width 160, right zone starts at 1390
        let (l, r) = compute_transport_center_span(348.0, 1912.0, 160.0, 1390.0);
        let mid = (348.0 + 1912.0) * 0.5;
        assert!(((l + r) * 0.5 - mid).abs() < 1e-3);
        assert!(r <= 1390.0);

        // Narrow window: right zone encroaches on true center -> shifts left cleanly
        let (l_narrow, r_narrow) = compute_transport_center_span(348.0, 1020.0, 160.0, 620.0);
        assert!(l_narrow >= 356.0);
        assert!(r_narrow <= 614.0);
    }
}
