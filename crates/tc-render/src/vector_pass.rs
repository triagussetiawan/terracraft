use crate::anchor_pass::AnchorAssets;
use crate::terrain::ElevationField;
use glam::DVec3;
use image::RgbaImage;
use std::f64::consts::PI;
use std::path::Path as FsPath;
use std::sync::Arc;
use tc_anim::anchor::{
    camera_view_proj, evaluate_layer_entrance, evaluate_layer_motion,
    lonlat_to_local_world_scaled, project_world_point, viewport_scale, GlobeCamera, LayerMotionMod,
};
use tc_anim::camera::CameraState;
use tc_core::project::{
    BlendModeKind, EntranceAnim, GraticuleSettings, LayerKind, PolygonStyle, ProjectionMode,
    RouteStyle, Scene,
};
use tc_geo::projection::{lonlat_to_sphere, shortest_lon_delta, subdivide_geodesic_segment};
use tc_tiles::flags::FlagCache;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint, Path, PathBuilder, Pixmap, Rect, Stroke,
    StrokeDash, Transform,
};

/// Resolve an overlay image with explicit local `image_path` taking priority over `flag_code`.
pub(crate) fn resolve_overlay_image(
    image_path: Option<&FsPath>,
    flag_code: Option<&str>,
    assets: &mut AnchorAssets,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) -> Option<Arc<RgbaImage>> {
    if let Some(p) = image_path {
        if !p.as_os_str().is_empty() {
            if let Some(img) = assets.load_image(p) {
                return Some(img);
            }
        }
    }
    if let (Some(code), Some(fc)) = (flag_code, flags) {
        if !code.trim().is_empty() {
            return fc.get_or_request(code, rt);
        }
    }
    None
}

/// Bilinearly sample straight RGBA image coordinates clamped to edge pixels.
#[inline]
fn sample_bilinear_rgba(img: &RgbaImage, x: f32, y: f32) -> [f32; 4] {
    let w = img.width();
    let h = img.height();
    let cx = x.clamp(0.0, (w - 1) as f32);
    let cy = y.clamp(0.0, (h - 1) as f32);
    let x0 = cx.floor() as u32;
    let y0 = cy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = cx - x0 as f32;
    let fy = cy - y0 as f32;
    let p00 = img.get_pixel(x0, y0).0;
    let p10 = img.get_pixel(x1, y0).0;
    let p01 = img.get_pixel(x0, y1).0;
    let p11 = img.get_pixel(x1, y1).0;
    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;
    [
        (p00[0] as f32 * w00 + p10[0] as f32 * w10 + p01[0] as f32 * w01 + p11[0] as f32 * w11)
            / 255.0,
        (p00[1] as f32 * w00 + p10[1] as f32 * w10 + p01[1] as f32 * w01 + p11[1] as f32 * w11)
            / 255.0,
        (p00[2] as f32 * w00 + p10[2] as f32 * w10 + p01[2] as f32 * w01 + p11[2] as f32 * w11)
            / 255.0,
        (p00[3] as f32 * w00 + p10[3] as f32 * w10 + p01[3] as f32 * w01 + p11[3] as f32 * w11)
            / 255.0,
    ]
}

fn to_tiny_skia_blend_mode(mode: BlendModeKind) -> tiny_skia::BlendMode {
    match mode {
        BlendModeKind::Normal => tiny_skia::BlendMode::SourceOver,
        BlendModeKind::Multiply => tiny_skia::BlendMode::Multiply,
        BlendModeKind::Screen => tiny_skia::BlendMode::Screen,
        BlendModeKind::Overlay => tiny_skia::BlendMode::Overlay,
        BlendModeKind::Add => tiny_skia::BlendMode::Plus,
        BlendModeKind::SoftLight => tiny_skia::BlendMode::SoftLight,
        BlendModeKind::HardLight => tiny_skia::BlendMode::HardLight,
        BlendModeKind::Darken => tiny_skia::BlendMode::Darken,
        BlendModeKind::Lighten => tiny_skia::BlendMode::Lighten,
        BlendModeKind::Color => tiny_skia::BlendMode::Color,
    }
}

#[inline]
fn blend_lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

#[inline]
fn blend_clip_color(mut c: [f32; 3]) -> [f32; 3] {
    let l = blend_lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 {
        let denom = (l - n).max(1e-6);
        c = [
            l + ((c[0] - l) * l) / denom,
            l + ((c[1] - l) * l) / denom,
            l + ((c[2] - l) * l) / denom,
        ];
    }
    if x > 1.0 {
        let denom = (x - l).max(1e-6);
        c = [
            l + ((c[0] - l) * (1.0 - l)) / denom,
            l + ((c[1] - l) * (1.0 - l)) / denom,
            l + ((c[2] - l) * (1.0 - l)) / denom,
        ];
    }
    [
        c[0].clamp(0.0, 1.0),
        c[1].clamp(0.0, 1.0),
        c[2].clamp(0.0, 1.0),
    ]
}

#[inline]
fn blend_set_lum(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - blend_lum(c);
    blend_clip_color([c[0] + d, c[1] + d, c[2] + d])
}

#[inline]
fn blend_channel(b: f32, s: f32, mode: BlendModeKind) -> f32 {
    match mode {
        BlendModeKind::Multiply => b * s,
        BlendModeKind::Screen => b + s - b * s,
        BlendModeKind::Overlay => {
            if b <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendModeKind::HardLight => {
            if s <= 0.5 {
                2.0 * b * s
            } else {
                1.0 - 2.0 * (1.0 - b) * (1.0 - s)
            }
        }
        BlendModeKind::SoftLight => {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 {
                    ((16.0 * b - 12.0) * b + 4.0) * b
                } else {
                    b.sqrt()
                };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }
        BlendModeKind::Darken => b.min(s),
        BlendModeKind::Lighten => b.max(s),
        _ => s,
    }
}

#[inline]
fn composite_pixel_blend(
    dst: [u8; 4],
    src_rgb: [f32; 3],
    src_a: f32,
    mode: BlendModeKind,
) -> [u8; 4] {
    let sp = [src_rgb[0] * src_a, src_rgb[1] * src_a, src_rgb[2] * src_a];
    if mode == BlendModeKind::Normal {
        let inv = 1.0 - src_a;
        return [
            (sp[0] * 255.0 + dst[0] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
            (sp[1] * 255.0 + dst[1] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
            (sp[2] * 255.0 + dst[2] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
            (src_a * 255.0 + dst[3] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8,
        ];
    }
    let dp = [
        dst[0] as f32 / 255.0,
        dst[1] as f32 / 255.0,
        dst[2] as f32 / 255.0,
    ];
    let da = dst[3] as f32 / 255.0;
    if mode == BlendModeKind::Add {
        return [
            ((sp[0] + dp[0]).min(1.0) * 255.0).round() as u8,
            ((sp[1] + dp[1]).min(1.0) * 255.0).round() as u8,
            ((sp[2] + dp[2]).min(1.0) * 255.0).round() as u8,
            ((src_a + da).min(1.0) * 255.0).round() as u8,
        ];
    }
    let db = if da > 1e-6 {
        [
            (dp[0] / da).clamp(0.0, 1.0),
            (dp[1] / da).clamp(0.0, 1.0),
            (dp[2] / da).clamp(0.0, 1.0),
        ]
    } else {
        [0.0, 0.0, 0.0]
    };
    let blended = if mode == BlendModeKind::Color {
        blend_set_lum(src_rgb, blend_lum(db))
    } else {
        [
            blend_channel(db[0], src_rgb[0], mode),
            blend_channel(db[1], src_rgb[1], mode),
            blend_channel(db[2], src_rgb[2], mode),
        ]
    };
    let inv_s = 1.0 - src_a;
    let inv_d = 1.0 - da;
    let sd_a = src_a * da;
    let out_a = (src_a + da - sd_a).clamp(0.0, 1.0);
    [
        ((inv_s * dp[0] + inv_d * sp[0] + sd_a * blended[0]).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((inv_s * dp[1] + inv_d * sp[1] + sd_a * blended[1]).clamp(0.0, 1.0) * 255.0).round() as u8,
        ((inv_s * dp[2] + inv_d * sp[2] + sd_a * blended[2]).clamp(0.0, 1.0) * 255.0).round() as u8,
        (out_a * 255.0).round() as u8,
    ]
}

/// Blit `img` cover-fit across `bounds` into `pixmap`, clipped strictly by `mask`.
/// Supports zoom scale, normalized X/Y offset, edge clamping vs transparency, and W3C blend modes.
#[allow(clippy::too_many_arguments)]
pub(crate) fn blit_cover_fit_masked(
    pixmap: &mut Pixmap,
    img: &RgbaImage,
    bounds: Rect,
    mask: &Mask,
    opacity: f32,
    scale: f32,
    offset: [f32; 2],
    edge_extend: bool,
    blend_mode: BlendModeKind,
) {
    let op = opacity.clamp(0.0, 1.0);
    if op <= 0.001 || img.width() == 0 || img.height() == 0 {
        return;
    }
    let bw = bounds.width();
    let bh = bounds.height();
    if bw <= 0.5 || bh <= 0.5 {
        return;
    }
    let sw = img.width() as f32;
    let sh = img.height() as f32;
    let cover_scale = (bw / sw).max(bh / sh);
    let eff_scale = cover_scale * scale.clamp(0.15, 3.0);
    let vis_w = bw / eff_scale;
    let vis_h = bh / eff_scale;
    let u0 = (sw - vis_w) * 0.5;
    let v0 = (sh - vis_h) * 0.5;
    let shift_x = offset[0] * bw;
    let shift_y = offset[1] * bh;

    let pw = pixmap.width() as usize;
    let ph = pixmap.height() as usize;
    let bx = bounds.left();
    let by = bounds.top();
    let x0 = bx.floor().clamp(0.0, pw as f32) as usize;
    let x1 = bounds.right().ceil().clamp(0.0, pw as f32) as usize;
    let y0 = by.floor().clamp(0.0, ph as f32) as usize;
    let y1 = bounds.bottom().ceil().clamp(0.0, ph as f32) as usize;
    if x1 <= x0 || y1 <= y0 {
        return;
    }

    let mask_data = mask.data();
    let data = pixmap.data_mut();
    for py in y0..y1 {
        let sy = v0 + ((py as f32 + 0.5 - by - shift_y) / bh) * vis_h - 0.5;
        if !edge_extend && (sy < 0.0 || sy >= sh) {
            continue;
        }
        let row_mask_off = py * pw;
        for px in x0..x1 {
            let m = mask_data[row_mask_off + px];
            if m == 0 {
                continue;
            }
            let sx = u0 + ((px as f32 + 0.5 - bx - shift_x) / bw) * vis_w - 0.5;
            if !edge_extend && (sx < 0.0 || sx >= sw) {
                continue;
            }
            let sp = sample_bilinear_rgba(img, sx, sy);
            let src_a = sp[3] * (m as f32 / 255.0) * op;
            if src_a <= 0.001 {
                continue;
            }
            let idx = (row_mask_off + px) * 4;
            let dst = [data[idx], data[idx + 1], data[idx + 2], data[idx + 3]];
            let out = composite_pixel_blend(dst, [sp[0], sp[1], sp[2]], src_a, blend_mode);
            data[idx] = out[0];
            data[idx + 1] = out[1];
            data[idx + 2] = out[2];
            data[idx + 3] = out[3];
        }
    }
}

fn draw_polygon_lift_shadow_and_wall(
    pixmap: &mut Pixmap,
    base_path: &Path,
    style: &PolygonStyle,
    opacity_mul: f32,
    lift: f32,
) {
    if style.lift_px <= 0.1 || lift <= 0.05 || opacity_mul <= 0.001 {
        return;
    }
    let shadow_strength = style.lift_shadow.clamp(0.0, 1.0) * opacity_mul;
    if shadow_strength > 0.005 {
        for (dx_mul, dy_mul, a_mul) in [(0.34_f32, 0.56_f32, 0.36_f32), (0.18, 0.32, 0.50)] {
            let alpha = (shadow_strength * a_mul * 255.0).round().clamp(0.0, 255.0) as u8;
            if alpha == 0 {
                continue;
            }
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(0, 0, 0, alpha));
            paint.anti_alias = true;
            let tx = Transform::from_translate(lift * dx_mul, lift * dy_mul);
            pixmap.fill_path(base_path, &paint, FillRule::EvenOdd, tx, None);
        }
    }

    let steps = (lift.ceil() as usize).clamp(2, 24);
    let side_c = style.lift_side_color;
    let base_a = side_c[3] as f32 * opacity_mul;
    if base_a >= 1.0 {
        for i in 0..steps {
            let u = i as f32 / (steps - 1) as f32;
            let shade = 0.62 + 0.38 * u;
            let r = (side_c[0] as f32 * shade).round().clamp(0.0, 255.0) as u8;
            let g = (side_c[1] as f32 * shade).round().clamp(0.0, 255.0) as u8;
            let b = (side_c[2] as f32 * shade).round().clamp(0.0, 255.0) as u8;
            let a = base_a.round().clamp(0.0, 255.0) as u8;
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(r, g, b, a));
            paint.anti_alias = true;
            let tx = Transform::from_translate(0.0, -lift * u);
            pixmap.fill_path(base_path, &paint, FillRule::EvenOdd, tx, None);
        }
    }
}

fn build_rings_path(rings: &[Vec<(f32, f32)>]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut any = false;
    for ring in rings {
        if ring.len() >= 3 {
            pb.move_to(ring[0].0, ring[0].1);
            for p in &ring[1..] {
                pb.line_to(p.0, p.1);
            }
            pb.close();
            any = true;
        }
    }
    if any {
        pb.finish()
    } else {
        None
    }
}

/// Renders a cartographic lat/lon graticule grid before user layers in both Flat Mercator
/// and horizon-clipped 3D Globe projections.
pub fn render_graticule(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    graticule: &GraticuleSettings,
    projection: ProjectionMode,
) {
    if !graticule.enabled || graticule.color[3] == 0 {
        return;
    }
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64);
    let rsf = rs as f32;
    let step = graticule.step_deg.clamp(5.0, 45.0) as f64;
    let width = (graticule.width_px.clamp(0.5, 4.0) * rsf).max(0.5);

    let mut pb = PathBuilder::new();
    let mut any = false;
    let push_polyline = |pb: &mut PathBuilder, any: &mut bool, pts: &[(f32, f32)]| {
        if pts.len() < 2 {
            return;
        }
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        *any = true;
    };

    if projection == ProjectionMode::Globe {
        let gc = GlobeCamera::from_camera(cam, w as f64, h as f64);
        // Meridians
        let mut lon = -180.0;
        while lon < 180.0 - 1e-6 {
            let mut pts = Vec::with_capacity(81);
            let mut lat = -80.0_f64;
            while lat <= 80.0 + 1e-6 {
                pts.push((lon, lat.min(80.0), 0.0));
                lat += 2.5;
            }
            let (arcs, _, _) = project_polyline_clipped_globe(&gc, &pts);
            for arc in &arcs {
                push_polyline(&mut pb, &mut any, &arc.screen);
            }
            lon += step;
        }
        // Parallels
        let lat_steps = (75.0 / step).floor() as i32;
        for li in -lat_steps..=lat_steps {
            let lat = li as f64 * step;
            let mut pts = Vec::with_capacity(145);
            let mut lon = -180.0_f64;
            while lon <= 180.0 + 1e-6 {
                pts.push((lon.min(180.0), lat, 0.0));
                lon += 2.5;
            }
            let (arcs, _, _) = project_polyline_clipped_globe(&gc, &pts);
            for arc in &arcs {
                push_polyline(&mut pb, &mut any, &arc.screen);
            }
        }
    } else {
        let vp = camera_view_proj(cam, w, h);
        // Meridians
        let mut lon = -180.0;
        while lon < 180.0 - 1e-6 {
            let mut cur: Vec<(f32, f32)> = Vec::new();
            let mut lat = -75.0_f64;
            while lat <= 75.0 + 1e-6 {
                let world = lonlat_to_local_world_scaled(cam, lon, lat.min(75.0), 0.0, rs);
                if let Some((sp, _)) = project_world_point(vp, world, w, h) {
                    if let Some(&prev) = cur.last() {
                        if (sp.x - prev.0).abs() > w * 0.55 || (sp.y - prev.1).abs() > h * 0.85 {
                            push_polyline(&mut pb, &mut any, &cur);
                            cur.clear();
                        }
                    }
                    cur.push((sp.x, sp.y));
                } else if !cur.is_empty() {
                    push_polyline(&mut pb, &mut any, &cur);
                    cur.clear();
                }
                lat += 5.0;
            }
            push_polyline(&mut pb, &mut any, &cur);
            lon += step;
        }
        // Parallels (start opposite camera longitude so lines never jump across viewport center)
        let lat_steps = (75.0 / step).floor() as i32;
        for li in -lat_steps..=lat_steps {
            let lat = li as f64 * step;
            let mut cur: Vec<(f32, f32)> = Vec::new();
            let mut d = -179.9_f64;
            while d <= 179.9 + 1e-6 {
                let lon = cam.lon + d.min(179.9);
                let world = lonlat_to_local_world_scaled(cam, lon, lat, 0.0, rs);
                if let Some((sp, _)) = project_world_point(vp, world, w, h) {
                    if let Some(&prev) = cur.last() {
                        if (sp.x - prev.0).abs() > w * 0.55 || (sp.y - prev.1).abs() > h * 0.85 {
                            push_polyline(&mut pb, &mut any, &cur);
                            cur.clear();
                        }
                    }
                    cur.push((sp.x, sp.y));
                } else if !cur.is_empty() {
                    push_polyline(&mut pb, &mut any, &cur);
                    cur.clear();
                }
                d += 4.0;
            }
            push_polyline(&mut pb, &mut any, &cur);
        }
    }

    if !any {
        return;
    }
    let Some(path) = pb.finish() else {
        return;
    };
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        graticule.color[0],
        graticule.color[1],
        graticule.color[2],
        graticule.color[3],
    ));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Butt,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

#[allow(clippy::too_many_arguments)]
pub fn render_vector_layers(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    scene: &Scene,
    time_s: f64,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
    assets: &mut AnchorAssets,
    flags: Option<&FlagCache>,
    rt: Option<&tokio::runtime::Handle>,
) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let vp = camera_view_proj(cam, w, h);
    let globe_cam = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    let elev_opt = elevation.filter(|e| !e.is_empty());

    for layer in &scene.layers {
        if !scene.is_layer_effectively_visible(layer) || time_s < layer.in_s || time_s > layer.out_s
        {
            continue;
        }
        let (opacity_mul, _) = evaluate_layer_entrance(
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
        let rs = viewport_scale(h as f64) as f32;
        let motion = evaluate_layer_motion(layer, time_s, rs);
        let eff_opacity = (opacity_mul * motion.pulse_mul).clamp(0.0, 1.0);
        if eff_opacity <= 0.001 {
            continue;
        }
        match &layer.kind {
            LayerKind::Polygon {
                rings,
                style,
                draw_on_s,
                ..
            } => {
                let progress = draw_on_progress(time_s, *draw_on_s);
                let fill_img = resolve_overlay_image(
                    style.fill_image_path.as_deref(),
                    style.flag_code.as_deref(),
                    assets,
                    flags,
                    rt,
                );
                if let Some(ref gc) = globe_cam {
                    draw_polygon_layer_globe(
                        pixmap,
                        gc,
                        rings,
                        style,
                        fill_img.as_deref(),
                        progress,
                        eff_opacity,
                        time_s,
                        layer.entrance_anim,
                        &motion,
                        elev_opt,
                    );
                } else {
                    draw_polygon_layer(
                        pixmap,
                        cam,
                        vp,
                        rings,
                        style,
                        fill_img.as_deref(),
                        progress,
                        eff_opacity,
                        time_s,
                        layer.entrance_anim,
                        &motion,
                        elev_opt,
                    );
                }
            }
            LayerKind::Route {
                points,
                style,
                draw_on_s,
                curved_arc,
                ..
            } => {
                let progress = draw_on_progress(time_s, *draw_on_s);
                if let Some(ref gc) = globe_cam {
                    draw_route_layer_globe(
                        pixmap,
                        gc,
                        points,
                        style,
                        progress,
                        *curved_arc,
                        eff_opacity,
                        time_s,
                        layer.in_s,
                        &motion,
                        elev_opt,
                    );
                } else {
                    draw_route_layer(
                        pixmap,
                        cam,
                        vp,
                        points,
                        style,
                        progress,
                        *curved_arc,
                        eff_opacity,
                        time_s,
                        layer.in_s,
                        &motion,
                        elev_opt,
                    );
                }
            }
            _ => {}
        }
    }
}

fn draw_on_progress(time_s: f64, draw_on_s: Option<(f64, f64)>) -> f32 {
    let Some((start, end)) = draw_on_s else {
        return 1.0;
    };
    let span = (end - start).max(1e-6);
    ((time_s - start) / span).clamp(0.0, 1.0) as f32
}

const TERRAIN_SUBDIV_TARGET_PX: f32 = 24.0;
const TERRAIN_SUBDIV_MAX_STEPS: usize = 16;

fn project_ring(
    cam: &CameraState,
    vp: glam::Mat4,
    ring: &[[f64; 2]],
    w: f32,
    h: f32,
    elevation: Option<&ElevationField>,
) -> Vec<(f32, f32)> {
    let rs = viewport_scale(h as f64);
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(ring.len().min(512));
    if let Some(elev) = elevation {
        if ring.len() < 2 {
            return out;
        }
        let proj_pt = |lon: f64, lat: f64| -> Option<(f32, f32)> {
            let h_px = elev.ground_height_px_flat(lon, lat, cam);
            let world = lonlat_to_local_world_scaled(cam, lon, lat, h_px, rs);
            project_world_point(vp, world, w, h).map(|(sp, _)| (sp.x, sp.y))
        };
        let mut prev_geo = ring[0];
        let mut prev_scr = proj_pt(prev_geo[0], prev_geo[1]);
        if let Some(sp) = prev_scr {
            out.push(sp);
        }
        for &cur_geo in &ring[1..] {
            let cur_scr = proj_pt(cur_geo[0], cur_geo[1]);
            if let (Some(ps), Some(cs)) = (prev_scr, cur_scr) {
                let dist = ((cs.0 - ps.0).powi(2) + (cs.1 - ps.1).powi(2)).sqrt();
                if dist > TERRAIN_SUBDIV_TARGET_PX {
                    let steps = ((dist / TERRAIN_SUBDIV_TARGET_PX).ceil() as usize)
                        .clamp(2, TERRAIN_SUBDIV_MAX_STEPS);
                    let dlon = shortest_lon_delta(prev_geo[0], cur_geo[0]);
                    let dlat = cur_geo[1] - prev_geo[1];
                    for s in 1..steps {
                        let u = s as f64 / steps as f64;
                        if let Some(mp) = proj_pt(prev_geo[0] + dlon * u, prev_geo[1] + dlat * u) {
                            push_decimated(&mut out, mp);
                        }
                    }
                }
            }
            if let Some(cs) = cur_scr {
                push_decimated(&mut out, cs);
            }
            prev_geo = cur_geo;
            prev_scr = cur_scr;
        }
        return out;
    }

    for pt in ring {
        let world = lonlat_to_local_world_scaled(cam, pt[0], pt[1], 0.0, rs);
        if let Some((sp, _)) = project_world_point(vp, world, w, h) {
            if let Some(&prev) = out.last() {
                let dx = sp.x - prev.0;
                let dy = sp.y - prev.1;
                // Sub-pixel decimation: skip vertices closer than ~1.2 px on screen
                if dx * dx + dy * dy < 1.44 {
                    continue;
                }
            }
            out.push((sp.x, sp.y));
        }
    }
    out
}

fn ring_intersects_viewport(ring: &[(f32, f32)], w: f32, h: f32, pad: f32) -> bool {
    let (mut minx, mut maxx, mut miny, mut maxy) =
        (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for &(x, y) in ring {
        minx = minx.min(x);
        maxx = maxx.max(x);
        miny = miny.min(y);
        maxy = maxy.max(y);
    }
    maxx >= -pad && minx <= w + pad && maxy >= -pad && miny <= h + pad
}

fn ring_area_cos_corrected(ring: &[[f64; 2]]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut unwrapped_x = Vec::with_capacity(ring.len());
    let mut cur_lon = ring[0][0];
    let mut lat_sum = ring[0][1];
    unwrapped_x.push(cur_lon);
    for pt in &ring[1..] {
        cur_lon += shortest_lon_delta(cur_lon, pt[0]);
        unwrapped_x.push(cur_lon);
        lat_sum += pt[1];
    }
    let mean_lat = (lat_sum / ring.len() as f64).clamp(-89.9, 89.9);
    let cos_lat = mean_lat.to_radians().cos().abs();

    let mut sum = 0.0_f64;
    let n = ring.len();
    for i in 0..n {
        let j = (i + 1) % n;
        sum += unwrapped_x[i] * ring[j][1] - unwrapped_x[j] * ring[i][1];
    }
    (0.5 * sum).abs() * cos_lat
}

pub fn filter_polygon_rings<'a>(
    rings: &'a [Vec<[f64; 2]>],
    style: &PolygonStyle,
) -> Vec<&'a Vec<[f64; 2]>> {
    if rings.is_empty() {
        return Vec::new();
    }
    if !style.mainland_only && !(style.min_island_ratio > 0.0) {
        return rings.iter().collect();
    }

    let areas: Vec<f64> = rings.iter().map(|r| ring_area_cos_corrected(r)).collect();
    let mut max_idx = 0usize;
    let mut max_area = areas[0];
    for (i, &area) in areas.iter().enumerate().skip(1) {
        if area > max_area {
            max_area = area;
            max_idx = i;
        }
    }

    if style.mainland_only {
        return vec![&rings[max_idx]];
    }

    let threshold = max_area * (style.min_island_ratio.clamp(0.0, 1.0) as f64);
    rings
        .iter()
        .enumerate()
        .filter(|&(i, _)| i == max_idx || areas[i] >= threshold)
        .map(|(_, r)| r)
        .collect()
}

fn build_wipe_rect_path(
    fill_path: &Path,
    entrance: EntranceAnim,
    wipe_frac: f32,
) -> Option<Path> {
    if wipe_frac >= 0.999 {
        return None;
    }
    let bounds = fill_path.bounds();
    let bw = bounds.width();
    let bh = bounds.height();
    let frac = wipe_frac.clamp(0.0, 1.0);
    let rect = match entrance {
        EntranceAnim::WipeLeftToRight => {
            let cw = bw * frac;
            if cw <= 0.01 || bh <= 0.01 {
                return None;
            }
            Rect::from_xywh(bounds.left(), bounds.top() - 2.0, cw, bh + 4.0)?
        }
        EntranceAnim::WipeTopToBottom => {
            let ch = bh * frac;
            if bw <= 0.01 || ch <= 0.01 {
                return None;
            }
            Rect::from_xywh(bounds.left() - 2.0, bounds.top(), bw + 4.0, ch)?
        }
        _ => return None,
    };
    Some(PathBuilder::from_rect(rect))
}

fn is_wipe_entrance(entrance: EntranceAnim) -> bool {
    matches!(
        entrance,
        EntranceAnim::WipeLeftToRight | EntranceAnim::WipeTopToBottom
    )
}

fn animated_dash(
    enabled: bool,
    stroke_w: f32,
    speed_px_s: f32,
    time_s: f64,
    rs: f32,
) -> Option<StrokeDash> {
    if !enabled {
        return None;
    }
    let dash_len = (stroke_w * 3.0).max(4.0 * rs);
    let gap_len = (stroke_w * 2.0).max(3.0 * rs);
    let period = dash_len + gap_len;
    let phase = (-(time_s as f32 * speed_px_s * rs)).rem_euclid(period);
    StrokeDash::new(vec![dash_len, gap_len], phase)
}

/// Strokes parallel diagonal hatch lines clipped inside `fill_path` using an antialiased EvenOdd mask.
pub fn draw_polygon_hatch(
    pixmap: &mut Pixmap,
    fill_path: &Path,
    style: &PolygonStyle,
    opacity_mul: f32,
    rs: f32,
) {
    draw_polygon_hatch_clipped(pixmap, fill_path, style, opacity_mul, rs, None);
}

fn draw_polygon_hatch_clipped(
    pixmap: &mut Pixmap,
    fill_path: &Path,
    style: &PolygonStyle,
    opacity_mul: f32,
    rs: f32,
    wipe_rect: Option<&Path>,
) {
    if !style.hatch_enabled || opacity_mul <= 0.001 || style.hatch_color[3] == 0 {
        return;
    }
    let hatch_alpha = (style.hatch_color[3] as f32 * opacity_mul).clamp(0.0, 255.0) as u8;
    if hatch_alpha == 0 {
        return;
    }
    let w = pixmap.width();
    let h = pixmap.height();
    let Some(mut mask) = Mask::new(w, h) else {
        return;
    };
    mask.fill_path(fill_path, FillRule::EvenOdd, true, Transform::identity());
    if let Some(wr) = wipe_rect {
        mask.intersect_path(wr, FillRule::Winding, true, Transform::identity());
    }

    let bounds = fill_path.bounds();
    let min_x = bounds.left().floor().clamp(0.0, w as f32);
    let max_x = bounds.right().ceil().clamp(0.0, w as f32);
    let min_y = bounds.top().floor().clamp(0.0, h as f32);
    let max_y = bounds.bottom().ceil().clamp(0.0, h as f32);
    if max_x <= min_x || max_y <= min_y {
        return;
    }

    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;
    let width_px = (style.hatch_width_px.clamp(0.5, 12.0) * rs).max(0.5);
    let diag = ((max_x - min_x).powi(2) + (max_y - min_y).powi(2)).sqrt();
    let half_extent = diag * 0.5 + width_px * 2.0;

    let angle_rad = style.hatch_angle_deg.clamp(0.0, 180.0).to_radians();
    let dx = angle_rad.cos();
    let dy = angle_rad.sin();
    let nx = -dy;
    let ny = dx;

    let spacing = (style.hatch_spacing_px.clamp(4.0, 64.0) * rs).max(2.0);
    let count = ((half_extent / spacing).ceil() as i32).min(4096);

    let mut pb = PathBuilder::new();
    for i in -count..=count {
        let offset = i as f32 * spacing;
        let ox = cx + nx * offset;
        let oy = cy + ny * offset;
        pb.move_to(ox - dx * half_extent, oy - dy * half_extent);
        pb.line_to(ox + dx * half_extent, oy + dy * half_extent);
    }
    let Some(hatch_path) = pb.finish() else {
        return;
    };

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        style.hatch_color[0],
        style.hatch_color[1],
        style.hatch_color[2],
        hatch_alpha,
    ));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: width_px,
        line_cap: LineCap::Butt,
        ..Stroke::default()
    };
    pixmap.stroke_path(
        &hatch_path,
        &paint,
        &stroke,
        Transform::identity(),
        Some(&mask),
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_polygon_layer(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    vp: glam::Mat4,
    rings: &[Vec<[f64; 2]>],
    style: &PolygonStyle,
    fill_img: Option<&RgbaImage>,
    progress: f32,
    opacity_mul: f32,
    time_s: f64,
    entrance: EntranceAnim,
    motion: &LayerMotionMod,
    elevation: Option<&ElevationField>,
) {
    if opacity_mul <= 0.001 {
        return;
    }
    let filtered = filter_polygon_rings(rings, style);
    if filtered.is_empty() {
        return;
    }
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;
    let stroke_w = style.stroke_width * rs;
    let eff_glow = style.glow + motion.glow_boost;
    let glow_w = eff_glow * rs;
    let lift = if style.lift_px > 0.1 {
        style.lift_px.clamp(0.0, 36.0) * rs
    } else {
        0.0
    };
    let pad = (stroke_w + glow_w * 2.0 + lift + 16.0 * rs).max(24.0);
    let mut projected: Vec<Vec<(f32, f32)>> = filtered
        .into_iter()
        .map(|r| project_ring(cam, vp, r, w, h, elevation))
        .filter(|r| r.len() >= 3 && ring_intersects_viewport(r, w, h, pad))
        .collect();
    if projected.is_empty() {
        return;
    }

    // Optional inverse mask dimming outside highlighted polygon (at ground base).
    if style.dim_outside > 0.001 {
        let mut pb = PathBuilder::new();
        // Outer full-screen rectangle (clockwise)
        pb.move_to(0.0, 0.0);
        pb.line_to(w, 0.0);
        pb.line_to(w, h);
        pb.line_to(0.0, h);
        pb.close();
        for ring in &projected {
            pb.move_to(ring[0].0, ring[0].1);
            for p in &ring[1..] {
                pb.line_to(p.0, p.1);
            }
            pb.close();
        }
        if let Some(mask_path) = pb.finish() {
            let alpha = (style.dim_outside.clamp(0.0, 1.0) * 255.0 * opacity_mul) as u8;
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(0, 0, 0, alpha));
            paint.anti_alias = true;
            pixmap.fill_path(&mask_path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }

    // 3D Country Lift drop shadow & extruded side wall before translating top surface upward.
    if lift > 0.05 {
        if let Some(base_path) = build_rings_path(&projected) {
            draw_polygon_lift_shadow_and_wall(pixmap, &base_path, style, opacity_mul, lift);
        }
        for ring in &mut projected {
            for p in ring.iter_mut() {
                p.1 -= lift;
            }
        }
    }

    // Polygon fill + optional masked flag/image fill + clipped diagonal hatch (with optional wipe sweep)
    let wipe_active = is_wipe_entrance(entrance) && motion.wipe_frac < 0.999;
    if (style.fill[3] > 0 || fill_img.is_some() || style.hatch_enabled)
        && (!wipe_active || motion.wipe_frac > 0.001)
    {
        if let Some(path) = build_rings_path(&projected) {
            let wipe_rect = if wipe_active {
                build_wipe_rect_path(&path, entrance, motion.wipe_frac)
            } else {
                None
            };
            let fill_mask = if let Some(ref wr) = wipe_rect {
                let mut m = Mask::new(pixmap.width(), pixmap.height());
                if let Some(ref mut mask) = m {
                    mask.fill_path(wr, FillRule::Winding, true, Transform::identity());
                }
                m
            } else {
                None
            };
            if style.fill[3] > 0 {
                let mut paint = Paint::default();
                let fill_a = ((style.fill[3] as f32) * progress * opacity_mul) as u8;
                paint.set_color(Color::from_rgba8(style.fill[0], style.fill[1], style.fill[2], fill_a));
                paint.blend_mode = to_tiny_skia_blend_mode(style.blend_mode);
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::EvenOdd,
                    Transform::identity(),
                    fill_mask.as_ref(),
                );
            }
            if let Some(img) = fill_img {
                let img_op = style.fill_image_opacity.clamp(0.0, 1.0) * opacity_mul * progress;
                if img_op > 0.001 {
                    if let Some(mut img_mask) = Mask::new(pixmap.width(), pixmap.height()) {
                        img_mask.fill_path(&path, FillRule::EvenOdd, true, Transform::identity());
                        if let Some(ref wr) = wipe_rect {
                            img_mask.intersect_path(wr, FillRule::Winding, true, Transform::identity());
                        }
                        blit_cover_fit_masked(
                            pixmap,
                            img,
                            path.bounds(),
                            &img_mask,
                            img_op,
                            style.fill_image_scale,
                            [style.fill_image_offset_x, style.fill_image_offset_y],
                            style.fill_image_edge_extend,
                            style.blend_mode,
                        );
                    }
                }
            }
            if style.hatch_enabled {
                draw_polygon_hatch_clipped(
                    pixmap,
                    &path,
                    style,
                    opacity_mul * progress,
                    rs,
                    wipe_rect.as_ref(),
                );
            }
        }
    }

    // Glow + crisp outline stroke (supports draw-on trim and animated dashes)
    let dash = animated_dash(
        style.stroke_dashed,
        stroke_w,
        style.stroke_dash_speed_px_s,
        time_s,
        rs,
    );
    let glow_alpha = ((64.0 + motion.glow_boost * 6.0) * opacity_mul).clamp(0.0, 180.0) as u8;
    for ring in &projected {
        let trimmed = trim_points(ring, progress);
        if trimmed.len() < 2 {
            continue;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(trimmed[0].0, trimmed[0].1);
        for p in &trimmed[1..] {
            pb.line_to(p.0, p.1);
        }
        if progress >= 0.999 {
            pb.close();
        }
        let Some(path) = pb.finish() else { continue };

        if eff_glow > 0.5 && glow_alpha > 0 {
            let mut g_paint = Paint::default();
            g_paint.set_color(Color::from_rgba8(
                style.stroke[0],
                style.stroke[1],
                style.stroke[2],
                glow_alpha,
            ));
            g_paint.anti_alias = true;
            let g_stroke = Stroke {
                width: stroke_w + glow_w * 1.4,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                dash: dash.clone(),
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &g_paint, &g_stroke, Transform::identity(), None);
        }

        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(
            style.stroke[0],
            style.stroke[1],
            style.stroke[2],
            ((style.stroke[3] as f32) * opacity_mul) as u8,
        ));
        paint.anti_alias = true;
        let stroke = Stroke {
            width: stroke_w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            dash: dash.clone(),
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn polyline_length(pts: &[(f32, f32)]) -> f32 {
    pts.windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum()
}

fn sample_screen_polyline(pts: &[(f32, f32)], dist: f32) -> Option<((f32, f32), (f32, f32))> {
    if pts.len() < 2 {
        return None;
    }
    let mut accum = 0.0_f32;
    for w in pts.windows(2) {
        let dx = w[1].0 - w[0].0;
        let dy = w[1].1 - w[0].1;
        let len = (dx * dx + dy * dy).sqrt();
        if len <= 1e-5 {
            continue;
        }
        if dist <= accum + len {
            let u = ((dist - accum) / len).clamp(0.0, 1.0);
            let px = w[0].0 + dx * u;
            let py = w[0].1 + dy * u;
            return Some(((px, py), (dx / len, dy / len)));
        }
        accum += len;
    }
    None
}

fn draw_route_chevrons_on_arcs(
    pixmap: &mut Pixmap,
    arcs: &[Vec<(f32, f32)>],
    route_w: f32,
    style: &RouteStyle,
    time_s: f64,
    opacity_mul: f32,
    rsf: f32,
) {
    if !style.chevron_enabled || opacity_mul <= 0.001 {
        return;
    }
    let spacing = style.chevron_spacing_px.clamp(12.0, 160.0) * rsf;
    if spacing <= 1.0 {
        return;
    }
    let offset = (time_s as f32 * style.chevron_speed_px_s * rsf).rem_euclid(spacing);
    let half_len = (route_w * 0.9).max(4.0 * rsf);
    let wing = (route_w * 0.85).max(4.0 * rsf);
    let stroke_w = (route_w * 0.34).max(1.6 * rsf);

    let mut pb = PathBuilder::new();
    let mut any = false;
    let mut global_accum = 0.0_f32;
    for arc in arcs {
        let alen = polyline_length(arc);
        if alen <= 1e-3 {
            continue;
        }
        let mut d = offset - (global_accum.rem_euclid(spacing));
        if d < 0.0 {
            d += spacing;
        }
        while d < alen {
            if let Some(((px, py), (tx, ty))) = sample_screen_polyline(arc, d) {
                let nx = -ty;
                let ny = tx;
                pb.move_to(px - tx * half_len + nx * wing, py - ty * half_len + ny * wing);
                pb.line_to(px + tx * half_len, py + ty * half_len);
                pb.line_to(px - tx * half_len - nx * wing, py - ty * half_len - ny * wing);
                any = true;
            }
            d += spacing;
        }
        global_accum += alen;
    }
    if !any {
        return;
    }
    let Some(path) = pb.finish() else {
        return;
    };

    // Crisp subtle dark backing + bright chevron stroke so chevrons pop over any basemap
    let mut back_paint = Paint::default();
    back_paint.set_color(Color::from_rgba8(
        0,
        0,
        0,
        (130.0 * opacity_mul).clamp(0.0, 255.0) as u8,
    ));
    back_paint.anti_alias = true;
    let back_stroke = Stroke {
        width: stroke_w + 1.8 * rsf,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &back_paint, &back_stroke, Transform::identity(), None);

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        255,
        255,
        255,
        (235.0 * opacity_mul).clamp(0.0, 255.0) as u8,
    ));
    paint.anti_alias = true;
    let stroke = Stroke {
        width: stroke_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
}

fn slice_arcs_range(arcs: &[Vec<(f32, f32)>], start_d: f32, end_d: f32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    let mut accum = 0.0_f32;
    for arc in arcs {
        if arc.len() < 2 {
            continue;
        }
        for w in arc.windows(2) {
            let dx = w[1].0 - w[0].0;
            let dy = w[1].1 - w[0].1;
            let len = (dx * dx + dy * dy).sqrt();
            if len <= 1e-5 {
                continue;
            }
            let s0 = accum;
            let s1 = accum + len;
            accum = s1;
            if s1 <= start_d || s0 >= end_d {
                continue;
            }
            let u0 = ((start_d - s0) / len).clamp(0.0, 1.0);
            let u1 = ((end_d - s0) / len).clamp(0.0, 1.0);
            let p0 = (w[0].0 + dx * u0, w[0].1 + dy * u0);
            let p1 = (w[0].0 + dx * u1, w[0].1 + dy * u1);
            if out.is_empty() {
                out.push(p0);
            }
            out.push(p1);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_route_comet_on_arcs(
    pixmap: &mut Pixmap,
    arcs: &[Vec<(f32, f32)>],
    route_w: f32,
    style: &RouteStyle,
    time_s: f64,
    in_s: f64,
    opacity_mul: f32,
    rsf: f32,
) {
    if !style.comet_enabled || opacity_mul <= 0.001 || style.comet_color[3] == 0 {
        return;
    }
    let total_len: f32 = arcs.iter().map(|a| polyline_length(a)).sum();
    if total_len <= 1.0 {
        return;
    }
    let period = style.comet_period_s.clamp(0.3, 12.0) as f64;
    let u = ((time_s - in_s).max(0.0) / period).fract() as f32;
    let head_d = u * total_len;
    let tail_len = (total_len * 0.14).clamp(18.0 * rsf, 140.0 * rsf).min(total_len);
    let tail_start = (head_d - tail_len).max(0.0);
    let c = style.comet_color;
    let base_a = (c[3] as f32 / 255.0) * opacity_mul;

    const SEGMENTS: usize = 8;
    let span = (head_d - tail_start).max(0.0);
    if span > 0.5 {
        for i in 0..SEGMENTS {
            let f0 = i as f32 / SEGMENTS as f32;
            let f1 = (i + 1) as f32 / SEGMENTS as f32;
            let d0 = tail_start + span * f0;
            let d1 = tail_start + span * f1;
            let seg = slice_arcs_range(arcs, d0, d1);
            if seg.len() < 2 {
                continue;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(seg[0].0, seg[0].1);
            for p in &seg[1..] {
                pb.line_to(p.0, p.1);
            }
            let Some(path) = pb.finish() else { continue };
            let alpha = ((f1.powf(1.6) * base_a) * 255.0).clamp(0.0, 255.0) as u8;
            if alpha == 0 {
                continue;
            }
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(c[0], c[1], c[2], alpha));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: route_w * (0.45 + 0.85 * f1),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }

    // Find head position across arcs
    let mut accum = 0.0_f32;
    let mut head_pos = None;
    for arc in arcs {
        let alen = polyline_length(arc);
        if head_d <= accum + alen {
            head_pos = sample_screen_polyline(arc, head_d - accum).map(|(p, _)| p);
            break;
        }
        accum += alen;
    }
    if let Some((hx, hy)) = head_pos {
        let head_r = (route_w * 1.15).max(4.0 * rsf);
        if let Some(halo) = PathBuilder::from_circle(hx, hy, head_r * 2.1) {
            let mut hp = Paint::default();
            hp.set_color(Color::from_rgba8(
                c[0],
                c[1],
                c[2],
                (base_a * 85.0).clamp(0.0, 255.0) as u8,
            ));
            hp.anti_alias = true;
            pixmap.fill_path(&halo, &hp, FillRule::Winding, Transform::identity(), None);
        }
        if let Some(dot) = PathBuilder::from_circle(hx, hy, head_r) {
            let mut dp = Paint::default();
            dp.set_color(Color::from_rgba8(
                c[0],
                c[1],
                c[2],
                (base_a * 255.0).clamp(0.0, 255.0) as u8,
            ));
            dp.anti_alias = true;
            pixmap.fill_path(&dot, &dp, FillRule::Winding, Transform::identity(), None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_route_layer(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    vp: glam::Mat4,
    points: &[[f64; 2]],
    style: &RouteStyle,
    progress: f32,
    curved_arc: bool,
    opacity_mul: f32,
    time_s: f64,
    in_s: f64,
    motion: &LayerMotionMod,
    elevation: Option<&ElevationField>,
) {
    if points.len() < 2 || progress <= 0.001 || opacity_mul <= 0.001 {
        return;
    }
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64);
    let rsf = rs as f32;
    let route_w = style.width * rsf;

    let expanded = if curved_arc && points.len() == 2 {
        sample_arc_points(points[0], points[1], 32)
    } else {
        points.iter().map(|p| (p[0], p[1], 0.0)).collect()
    };

    let proj: Vec<(f32, f32)> = if let Some(elev) = elevation {
        let mut out = Vec::with_capacity(expanded.len() * 2);
        let proj_pt = |lon: f64, lat: f64, base_h: f64| -> Option<(f32, f32)> {
            let h_px = base_h + elev.ground_height_px_flat(lon, lat, cam);
            let world = lonlat_to_local_world_scaled(cam, lon, lat, h_px, rs);
            project_world_point(vp, world, w, h).map(|(sp, _)| (sp.x, sp.y))
        };
        let mut prev = expanded[0];
        let mut prev_scr = proj_pt(prev.0, prev.1, prev.2);
        if let Some(sp) = prev_scr {
            out.push(sp);
        }
        for &cur in &expanded[1..] {
            let cur_scr = proj_pt(cur.0, cur.1, cur.2);
            if let (Some(ps), Some(cs)) = (prev_scr, cur_scr) {
                let dist = ((cs.0 - ps.0).powi(2) + (cs.1 - ps.1).powi(2)).sqrt();
                if dist > TERRAIN_SUBDIV_TARGET_PX {
                    let steps = ((dist / TERRAIN_SUBDIV_TARGET_PX).ceil() as usize)
                        .clamp(2, TERRAIN_SUBDIV_MAX_STEPS);
                    let dlon = shortest_lon_delta(prev.0, cur.0);
                    let dlat = cur.1 - prev.1;
                    let dh = cur.2 - prev.2;
                    for s in 1..steps {
                        let u = s as f64 / steps as f64;
                        if let Some(mp) =
                            proj_pt(prev.0 + dlon * u, prev.1 + dlat * u, prev.2 + dh * u)
                        {
                            out.push(mp);
                        }
                    }
                }
            }
            if let Some(cs) = cur_scr {
                out.push(cs);
            }
            prev = cur;
            prev_scr = cur_scr;
        }
        out
    } else {
        expanded
            .iter()
            .filter_map(|&(lon, lat, elev)| {
                let world = lonlat_to_local_world_scaled(cam, lon, lat, elev, rs);
                project_world_point(vp, world, w, h).map(|(sp, _)| (sp.x, sp.y))
            })
            .collect()
    };

    let trimmed = trim_points(&proj, progress);
    if trimmed.len() < 2 {
        return;
    }

    let mut pb = PathBuilder::new();
    pb.move_to(trimmed[0].0, trimmed[0].1);
    for p in &trimmed[1..] {
        pb.line_to(p.0, p.1);
    }
    let Some(path) = pb.finish() else { return };

    // 1. Soft outer glow
    let eff_glow = (style.glow + motion.glow_boost).max(0.0);
    if eff_glow > 0.5 {
        let glow_alpha = ((68.0 + motion.glow_boost * 6.0) * opacity_mul).clamp(0.0, 180.0) as u8;
        if glow_alpha > 0 {
            let mut g_paint = Paint::default();
            g_paint.set_color(Color::from_rgba8(
                style.color[0],
                style.color[1],
                style.color[2],
                glow_alpha,
            ));
            g_paint.anti_alias = true;
            let g_stroke = Stroke {
                width: route_w + style.casing_width.max(0.0) * 2.0 * rsf + eff_glow * 1.5 * rsf,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &g_paint, &g_stroke, Transform::identity(), None);
        }
    }

    // 2. Contrasting casing stroke underneath
    if style.casing_width > 0.01 && style.casing_color[3] > 0 {
        let mut c_paint = Paint::default();
        c_paint.set_color(Color::from_rgba8(
            style.casing_color[0],
            style.casing_color[1],
            style.casing_color[2],
            ((style.casing_color[3] as f32) * opacity_mul).clamp(0.0, 255.0) as u8,
        ));
        c_paint.anti_alias = true;
        let c_stroke = Stroke {
            width: route_w + style.casing_width * 2.0 * rsf,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &c_paint, &c_stroke, Transform::identity(), None);
    }

    // 3. Main route stroke (with optional animated dashes)
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        style.color[0],
        style.color[1],
        style.color[2],
        ((style.color[3] as f32) * opacity_mul) as u8,
    ));
    paint.anti_alias = true;
    let dash = animated_dash(style.dashed, route_w, style.dash_speed_px_s, time_s, rsf);
    let stroke = Stroke {
        width: route_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);

    // 4. Marching chevrons & 5. Looping comet light pulse
    let single_arc = [trimmed.clone()];
    draw_route_chevrons_on_arcs(pixmap, &single_arc, route_w, style, time_s, opacity_mul, rsf);
    draw_route_comet_on_arcs(
        pixmap,
        &single_arc,
        route_w,
        style,
        time_s,
        in_s,
        opacity_mul,
        rsf,
    );

    if style.arrow_head {
        let a = trimmed[trimmed.len() - 2];
        let b = trimmed[trimmed.len() - 1];
        let ang = (b.1 - a.1).atan2(b.0 - a.0);
        let len = (route_w * 3.5).max(10.0 * rsf);
        let p1 = (b.0 - len * (ang - 0.5).cos(), b.1 - len * (ang - 0.5).sin());
        let p2 = (b.0 - len * (ang + 0.5).cos(), b.1 - len * (ang + 0.5).sin());
        let mut ab = PathBuilder::new();
        ab.move_to(b.0, b.1);
        ab.line_to(p1.0, p1.1);
        ab.line_to(p2.0, p2.1);
        ab.close();
        if let Some(arrow) = ab.finish() {
            pixmap.fill_path(&arrow, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }
}

fn sample_arc_points(a: [f64; 2], b: [f64; 2], steps: usize) -> Vec<(f64, f64, f64)> {
    let dist = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let max_h = (dist * 8.0).clamp(20.0, 180.0);
    (0..=steps)
        .map(|i| {
            let u = i as f64 / steps as f64;
            let lon = a[0] + (b[0] - a[0]) * u;
            let lat = a[1] + (b[1] - a[1]) * u;
            let elev = (std::f64::consts::PI * u).sin() * max_h;
            (lon, lat, elev)
        })
        .collect()
}

fn trim_points(pts: &[(f32, f32)], progress: f32) -> Vec<(f32, f32)> {
    if progress >= 0.999 || pts.len() < 2 {
        return pts.to_vec();
    }
    let mut total = 0.0_f32;
    let mut lens = Vec::with_capacity(pts.len() - 1);
    for w in pts.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        lens.push(d);
        total += d;
    }
    let target = total * progress.clamp(0.0, 1.0);
    let mut out = vec![pts[0]];
    let mut accum = 0.0;
    for (i, &len) in lens.iter().enumerate() {
        if accum + len <= target {
            out.push(pts[i + 1]);
            accum += len;
        } else {
            let u = if len > 1e-6 {
                (target - accum) / len
            } else {
                0.0
            };
            let a = pts[i];
            let b = pts[i + 1];
            out.push((a.0 + (b.0 - a.0) * u, a.1 + (b.1 - a.1) * u));
            break;
        }
    }
    out
}

const GLOBE_GEODESIC_STEP_DEG: f64 = 2.0;

fn subdivide_polyline_geodesic(pts: &[[f64; 2]], closed: bool, max_step_deg: f64) -> Vec<[f64; 2]> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(pts.len() * 2);
    out.push(pts[0]);
    for w in pts.windows(2) {
        let seg = subdivide_geodesic_segment(w[0], w[1], max_step_deg);
        for &p in seg.iter().skip(1) {
            out.push(p);
        }
    }
    if closed {
        let first = pts[0];
        let last = *pts.last().unwrap();
        if (first[0] - last[0]).abs() > 1e-9 || (first[1] - last[1]).abs() > 1e-9 {
            let seg = subdivide_geodesic_segment(last, first, max_step_deg);
            for &p in seg.iter().skip(1) {
                out.push(p);
            }
        }
    }
    out
}

#[inline]
fn find_horizon_crossing(gc: &GlobeCamera, p_vis: DVec3, p_occ: DVec3) -> DVec3 {
    let r_vis = p_vis.length();
    let r_occ = p_occ.length();
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    let mut best = p_vis;
    for _ in 0..8 {
        let mid = (lo + hi) * 0.5;
        let dir = p_vis.lerp(p_occ, mid).normalize_or_zero();
        let r = r_vis + (r_occ - r_vis) * mid;
        let cand = dir * r;
        if gc.is_point_visible(cand) {
            best = cand;
            lo = mid;
        } else {
            hi = mid;
        }
    }
    best
}

#[inline]
fn push_decimated(arc: &mut Vec<(f32, f32)>, pt: (f32, f32)) {
    if let Some(&prev) = arc.last() {
        let dx = pt.0 - prev.0;
        let dy = pt.1 - prev.1;
        if dx * dx + dy * dy < 1.44 {
            return;
        }
    }
    arc.push(pt);
}

struct ClippedGlobeArc {
    screen: Vec<(f32, f32)>,
    start_world: Option<DVec3>,
    end_world: Option<DVec3>,
}

fn project_polyline_clipped_globe(
    gc: &GlobeCamera,
    pts: &[(f64, f64, f64)],
) -> (Vec<ClippedGlobeArc>, bool, bool) {
    if pts.is_empty() {
        return (Vec::new(), false, false);
    }
    let mut arcs: Vec<ClippedGlobeArc> = Vec::new();
    let mut current: Option<ClippedGlobeArc> = None;
    let mut any_clipped = false;
    let mut last_visible = false;

    let mut prev_world = gc.lonlat_to_world(pts[0].0, pts[0].1, pts[0].2);
    let mut prev_vis = gc.is_point_visible(prev_world);
    if prev_vis {
        if let Some((sp, _)) = gc.project_world_unchecked(prev_world) {
            current = Some(ClippedGlobeArc {
                screen: vec![(sp.x, sp.y)],
                start_world: None,
                end_world: None,
            });
        }
    } else {
        any_clipped = true;
    }

    for &(lon, lat, elev) in &pts[1..] {
        let cur_world = gc.lonlat_to_world(lon, lat, elev);
        let cur_vis = gc.is_point_visible(cur_world);

        match (prev_vis, cur_vis) {
            (true, true) => {
                if let Some((sp, _)) = gc.project_world_unchecked(cur_world) {
                    if let Some(ref mut arc) = current {
                        push_decimated(&mut arc.screen, (sp.x, sp.y));
                    } else {
                        current = Some(ClippedGlobeArc {
                            screen: vec![(sp.x, sp.y)],
                            start_world: None,
                            end_world: None,
                        });
                    }
                }
            }
            (true, false) => {
                any_clipped = true;
                let limb = find_horizon_crossing(gc, prev_world, cur_world);
                if let Some(mut arc) = current.take() {
                    if let Some((sp, _)) = gc.project_world_unchecked(limb) {
                        arc.screen.push((sp.x, sp.y));
                    }
                    arc.end_world = Some(limb);
                    if arc.screen.len() >= 2 {
                        arcs.push(arc);
                    }
                }
            }
            (false, true) => {
                any_clipped = true;
                let limb = find_horizon_crossing(gc, cur_world, prev_world);
                let mut screen = Vec::new();
                if let Some((sp, _)) = gc.project_world_unchecked(limb) {
                    screen.push((sp.x, sp.y));
                }
                if let Some((sp, _)) = gc.project_world_unchecked(cur_world) {
                    push_decimated(&mut screen, (sp.x, sp.y));
                }
                current = Some(ClippedGlobeArc {
                    screen,
                    start_world: Some(limb),
                    end_world: None,
                });
            }
            (false, false) => {
                any_clipped = true;
            }
        }

        prev_world = cur_world;
        prev_vis = cur_vis;
        last_visible = cur_vis;
    }

    if let Some(arc) = current.take() {
        if arc.screen.len() >= 2 {
            arcs.push(arc);
        }
    }
    (arcs, any_clipped, last_visible)
}

fn globe_horizon_basis(gc: &GlobeCamera) -> Option<(DVec3, DVec3, DVec3, f64, f64)> {
    let e_len = gc.eye.length();
    if e_len <= 1.0 + 1e-6 || !e_len.is_finite() {
        return None;
    }
    let eye_hat = gc.eye / e_len;
    let cos_a = 1.0 / e_len;
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
    let ref_axis = if eye_hat.z.abs() < 0.9 {
        DVec3::Z
    } else {
        DVec3::X
    };
    let u = ref_axis.cross(eye_hat).normalize();
    let v = eye_hat.cross(u).normalize();
    Some((eye_hat, u, v, cos_a, sin_a))
}

fn globe_horizon_circle_screen(gc: &GlobeCamera, steps: usize) -> Option<Vec<(f32, f32)>> {
    let (eye_hat, u, v, cos_a, sin_a) = globe_horizon_basis(gc)?;
    let mut pts = Vec::with_capacity(steps);
    for i in 0..steps {
        let theta = 2.0 * PI * (i as f64 / steps as f64);
        let p = eye_hat * cos_a + (u * theta.cos() + v * theta.sin()) * sin_a;
        let (sp, _) = gc.project_world_unchecked(p)?;
        pts.push((sp.x, sp.y));
    }
    Some(pts)
}

fn append_horizon_arc(gc: &GlobeCamera, out: &mut Vec<(f32, f32)>, from_p: DVec3, to_p: DVec3) {
    let Some((eye_hat, u, v, cos_a, sin_a)) = globe_horizon_basis(gc) else {
        return;
    };
    let a0 = from_p.dot(v).atan2(from_p.dot(u));
    let a1 = to_p.dot(v).atan2(to_p.dot(u));
    let mut delta = a1 - a0;
    if delta > PI {
        delta -= 2.0 * PI;
    } else if delta < -PI {
        delta += 2.0 * PI;
    }
    let steps = (delta.abs().to_degrees() / 4.0).ceil().clamp(2.0, 48.0) as usize;
    for i in 1..steps {
        let theta = a0 + delta * (i as f64 / steps as f64);
        let p = eye_hat * cos_a + (u * theta.cos() + v * theta.sin()) * sin_a;
        if let Some((sp, _)) = gc.project_world_unchecked(p) {
            out.push((sp.x, sp.y));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_polygon_layer_globe(
    pixmap: &mut Pixmap,
    gc: &GlobeCamera,
    rings: &[Vec<[f64; 2]>],
    style: &PolygonStyle,
    fill_img: Option<&RgbaImage>,
    progress: f32,
    opacity_mul: f32,
    time_s: f64,
    entrance: EntranceAnim,
    motion: &LayerMotionMod,
    elevation: Option<&ElevationField>,
) {
    if opacity_mul <= 0.001 {
        return;
    }
    let filtered = filter_polygon_rings(rings, style);
    if filtered.is_empty() {
        return;
    }
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let rs = viewport_scale(h as f64) as f32;
    let stroke_w = style.stroke_width * rs;
    let eff_glow = style.glow + motion.glow_boost;
    let glow_w = eff_glow * rs;
    let lift = if style.lift_px > 0.1 {
        style.lift_px.clamp(0.0, 36.0) * rs
    } else {
        0.0
    };
    let pad = (stroke_w + glow_w * 2.0 + lift + 16.0 * rs).max(24.0);

    struct RingGlobeData {
        arcs: Vec<ClippedGlobeArc>,
        fill_ring: Vec<(f32, f32)>,
        any_clipped: bool,
    }

    let mut ring_data: Vec<RingGlobeData> = Vec::with_capacity(filtered.len());
    for raw_ring in filtered {
        if raw_ring.len() < 3 {
            continue;
        }
        let dense = subdivide_polyline_geodesic(raw_ring, true, GLOBE_GEODESIC_STEP_DEG);
        let pts3d: Vec<(f64, f64, f64)> = if let Some(elev) = elevation {
            dense
                .into_iter()
                .map(|p| (p[0], p[1], elev.ground_height_px_globe(p[0], p[1], gc)))
                .collect()
        } else {
            dense.into_iter().map(|p| (p[0], p[1], 0.0)).collect()
        };
        let (arcs, any_clipped, _) = project_polyline_clipped_globe(gc, &pts3d);
        if arcs.is_empty() {
            continue;
        }
        if !arcs.iter().any(|a| ring_intersects_viewport(&a.screen, w, h, pad)) {
            continue;
        }

        let mut fill_ring = Vec::new();
        for (idx, arc) in arcs.iter().enumerate() {
            if idx > 0 {
                if let (Some(prev_end), Some(cur_start)) =
                    (arcs[idx - 1].end_world, arc.start_world)
                {
                    append_horizon_arc(gc, &mut fill_ring, prev_end, cur_start);
                }
            }
            fill_ring.extend_from_slice(&arc.screen);
        }
        if arcs.len() >= 1 && any_clipped {
            if let (Some(last_end), Some(first_start)) =
                (arcs.last().unwrap().end_world, arcs[0].start_world)
            {
                append_horizon_arc(gc, &mut fill_ring, last_end, first_start);
            }
        }

        ring_data.push(RingGlobeData {
            arcs,
            fill_ring,
            any_clipped,
        });
    }
    if ring_data.is_empty() {
        return;
    }

    // Silhouette-aware dim_outside mask (keeps space background un-dimmed).
    if style.dim_outside > 0.001 {
        let mut pb = PathBuilder::new();
        if let Some(limb) = globe_horizon_circle_screen(gc, 96) {
            pb.move_to(limb[0].0, limb[0].1);
            for p in &limb[1..] {
                pb.line_to(p.0, p.1);
            }
            pb.close();
        } else {
            pb.move_to(0.0, 0.0);
            pb.line_to(w, 0.0);
            pb.line_to(w, h);
            pb.line_to(0.0, h);
            pb.close();
        }
        for rd in &ring_data {
            if rd.fill_ring.len() >= 3 {
                pb.move_to(rd.fill_ring[0].0, rd.fill_ring[0].1);
                for p in &rd.fill_ring[1..] {
                    pb.line_to(p.0, p.1);
                }
                pb.close();
            }
        }
        if let Some(mask_path) = pb.finish() {
            let alpha = (style.dim_outside.clamp(0.0, 1.0) * 255.0 * opacity_mul) as u8;
            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(0, 0, 0, alpha));
            paint.anti_alias = true;
            pixmap.fill_path(&mask_path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }

    // 3D Country Lift drop shadow & extruded side wall before lifting top surface.
    if lift > 0.05 {
        let mut pb = PathBuilder::new();
        let mut any = false;
        for rd in &ring_data {
            if rd.fill_ring.len() >= 3 {
                pb.move_to(rd.fill_ring[0].0, rd.fill_ring[0].1);
                for p in &rd.fill_ring[1..] {
                    pb.line_to(p.0, p.1);
                }
                pb.close();
                any = true;
            }
        }
        if any {
            if let Some(base_path) = pb.finish() {
                draw_polygon_lift_shadow_and_wall(pixmap, &base_path, style, opacity_mul, lift);
            }
        }
        for rd in &mut ring_data {
            for p in &mut rd.fill_ring {
                p.1 -= lift;
            }
            for arc in &mut rd.arcs {
                for p in &mut arc.screen {
                    p.1 -= lift;
                }
            }
        }
    }

    let wipe_active = is_wipe_entrance(entrance) && motion.wipe_frac < 0.999;
    if (style.fill[3] > 0 || fill_img.is_some() || style.hatch_enabled)
        && (!wipe_active || motion.wipe_frac > 0.001)
    {
        let mut pb = PathBuilder::new();
        for rd in &ring_data {
            if rd.fill_ring.len() >= 3 {
                pb.move_to(rd.fill_ring[0].0, rd.fill_ring[0].1);
                for p in &rd.fill_ring[1..] {
                    pb.line_to(p.0, p.1);
                }
                pb.close();
            }
        }
        if let Some(path) = pb.finish() {
            let wipe_rect = if wipe_active {
                build_wipe_rect_path(&path, entrance, motion.wipe_frac)
            } else {
                None
            };
            let fill_mask = if let Some(ref wr) = wipe_rect {
                let mut m = Mask::new(pixmap.width(), pixmap.height());
                if let Some(ref mut mask) = m {
                    mask.fill_path(wr, FillRule::Winding, true, Transform::identity());
                }
                m
            } else {
                None
            };
            if style.fill[3] > 0 {
                let mut paint = Paint::default();
                let fill_a = ((style.fill[3] as f32) * progress * opacity_mul) as u8;
                paint.set_color(Color::from_rgba8(style.fill[0], style.fill[1], style.fill[2], fill_a));
                paint.blend_mode = to_tiny_skia_blend_mode(style.blend_mode);
                paint.anti_alias = true;
                pixmap.fill_path(
                    &path,
                    &paint,
                    FillRule::EvenOdd,
                    Transform::identity(),
                    fill_mask.as_ref(),
                );
            }
            if let Some(img) = fill_img {
                let img_op = style.fill_image_opacity.clamp(0.0, 1.0) * opacity_mul * progress;
                if img_op > 0.001 {
                    if let Some(mut img_mask) = Mask::new(pixmap.width(), pixmap.height()) {
                        img_mask.fill_path(&path, FillRule::EvenOdd, true, Transform::identity());
                        if let Some(ref wr) = wipe_rect {
                            img_mask.intersect_path(wr, FillRule::Winding, true, Transform::identity());
                        }
                        blit_cover_fit_masked(
                            pixmap,
                            img,
                            path.bounds(),
                            &img_mask,
                            img_op,
                            style.fill_image_scale,
                            [style.fill_image_offset_x, style.fill_image_offset_y],
                            style.fill_image_edge_extend,
                            style.blend_mode,
                        );
                    }
                }
            }
            if style.hatch_enabled {
                draw_polygon_hatch_clipped(
                    pixmap,
                    &path,
                    style,
                    opacity_mul * progress,
                    rs,
                    wipe_rect.as_ref(),
                );
            }
        }
    }

    // Glow + crisp outline stroke along each visible arc (never drawing chords across clipped horizon).
    let dash = animated_dash(
        style.stroke_dashed,
        stroke_w,
        style.stroke_dash_speed_px_s,
        time_s,
        rs,
    );
    let glow_alpha = ((64.0 + motion.glow_boost * 6.0) * opacity_mul).clamp(0.0, 180.0) as u8;
    for rd in &ring_data {
        let can_close = !rd.any_clipped && rd.arcs.len() == 1 && progress >= 0.999;
        for arc in &rd.arcs {
            let trimmed = trim_points(&arc.screen, progress);
            if trimmed.len() < 2 {
                continue;
            }
            let mut pb = PathBuilder::new();
            pb.move_to(trimmed[0].0, trimmed[0].1);
            for p in &trimmed[1..] {
                pb.line_to(p.0, p.1);
            }
            if can_close {
                pb.close();
            }
            let Some(path) = pb.finish() else { continue };

            if eff_glow > 0.5 && glow_alpha > 0 {
                let mut g_paint = Paint::default();
                g_paint.set_color(Color::from_rgba8(
                    style.stroke[0],
                    style.stroke[1],
                    style.stroke[2],
                    glow_alpha,
                ));
                g_paint.anti_alias = true;
                let g_stroke = Stroke {
                    width: stroke_w + glow_w * 1.4,
                    line_cap: LineCap::Round,
                    line_join: LineJoin::Round,
                    dash: dash.clone(),
                    ..Stroke::default()
                };
                pixmap.stroke_path(&path, &g_paint, &g_stroke, Transform::identity(), None);
            }

            let mut paint = Paint::default();
            paint.set_color(Color::from_rgba8(
                style.stroke[0],
                style.stroke[1],
                style.stroke[2],
                ((style.stroke[3] as f32) * opacity_mul) as u8,
            ));
            paint.anti_alias = true;
            let stroke = Stroke {
                width: stroke_w,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                dash: dash.clone(),
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_route_layer_globe(
    pixmap: &mut Pixmap,
    gc: &GlobeCamera,
    points: &[[f64; 2]],
    style: &RouteStyle,
    progress: f32,
    curved_arc: bool,
    opacity_mul: f32,
    time_s: f64,
    in_s: f64,
    motion: &LayerMotionMod,
    elevation: Option<&ElevationField>,
) {
    if points.len() < 2 || progress <= 0.001 || opacity_mul <= 0.001 {
        return;
    }
    let h = pixmap.height() as f32;
    let rsf = viewport_scale(h as f64) as f32;
    let route_w = style.width * rsf;

    let expanded: Vec<(f64, f64, f64)> = if curved_arc && points.len() == 2 {
        let pa = DVec3::from_array(lonlat_to_sphere(points[0][0], points[0][1]));
        let pb = DVec3::from_array(lonlat_to_sphere(points[1][0], points[1][1]));
        let angular_deg = pa.dot(pb).clamp(-1.0, 1.0).acos().to_degrees();
        let max_h = (angular_deg * 8.0).clamp(20.0, 180.0);
        let geo = subdivide_geodesic_segment(points[0], points[1], GLOBE_GEODESIC_STEP_DEG);
        let denom = (geo.len().saturating_sub(1)).max(1) as f64;
        geo.into_iter()
            .enumerate()
            .map(|(i, p)| {
                let u = i as f64 / denom;
                let base_h = (PI * u).sin() * max_h;
                let gh = elevation.map_or(0.0, |e| e.ground_height_px_globe(p[0], p[1], gc));
                (p[0], p[1], base_h + gh)
            })
            .collect()
    } else {
        subdivide_polyline_geodesic(points, false, GLOBE_GEODESIC_STEP_DEG)
            .into_iter()
            .map(|p| {
                let gh = elevation.map_or(0.0, |e| e.ground_height_px_globe(p[0], p[1], gc));
                (p[0], p[1], gh)
            })
            .collect()
    };

    let (arcs, _, end_visible) = project_polyline_clipped_globe(gc, &expanded);
    if arcs.is_empty() {
        return;
    }

    let mut total_len = 0.0_f32;
    let mut arc_lens = Vec::with_capacity(arcs.len());
    for arc in &arcs {
        let mut l = 0.0_f32;
        for w in arc.screen.windows(2) {
            l += ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        }
        arc_lens.push(l);
        total_len += l;
    }
    let target_len = total_len * progress.clamp(0.0, 1.0);

    let mut trimmed_arcs: Vec<Vec<(f32, f32)>> = Vec::with_capacity(arcs.len());
    let mut accum = 0.0_f32;
    let mut last_tip: Option<((f32, f32), (f32, f32))> = None;
    for (idx, arc) in arcs.iter().enumerate() {
        let alen = arc_lens[idx];
        let trimmed = if progress >= 0.999 || accum + alen <= target_len {
            accum += alen;
            arc.screen.clone()
        } else if accum < target_len {
            let local_p = if alen > 1e-6 {
                ((target_len - accum) / alen).clamp(0.0, 1.0)
            } else {
                0.0
            };
            accum = target_len;
            trim_points(&arc.screen, local_p)
        } else {
            break;
        };
        if trimmed.len() >= 2 {
            last_tip = Some((trimmed[trimmed.len() - 2], trimmed[trimmed.len() - 1]));
            trimmed_arcs.push(trimmed);
        }
    }
    if trimmed_arcs.is_empty() {
        return;
    }

    let dash = animated_dash(style.dashed, route_w, style.dash_speed_px_s, time_s, rsf);
    let eff_glow = (style.glow + motion.glow_boost).max(0.0);
    let glow_alpha = ((68.0 + motion.glow_boost * 6.0) * opacity_mul).clamp(0.0, 180.0) as u8;
    let stroke = Stroke {
        width: route_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    };

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        style.color[0],
        style.color[1],
        style.color[2],
        ((style.color[3] as f32) * opacity_mul) as u8,
    ));
    paint.anti_alias = true;

    for trimmed in &trimmed_arcs {
        let mut pb = PathBuilder::new();
        pb.move_to(trimmed[0].0, trimmed[0].1);
        for p in &trimmed[1..] {
            pb.line_to(p.0, p.1);
        }
        let Some(path) = pb.finish() else { continue };

        if eff_glow > 0.5 && glow_alpha > 0 {
            let mut g_paint = Paint::default();
            g_paint.set_color(Color::from_rgba8(
                style.color[0],
                style.color[1],
                style.color[2],
                glow_alpha,
            ));
            g_paint.anti_alias = true;
            let g_stroke = Stroke {
                width: route_w + style.casing_width.max(0.0) * 2.0 * rsf + eff_glow * 1.5 * rsf,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &g_paint, &g_stroke, Transform::identity(), None);
        }

        if style.casing_width > 0.01 && style.casing_color[3] > 0 {
            let mut c_paint = Paint::default();
            c_paint.set_color(Color::from_rgba8(
                style.casing_color[0],
                style.casing_color[1],
                style.casing_color[2],
                ((style.casing_color[3] as f32) * opacity_mul).clamp(0.0, 255.0) as u8,
            ));
            c_paint.anti_alias = true;
            let c_stroke = Stroke {
                width: route_w + style.casing_width * 2.0 * rsf,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(&path, &c_paint, &c_stroke, Transform::identity(), None);
        }

        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }

    draw_route_chevrons_on_arcs(
        pixmap,
        &trimmed_arcs,
        route_w,
        style,
        time_s,
        opacity_mul,
        rsf,
    );
    draw_route_comet_on_arcs(
        pixmap,
        &trimmed_arcs,
        route_w,
        style,
        time_s,
        in_s,
        opacity_mul,
        rsf,
    );

    if style.arrow_head && (progress < 0.999 || end_visible) {
        if let Some((a, b)) = last_tip {
            let ang = (b.1 - a.1).atan2(b.0 - a.0);
            let len = (route_w * 3.5).max(10.0 * rsf);
            let p1 = (b.0 - len * (ang - 0.5).cos(), b.1 - len * (ang - 0.5).sin());
            let p2 = (b.0 - len * (ang + 0.5).cos(), b.1 - len * (ang + 0.5).sin());
            let mut ab = PathBuilder::new();
            ab.move_to(b.0, b.1);
            ab.line_to(p1.0, p1.1);
            ab.line_to(p2.0, p2.1);
            ab.close();
            if let Some(arrow) = ab.finish() {
                pixmap.fill_path(&arrow, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}
