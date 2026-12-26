use crate::fonts::bundled_font;
use crate::terrain::ElevationField;
use crate::vector_pass::{blit_cover_fit_masked, resolve_overlay_image};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::RgbaImage;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tc_anim::anchor::{
    camera_view_proj, evaluate_layer_entrance, evaluate_layer_keyframe, evaluate_layer_motion,
    lonlat_to_local_world_scaled, project_anchor, project_anchor_with_globe, project_world_point,
    sample_path_at, slice_typewriter_text, viewport_scale, AnchorScreenTransform, GlobeCamera,
};
use tc_anim::camera::CameraState;
use tc_core::project::{
    Anchor, CalloutPreset, CalloutStyle, EntranceAnim, FontFamily, Layer, LayerKind,
    OrientationMode, PinMarkerStyle, ProjectionMode, Scene, TextStyle,
};
use tc_geo::projection::{shortest_lon_delta, subdivide_geodesic_segment, wrap_lon};
use tc_tiles::flags::FlagCache;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform,
};

pub struct AnchorAssets {
    images: HashMap<PathBuf, (Option<SystemTime>, Arc<RgbaImage>)>,
}

impl Default for AnchorAssets {
    fn default() -> Self {
        Self::new()
    }
}

impl AnchorAssets {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
        }
    }

    pub fn load_image(&mut self, path: &Path) -> Option<Arc<RgbaImage>> {
        let modified = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        if let Some((cached_mtime, img)) = self.images.get(path) {
            if cached_mtime.is_some() && *cached_mtime == modified {
                return Some(img.clone());
            }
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
            let mut raw = pm.take();
            // resvg outputs premultiplied RGBA; convert to straight RGBA to match image::open.
            for px in raw.chunks_exact_mut(4) {
                let a = px[3] as f32 / 255.0;
                if a > 0.0 && px[3] < 255 {
                    px[0] = ((px[0] as f32 / a).round()).clamp(0.0, 255.0) as u8;
                    px[1] = ((px[1] as f32 / a).round()).clamp(0.0, 255.0) as u8;
                    px[2] = ((px[2] as f32 / a).round()).clamp(0.0, 255.0) as u8;
                }
            }
            RgbaImage::from_raw(size.width().max(1), size.height().max(1), raw)?
        } else {
            image::open(path).ok()?.to_rgba8()
        };
        let arc = Arc::new(decoded);
        self.images
            .insert(path.to_path_buf(), (modified, arc.clone()));
        Some(arc)
    }
}

#[inline]
fn project_anchor_dispatch(
    globe_cam: Option<&GlobeCamera>,
    cam: &CameraState,
    anchor: &Anchor,
    heading: Option<f64>,
    w: f32,
    h: f32,
) -> Option<AnchorScreenTransform> {
    if let Some(gc) = globe_cam {
        project_anchor_with_globe(gc, anchor, heading)
    } else {
        project_anchor(cam, anchor, heading, w, h)
    }
}

#[inline]
fn standing_squash_dispatch(globe_cam: Option<&GlobeCamera>, anchor: &Anchor, pitch_deg: f64) -> f32 {
    if let Some(gc) = globe_cam {
        let p = gc.lonlat_to_world(anchor.lon, anchor.lat, anchor.height);
        let ndotv = gc.surface_ndotv(p);
        let local_pitch_deg = ndotv.acos().to_degrees();
        standing_pitch_squash(local_pitch_deg)
    } else {
        standing_pitch_squash(pitch_deg)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn render_anchor_layers(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    scene: &Scene,
    time_s: f64,
    assets: &mut AnchorAssets,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
    counter_time_s: Option<f64>,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;
    let vp = camera_view_proj(cam, w, h);
    let globe_cam = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    let gc_ref = globe_cam.as_ref();
    let elev_opt = elevation.filter(|e| !e.is_empty());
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
        let motion = evaluate_layer_motion(layer, time_s, rs);
        let parent_delta = resolve_parent_delta(layer, layers, time_s);
        let kf = evaluate_layer_keyframe(&layer.keyframes, time_s);
        let kf_scale = kf.as_ref().map(|k| k.scale.max(0.05)).unwrap_or(1.0);
        let kf_alpha = kf.as_ref().map(|k| k.opacity.clamp(0.0, 1.0)).unwrap_or(1.0);
        let eff_opacity = (kf_alpha * opacity_mul * motion.pulse_mul).clamp(0.0, 1.0);
        if eff_opacity <= 0.001 {
            continue;
        }
        let eff_scale_mul = kf_scale * pop_scale;
        let is_typewriter = layer.entrance_anim == EntranceAnim::Typewriter;
        let tracking_add = motion.tracking_add_px;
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
            a.height += parent_delta.2 + motion.height_add_px;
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
                marker_style,
                pulse_enabled,
                pulse_period_s,
                pulse_max_radius_px,
                pulse_rings,
            } => {
                let eff = apply_delta(override_anchor(anchor));
                let ground_h_px =
                    elev_opt.map_or(0.0, |e| e.ground_height_px(eff.lon, eff.lat, cam, gc_ref));
                let draped = Anchor {
                    height: eff.height + ground_h_px,
                    ..eff
                };
                let zs = zoom_scale(&eff);
                if let Some(tx) = project_anchor_dispatch(gc_ref, cam, &draped, None, w, h) {
                    let s = tx.scale * eff_scale_mul * zs * rs;
                    let r = (*radius_px * s).clamp(2.0, 256.0 * rs);
                    draw_shadow_and_stem(
                        pixmap,
                        gc_ref,
                        cam,
                        vp,
                        &eff,
                        ground_h_px,
                        (r * 1.15).max(5.0 * rs),
                        eff_opacity,
                        w,
                        h,
                        rs,
                    );
                    let squash = standing_squash_dispatch(gc_ref, &eff, cam.pitch);
                    let base_x = tx.screen_pos.x + motion.offset_px[0];
                    let base_y = tx.screen_pos.y + motion.offset_px[1];
                    let (pin_cx, pin_cy) = if eff.orientation == OrientationMode::Standing3D {
                        let lift = r * squash + 2.0 * rs;
                        (
                            base_x + lift * tx.rotation_rad.sin(),
                            base_y - lift * tx.rotation_rad.cos(),
                        )
                    } else {
                        (base_x, base_y)
                    };
                    let elapsed_s = (time_s - layer.in_s).max(0.0);
                    if *pulse_enabled && *marker_style != PinMarkerStyle::Shockwave {
                        let pulse_y_squash = if eff.orientation == OrientationMode::FlatOnMap {
                            if let Some(gc) = gc_ref {
                                let p = gc.lonlat_to_world(eff.lon, eff.lat, eff.height);
                                (gc.surface_ndotv(p) as f32).clamp(0.25, 1.0)
                            } else {
                                (cam.pitch as f32).to_radians().cos().clamp(0.25, 1.0)
                            }
                        } else {
                            1.0
                        };
                        let max_r = (*pulse_max_radius_px * s).clamp(0.0, 512.0 * rs);
                        draw_pin_pulse_rings(
                            pixmap,
                            pin_cx,
                            pin_cy,
                            r,
                            max_r,
                            *pulse_period_s,
                            *pulse_rings,
                            elapsed_s,
                            *color,
                            eff_opacity,
                            pulse_y_squash,
                            s,
                            rs,
                        );
                    }
                    let mut col = *color;
                    col[3] = (col[3] as f32 * eff_opacity) as u8;
                    match *marker_style {
                        PinMarkerStyle::Dot => draw_pin(pixmap, pin_cx, pin_cy, r, col, eff_opacity),
                        PinMarkerStyle::TargetReticle => {
                            draw_pin_target_reticle(pixmap, pin_cx, pin_cy, r, col, eff_opacity, elapsed_s, rs);
                        }
                        PinMarkerStyle::Shockwave => {
                            let max_r = (*pulse_max_radius_px * s).max(r * 2.6).clamp(10.0 * rs, 512.0 * rs);
                            draw_pin_shockwave(
                                pixmap,
                                pin_cx,
                                pin_cy,
                                r,
                                max_r,
                                *pulse_period_s,
                                elapsed_s,
                                col,
                                eff_opacity,
                                rs,
                            );
                        }
                    }
                    if !label.is_empty() && s > 0.08 * rs {
                        let style = TextStyle {
                            font_family: FontFamily::Sans,
                            color: [255, 255, 255, (255.0 * eff_opacity) as u8],
                            font_size: (24.0 * s).clamp(4.0, 320.0 * rs),
                            stroke_color: [0, 0, 0, (220.0 * eff_opacity) as u8],
                            stroke_width: 3.0 * rs,
                            letter_spacing: 0.0,
                        };
                        let (lbl_x, lbl_y, lbl_rot, lbl_squash) =
                            if eff.orientation == OrientationMode::Standing3D {
                                let gap = r + 6.0 * s.min(1.5 * rs);
                                (
                                    pin_cx + gap * tx.rotation_rad.sin(),
                                    pin_cy - gap * tx.rotation_rad.cos(),
                                    tx.rotation_rad,
                                    squash,
                                )
                            } else {
                                (
                                    pin_cx,
                                    pin_cy - r - 6.0 * s.min(1.5 * rs),
                                    0.0,
                                    1.0,
                                )
                            };
                        draw_text_transformed_tracked(
                            pixmap,
                            bundled_font(FontFamily::Sans),
                            label,
                            lbl_x,
                            lbl_y,
                            &style,
                            lbl_rot,
                            lbl_squash,
                            0.0,
                        );
                    }
                }
            }
            LayerKind::Text {
                text,
                anchor,
                style,
                path_points,
            } => {
                let eff = apply_delta(override_anchor(anchor));
                let ground_h_px =
                    elev_opt.map_or(0.0, |e| e.ground_height_px(eff.lon, eff.lat, cam, gc_ref));
                let draped = Anchor {
                    height: eff.height + ground_h_px,
                    ..eff
                };
                let zs = zoom_scale(&eff);
                let shown_text = if is_typewriter {
                    slice_typewriter_text(text, motion.char_frac)
                } else {
                    text.as_str()
                };
                if path_points.len() >= 2 && !shown_text.is_empty() {
                    let screen_pts = project_text_path_screen(
                        cam,
                        vp,
                        gc_ref,
                        path_points,
                        elev_opt,
                        w,
                        h,
                        rs,
                    );
                    if screen_pts.len() >= 2 {
                        let fs = (style.font_size * eff_scale_mul * zs * rs).clamp(4.0, 260.0 * rs);
                        let mut c = style.color;
                        c[3] = (c[3] as f32 * eff_opacity) as u8;
                        let mut sc = style.stroke_color;
                        sc[3] = (sc[3] as f32 * eff_opacity) as u8;
                        let scaled = TextStyle {
                            color: c,
                            stroke_color: sc,
                            font_size: fs,
                            stroke_width: style.stroke_width * rs,
                            letter_spacing: style.letter_spacing * rs + tracking_add,
                            ..style.clone()
                        };
                        draw_text_along_path(
                            pixmap,
                            bundled_font(style.font_family),
                            shown_text,
                            &screen_pts,
                            &scaled,
                            motion.offset_px,
                        );
                    }
                } else if let Some(tx) = project_anchor_dispatch(gc_ref, cam, &draped, None, w, h) {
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
                        let shadow_rx = text_shadow_radius_px(fs, text.chars().count(), rs);
                        draw_shadow_and_stem(
                            pixmap,
                            gc_ref,
                            cam,
                            vp,
                            &eff,
                            ground_h_px,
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
                                if let Some(gc) = gc_ref {
                                    let p = gc.lonlat_to_world(eff.lon, eff.lat, eff.height);
                                    (gc.surface_ndotv(p) as f32).clamp(0.25, 1.0)
                                } else {
                                    (cam.pitch as f32).to_radians().cos().clamp(0.25, 1.0)
                                }
                            }
                            OrientationMode::Standing3D => {
                                standing_squash_dispatch(gc_ref, &eff, cam.pitch)
                            }
                            _ => 1.0,
                        };
                        if !shown_text.is_empty() {
                            draw_text_transformed_tracked(
                                pixmap,
                                bundled_font(style.font_family),
                                shown_text,
                                tx.screen_pos.x + motion.offset_px[0],
                                tx.screen_pos.y + motion.offset_px[1],
                                &scaled,
                                tx.rotation_rad,
                                pitch_squash,
                                tracking_add + style.letter_spacing * tx.scale * eff_scale_mul * zs * rs,
                            );
                        }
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
                let ground_h_px = elev_opt.map_or(0.0, |e| {
                    e.ground_height_px(effective_anchor.lon, effective_anchor.lat, cam, gc_ref)
                });
                let draped = Anchor {
                    height: effective_anchor.height + ground_h_px,
                    ..effective_anchor
                };
                if let (Some(tx), Some(img)) = (
                    project_anchor_dispatch(gc_ref, cam, &draped, heading, w, h),
                    assets.load_image(path),
                ) {
                    let dw = (*width_px * tx.scale * eff_scale_mul * zs * rs).max(1.0);
                    let dh = (*height_px * tx.scale * eff_scale_mul * zs * rs).max(1.0);
                    draw_shadow_and_stem(
                        pixmap,
                        gc_ref,
                        cam,
                        vp,
                        &effective_anchor,
                        ground_h_px,
                        (dw * 0.45).clamp(8.0 * rs, 200.0 * rs),
                        eff_opacity,
                        w,
                        h,
                        rs,
                    );
                    let base_x = tx.screen_pos.x + motion.offset_px[0];
                    let base_y = tx.screen_pos.y + motion.offset_px[1];
                    let (cx, cy, draw_h) = if effective_anchor.orientation == OrientationMode::Standing3D {
                        let dh_eff = (dh * standing_squash_dispatch(gc_ref, &effective_anchor, cam.pitch)).max(1.0);
                        // Position bottom-center at `tx.screen_pos` so standing image rests on ground/stem.
                        let cx = base_x + dh_eff * 0.5 * tx.rotation_rad.sin();
                        let cy = base_y - dh_eff * 0.5 * tx.rotation_rad.cos();
                        (cx, cy, dh_eff)
                    } else {
                        (base_x, base_y, dh)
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
            LayerKind::Callout {
                title,
                subtitle,
                anchor,
                style,
            } => {
                let eff = apply_delta(override_anchor(anchor));
                let ground_h_px =
                    elev_opt.map_or(0.0, |e| e.ground_height_px(eff.lon, eff.lat, cam, gc_ref));
                let draped = Anchor {
                    height: eff.height + ground_h_px,
                    ..eff
                };
                let zs = zoom_scale(&eff);
                if let Some(tx) = project_anchor_dispatch(gc_ref, cam, &draped, None, w, h) {
                    let s = tx.scale * eff_scale_mul * zs * rs;
                    if s > 0.01 && s <= 12.0 * rs.max(1.0) {
                        draw_shadow_and_stem(
                            pixmap,
                            gc_ref,
                            cam,
                            vp,
                            &eff,
                            ground_h_px,
                            10.0 * s,
                            eff_opacity,
                            w,
                            h,
                            rs,
                        );
                        let eff_counter_t = if style.preset == CalloutPreset::Counter {
                            counter_time_s.unwrap_or(time_s)
                        } else {
                            time_s
                        };
                        let progress = ((eff_counter_t - layer.in_s)
                            / (layer.out_s - layer.in_s).max(1e-6))
                        .clamp(0.0, 1.0);
                        let (shown_title, shown_subtitle) = if is_typewriter {
                            let t_len = title.chars().count();
                            let s_len = subtitle.chars().count();
                            let total = t_len + s_len;
                            if total == 0 {
                                ("", "")
                            } else {
                                let keep = ((total as f32) * motion.char_frac.clamp(0.0, 1.0))
                                    .round() as usize;
                                let t_frac = if t_len > 0 {
                                    (keep.min(t_len) as f32) / (t_len as f32)
                                } else {
                                    1.0
                                };
                                let s_frac = if s_len > 0 {
                                    (keep.saturating_sub(t_len).min(s_len) as f32) / (s_len as f32)
                                } else {
                                    1.0
                                };
                                (
                                    slice_typewriter_text(title, t_frac),
                                    slice_typewriter_text(subtitle, s_frac),
                                )
                            }
                        } else {
                            (title.as_str(), subtitle.as_str())
                        };
                        draw_callout_layer(
                            pixmap,
                            bundled_font(style.font_family),
                            tx.screen_pos.x + motion.offset_px[0],
                            tx.screen_pos.y + motion.offset_px[1],
                            shown_title,
                            shown_subtitle,
                            style,
                            s,
                            eff_opacity,
                            progress,
                            assets,
                            flags,
                            rt,
                        );
                    }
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

/// Computes a compact, proportional ground shadow horizontal radius for text labels.
pub fn text_shadow_radius_px(fs: f32, char_count: usize, rs: f32) -> f32 {
    ((fs * 0.65) + (char_count.min(10) as f32) * fs * 0.08).clamp(8.0 * rs, 36.0 * rs)
}

#[allow(clippy::too_many_arguments)]
fn draw_shadow_and_stem(
    pixmap: &mut Pixmap,
    globe_cam: Option<&GlobeCamera>,
    cam: &CameraState,
    vp: glam::Mat4,
    anchor: &Anchor,
    ground_h_px: f64,
    base_shadow_rx: f32,
    opacity: f32,
    w: f32,
    h: f32,
    rs: f32,
) {
    if (!anchor.show_shadow && !(anchor.show_stem && anchor.height > 0.5)) || opacity <= 0.001 {
        return;
    }
    let ground_opt = if let Some(gc) = globe_cam {
        gc.project_lonlat(anchor.lon, anchor.lat, ground_h_px)
    } else {
        let ground_world =
            lonlat_to_local_world_scaled(cam, anchor.lon, anchor.lat, ground_h_px, rs as f64);
        project_world_point(vp, ground_world, w, h)
    };
    let Some((ground_pos, _)) = ground_opt else {
        return;
    };

    if anchor.show_shadow {
        let height_factor = (1.0 - (anchor.height.max(0.0) as f32 / 600.0).min(0.45)).clamp(0.55, 1.0);
        let rx = (base_shadow_rx * height_factor).max(3.0 * rs);
        let ry_cos = if let Some(gc) = globe_cam {
            gc.surface_ndotv(gc.lonlat_to_world(anchor.lon, anchor.lat, ground_h_px)) as f32
        } else {
            (cam.pitch as f32).to_radians().cos()
        };
        let ry = (rx * ry_cos.max(0.22)).max(1.5 * rs);
        let shadow_alpha = (105.0 * opacity * (0.7 + 0.3 * height_factor)).clamp(0.0, 255.0) as u8;
        if shadow_alpha > 0 {
            draw_ellipse(pixmap, ground_pos.x, ground_pos.y, rx, ry, [0, 0, 0, shadow_alpha]);
        }
    }

    if anchor.show_stem && anchor.height > 0.5 {
        let top_h = ground_h_px + anchor.height;
        let top_opt = if let Some(gc) = globe_cam {
            gc.project_lonlat(anchor.lon, anchor.lat, top_h)
        } else {
            let top_world =
                lonlat_to_local_world_scaled(cam, anchor.lon, anchor.lat, top_h, rs as f64);
            project_world_point(vp, top_world, w, h)
        };
        if let Some((top_pos, _)) = top_opt {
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

fn ellipse_path(cx: f32, cy: f32, rx: f32, ry: f32) -> Option<tiny_skia::Path> {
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
    pb.finish()
}

fn draw_ellipse(pixmap: &mut Pixmap, cx: f32, cy: f32, rx: f32, ry: f32, color: [u8; 4]) {
    if let Some(path) = ellipse_path(cx, cy, rx, ry) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        pixmap.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn stroke_ellipse(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    width: f32,
    color: [u8; 4],
) {
    if let Some(path) = ellipse_path(cx, cy, rx, ry) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), None);
    }
}

/// Renders staggered expanding radar pulse rings behind a pin marker.
#[allow(clippy::too_many_arguments)]
pub fn draw_pin_pulse_rings(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    base_r: f32,
    max_r: f32,
    period_s: f32,
    rings: u8,
    elapsed_s: f64,
    color: [u8; 4],
    opacity: f32,
    y_squash: f32,
    s: f32,
    rs: f32,
) {
    if opacity <= 0.001 || color[3] == 0 {
        return;
    }
    let ring_count = rings.clamp(1, 4);
    let period = period_s.clamp(0.3, 6.0) as f64;
    let t_nonneg = elapsed_s.max(0.0);
    let squash = y_squash.clamp(0.15, 1.0);
    let span = (max_r - base_r).max(2.0 * rs);

    for k in 0..ring_count {
        let phase = ((t_nonneg / period) + k as f64 / ring_count as f64).fract() as f32;
        let eased = 1.0 - (1.0 - phase).powi(2);
        let ring_r = base_r + span * eased;
        let alpha =
            ((1.0 - phase).powf(1.6) * 0.85 * opacity * (color[3] as f32 / 255.0)).clamp(0.0, 1.0);
        let alpha_u8 = (alpha * 255.0).round() as u8;
        if alpha_u8 == 0 || ring_r <= 0.5 {
            continue;
        }
        let stroke_w = (2.2 * s).clamp(1.0 * rs, 5.0 * rs) * (1.0 - phase * 0.4);
        stroke_ellipse(
            pixmap,
            cx,
            cy,
            ring_r,
            ring_r * squash,
            stroke_w.max(0.5),
            [color[0], color[1], color[2], alpha_u8],
        );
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

/// Smoothly interpolates `start -> end` over `progress` in `[0.0, 1.0]` with ease-out cubic
/// and formats the value using `decimals` (`0..=2`), `prefix`, and `suffix`.
pub fn format_callout_counter(
    start: f64,
    end: f64,
    decimals: u8,
    prefix: &str,
    suffix: &str,
    progress: f64,
) -> String {
    let p = progress.clamp(0.0, 1.0);
    let eased = 1.0 - (1.0 - p).powi(3);
    let raw = start + (end - start) * eased;
    let dec = decimals.min(2) as usize;
    let threshold = 0.5 * 10_f64.powi(-(dec as i32));
    let val = if raw.abs() < threshold { 0.0 } else { raw };
    format!("{prefix}{val:.dec$}{suffix}")
}

fn format_stat_value(val: f64) -> String {
    if !val.is_finite() {
        return "0".into();
    }
    if val.abs() >= 100.0 || (val - val.round()).abs() < 0.05 {
        format!("{:.0}", val.round())
    } else {
        format!("{val:.1}")
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_callout_layer(
    pixmap: &mut Pixmap,
    font: &FontArc,
    ax: f32,
    ay: f32,
    title: &str,
    subtitle: &str,
    style: &CalloutStyle,
    s: f32,
    opacity: f32,
    progress: f64,
    assets: &mut AnchorAssets,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) {
    let mod_a = |c: [u8; 4], mul: f32| -> [u8; 4] {
        [
            c[0],
            c[1],
            c[2],
            (c[3] as f32 * opacity * mul).clamp(0.0, 255.0) as u8,
        ]
    };
    let bg = mod_a(style.bg_color, 1.0);
    let accent = mod_a(style.accent_color, 1.0);
    let text_col = mod_a(style.text_color, 1.0);
    let sub_col = mod_a(style.text_color, 0.78);
    let shadow_col = [0, 0, 0, (190.0 * opacity).clamp(0.0, 255.0) as u8];
    let ox = style.offset_px[0] * s;
    let oy = style.offset_px[1] * s;
    let ex = ax + ox;
    let ey = ay + oy;
    let offset_len = style.offset_px[0].hypot(style.offset_px[1]);
    let line_w = (2.0 * s).max(1.25);
    let dot_r = (4.5 * s).max(2.5);
    let side_dir = if ox >= 0.0 { 1.0 } else { -1.0 };

    match style.preset {
        CalloutPreset::Card => {
            let fs = (style.font_size * s).max(6.0);
            let sub_fs = (fs * 0.68).max(5.0);
            let pad_x = fs * 0.62;
            let pad_y = fs * 0.44;
            let bar_w = (3.5 * s).max(2.0);
            let title_w = measure_text_width(font, title, fs);
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let content_w = title_w.max(sub_w).max(fs * 2.4);
            let card_w = content_w + pad_x * 2.0 + bar_w;
            let gap = if subtitle.is_empty() { 0.0 } else { fs * 0.24 };
            let sub_h = if subtitle.is_empty() { 0.0 } else { sub_fs * 1.1 };
            let card_h = pad_y * 2.0 + fs * 1.05 + gap + sub_h;
            let radius = (fs * 0.26).clamp(2.0, card_h * 0.3);

            draw_elbow_leader(pixmap, ax, ay, ex, ey, side_dir, line_w, accent);
            draw_callout_anchor_dot(pixmap, ax, ay, dot_r, accent, bg);

            let card_x = if side_dir >= 0.0 { ex } else { ex - card_w };
            let card_y = ey - card_h * 0.5;
            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.0 * s).max(0.75),
                mod_a(style.accent_color, 0.35),
            );
            // Left-side accent strip anchors the elbow leader directly to the card edge.
            let bar_x = if side_dir >= 0.0 {
                card_x
            } else {
                card_x + card_w - bar_w
            };
            fill_rounded_rect(
                pixmap,
                bar_x,
                card_y + radius * 0.35,
                bar_w,
                (card_h - radius * 0.7).max(2.0),
                (bar_w * 0.45).max(1.0),
                accent,
            );

            let tx_left = if side_dir >= 0.0 {
                card_x + bar_w + pad_x
            } else {
                card_x + pad_x
            };
            let title_base_y = card_y + pad_y + fs * 0.80;
            draw_text_aligned(pixmap, font, title, tx_left, title_base_y, fs, text_col, false);
            if !subtitle.is_empty() {
                let sub_base_y = title_base_y + gap + sub_fs * 0.82;
                draw_text_aligned(
                    pixmap,
                    font,
                    subtitle,
                    tx_left,
                    sub_base_y,
                    sub_fs,
                    sub_col,
                    false,
                );
            }
        }
        CalloutPreset::LeaderLabel => {
            let fs = (style.font_size * s).max(6.0);
            let sub_fs = (fs * 0.66).max(5.0);
            let title_w = measure_text_width(font, title, fs);
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let rule_w = title_w.max(sub_w).max(fs * 2.5) + fs * 0.5;
            let rule_end_x = ex + side_dir * rule_w;
            let text_left = if side_dir >= 0.0 {
                ex + fs * 0.12
            } else {
                rule_end_x + fs * 0.12
            };

            draw_elbow_leader(pixmap, ax, ay, ex, ey, side_dir, line_w, accent);
            draw_line_segment(pixmap, ex, ey, rule_end_x, ey, (2.2 * s).max(1.5), accent);
            draw_callout_anchor_dot(pixmap, ax, ay, dot_r, accent, bg);

            let title_base_y = ey - fs * 0.28;
            draw_text_aligned(
                pixmap,
                font,
                title,
                text_left + (1.0 * s).max(0.7),
                title_base_y + (1.0 * s).max(0.7),
                fs,
                shadow_col,
                false,
            );
            draw_text_aligned(pixmap, font, title, text_left, title_base_y, fs, text_col, false);
            if !subtitle.is_empty() {
                let sub_base_y = ey + sub_fs * 1.05;
                draw_text_aligned(
                    pixmap,
                    font,
                    subtitle,
                    text_left + (1.0 * s).max(0.7),
                    sub_base_y + (1.0 * s).max(0.7),
                    sub_fs,
                    shadow_col,
                    false,
                );
                draw_text_aligned(
                    pixmap,
                    font,
                    subtitle,
                    text_left,
                    sub_base_y,
                    sub_fs,
                    sub_col,
                    false,
                );
            }
        }
        CalloutPreset::EraBadge => {
            let fs = (style.font_size * 1.6 * s).max(8.0);
            let sub_fs = (style.font_size * 0.72 * s).max(6.0);
            let pad_x = fs * 0.65;
            let pad_y = fs * 0.36;
            let title_w = measure_text_width(font, title, fs);
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let card_w = title_w.max(sub_w).max(fs * 2.2) + pad_x * 2.0;
            let gap = if subtitle.is_empty() { 0.0 } else { sub_fs * 0.35 };
            let sub_h = if subtitle.is_empty() { 0.0 } else { sub_fs * 1.05 };
            let card_h = pad_y * 2.0 + fs * 0.96 + gap + sub_h;
            let radius = (card_h * 0.26).clamp(4.0, 48.0 * s.max(1.0));
            let card_x = ex - card_w * 0.5;
            let card_y = ey - card_h * 0.5;

            if offset_len > 20.0 {
                let join_x = ex.clamp(card_x, card_x + card_w);
                let join_y = if ay > ey { card_y + card_h } else { card_y };
                draw_line_segment(
                    pixmap,
                    ax,
                    ay,
                    join_x,
                    join_y,
                    (1.5 * s).max(1.0),
                    mod_a(style.accent_color, 0.75),
                );
                draw_callout_anchor_dot(pixmap, ax, ay, dot_r * 0.85, accent, bg);
            }

            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (2.2 * s).max(1.5),
                accent,
            );
            let title_base_y = card_y + pad_y + fs * 0.76;
            draw_text_aligned(pixmap, font, title, ex, title_base_y, fs, text_col, true);
            if !subtitle.is_empty() {
                let sub_base_y = title_base_y + gap + sub_fs * 0.85;
                draw_text_aligned(pixmap, font, subtitle, ex, sub_base_y, sub_fs, sub_col, true);
            }
        }
        CalloutPreset::Counter => {
            let value_str = format_callout_counter(
                style.counter_start,
                style.counter_end,
                style.counter_decimals,
                &style.counter_prefix,
                &style.counter_suffix,
                progress,
            );
            let val_fs = (style.font_size * 1.5 * s).max(8.0);
            let title_fs = (style.font_size * 0.78 * s).max(6.0);
            let sub_fs = (style.font_size * 0.62 * s).max(5.0);
            let pad_x = val_fs * 0.62;
            let pad_y = val_fs * 0.38;
            let val_w = measure_text_width(font, &value_str, val_fs);
            let title_w = if title.is_empty() {
                0.0
            } else {
                measure_text_width(font, title, title_fs)
            };
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let card_w = val_w.max(title_w).max(sub_w).max(val_fs * 2.2) + pad_x * 2.0;
            let title_gap = if title.is_empty() { 0.0 } else { title_fs * 0.32 };
            let title_h = if title.is_empty() { 0.0 } else { title_fs * 1.05 };
            let sub_gap = if subtitle.is_empty() { 0.0 } else { sub_fs * 0.25 };
            let sub_h = if subtitle.is_empty() { 0.0 } else { sub_fs * 1.05 };
            let bar_h = (3.5 * s).max(2.0);
            let card_h = bar_h + pad_y * 2.0 + val_fs * 0.96 + title_gap + title_h + sub_gap + sub_h;
            let radius = (val_fs * 0.22).clamp(3.0, card_h * 0.25);
            let card_x = ex - card_w * 0.5;
            let card_y = ey - card_h * 0.5;

            if offset_len > 20.0 {
                let (join_x, join_y, use_elbow, actual_dir) =
                    counter_leader_target(ax, ex, ey, card_x, card_y, card_w, card_h, ox, oy);
                if use_elbow {
                    draw_elbow_leader(pixmap, ax, ay, join_x, join_y, actual_dir, line_w, accent);
                } else {
                    draw_line_segment(pixmap, ax, ay, join_x, join_y, line_w, accent);
                }
                draw_callout_anchor_dot(pixmap, ax, ay, dot_r, accent, bg);
            }

            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.2 * s).max(0.8),
                mod_a(style.accent_color, 0.45),
            );
            fill_rounded_rect(
                pixmap,
                card_x + radius * 0.5,
                card_y,
                (card_w - radius).max(2.0),
                bar_h,
                (bar_h * 0.45).max(1.0),
                accent,
            );

            let val_base_y = card_y + bar_h + pad_y + val_fs * 0.78;
            draw_text_aligned(pixmap, font, &value_str, ex, val_base_y, val_fs, text_col, true);
            let mut cur_y = val_base_y;
            if !title.is_empty() {
                cur_y += title_gap + title_fs * 0.85;
                draw_text_aligned(pixmap, font, title, ex, cur_y, title_fs, accent, true);
            }
            if !subtitle.is_empty() {
                cur_y += sub_gap + sub_fs * 0.85;
                draw_text_aligned(pixmap, font, subtitle, ex, cur_y, sub_fs, sub_col, true);
            }
        }
        CalloutPreset::FlagCard => {
            let fs = (style.font_size * s).max(6.0);
            let sub_fs = (fs * 0.66).max(5.0);
            let pad_x = fs * 0.56;
            let pad_y = fs * 0.44;
            let thumb_h = (fs * 1.95).max(18.0 * s);
            let thumb_w = thumb_h * 1.5;
            let thumb_gap = fs * 0.52;
            let title_w = measure_text_width(font, title, fs);
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let text_w = title_w.max(sub_w).max(fs * 2.4);
            let card_w = pad_x * 2.0 + thumb_w + thumb_gap + text_w;
            let gap = if subtitle.is_empty() { 0.0 } else { fs * 0.24 };
            let sub_h = if subtitle.is_empty() { 0.0 } else { sub_fs * 1.1 };
            let text_block_h = fs * 1.05 + gap + sub_h;
            let card_h = pad_y * 2.0 + thumb_h.max(text_block_h);
            let radius = (fs * 0.28).clamp(2.5, card_h * 0.28);

            draw_elbow_leader(pixmap, ax, ay, ex, ey, side_dir, line_w, accent);
            draw_callout_anchor_dot(pixmap, ax, ay, dot_r, accent, bg);

            let card_x = if side_dir >= 0.0 { ex } else { ex - card_w };
            let card_y = ey - card_h * 0.5;
            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.2 * s).max(0.8),
                mod_a(style.accent_color, 0.48),
            );

            let thumb_x = card_x + pad_x;
            let thumb_y = card_y + (card_h - thumb_h) * 0.5;
            let thumb_r = (fs * 0.16).clamp(1.5, thumb_h * 0.2);
            let thumb_img = resolve_overlay_image(
                style.image_path.as_deref(),
                style.flag_code.as_deref(),
                assets,
                flags,
                rt,
            );
            if let Some(img) = thumb_img {
                if let (Some(thumb_path), Some(bounds), Some(mut mask)) = (
                    rounded_rect_path(thumb_x, thumb_y, thumb_w, thumb_h, thumb_r),
                    Rect::from_xywh(thumb_x, thumb_y, thumb_w, thumb_h),
                    Mask::new(pixmap.width(), pixmap.height()),
                ) {
                    mask.fill_path(&thumb_path, FillRule::Winding, true, Transform::identity());
                    blit_cover_fit_masked(
                        pixmap,
                        &img,
                        bounds,
                        &mask,
                        opacity,
                        1.0,
                        [0.0, 0.0],
                        true,
                        tc_core::project::BlendModeKind::Normal,
                    );
                }
                stroke_rounded_rect(
                    pixmap,
                    thumb_x,
                    thumb_y,
                    thumb_w,
                    thumb_h,
                    thumb_r,
                    (1.0 * s).max(0.75),
                    mod_a(style.text_color, 0.25),
                );
            } else {
                fill_rounded_rect(
                    pixmap,
                    thumb_x,
                    thumb_y,
                    thumb_w,
                    thumb_h,
                    thumb_r,
                    mod_a(style.accent_color, 0.22),
                );
                stroke_rounded_rect(
                    pixmap,
                    thumb_x,
                    thumb_y,
                    thumb_w,
                    thumb_h,
                    thumb_r,
                    (1.2 * s).max(0.8),
                    accent,
                );
                let monogram: String = style
                    .flag_code
                    .as_deref()
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or(title)
                    .trim()
                    .chars()
                    .take(2)
                    .collect::<String>()
                    .to_ascii_uppercase();
                let mono = if monogram.is_empty() { "FL" } else { monogram.as_str() };
                let m_fs = (thumb_h * 0.44).max(7.0);
                draw_text_aligned(
                    pixmap,
                    font,
                    mono,
                    thumb_x + thumb_w * 0.5,
                    thumb_y + thumb_h * 0.5 + m_fs * 0.34,
                    m_fs,
                    accent,
                    true,
                );
            }

            let tx_left = thumb_x + thumb_w + thumb_gap;
            let text_top = card_y + (card_h - text_block_h) * 0.5;
            let title_base_y = text_top + fs * 0.80;
            draw_text_aligned(pixmap, font, title, tx_left, title_base_y, fs, text_col, false);
            if !subtitle.is_empty() {
                let sub_base_y = title_base_y + gap + sub_fs * 0.82;
                draw_text_aligned(
                    pixmap,
                    font,
                    subtitle,
                    tx_left,
                    sub_base_y,
                    sub_fs,
                    sub_col,
                    false,
                );
            }
        }
        CalloutPreset::StatBar => {
            let fs = (style.font_size * 0.86 * s).max(6.5);
            let lbl_fs = (fs * 0.72).max(5.5);
            let pad_x = fs * 0.70;
            let pad_y = fs * 0.52;
            let bar_h = (fs * 0.52).max(4.0);
            let row_gap = fs * 0.46;
            let header_gap = if title.is_empty() { 0.0 } else { fs * 0.50 };
            let eased = 1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3);

            let lbl_a = if style.stat_a_label.trim().is_empty() {
                "A"
            } else {
                style.stat_a_label.trim()
            };
            let lbl_b = if style.stat_b_label.trim().is_empty() {
                "B"
            } else {
                style.stat_b_label.trim()
            };
            let val_a_cur = style.stat_a_value.max(0.0) * eased;
            let val_b_cur = style.stat_b_value.max(0.0) * eased;
            let val_a_str = format_stat_value(val_a_cur);
            let val_b_str = format_stat_value(val_b_cur);
            let val_a_full = format_stat_value(style.stat_a_value.max(0.0));
            let val_b_full = format_stat_value(style.stat_b_value.max(0.0));
            let max_val = style.stat_a_value.abs().max(style.stat_b_value.abs()).max(1e-6);
            let frac_a = (style.stat_a_value.max(0.0) / max_val).clamp(0.0, 1.0) as f32 * eased as f32;
            let frac_b = (style.stat_b_value.max(0.0) / max_val).clamp(0.0, 1.0) as f32 * eased as f32;

            let title_w = if title.is_empty() {
                0.0
            } else {
                measure_text_width(font, title, fs)
            };
            let lbl_w_max = measure_text_width(font, lbl_a, lbl_fs)
                .max(measure_text_width(font, lbl_b, lbl_fs));
            let val_w_max = measure_text_width(font, &val_a_full, lbl_fs)
                .max(measure_text_width(font, &val_b_full, lbl_fs));
            let track_min_w = (fs * 7.2).max(90.0 * s);
            let inner_w = title_w.max(lbl_w_max + val_w_max + fs * 1.4).max(track_min_w);
            let card_w = inner_w + pad_x * 2.0;
            let header_h = if title.is_empty() { 0.0 } else { fs * 1.05 };
            let row_h = lbl_fs * 1.02 + fs * 0.22 + bar_h;
            let card_h = pad_y * 2.0 + header_h + header_gap + row_h * 2.0 + row_gap;
            let radius = (fs * 0.28).clamp(2.5, card_h * 0.22);

            draw_elbow_leader(pixmap, ax, ay, ex, ey, side_dir, line_w, accent);
            draw_callout_anchor_dot(pixmap, ax, ay, dot_r, accent, bg);

            let card_x = if side_dir >= 0.0 { ex } else { ex - card_w };
            let card_y = ey - card_h * 0.5;
            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.2 * s).max(0.8),
                mod_a(style.accent_color, 0.42),
            );

            let left = card_x + pad_x;
            let mut cur_y = card_y + pad_y;
            if !title.is_empty() {
                draw_text_aligned(pixmap, font, title, left, cur_y + fs * 0.80, fs, text_col, false);
                cur_y += header_h + header_gap;
            }

            let track_col = mod_a([255, 255, 255, 36], 1.0);
            let bar_b_col = mod_a(style.stat_b_color, 1.0);
            for (lbl, val_str, frac, bar_col) in [
                (lbl_a, val_a_str.as_str(), frac_a, accent),
                (lbl_b, val_b_str.as_str(), frac_b, bar_b_col),
            ] {
                let lbl_base_y = cur_y + lbl_fs * 0.80;
                draw_text_aligned(pixmap, font, lbl, left, lbl_base_y, lbl_fs, sub_col, false);
                let vw = measure_text_width(font, val_str, lbl_fs);
                draw_text_aligned(
                    pixmap,
                    font,
                    val_str,
                    left + inner_w - vw,
                    lbl_base_y,
                    lbl_fs,
                    text_col,
                    false,
                );
                let bar_y = cur_y + lbl_fs * 1.02 + fs * 0.22;
                let bar_r = bar_h * 0.5;
                fill_rounded_rect(pixmap, left, bar_y, inner_w, bar_h, bar_r, track_col);
                let fill_w = (inner_w * frac).max(0.0);
                if fill_w > 0.5 {
                    fill_rounded_rect(
                        pixmap,
                        left,
                        bar_y,
                        fill_w.max(bar_h.min(inner_w)),
                        bar_h,
                        bar_r,
                        bar_col,
                    );
                }
                cur_y += row_h + row_gap;
            }
        }
        CalloutPreset::BracketStamp => {
            let fs = (style.font_size * 1.15 * s).max(7.5);
            let sub_fs = (style.font_size * 0.64 * s).max(5.5);
            let pad_x = fs * 0.72;
            let pad_y = fs * 0.44;
            let title_w = measure_text_width(font, title, fs);
            let sub_w = if subtitle.is_empty() {
                0.0
            } else {
                measure_text_width(font, subtitle, sub_fs)
            };
            let card_w = title_w.max(sub_w).max(fs * 2.8) + pad_x * 2.0;
            let gap = if subtitle.is_empty() { 0.0 } else { sub_fs * 0.34 };
            let sub_h = if subtitle.is_empty() { 0.0 } else { sub_fs * 1.05 };
            let card_h = pad_y * 2.0 + fs * 0.98 + gap + sub_h;
            let card_x = ex - card_w * 0.5;
            let card_y = ey - card_h * 0.5;

            if offset_len > 20.0 {
                let (join_x, join_y, use_elbow, actual_dir) =
                    counter_leader_target(ax, ex, ey, card_x, card_y, card_w, card_h, ox, oy);
                if use_elbow {
                    draw_elbow_leader(
                        pixmap,
                        ax,
                        ay,
                        join_x,
                        join_y,
                        actual_dir,
                        (1.6 * s).max(1.0),
                        mod_a(style.accent_color, 0.8),
                    );
                } else {
                    draw_line_segment(
                        pixmap,
                        ax,
                        ay,
                        join_x,
                        join_y,
                        (1.6 * s).max(1.0),
                        mod_a(style.accent_color, 0.8),
                    );
                }
                draw_callout_anchor_dot(pixmap, ax, ay, dot_r * 0.85, accent, bg);
            }

            fill_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                (2.0 * s).max(1.0),
                mod_a(style.bg_color, 0.72),
            );
            // Crisp L-shaped archival corner brackets
            let bw = (2.4 * s).max(1.5);
            let arm = (card_h * 0.28).clamp(8.0 * s, 22.0 * s).min(card_w * 0.32);
            let x0 = card_x;
            let y0 = card_y;
            let x1 = card_x + card_w;
            let y1 = card_y + card_h;
            let mut pb = PathBuilder::new();
            // Top-left
            pb.move_to(x0, y0 + arm);
            pb.line_to(x0, y0);
            pb.line_to(x0 + arm, y0);
            // Top-right
            pb.move_to(x1 - arm, y0);
            pb.line_to(x1, y0);
            pb.line_to(x1, y0 + arm);
            // Bottom-left
            pb.move_to(x0, y1 - arm);
            pb.line_to(x0, y1);
            pb.line_to(x0 + arm, y1);
            // Bottom-right
            pb.move_to(x1 - arm, y1);
            pb.line_to(x1, y1);
            pb.line_to(x1, y1 - arm);
            if let Some(bracket_path) = pb.finish() {
                let mut bp = Paint::default();
                bp.set_color(Color::from_rgba8(accent[0], accent[1], accent[2], accent[3]));
                bp.anti_alias = true;
                let stroke = Stroke {
                    width: bw,
                    line_cap: LineCap::Square,
                    line_join: LineJoin::Miter,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&bracket_path, &bp, &stroke, Transform::identity(), None);
            }

            let title_base_y = card_y + pad_y + fs * 0.78;
            draw_text_aligned(pixmap, font, title, ex, title_base_y, fs, text_col, true);
            if !subtitle.is_empty() {
                let sub_base_y = title_base_y + gap + sub_fs * 0.85;
                draw_text_aligned(pixmap, font, subtitle, ex, sub_base_y, sub_fs, accent, true);
            }
        }
        CalloutPreset::PillTag => {
            let fs = (style.font_size * 0.92 * s).max(6.5);
            let pad_x = fs * 0.68;
            let pad_y = fs * 0.36;
            let lead_dot_r = (fs * 0.22).max(2.5);
            let dot_gap = fs * 0.38;
            let title_w = measure_text_width(font, title, fs);
            let card_w = pad_x * 2.0 + lead_dot_r * 2.0 + dot_gap + title_w.max(fs * 1.4);
            let card_h = pad_y * 2.0 + fs * 1.05;
            let radius = card_h * 0.5;
            let card_x = ex - card_w * 0.5;
            let card_y = ey - card_h * 0.5;

            if offset_len > 20.0 {
                let (join_x, join_y, use_elbow, actual_dir) =
                    counter_leader_target(ax, ex, ey, card_x, card_y, card_w, card_h, ox, oy);
                if use_elbow {
                    draw_elbow_leader(
                        pixmap,
                        ax,
                        ay,
                        join_x,
                        join_y,
                        actual_dir,
                        (1.6 * s).max(1.0),
                        mod_a(style.accent_color, 0.8),
                    );
                } else {
                    draw_line_segment(
                        pixmap,
                        ax,
                        ay,
                        join_x,
                        join_y,
                        (1.6 * s).max(1.0),
                        mod_a(style.accent_color, 0.8),
                    );
                }
                draw_callout_anchor_dot(pixmap, ax, ay, dot_r * 0.8, accent, bg);
            }

            fill_rounded_rect(pixmap, card_x, card_y, card_w, card_h, radius, bg);
            stroke_rounded_rect(
                pixmap,
                card_x,
                card_y,
                card_w,
                card_h,
                radius,
                (1.4 * s).max(0.9),
                mod_a(style.accent_color, 0.6),
            );
            let dcx = card_x + pad_x + lead_dot_r;
            let dcy = card_y + card_h * 0.5;
            if let Some(dot) = PathBuilder::from_circle(dcx, dcy, lead_dot_r) {
                let mut dp = Paint::default();
                dp.set_color(Color::from_rgba8(accent[0], accent[1], accent[2], accent[3]));
                dp.anti_alias = true;
                pixmap.fill_path(&dot, &dp, FillRule::Winding, Transform::identity(), None);
            }
            let tx_left = dcx + lead_dot_r + dot_gap;
            let title_base_y = card_y + card_h * 0.5 + fs * 0.34;
            draw_text_aligned(pixmap, font, title, tx_left, title_base_y, fs, text_col, false);
        }
    }
}

fn draw_callout_anchor_dot(
    pixmap: &mut Pixmap,
    ax: f32,
    ay: f32,
    radius: f32,
    accent: [u8; 4],
    bg: [u8; 4],
) {
    if let Some(outer) = PathBuilder::from_circle(ax, ay, radius * 1.45) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(bg[0], bg[1], bg[2], accent[3]));
        p.anti_alias = true;
        pixmap.fill_path(&outer, &p, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(inner) = PathBuilder::from_circle(ax, ay, radius) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(accent[0], accent[1], accent[2], accent[3]));
        p.anti_alias = true;
        pixmap.fill_path(&inner, &p, FillRule::Winding, Transform::identity(), None);
    }
}

/// Computes the intermediate knee point `(kx, ty)` for an elbow leader from `(ax, ay)` to
/// `(tx, ty)`, or `None` when a direct segment should be drawn so the knee never overshoots
/// outside `ax..tx`.
pub fn elbow_leader_knee(
    ax: f32,
    ay: f32,
    tx: f32,
    ty: f32,
    side_dir: f32,
) -> Option<(f32, f32)> {
    let dir = if side_dir > 0.0 {
        1.0
    } else if side_dir < 0.0 {
        -1.0
    } else {
        return None;
    };
    let dx = (tx - ax).abs();
    let dy = (ty - ay).abs();
    let knee_run = (dx * 0.35).min(dy.max(18.0));
    if dir * (tx - ax) <= 0.0 || dx <= knee_run + 6.0 || dy <= 4.0 {
        return None;
    }
    Some((tx - dir * knee_run, ty))
}

/// Computes the leader attachment target for a `CalloutPreset::Counter` card.
/// Returns `(tx, ty, use_elbow, actual_dir)`.
#[allow(clippy::too_many_arguments)]
pub fn counter_leader_target(
    ax: f32,
    ex: f32,
    ey: f32,
    card_x: f32,
    card_y: f32,
    card_w: f32,
    card_h: f32,
    ox: f32,
    oy: f32,
) -> (f32, f32, bool, f32) {
    if oy.abs() >= ox.abs() {
        let join_y = if oy >= 0.0 { card_y } else { card_y + card_h };
        let actual_dir = if ex >= ax { 1.0 } else { -1.0 };
        (ex, join_y, false, actual_dir)
    } else {
        let left_x = card_x;
        let right_x = card_x + card_w;
        let join_x = if (left_x - ax).abs() <= (right_x - ax).abs() {
            left_x
        } else {
            right_x
        };
        let actual_dir = if join_x >= ax { 1.0 } else { -1.0 };
        (join_x, ey, true, actual_dir)
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_elbow_leader(
    pixmap: &mut Pixmap,
    ax: f32,
    ay: f32,
    tx: f32,
    ty: f32,
    side_dir: f32,
    width: f32,
    color: [u8; 4],
) {
    let mut pb = PathBuilder::new();
    pb.move_to(ax, ay);
    if let Some((kx, ky)) = elbow_leader_knee(ax, ay, tx, ty, side_dir) {
        pb.line_to(kx, ky);
    }
    pb.line_to(tx, ty);
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), None);
    }
}

fn draw_line_segment(
    pixmap: &mut Pixmap,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    width: f32,
    color: [u8; 4],
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    if let Some(path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), None);
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.clamp(0.0, w.min(h) * 0.5);
    let k = r * 0.5522848;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

pub(crate) fn fill_rounded_rect(pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: [u8; 4]) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        pixmap.fill_path(&path, &p, FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn stroke_rounded_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    color: [u8; 4],
) {
    if let Some(path) = rounded_rect_path(x, y, w, h, r) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &p, &stroke, Transform::identity(), None);
    }
}

pub(crate) fn measure_text_width(font: &FontArc, text: &str, font_size: f32) -> f32 {
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    text.chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .sum()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_aligned(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    anchor_x: f32,
    baseline_y: f32,
    font_size: f32,
    color: [u8; 4],
    centered: bool,
) {
    if text.is_empty() || color[3] == 0 {
        return;
    }
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let total_w: f32 = text
        .chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .sum();
    let mut x = if centered {
        anchor_x - total_w * 0.5
    } else {
        anchor_x
    };
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let data = pixmap.data_mut();
    let alpha_scale = color[3] as f32 / 255.0;

    for ch in text.chars() {
        let gid = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(x, baseline_y));
        x += scaled.h_advance(gid);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let px = bounds.min.x as i32 + gx as i32;
                let py = bounds.min.y as i32 + gy as i32;
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let a = (cov * alpha_scale).clamp(0.0, 1.0);
                let idx = ((py * w + px) * 4) as usize;
                let inv = 1.0 - a;
                data[idx] = (data[idx] as f32 * inv + color[0] as f32 * a) as u8;
                data[idx + 1] = (data[idx + 1] as f32 * inv + color[1] as f32 * a) as u8;
                data[idx + 2] = (data[idx + 2] as f32 * inv + color[2] as f32 * a) as u8;
                data[idx + 3] = 255;
            });
        }
    }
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
fn draw_pin_target_reticle(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    color: [u8; 4],
    opacity: f32,
    elapsed_s: f64,
    rs: f32,
) {
    let outer_r = (radius * 1.9).max(10.0 * rs);
    let rot = (elapsed_s * 0.75) as f32;
    let stroke_w = (2.0 * rs).max(1.25);

    // Rotating 4 segmented outer arcs
    let mut pb = PathBuilder::new();
    let seg_span = 0.95_f32;
    const STEPS: usize = 8;
    for q in 0..4 {
        let base_a = rot + q as f32 * std::f32::consts::FRAC_PI_2 - seg_span * 0.5;
        for s in 0..=STEPS {
            let a = base_a + seg_span * (s as f32 / STEPS as f32);
            let px = cx + a.cos() * outer_r;
            let py = cy + a.sin() * outer_r;
            if s == 0 {
                pb.move_to(px, py);
            } else {
                pb.line_to(px, py);
            }
        }
    }
    if let Some(arcs_path) = pb.finish() {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(
            color[0],
            color[1],
            color[2],
            (235.0 * opacity).clamp(0.0, 255.0) as u8,
        ));
        p.anti_alias = true;
        let st = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&arcs_path, &p, &st, Transform::identity(), None);
    }

    // 4 cardinal crosshair ticks (white crisp backing + accent ticks)
    let mut ticks = PathBuilder::new();
    let t_in = outer_r * 0.52;
    let t_out = outer_r * 1.28;
    for q in 0..4 {
        let a = rot + q as f32 * std::f32::consts::FRAC_PI_2;
        ticks.move_to(cx + a.cos() * t_in, cy + a.sin() * t_in);
        ticks.line_to(cx + a.cos() * t_out, cy + a.sin() * t_out);
    }
    if let Some(tick_path) = ticks.finish() {
        let mut tp = Paint::default();
        tp.set_color(Color::from_rgba8(
            255,
            255,
            255,
            (225.0 * opacity).clamp(0.0, 255.0) as u8,
        ));
        tp.anti_alias = true;
        let st = Stroke {
            width: (1.5 * rs).max(1.0),
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&tick_path, &tp, &st, Transform::identity(), None);
    }

    // Center dot
    let dot_r = (radius * 0.42).max(2.5 * rs);
    if let Some(inner) = PathBuilder::from_circle(cx, cy, dot_r) {
        let mut p = Paint::default();
        p.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        p.anti_alias = true;
        pixmap.fill_path(&inner, &p, FillRule::Winding, Transform::identity(), None);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_pin_shockwave(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    max_r: f32,
    period_s: f32,
    elapsed_s: f64,
    color: [u8; 4],
    opacity: f32,
    rs: f32,
) {
    let period = (period_s.min(1.2)).max(0.25) as f64;
    let phase = (elapsed_s.max(0.0) / period).fract() as f32;
    let eased = 1.0 - (1.0 - phase).powi(3);
    let ring_r = radius * 0.6 + (max_r - radius * 0.6).max(4.0 * rs) * eased;
    let ring_a = ((1.0 - phase).powf(1.4) * 245.0 * opacity).clamp(0.0, 255.0) as u8;
    if ring_a > 0 {
        let ring_w = (3.0 * rs * (1.0 - phase * 0.55)).max(1.0);
        stroke_ellipse(
            pixmap,
            cx,
            cy,
            ring_r,
            ring_r,
            ring_w,
            [color[0], color[1], color[2], ring_a],
        );
    }

    // Secondary trailing shock ring
    let phase2 = (phase - 0.14).rem_euclid(1.0);
    let eased2 = 1.0 - (1.0 - phase2).powi(3);
    let ring_r2 = radius * 0.4 + (max_r * 0.78 - radius * 0.4).max(2.0 * rs) * eased2;
    let ring_a2 = ((1.0 - phase2).powf(1.8) * 185.0 * opacity).clamp(0.0, 255.0) as u8;
    if ring_a2 > 0 {
        stroke_ellipse(
            pixmap,
            cx,
            cy,
            ring_r2,
            ring_r2,
            (1.6 * rs).max(0.8),
            [255, 255, 255, ring_a2],
        );
    }

    // Fast white inner flash during initial impact burst
    if phase < 0.25 {
        let flash = (1.0 - phase / 0.25) * opacity;
        let fr = radius * (1.0 + 0.9 * (phase / 0.25));
        if let Some(c) = PathBuilder::from_circle(cx, cy, fr) {
            let mut fp = Paint::default();
            fp.set_color(Color::from_rgba8(
                255,
                255,
                255,
                (flash * 210.0).clamp(0.0, 255.0) as u8,
            ));
            fp.anti_alias = true;
            pixmap.fill_path(&c, &fp, FillRule::Winding, Transform::identity(), None);
        }
    }

    draw_pin(pixmap, cx, cy, (radius * 0.75).max(2.5 * rs), color, opacity);
}

#[allow(clippy::too_many_arguments)]
fn project_text_path_screen(
    cam: &CameraState,
    vp: glam::Mat4,
    globe_cam: Option<&GlobeCamera>,
    path_points: &[[f64; 2]],
    elevation: Option<&ElevationField>,
    w: f32,
    h: f32,
    rs: f32,
) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    if let Some(gc) = globe_cam {
        let mut dense = Vec::new();
        for win in path_points.windows(2) {
            let seg = subdivide_geodesic_segment(win[0], win[1], 2.0);
            if dense.is_empty() {
                dense.extend_from_slice(&seg);
            } else {
                dense.extend_from_slice(&seg[1..]);
            }
        }
        for p in dense {
            let gh = elevation.map_or(0.0, |e| e.ground_height_px_globe(p[0], p[1], gc));
            if let Some((sp, _)) = gc.project_lonlat(p[0], p[1], gh) {
                out.push((sp.x, sp.y));
            }
        }
    } else {
        for p in path_points {
            let gh = elevation.map_or(0.0, |e| e.ground_height_px_flat(p[0], p[1], cam));
            let world = lonlat_to_local_world_scaled(cam, p[0], p[1], gh, rs as f64);
            if let Some((sp, _)) = project_world_point(vp, world, w, h) {
                out.push((sp.x, sp.y));
            }
        }
    }
    out
}

fn sample_screen_tangent(pts: &[(f32, f32)], dist: f32) -> Option<((f32, f32), (f32, f32))> {
    let mut accum = 0.0_f32;
    for win in pts.windows(2) {
        let dx = win[1].0 - win[0].0;
        let dy = win[1].1 - win[0].1;
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-4 {
            continue;
        }
        if dist <= accum + len || dist <= 0.0 {
            let u = ((dist - accum) / len).clamp(0.0, 1.0);
            return Some(((win[0].0 + dx * u, win[0].1 + dy * u), (dx / len, dy / len)));
        }
        accum += len;
    }
    if let (Some(a), Some(b)) = (pts.get(pts.len().saturating_sub(2)), pts.last()) {
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let len = (dx * dx + dy * dy).sqrt().max(1e-4);
        return Some((*b, (dx / len, dy / len)));
    }
    None
}

fn draw_text_along_path(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    raw_pts: &[(f32, f32)],
    style: &TextStyle,
    offset_px: [f32; 2],
) {
    if text.is_empty() || raw_pts.len() < 2 || style.color[3] == 0 {
        return;
    }
    let mut pts = raw_pts.to_vec();
    // Auto-reverse right-to-left paths so glyphs never render upside down.
    if pts.last().unwrap().0 < pts[0].0 - 1.0 {
        pts.reverse();
    }
    let total_len: f32 = pts
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum();
    if total_len <= 1.0 {
        return;
    }

    let scale = PxScale::from(style.font_size);
    let scaled = font.as_scaled(scale);
    let char_count = text.chars().count();
    let tracking = if char_count > 1 { style.letter_spacing } else { 0.0 };
    let advances: Vec<f32> = text
        .chars()
        .map(|ch| scaled.h_advance(scaled.glyph_id(ch)))
        .collect();
    let total_w: f32 =
        advances.iter().sum::<f32>() + tracking * char_count.saturating_sub(1) as f32;

    let mut cur_d = ((total_len - total_w) * 0.5).clamp(0.0, total_len);
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let data = pixmap.data_mut();
    let baseline_shift = style.font_size * 0.34;
    let stroke_enabled = style.stroke_width > 0.2 && style.stroke_color[3] > 0;
    let stroke_r = (style.stroke_width * 0.45).round().clamp(1.0, 4.0) as i32;

    for (idx, ch) in text.chars().enumerate() {
        let adv = advances[idx];
        let center_d = (cur_d + adv * 0.5).clamp(0.0, total_len);
        cur_d += adv + tracking;
        let Some(((px, py), (tx, ty))) = sample_screen_tangent(&pts, center_d) else {
            continue;
        };
        let rot = ty.atan2(tx);
        let cos_r = rot.cos();
        let sin_r = rot.sin();
        let cx = px + offset_px[0];
        let cy = py + offset_px[1];
        let gid = scaled.glyph_id(ch);
        let glyph = gid.with_scale_and_position(scale, ab_glyph::point(-adv * 0.5, baseline_shift));
        if let Some(outlined) = font.outline_glyph(glyph) {
            let bounds = outlined.px_bounds();
            if stroke_enabled {
                let sa_base = style.stroke_color[3] as f32 / 255.0;
                outlined.draw(|gx, gy, cov| {
                    let lx = bounds.min.x + gx as f32;
                    let ly = bounds.min.y + gy as f32;
                    let bx = (cx + lx * cos_r - ly * sin_r).round() as i32;
                    let by = (cy + lx * sin_r + ly * cos_r).round() as i32;
                    let a = (cov * sa_base).clamp(0.0, 1.0);
                    if a <= 0.01 {
                        return;
                    }
                    for oy in -stroke_r..=stroke_r {
                        let py_i = by + oy;
                        if py_i < 0 || py_i >= h {
                            continue;
                        }
                        for ox in -stroke_r..=stroke_r {
                            if ox * ox + oy * oy > stroke_r * stroke_r {
                                continue;
                            }
                            let px_i = bx + ox;
                            if px_i < 0 || px_i >= w {
                                continue;
                            }
                            let pi = ((py_i * w + px_i) * 4) as usize;
                            let inv = 1.0 - a;
                            data[pi] = (data[pi] as f32 * inv + style.stroke_color[0] as f32 * a) as u8;
                            data[pi + 1] = (data[pi + 1] as f32 * inv + style.stroke_color[1] as f32 * a) as u8;
                            data[pi + 2] = (data[pi + 2] as f32 * inv + style.stroke_color[2] as f32 * a) as u8;
                            data[pi + 3] = 255;
                        }
                    }
                });
            }
            let fa_base = style.color[3] as f32 / 255.0;
            outlined.draw(|gx, gy, cov| {
                let lx = bounds.min.x + gx as f32;
                let ly = bounds.min.y + gy as f32;
                let px_i = (cx + lx * cos_r - ly * sin_r).round() as i32;
                let py_i = (cy + lx * sin_r + ly * cos_r).round() as i32;
                if px_i < 0 || py_i < 0 || px_i >= w || py_i >= h {
                    return;
                }
                let a = (cov * fa_base).clamp(0.0, 1.0);
                let pi = ((py_i * w + px_i) * 4) as usize;
                let inv = 1.0 - a;
                data[pi] = (data[pi] as f32 * inv + style.color[0] as f32 * a) as u8;
                data[pi + 1] = (data[pi + 1] as f32 * inv + style.color[1] as f32 * a) as u8;
                data[pi + 2] = (data[pi + 2] as f32 * inv + style.color[2] as f32 * a) as u8;
                data[pi + 3] = 255;
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_text_transformed_tracked(
    pixmap: &mut Pixmap,
    font: &FontArc,
    text: &str,
    cx: f32,
    baseline_y: f32,
    style: &TextStyle,
    rot_rad: f32,
    y_squash: f32,
    tracking_add_px: f32,
) {
    let scale = PxScale::from(style.font_size);
    let scaled = font.as_scaled(scale);
    let char_count = text.chars().count();
    let tracking = if char_count > 1 { tracking_add_px } else { 0.0 };

    let mut total_w = 0.0_f32;
    for (idx, ch) in text.chars().enumerate() {
        let id = scaled.glyph_id(ch);
        total_w += scaled.h_advance(id);
        if idx + 1 < char_count {
            total_w += tracking;
        }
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
        x += scaled.h_advance(gid) + tracking;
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
