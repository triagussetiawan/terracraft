use tc_anim::anchor::{
    camera_view_proj, evaluate_layer_entrance, lonlat_to_local_world_scaled, project_world_point,
    viewport_scale,
};
use tc_anim::camera::CameraState;
use tc_core::project::{LayerKind, PolygonStyle, RouteStyle, Scene};
use tc_geo::projection::shortest_lon_delta;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, StrokeDash, Transform,
};

pub fn render_vector_layers(pixmap: &mut Pixmap, cam: &CameraState, scene: &Scene, time_s: f64) {
    let w = pixmap.width() as f32;
    let h = pixmap.height() as f32;
    let vp = camera_view_proj(cam, w, h);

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
        match &layer.kind {
            LayerKind::Polygon {
                rings,
                style,
                draw_on_s,
                ..
            } => {
                let progress = draw_on_progress(time_s, *draw_on_s);
                draw_polygon_layer(pixmap, cam, vp, rings, style, progress, opacity_mul);
            }
            LayerKind::Route {
                points,
                style,
                draw_on_s,
                curved_arc,
                ..
            } => {
                let progress = draw_on_progress(time_s, *draw_on_s);
                draw_route_layer(
                    pixmap,
                    cam,
                    vp,
                    points,
                    style,
                    progress,
                    *curved_arc,
                    opacity_mul,
                );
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

fn project_ring(
    cam: &CameraState,
    vp: glam::Mat4,
    ring: &[[f64; 2]],
    w: f32,
    h: f32,
) -> Vec<(f32, f32)> {
    let rs = viewport_scale(h as f64);
    let mut out: Vec<(f32, f32)> = Vec::with_capacity(ring.len().min(512));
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

fn draw_polygon_layer(
    pixmap: &mut Pixmap,
    cam: &CameraState,
    vp: glam::Mat4,
    rings: &[Vec<[f64; 2]>],
    style: &PolygonStyle,
    progress: f32,
    opacity_mul: f32,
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
    let glow_w = style.glow * rs;
    let pad = (stroke_w + glow_w * 2.0 + 16.0 * rs).max(24.0);
    let projected: Vec<Vec<(f32, f32)>> = filtered
        .into_iter()
        .map(|r| project_ring(cam, vp, r, w, h))
        .filter(|r| r.len() >= 3 && ring_intersects_viewport(r, w, h, pad))
        .collect();
    if projected.is_empty() {
        return;
    }

    // Optional inverse mask dimming outside highlighted polygon.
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

    // Polygon fill
    if style.fill[3] > 0 {
        let mut pb = PathBuilder::new();
        for ring in &projected {
            pb.move_to(ring[0].0, ring[0].1);
            for p in &ring[1..] {
                pb.line_to(p.0, p.1);
            }
            pb.close();
        }
        if let Some(path) = pb.finish() {
            let mut paint = Paint::default();
            let fill_a = ((style.fill[3] as f32) * progress * opacity_mul) as u8;
            paint.set_color(Color::from_rgba8(style.fill[0], style.fill[1], style.fill[2], fill_a));
            paint.anti_alias = true;
            pixmap.fill_path(&path, &paint, FillRule::EvenOdd, Transform::identity(), None);
        }
    }

    // Glow + crisp outline stroke (supports draw-on trim)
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

        if style.glow > 0.5 {
            let mut g_paint = Paint::default();
            g_paint.set_color(Color::from_rgba8(
                style.stroke[0],
                style.stroke[1],
                style.stroke[2],
                (64.0 * opacity_mul) as u8,
            ));
            g_paint.anti_alias = true;
            let g_stroke = Stroke {
                width: stroke_w + glow_w * 1.4,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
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
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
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

    let proj: Vec<(f32, f32)> = expanded
        .iter()
        .filter_map(|&(lon, lat, elev)| {
            let world = lonlat_to_local_world_scaled(cam, lon, lat, elev, rs);
            project_world_point(vp, world, w, h).map(|(sp, _)| (sp.x, sp.y))
        })
        .collect();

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

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        style.color[0],
        style.color[1],
        style.color[2],
        ((style.color[3] as f32) * opacity_mul) as u8,
    ));
    paint.anti_alias = true;
    let dash = if style.dashed {
        StrokeDash::new(vec![route_w * 3.0, route_w * 2.0], 0.0)
    } else {
        None
    };
    let stroke = Stroke {
        width: route_w,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        dash,
        ..Stroke::default()
    };
    pixmap.stroke_path(&path, &paint, &stroke, Transform::identity(), None);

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
