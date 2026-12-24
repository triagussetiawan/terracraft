use eframe::egui::{self, Color32, Pos2, Rect, Sense, Shape, Stroke, Vec2};
use tc_anim::easing::eval_easing;
use tc_core::project::EasingKind;

use crate::theme;

pub const PRESET_LINEAR: [f64; 4] = [0.0, 0.0, 1.0, 1.0];
pub const PRESET_EASY_EASE: [f64; 4] = [0.42, 0.0, 0.58, 1.0];
pub const PRESET_SNAPPY: [f64; 4] = [0.16, 1.0, 0.30, 1.0];
pub const PRESET_DRAMATIC: [f64; 4] = [0.76, 0.0, 0.24, 1.0];

pub const BEZIER_X_MIN: f64 = 0.0;
pub const BEZIER_X_MAX: f64 = 1.0;
pub const BEZIER_Y_MIN: f64 = -0.35;
pub const BEZIER_Y_MAX: f64 = 1.35;

pub const GRAPH_PRESETS: [(&str, [f64; 4]); 4] = [
    ("Linear", PRESET_LINEAR),
    ("Easy Ease", PRESET_EASY_EASE),
    ("Snappy", PRESET_SNAPPY),
    ("Dramatic", PRESET_DRAMATIC),
];

/// Map any `EasingKind` to its equivalent cubic Bezier control points `[x1, y1, x2, y2]`.
pub fn easing_to_bezier_points(ease: EasingKind) -> [f64; 4] {
    match ease {
        EasingKind::Linear => PRESET_LINEAR,
        EasingKind::EaseIn => [0.42, 0.0, 1.0, 1.0],
        EasingKind::EaseOut => [0.0, 0.0, 0.58, 1.0],
        EasingKind::EaseInOut | EasingKind::SmoothFlyTo => PRESET_EASY_EASE,
        EasingKind::CubicBezier(p) => p,
    }
}

/// Clamp cubic Bezier control points to valid Graph Editor bounds (`x in [0, 1]`, `y in [-0.35, 1.35]`).
pub fn clamp_bezier_points(pts: [f64; 4]) -> [f64; 4] {
    [
        pts[0].clamp(BEZIER_X_MIN, BEZIER_X_MAX),
        pts[1].clamp(BEZIER_Y_MIN, BEZIER_Y_MAX),
        pts[2].clamp(BEZIER_X_MIN, BEZIER_X_MAX),
        pts[3].clamp(BEZIER_Y_MIN, BEZIER_Y_MAX),
    ]
}

/// Sample normalized non-negative speed derivative (`|du/dt|`) across `0..=1` using finite differences.
pub fn sample_speed_curve(pts: [f64; 4], samples: usize) -> Vec<(f64, f64)> {
    let n = samples.max(2);
    let clamped = clamp_bezier_points(pts);
    let ease = EasingKind::CubicBezier(clamped);
    let eps = 0.002_f64;
    let mut raw: Vec<(f64, f64)> = Vec::with_capacity(n + 1);
    let mut max_speed = 0.0_f64;

    for i in 0..=n {
        let t = i as f64 / n as f64;
        let t0 = (t - eps).max(0.0);
        let t1 = (t + eps).min(1.0);
        let dt = (t1 - t0).max(1e-6);
        let y0 = eval_easing(ease, t0);
        let y1 = eval_easing(ease, t1);
        let speed = ((y1 - y0) / dt).abs();
        let safe_speed = if speed.is_finite() { speed } else { 0.0 };
        if safe_speed > max_speed {
            max_speed = safe_speed;
        }
        raw.push((t, safe_speed));
    }

    if max_speed <= 1e-9 {
        return raw.into_iter().map(|(t, _)| (t, 0.0)).collect();
    }

    raw.into_iter()
        .map(|(t, s)| (t, (s / max_speed).clamp(0.0, 1.0)))
        .collect()
}

/// Result of one frame of Graph Editor interaction.
#[derive(Debug, Default)]
pub struct GraphEditorOutput {
    /// Set on the frame a handle drag starts (caller captures 1 undo snapshot).
    pub drag_started: bool,
    /// Set on drag finish / pointer release.
    pub drag_stopped: bool,
    /// New Bezier control points whenever a handle is dragged or a preset button is clicked.
    pub new_points: Option<[f64; 4]>,
    /// True when `new_points` came from a discrete preset click (caller records 1 undo snapshot immediately).
    pub preset_clicked: bool,
}

/// Render the interactive Cubic Bezier Graph Editor canvas, readout, and quick preset buttons.
pub fn draw_graph_editor(ui: &mut egui::Ui, current_pts: [f64; 4]) -> GraphEditorOutput {
    let mut out = GraphEditorOutput::default();
    let pts = clamp_bezier_points(current_pts);

    let canvas_w = ui.available_width().clamp(180.0, 260.0);
    let canvas_h = 140.0_f32;
    let pad_l = 14.0_f32;
    let pad_r = 14.0_f32;
    let pad_t = 22.0_f32;
    let pad_b = 22.0_f32;

    let (canvas_rect, resp) =
        ui.allocate_exact_size(Vec2::new(canvas_w, canvas_h), Sense::click_and_drag());
    let plot_rect = Rect::from_min_max(
        Pos2::new(canvas_rect.left() + pad_l, canvas_rect.top() + pad_t),
        Pos2::new(canvas_rect.right() - pad_r, canvas_rect.bottom() - pad_b),
    );

    let to_screen = |x: f64, y: f64| -> Pos2 {
        let sx = plot_rect.left() + (x as f32) * plot_rect.width();
        let sy = plot_rect.bottom() - (y as f32) * plot_rect.height();
        Pos2::new(sx, sy)
    };
    let from_screen = |p: Pos2| -> (f64, f64) {
        let x = ((p.x - plot_rect.left()) / plot_rect.width().max(1.0)) as f64;
        let y = ((plot_rect.bottom() - p.y) / plot_rect.height().max(1.0)) as f64;
        (x.clamp(BEZIER_X_MIN, BEZIER_X_MAX), y.clamp(BEZIER_Y_MIN, BEZIER_Y_MAX))
    };

    let drag_id = ui.make_persistent_id("cam_graph_active_handle");
    let mut active_handle: Option<u8> = ui.ctx().data(|d| d.get_temp(drag_id)).unwrap_or(None);

    let p0_screen = to_screen(0.0, 0.0);
    let p3_screen = to_screen(1.0, 1.0);
    let p1_screen = to_screen(pts[0], pts[1]);
    let p2_screen = to_screen(pts[2], pts[3]);

    let hover_pos = resp.hover_pos().or_else(|| ui.input(|i| i.pointer.hover_pos()));
    let hit_radius = 12.0_f32;
    let hovered_handle = hover_pos.and_then(|hp| {
        let d1 = hp.distance(p1_screen);
        let d2 = hp.distance(p2_screen);
        if d1 <= hit_radius && d1 <= d2 {
            Some(1u8)
        } else if d2 <= hit_radius {
            Some(2u8)
        } else {
            None
        }
    });

    if resp.drag_started() {
        if let Some(press_pos) = resp
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.press_origin()))
        {
            let d1 = press_pos.distance(p1_screen);
            let d2 = press_pos.distance(p2_screen);
            let picked = if d1 <= hit_radius + 4.0 && d1 <= d2 {
                Some(1u8)
            } else if d2 <= hit_radius + 4.0 {
                Some(2u8)
            } else {
                None
            };
            active_handle = picked;
            ui.ctx().data_mut(|d| d.insert_temp(drag_id, active_handle));
            if active_handle.is_some() {
                out.drag_started = true;
            }
        }
    }

    let mut draw_pts = pts;
    if resp.dragged() {
        if let (Some(h), Some(pos)) = (active_handle, resp.interact_pointer_pos()) {
            let (nx, ny) = from_screen(pos);
            if h == 1 {
                draw_pts[0] = nx;
                draw_pts[1] = ny;
            } else {
                draw_pts[2] = nx;
                draw_pts[3] = ny;
            }
            draw_pts = clamp_bezier_points(draw_pts);
            out.new_points = Some(draw_pts);
        }
    }

    if resp.drag_stopped() {
        if active_handle.is_some() {
            out.drag_stopped = true;
        }
        active_handle = None;
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, Option::<u8>::None));
    }

    if active_handle.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if resp.hovered() && hovered_handle.is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }

    // Paint canvas background & border
    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, 4.0, theme::SURFACE_INPUT);
    painter.rect_stroke(
        canvas_rect,
        4.0,
        Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    // Subtle 4x4 grid inside [0, 1] x [0, 1]
    let grid_stroke = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 16));
    for i in 0..=4 {
        let f = i as f64 / 4.0;
        let gx = to_screen(f, 0.0).x;
        painter.line_segment(
            [Pos2::new(gx, plot_rect.top()), Pos2::new(gx, plot_rect.bottom())],
            grid_stroke,
        );
        let gy = to_screen(0.0, f).y;
        painter.line_segment(
            [Pos2::new(plot_rect.left(), gy), Pos2::new(plot_rect.right(), gy)],
            grid_stroke,
        );
    }

    // Diagonal Linear reference line
    painter.line_segment(
        [p0_screen, p3_screen],
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(154, 165, 181, 80)),
    );

    // Faint Speed Graph derivative curve overlay (normalized du/dt)
    let speed_samples = sample_speed_curve(draw_pts, 48);
    if speed_samples.len() >= 2 {
        let speed_pts: Vec<Pos2> = speed_samples
            .iter()
            .map(|&(t, s)| to_screen(t, s * 0.85))
            .collect();
        painter.add(Shape::line(
            speed_pts,
            Stroke::new(1.4_f32, Color32::from_rgba_unmultiplied(125, 200, 245, 95)),
        ));
    }

    // Main warm amber Cubic Bezier easing curve
    let curve_samples = 48usize;
    let curve_pts: Vec<Pos2> = (0..=curve_samples)
        .map(|i| {
            let t = i as f64 / curve_samples as f64;
            let y = eval_easing(EasingKind::CubicBezier(draw_pts), t);
            to_screen(t, y)
        })
        .collect();
    painter.add(Shape::line(
        curve_pts,
        Stroke::new(2.2_f32, theme::ACCENT_AMBER),
    ));

    // Recompute handle screen positions for live drag feedback
    let p1_draw = to_screen(draw_pts[0], draw_pts[1]);
    let p2_draw = to_screen(draw_pts[2], draw_pts[3]);

    // Tangent lines (0,0) -> P1 and (1,1) -> P2
    let tan_stroke = Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(230, 234, 240, 145));
    painter.line_segment([p0_screen, p1_draw], tan_stroke);
    painter.line_segment([p3_screen, p2_draw], tan_stroke);

    // Fixed anchor endpoints
    painter.circle_filled(p0_screen, 2.8, theme::TEXT_MUTED);
    painter.circle_filled(p3_screen, 2.8, theme::TEXT_MUTED);

    // Draggable P1 / P2 handle circles
    for (id, hp, label) in [(1u8, p1_draw, "P1"), (2u8, p2_draw, "P2")] {
        let is_active = active_handle == Some(id);
        let is_hover = hovered_handle == Some(id);
        let r = if is_active {
            6.5
        } else if is_hover {
            6.0
        } else {
            5.0
        };
        let fill = if is_active || is_hover {
            Color32::WHITE
        } else {
            theme::ACCENT_AMBER
        };
        painter.circle_filled(hp, r, fill);
        painter.circle_stroke(hp, r, Stroke::new(1.5_f32, theme::ACCENT_DARK_TEXT));
        painter.text(
            hp + Vec2::new(0.0, if id == 1 { -10.0 } else { 11.0 }),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::monospace(9.0),
            Color32::from_rgba_unmultiplied(230, 234, 240, 175),
        );
    }

    // Subtle speed legend in top-left corner of plot
    painter.text(
        Pos2::new(canvas_rect.left() + 6.0, canvas_rect.top() + 5.0),
        egui::Align2::LEFT_TOP,
        "Curve / Speed",
        egui::FontId::proportional(9.5),
        Color32::from_rgba_unmultiplied(154, 165, 181, 180),
    );

    ui.add_space(4.0);

    // Monospace [x1, y1, x2, y2] readout
    ui.label(
        egui::RichText::new(format!(
            "[{:.2}, {:.2}, {:.2}, {:.2}]",
            draw_pts[0], draw_pts[1], draw_pts[2], draw_pts[3]
        ))
        .small()
        .monospace()
        .color(theme::TEXT_MUTED),
    );

    ui.add_space(3.0);

    // 4 quick preset buttons
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.spacing_mut().item_spacing.y = 4.0;
        for (label, preset) in GRAPH_PRESETS {
            let is_match = (draw_pts[0] - preset[0]).abs() < 0.01
                && (draw_pts[1] - preset[1]).abs() < 0.01
                && (draw_pts[2] - preset[2]).abs() < 0.01
                && (draw_pts[3] - preset[3]).abs() < 0.01;
            if ui
                .selectable_label(is_match, egui::RichText::new(label).small())
                .on_hover_text(format!(
                    "Apply {} [{:.2}, {:.2}, {:.2}, {:.2}]",
                    label, preset[0], preset[1], preset[2], preset[3]
                ))
                .clicked()
                && !is_match
            {
                out.new_points = Some(preset);
                out.preset_clicked = true;
            }
        }
    });

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_to_bezier_points_maps_all_variants() {
        assert_eq!(easing_to_bezier_points(EasingKind::Linear), [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(easing_to_bezier_points(EasingKind::EaseIn), [0.42, 0.0, 1.0, 1.0]);
        assert_eq!(easing_to_bezier_points(EasingKind::EaseOut), [0.0, 0.0, 0.58, 1.0]);
        assert_eq!(
            easing_to_bezier_points(EasingKind::EaseInOut),
            [0.42, 0.0, 0.58, 1.0]
        );
        assert_eq!(
            easing_to_bezier_points(EasingKind::SmoothFlyTo),
            [0.42, 0.0, 0.58, 1.0]
        );
        let custom = [0.16, 1.15, 0.30, -0.2];
        assert_eq!(easing_to_bezier_points(EasingKind::CubicBezier(custom)), custom);
    }

    #[test]
    fn clamp_bezier_points_enforces_x_and_y_bounds() {
        let clamped = clamp_bezier_points([-0.5, -1.0, 1.8, 2.5]);
        assert_eq!(clamped, [0.0, -0.35, 1.0, 1.35]);

        let valid = [0.25, -0.1, 0.75, 1.2];
        assert_eq!(clamp_bezier_points(valid), valid);
    }

    #[test]
    fn speed_curve_returns_finite_non_negative_normalized_values_for_presets() {
        for (name, preset) in GRAPH_PRESETS {
            let samples = sample_speed_curve(preset, 40);
            assert!(
                samples.len() >= 10,
                "preset {name} should produce curve samples"
            );
            let mut max_val = 0.0_f64;
            for &(t, s) in &samples {
                assert!(t.is_finite() && (0.0..=1.0).contains(&t), "bad t for {name}: {t}");
                assert!(
                    s.is_finite() && s >= 0.0 && s <= 1.0001,
                    "bad speed for {name} at t={t}: {s}"
                );
                if s > max_val {
                    max_val = s;
                }
            }
            assert!(
                (max_val - 1.0).abs() < 1e-4,
                "preset {name} speed curve should be normalized to peak 1.0, got {max_val}"
            );
        }
    }
}
