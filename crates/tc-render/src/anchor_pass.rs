use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tc_anim::anchor::{
    camera_view_proj, evaluate_layer_entrance, evaluate_layer_keyframe,
    lonlat_to_local_world_scaled, project_anchor, project_world_point, sample_path_at,
    viewport_scale,
};
use tc_anim::camera::CameraState;
use tc_core::project::{Anchor, Layer, LayerKind, OrientationMode, Scene, TextStyle};
use tc_geo::projection::{shortest_lon_delta, wrap_lon};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform,
};

pub struct AnchorAssets {
    font: Option<FontArc>,
    images: HashMap<PathBuf, Arc<RgbaImage>>,
}

impl Default for AnchorAssets {
    fn default() -> Self {
        Self::new()
    }
}

impl AnchorAssets {
    pub fn new() -> Self {
        let candidates = [
            r"C:\Windows\Fonts\segoeuib.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arialbd.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ];
        let font = candidates.iter().find_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            FontArc::try_from_vec(bytes).ok()
        });
        Self {
            font,
            images: HashMap::new(),
        }
    }

    fn load_image(&mut self, path: &Path) -> Option<Arc<RgbaImage>> {
        if let Some(img) = self.images.get(path) {
            return Some(img.clone());
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();

        let decoded = if ext == "svg" {
            let svg_bytes = std::fs::read(path).ok()?;
            let tree = resvg::usvg::Tree::from_data(&svg_bytes, &resvg::usvg::Options::default()).ok()?;
            let size = tree.size().to_int_size();
            let mut pm = Pixmap::new(size.width().max(1), size.height().max(1))?;
            resvg::render(&tree, Transform::identity(), &mut pm.as_mut());
            RgbaImage::from_raw(pm.width(), pm.height(), pm.take())?
        } else {
            image::open(path).ok()?.to_rgba8()
        };
        let arc = Arc::new(decoded);
        self.images.insert(path.to_path_buf(), arc.clone());
        Some(arc)
    }
}

pub fn render_anchor_layers(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    scene: &Scene,
    time_s: f64,
    assets: &mut AnchorAssets,
) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;
    let vp = camera_view_proj(cam, w, h);
    let layers = &scene.layers;

    for layer in layers {
        if !scene.is_layer_effectively_visible(layer) || time_s < layer.in_s || time_s > layer.out_s
        {
            continue;
        }
        let (opacity_mul, pop_scale) = evaluate_layer_entrance(
            layer.in_s,
            layer.out_s,
            layer.fade_in_s,
            layer.fade_out_s,
            layer.pop_in_s,
            time_s,
        );
        if opacity_mul <= 0.001 {
            continue;
        }
        let parent_delta = resolve_parent_delta(layer, layers, time_s);
        let kf = evaluate_layer_keyframe(&layer.keyframes, time_s);
        let kf_scale = kf.as_ref().map(|k| k.scale.max(0.05)).unwrap_or(1.0);
        let kf_alpha = kf.as_ref().map(|k| k.opacity.clamp(0.0, 1.0)).unwrap_or(1.0);
        let eff_opacity = (kf_alpha * opacity_mul).clamp(0.0, 1.0);
        if eff_opacity <= 0.001 {
            continue;
        }
        let eff_scale_mul = kf_scale * pop_scale;
        let override_anchor = |base: &Anchor| -> Anchor {
            if let Some(ref k) = kf {
                Anchor {
                    lon: k.lon,
                    lat: k.lat,
                    height: k.height,
                    orientation: base.orientation,
                    ref_zoom: base.ref_zoom,
                    scale_with_zoom: base.scale_with_zoom,
                    show_shadow: base.show_shadow,
                    show_stem: base.show_stem,
                }
            } else {
                *base
            }
        };
        let apply_delta = |mut a: Anchor| -> Anchor {
            a.lon = wrap_lon(a.lon + parent_delta.0);
            a.lat += parent_delta.1;
            a.height += parent_delta.2;
            a
        };
        let zoom_scale = |a: &Anchor| -> f32 {
            if a.scale_with_zoom {
                let rz = a.ref_zoom.unwrap_or(6.0);
                // Unclamped exponential scale so zooming in flies right past giant floating labels
                (2.0_f64.powf(cam.zoom - rz) as f32).clamp(0.01, 256.0)
            } else {
                1.0
            }
        };

        match &layer.kind {
            LayerKind::Pin {
                label,
                anchor,
                color,
                radius_px,
            } => {
                let eff = apply_delta(override_anchor(anchor));
                let zs = zoom_scale(&eff);
                if let Some(tx) = project_anchor(cam, &eff, None, w, h) {
                    let s = tx.scale * eff_scale_mul * zs * rs;
                    let r = (*radius_px * s).clamp(2.0, 256.0 * rs);
                    draw_shadow_and_stem(
                        pixmap,
                        cam,
                        vp,
                        &eff,
                        (r * 1.15).max(5.0 * rs),
                        eff_opacity,
                        w,
                        h,
                        rs,
                    );
                    let (pin_cx, pin_cy) = if eff.orientation == OrientationMode::Standing3D {
                        let squash = standing_pitch_squash(cam.pitch);
                        let lift = r * squash + 2.0 * rs;
                        (
                            tx.screen_pos.x + lift * tx.rotation_rad.sin(),
                            tx.screen_pos.y - lift * tx.rotation_rad.cos(),
                        )
                    } else {
                        (tx.screen_pos.x, tx.screen_pos.y)
                    };
                    let mut col = *color;
                    col[3] = (col[3] as f32 * eff_opacity) as u8;
                    draw_pin(pixmap, pin_cx, pin_cy, r, col, eff_opacity);
                    if !label.is_empty() && s > 0.08 * rs {
                        let style = TextStyle {
                            color: [255, 255, 255, (255.0 * eff_opacity) as u8],
                            font_size: (24.0 * s).clamp(4.0, 320.0 * rs),
                            stroke_color: [0, 0, 0, (220.0 * eff_opacity) as u8],
                            stroke_width: 3.0 * rs,
                        };
                        let (lbl_x, lbl_y, lbl_rot, lbl_squash) =
                            if eff.orientation == OrientationMode::Standing3D {
                                let gap = r + 6.0 * s.min(1.5 * rs);
                                (
                                    pin_cx + gap * tx.rotation_rad.sin(),
                                    pin_cy - gap * tx.rotation_rad.cos(),
                                    tx.rotation_rad,
                                    standing_pitch_squash(cam.pitch),
                                )
                            } else {
                                (
                                    pin_cx,
                                    pin_cy - r - 6.0 * s.min(1.5 * rs),
                                    0.0,
                                    1.0,
                                )
                            };
                        draw_text_transformed(
                            pixmap,
                            assets.font.as_ref(),
                            label,
                            lbl_x,
                            lbl_y,
                            &style,
                            lbl_rot,
                            lbl_squash,
                        );
                    }
                }
            }
            LayerKind::Text {
                text,
                anchor,
                style,
            } => {
                let eff = apply_delta(override_anchor(anchor));
                let zs = zoom_scale(&eff);
                if let Some(tx) = project_anchor(cam, &eff, None, w, h) {
                    let fs = style.font_size * tx.scale * eff_scale_mul * zs * rs;
                    // Real 3D fly-through feel: hide smoothly when zoomed too far out
                    // or when camera flies right through/past the floating label
                    let max_fs = 1200.0 * rs;
                    let fade_start = 650.0 * rs;
                    if fs >= 3.0 && fs <= max_fs {
                        let near_fade = if fs > fade_start {
                            (1.0 - (fs - fade_start) / (max_fs - fade_start)).clamp(0.0, 1.0)
                        } else {
                            1.0
                        };
                        let alpha_mul = eff_opacity * near_fade;
                        let shadow_rx = (fs * text.chars().count().max(2) as f32 * 0.24)
                            .clamp(10.0 * rs, 180.0 * rs);
                        draw_shadow_and_stem(
                            pixmap,
                            cam,
                            vp,
                            &eff,
                            shadow_rx,
                            alpha_mul,
                            w,
                            h,
                            rs,
                        );
                        let mut c = style.color;
                        c[3] = (c[3] as f32 * alpha_mul) as u8;
                        let scaled = TextStyle {
                            color: c,
                            font_size: fs,
                            ..style.clone()
                        };
                        let pitch_squash = match eff.orientation {
                            OrientationMode::FlatOnMap => {
                                (cam.pitch as f32).to_radians().cos().clamp(0.25, 1.0)
                            }
                            OrientationMode::Standing3D => standing_pitch_squash(cam.pitch),
                            _ => 1.0,
                        };
                        draw_text_transformed(
                            pixmap,
                            assets.font.as_ref(),
                            text,
                            tx.screen_pos.x,
                            tx.screen_pos.y,
                            &scaled,
                            tx.rotation_rad,
                            pitch_squash,
                        );
                    }
                }
            }
            LayerKind::Image {
                path,
                anchor,
                width_px,
                height_px,
                path_layer_id,
            } => {
                let eff_base = override_anchor(anchor);
                let zs = zoom_scale(&eff_base);
                let (effective_anchor, heading) =
                    resolve_path_anchor(&eff_base, path_layer_id.as_deref(), layers, time_s);
                let effective_anchor = apply_delta(effective_anchor);
                if let (Some(tx), Some(img)) = (
                    project_anchor(cam, &effective_anchor, heading, w, h),
                    assets.load_image(path),
                ) {
                    let dw = (*width_px * tx.scale * eff_scale_mul * zs * rs).max(1.0);
                    let dh = (*height_px * tx.scale * eff_scale_mul * zs * rs).max(1.0);
                    draw_shadow_and_stem(
                        pixmap,
                        cam,
                        vp,
                        &effective_anchor,
                        (dw * 0.45).clamp(8.0 * rs, 200.0 * rs),
                        eff_opacity,
                        w,
                        h,
                        rs,
                    );
                    let (cx, cy, draw_h) = if effective_anchor.orientation == OrientationMode::Standing3D {
                        let dh_eff = (dh * standing_pitch_squash(cam.pitch)).max(1.0);
                        // Position bottom-center at `tx.screen_pos` so standing image rests on ground/stem.
                        let cx = tx.screen_pos.x + dh_eff * 0.5 * tx.rotation_rad.sin();
                        let cy = tx.screen_pos.y - dh_eff * 0.5 * tx.rotation_rad.cos();
                        (cx, cy, dh_eff)
                    } else {
                        (tx.screen_pos.x, tx.screen_pos.y, dh)
                    };
                    blit_image_rotated(
                        pixmap,
                        &img,
                        cx,
                        cy,
                        dw,
                        draw_h,
                        tx.rotation_rad,
                        eff_opacity,
                    );
                }
            }
            _ => {}
        }
    }
}

fn standing_pitch_squash(pitch_deg: f64) -> f32 {
    let p = pitch_deg.max(0.0) as f32;
    if p >= 25.0 {
        1.0
    } else {
        0.30 + 0.70 * (p / 25.0).clamp(0.0, 1.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_shadow_and_stem(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    vp: glam::Mat4,
    anchor: &Anchor,
    base_shadow_rx: f32,
    opacity: f32,
    w: f32,
    h: f32,
    rs: f32,
) {
    if (!anchor.show_shadow && !(anchor.show_stem && anchor.height > 0.5)) || opacity <= 0.001 {
        return;
    }
    let ground_world =
        lonlat_to_local_world_scaled(cam, anchor.lon, anchor.lat, 0.0, rs as f64);
    let Some((ground_pos, _)) = project_world_point(vp, ground_world, w, h) else {
        return;
    };

    if anchor.show_shadow {
        let height_factor = (1.0 - (anchor.height.max(0.0) as f32 / 600.0).min(0.45)).clamp(0.55, 1.0);
        let rx = (base_shadow_rx * height_factor).max(3.0 * rs);
        let ry = (rx * (cam.pitch as f32).to_radians().cos().max(0.22)).max(1.5 * rs);
        let shadow_alpha = (105.0 * opacity * (0.7 + 0.3 * height_factor)).clamp(0.0, 255.0) as u8;
        if shadow_alpha > 0 {
            draw_ellipse(pixmap, ground_pos.x, ground_pos.y, rx, ry, [0, 0, 0, shadow_alpha]);
        }
    }

    if anchor.show_stem && anchor.height > 0.5 {
        let top_world =
            lonlat_to_local_world_scaled(cam, anchor.lon, anchor.lat, anchor.height, rs as f64);
        if let Some((top_pos, _)) = project_world_point(vp, top_world, w, h) {
            let mut pb = PathBuilder::new();
            pb.move_to(ground_pos.x, ground_pos.y);
            pb.line_to(top_pos.x, top_pos.y);
            if let Some(stem_path) = pb.finish() {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(
                    255,
                    255,
                    255,
                    (200.0 * opacity).clamp(0.0, 255.0) as u8,
                ));
                paint.anti_alias = true;
                let stroke = Stroke {
                    width: (1.5 * rs).max(1.0),
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&stem_path, &paint, &stroke, Transform::identity(), None);
            }
            if let Some(dot) = PathBuilder::from_circle(ground_pos.x, ground_pos.y, (3.0 * rs).max(2.0)) {
                let mut paint = Paint::default();
                paint.set_color(Color::from_rgba8(
                    255,
                    255,
                    255,
                    (230.0 * opacity).clamp(0.0, 255.0) as u8,
                ));
                paint.anti_alias = true;
                pixmap.fill_path(&dot, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn draw_ellipse(pixmap: &mut Pixmap, cx: f32, cy: f32, rx: f32, ry: f32, color: [u8; 4]) {
    let k = 0.5522848_f32;
    let ox = rx * k;
    let oy = ry * k;
    let mut pb = PathBuilder::new();
    pb.move_to(cx - rx, cy);
    pb.cubic_to(cx - rx, cy - oy, cx - ox, cy - ry, cx, cy - ry);
    pb.cubic_to(cx + ox, cy - ry, cx + rx, cy - oy, cx + rx, cy);
    pb.cubic_to(cx + rx, cy + oy, cx + ox, cy + ry, cx, cy + ry);
    pb.cubic_to(cx - ox, cy + ry, cx - rx, cy + oy, cx - rx, cy);
    pb.close();
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        pixmap.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

/// Computes the cumulative animated anchor displacement `(dlon, dlat, dheight)` contributed
/// by a layer's parent chain at `time_s` (including parent `LayerKeyframe` and `FollowPath`
/// route motion). Cycle-safe with max depth 8.
pub fn resolve_parent_delta(layer: &Layer, layers: &[Layer], time_s: f64) -> (f64, f64, f64) {
    const MAX_DEPTH: usize = 8;
    let mut visited: Vec<&str> = Vec::with_capacity(MAX_DEPTH + 1);
    visited.push(layer.id.as_str());

    let mut total_dlon = 0.0_f64;
    let mut total_dlat = 0.0_f64;
    let mut total_dheight = 0.0_f64;
    let mut cur_parent_id = layer.parent_id.as_deref();

    for _ in 0..MAX_DEPTH {
        let Some(pid) = cur_parent_id else {
            break;
        };
        if visited.contains(&pid) {
            break;
        }
        let Some(parent) = layers.iter().find(|l| l.id == pid) else {
            break;
        };
        visited.push(parent.id.as_str());

        if let Some(base) = parent.anchor() {
            let mut eff = if let Some(k) = evaluate_layer_keyframe(&parent.keyframes, time_s) {
                Anchor {
                    lon: k.lon,
                    lat: k.lat,
                    height: k.height,
                    ..*base
                }
            } else {
                *base
            };
            if let LayerKind::Image { path_layer_id, .. } = &parent.kind {
                let (path_anchor, _) =
                    resolve_path_anchor(&eff, path_layer_id.as_deref(), layers, time_s);
                eff = path_anchor;
            }
            total_dlon += shortest_lon_delta(base.lon, eff.lon);
            total_dlat += eff.lat - base.lat;
            total_dheight += eff.height - base.height;
        }

        cur_parent_id = parent.parent_id.as_deref();
    }

    (total_dlon, total_dlat, total_dheight)
}

fn resolve_path_anchor(
    anchor: &Anchor,
    path_layer_id: Option<&str>,
    layers: &[Layer],
    time_s: f64,
) -> (Anchor, Option<f64>) {
    let Some(pid) = path_layer_id else {
        return (*anchor, None);
    };
    let Some(route_layer) = layers.iter().find(|l| l.id == pid) else {
        return (*anchor, None);
    };
    if let LayerKind::Route { points, .. } = &route_layer.kind {
        let span = (route_layer.out_s - route_layer.in_s).max(1e-6);
        let prog = ((time_s - route_layer.in_s) / span).clamp(0.0, 1.0);
        let (pos, heading) = sample_path_at(points, prog);
        return (
            Anchor {
                lon: pos[0],
                lat: pos[1],
                ..*anchor
            },
            Some(heading),
        );
    }
    (*anchor, None)
}

fn draw_pin(pixmap: &mut Pixmap, cx: f32, cy: f32, radius: f32, color: [u8; 4], opacity: f32) {
    // Soft outer halo
    if let Some(halo) = PathBuilder::from_circle(cx, cy, radius * 1.9) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(
            color[0],
            color[1],
            color[2],
            (70.0 * opacity).clamp(0.0, 255.0) as u8,
        ));
        p.anti_alias = true;
        pixmap.fill_path(&halo, &p, FillRule::Winding, Transform::identity(), None);
    }
    // White ring
    if let Some(outer) = PathBuilder::from_circle(cx, cy, radius + 2.5) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(
            255,
            255,
            255,
            (255.0 * opacity).clamp(0.0, 255.0) as u8,
        ));
        p.anti_alias = true;
        pixmap.fill_path(&outer, &p, FillRule::Winding, Transform::identity(), None);
    }
    // Core dot
    if let Some(inner) = PathBuilder::from_circle(cx, cy, radius) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        pixmap.fill_path(&inner, &p, FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_transformed(
    pixmap: &mut Pixmap,
    font: Option<&FontArc>,
    text: &str,
    cx: f32,
    baseline_y: f32,
    style: &TextStyle,
    rot_rad: f32,
    y_squash: f32,
) {
    let Some(font) = font else { return };
    let scale = PxScale::from(style.font_size);
    let scaled = font.as_scaled(scale);

    let mut total_w = 0.0_f32;
    for ch in text.chars() {
        let id = scaled.glyph_id(ch);
        total_w += scaled.h_advance(id);
    }

    let mut x = -total_w * 0.5;
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let data = pixmap.data_mut();
    let cos_r = rot_rad.cos();
    let sin_r = rot_rad.sin();

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, 0.0));
        x += scaled.h_advance(gid);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let lx = bounds.min.x + gx as f32;
                let ly = (bounds.min.y + gy as f32) * y_squash;
                let px = (cx + lx * cos_r - ly * sin_r).round() as i32;
                let py = (baseline_y + lx * sin_r + ly * cos_r).round() as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let a = (cov * (style.color[3] as f32 / 255.0)).clamp(0.0, 1.0);
                let idx = ((py * w + px) * 4) as usize;
                let inv = 1.0 - a;
                data[idx] = (data[idx] as f32 * inv + style.color[0] as f32 * a) as u8;
                data[idx + 1] = (data[idx + 1] as f32 * inv + style.color[1] as f32 * a) as u8;
                data[idx + 2] = (data[idx + 2] as f32 * inv + style.color[2] as f32 * a) as u8;
                data[idx + 3] = 255;
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_image_rotated(
    dst: &mut Pixmap,
    src: &RgbaImage,
    cx: f32,
    cy: f32,
    dw: f32,
    dh: f32,
    angle_rad: f32,
    opacity: f32,
) {
    if opacity <= 0.001 {
        return;
    }
    let w = dst.width() as i32;
    let h = dst.height() as i32;
    let half_diag = (dw * dw + dh * dh).sqrt() * 0.5;
    let x0 = (cx - half_diag).floor().max(0.0) as i32;
    let x1 = (cx + half_diag).ceil().min(w as f32) as i32;
    let y0 = (cy - half_diag).floor().max(0.0) as i32;
    let y1 = (cy + half_diag).ceil().min(h as f32) as i32;
    let cos_a = (-angle_rad).cos();
    let sin_a = (-angle_rad).sin();
    let sw = src.width() as f32;
    let sh = src.height() as f32;
    let data = dst.data_mut();

    for py in y0..y1 {
        for px in x0..x1 {
            let lx = px as f32 + 0.5 - cx;
            let ly = py as f32 + 0.5 - cy;
            let rx = lx * cos_a - ly * sin_a;
            let ry = lx * sin_a + ly * cos_a;
            let u = rx / dw + 0.5;
            let v = ry / dh + 0.5;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let p = src.get_pixel((u * sw) as u32, (v * sh) as u32).0;
            let a = (p[3] as f32 / 255.0) * opacity;
            if a <= 0.001 {
                continue;
            }
            let idx = ((py * w + px) * 4) as usize;
            let inv = 1.0 - a;
            data[idx] = (data[idx] as f32 * inv + p[0] as f32 * a) as u8;
            data[idx + 1] = (data[idx + 1] as f32 * inv + p[1] as f32 * a) as u8;
            data[idx + 2] = (data[idx + 2] as f32 * inv + p[2] as f32 * a) as u8;
            data[idx + 3] = 255;
        }
    }
}
