use crate::theme;
use eframe::egui::{self, Color32, Painter, Pos2, Shape, Stroke};
use tc_anim::anchor::{
    camera_view_proj, lonlat_to_local_world_scaled, project_world_point, viewport_scale,
    world_pixels, GlobeCamera,
};
use tc_anim::camera::CameraState;
use tc_core::project::{
    eval_cubic_bezier, sample_bezier_path, BezierNode, LayerKind, ProjectionMode,
};
use tc_geo::projection::{
    lonlat_to_mercator, mercator_to_lonlat, shortest_lon_delta, sphere_to_lonlat, wrap_lon,
    MAX_MERCATOR_LAT,
};
use tc_render::terrain::ElevationField;

pub const MAX_LEGACY_EDITABLE_POINTS: usize = 200;
pub const DEFAULT_BEZIER_SEGMENTS: usize = 20;
pub const CLOSE_POLYGON_RADIUS_PX: f32 = 12.0;
pub const VERTEX_HIT_RADIUS_PX: f32 = 9.0;
pub const HANDLE_HIT_RADIUS_PX: f32 = 9.0;
pub const DRAFT_HIT_RADIUS_PX: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawTool {
    Select,
    Pen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenKind {
    Route,
    Polygon,
}

impl PenKind {
    pub fn min_points(self) -> usize {
        match self {
            PenKind::Route => 2,
            PenKind::Polygon => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandleSide {
    In,
    Out,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VertexDragTarget {
    Node(usize),
    Handle(usize, HandleSide),
}

impl VertexDragTarget {
    pub fn node_index(self) -> usize {
        match self {
            VertexDragTarget::Node(i) | VertexDragTarget::Handle(i, _) => i,
        }
    }
}

/// Result of checking viewport scroll zoom and right/middle-button orbit input.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CameraOrbitZoomResult {
    pub zoomed: bool,
    pub orbited: bool,
}

impl CameraOrbitZoomResult {
    pub fn any(self) -> bool {
        self.zoomed || self.orbited
    }
}

/// Apply scroll zoom and right/middle-button tilt/bearing orbit on the viewport.
pub fn handle_camera_orbit_and_zoom(
    ui: &egui::Ui,
    response: &egui::Response,
    cam: &mut CameraState,
) -> CameraOrbitZoomResult {
    let mut result = CameraOrbitZoomResult::default();

    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            cam.zoom = (cam.zoom + (scroll as f64) * 0.008).clamp(0.5, 19.0);
            result.zoomed = true;
        }
    }

    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let d = response.drag_delta();
        cam.bearing = (cam.bearing + d.x as f64 * 0.35).rem_euclid(360.0);
        cam.pitch = (cam.pitch - d.y as f64 * 0.3).clamp(0.0, 75.0);
        result.orbited = true;
    }

    result
}

/// Pan the map camera by a screen-space drag delta.
pub fn pan_camera(
    cam: &mut CameraState,
    rect: egui::Rect,
    delta: egui::Vec2,
    projection: ProjectionMode,
) {
    if projection == ProjectionMode::Globe {
        let h = rect.height().max(1.0) as f64;
        let gc = GlobeCamera::from_camera(cam, rect.width().max(1.0) as f64, h);
        let deg_per_px = (gc.span_rad / h).to_degrees().min(180.0 / h * 1.4);
        let br = (cam.bearing as f64).to_radians();
        let dx = -delta.x as f64 * deg_per_px;
        let dy = delta.y as f64 * deg_per_px;
        let east_deg = dx * br.cos() + dy * br.sin();
        let north_deg = -dx * br.sin() + dy * br.cos();
        let cos_lat = cam.lat.clamp(-85.0, 85.0).to_radians().cos().max(0.15);
        cam.lon = wrap_lon(cam.lon + east_deg / cos_lat);
        cam.lat = (cam.lat + north_deg).clamp(-85.0, 85.0);
        return;
    }
    let wp = world_pixels(cam.zoom) * viewport_scale(rect.height() as f64);
    let br = (cam.bearing as f64).to_radians();
    let dx_local = (-delta.x as f64) * br.cos() - (-delta.y as f64) * br.sin();
    let dy_local = (-delta.x as f64) * br.sin() + (-delta.y as f64) * br.cos();
    let (mx, my) = lonlat_to_mercator(cam.lon, cam.lat);
    let nmx = (mx + dx_local / wp).rem_euclid(1.0);
    let nmy = (my + dy_local / wp).clamp(0.01, 0.99);
    let (nlon, nlat) = mercator_to_lonlat(nmx, nmy);
    cam.lon = wrap_lon(nlon);
    cam.lat = nlat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
}

/// Exact inverse ray intersection from viewport screen position onto the `z = 0` Mercator plane
/// (or unit sphere in `Globe` mode; returns `None` when clicking empty space off the globe).
pub fn screen_to_lonlat(
    pos: egui::Pos2,
    rect: egui::Rect,
    cam: &CameraState,
    projection: ProjectionMode,
) -> Option<[f64; 2]> {
    if projection == ProjectionMode::Globe {
        let w = rect.width().max(1.0) as f64;
        let h = rect.height().max(1.0) as f64;
        let ndc_x = 2.0 * ((pos.x - rect.left()) as f64 / w) - 1.0;
        let ndc_y = 1.0 - 2.0 * ((pos.y - rect.top()) as f64 / h);
        let gc = GlobeCamera::from_camera(cam, w, h);
        let p = gc.intersect_sphere(ndc_x, ndc_y)?;
        let (lon, lat) = sphere_to_lonlat([p.x, p.y, p.z]);
        return Some([lon, lat]);
    }
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let ndc_x = 2.0 * ((pos.x - rect.left()) / w) - 1.0;
    let ndc_y = 1.0 - 2.0 * ((pos.y - rect.top()) / h);

    let inv_vp = camera_view_proj(cam, w, h).inverse();
    let p_near = inv_vp * glam::Vec4::new(ndc_x, ndc_y, 0.0, 1.0);
    let p_far = inv_vp * glam::Vec4::new(ndc_x, ndc_y, 1.0, 1.0);
    if p_near.w.abs() < 1e-6 || p_far.w.abs() < 1e-6 {
        return None;
    }
    let a = p_near.truncate() / p_near.w;
    let b = p_far.truncate() / p_far.w;
    let dz = b.z - a.z;
    if dz.abs() < 1e-6 {
        return None;
    }
    let t = -a.z / dz;
    if t < 0.0 {
        return None;
    }
    let hit = a + (b - a) * t;
    let wp = world_pixels(cam.zoom) * viewport_scale(h as f64);
    let (cam_mx, cam_my) = lonlat_to_mercator(cam.lon, cam.lat);
    let mx = (cam_mx + hit.x as f64 / wp).rem_euclid(1.0);
    let my = (cam_my - hit.y as f64 / wp).clamp(0.01, 0.99);
    let (lon, lat) = mercator_to_lonlat(mx, my);
    Some([lon, lat])
}

/// Project `(lon, lat)` at terrain surface height (or `z = 0` when `elevation` is `None`)
/// onto viewport screen coordinates using a precomputed `vp` or optional `GlobeCamera`.
#[allow(clippy::too_many_arguments)]
pub fn project_lonlat_with_vp(
    lon: f64,
    lat: f64,
    rect: egui::Rect,
    cam: &CameraState,
    vp: glam::Mat4,
    globe_cam: Option<&GlobeCamera>,
    elevation: Option<&ElevationField>,
) -> Option<Pos2> {
    let ground_h = elevation.map_or(0.0, |e| e.ground_height_px(lon, lat, cam, globe_cam));
    if let Some(gc) = globe_cam {
        let (sp, _) = gc.project_lonlat(lon, lat, ground_h)?;
        return Some(egui::pos2(rect.left() + sp.x, rect.top() + sp.y));
    }
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let rs = viewport_scale(h as f64);
    let clamped_lat = lat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
    let world = lonlat_to_local_world_scaled(cam, wrap_lon(lon), clamped_lat, ground_h, rs);
    let (sp, _) = project_world_point(vp, world, w, h)?;
    Some(egui::pos2(rect.left() + sp.x, rect.top() + sp.y))
}

/// Project `(lon, lat)` onto viewport screen coordinates (draped if `elevation` is `Some`).
pub fn project_lonlat(
    lon: f64,
    lat: f64,
    rect: egui::Rect,
    cam: &CameraState,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) -> Option<Pos2> {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let vp = camera_view_proj(cam, w, h);
    let gc = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    project_lonlat_with_vp(lon, lat, rect, cam, vp, gc.as_ref(), elevation)
}

fn total_polygon_points(rings: &[Vec<[f64; 2]>]) -> usize {
    rings.iter().map(|r| r.len()).sum()
}

fn legacy_ring_to_nodes(ring: &[[f64; 2]], closed: bool) -> Vec<BezierNode> {
    let mut pts = ring;
    if closed && pts.len() >= 2 {
        let f = pts[0];
        let l = pts[pts.len() - 1];
        if (f[0] - l[0]).abs() < 1e-9 && (f[1] - l[1]).abs() < 1e-9 {
            pts = &pts[..pts.len() - 1];
        }
    }
    pts.iter().copied().map(BezierNode::sharp).collect()
}

/// True when a `Polygon` or `Route` layer is eligible for interactive vertex/handle editing.
/// High-vertex fetched borders (`> 200` raw points without `bezier_nodes`) are excluded.
pub fn is_layer_editable_geometry(kind: &LayerKind) -> bool {
    match kind {
        LayerKind::Polygon {
            rings,
            bezier_nodes,
            ..
        } => {
            !bezier_nodes.is_empty()
                || (!rings.is_empty()
                    && !rings[0].is_empty()
                    && total_polygon_points(rings) <= MAX_LEGACY_EDITABLE_POINTS)
        }
        LayerKind::Route {
            points,
            bezier_nodes,
            ..
        } => {
            !bezier_nodes.is_empty()
                || (!points.is_empty() && points.len() <= MAX_LEGACY_EDITABLE_POINTS)
        }
        _ => false,
    }
}

/// Extract displayable `BezierNode`s and closure flag for an editable layer without mutating it.
pub fn layer_display_nodes(kind: &LayerKind) -> Option<(Vec<BezierNode>, bool)> {
    if !is_layer_editable_geometry(kind) {
        return None;
    }
    match kind {
        LayerKind::Polygon {
            rings,
            bezier_nodes,
            ..
        } => {
            let nodes = if !bezier_nodes.is_empty() {
                bezier_nodes.clone()
            } else {
                legacy_ring_to_nodes(&rings[0], true)
            };
            Some((nodes, true))
        }
        LayerKind::Route {
            points,
            bezier_nodes,
            ..
        } => {
            let nodes = if !bezier_nodes.is_empty() {
                bezier_nodes.clone()
            } else {
                legacy_ring_to_nodes(points, false)
            };
            Some((nodes, false))
        }
        _ => None,
    }
}

/// Lazily promotes legacy manual geometry into `bezier_nodes`, applies `mutate`,
/// and immediately re-samples `rings[0]` or `points`.
pub fn mutate_bezier_nodes_and_resample(
    kind: &mut LayerKind,
    mutate: impl FnOnce(&mut Vec<BezierNode>, bool),
) -> bool {
    if !is_layer_editable_geometry(kind) {
        return false;
    }
    match kind {
        LayerKind::Polygon {
            rings,
            bezier_nodes,
            ..
        } => {
            if bezier_nodes.is_empty() {
                *bezier_nodes = legacy_ring_to_nodes(&rings[0], true);
            }
            mutate(bezier_nodes, true);
            let sampled = sample_bezier_path(bezier_nodes, true, DEFAULT_BEZIER_SEGMENTS);
            if rings.is_empty() {
                rings.push(sampled);
            } else {
                rings[0] = sampled;
            }
            true
        }
        LayerKind::Route {
            points,
            bezier_nodes,
            ..
        } => {
            if bezier_nodes.is_empty() {
                *bezier_nodes = legacy_ring_to_nodes(points, false);
            }
            mutate(bezier_nodes, false);
            *points = sample_bezier_path(bezier_nodes, false, DEFAULT_BEZIER_SEGMENTS);
            true
        }
        _ => false,
    }
}

/// Update a node's Bezier handle relative to `cursor_lonlat`, mirroring the opposite handle
/// unless `break_symmetry` is true (e.g. `Alt` held for a sharp cusp).
pub fn apply_handle_drag(
    node: &mut BezierNode,
    side: HandleSide,
    cursor_lonlat: [f64; 2],
    break_symmetry: bool,
) {
    let offset = [
        shortest_lon_delta(node.pos[0], cursor_lonlat[0]),
        cursor_lonlat[1] - node.pos[1],
    ];
    match side {
        HandleSide::Out => {
            node.handle_out = offset;
            if !break_symmetry {
                node.handle_in = [-offset[0], -offset[1]];
            }
        }
        HandleSide::In => {
            node.handle_in = offset;
            if !break_symmetry {
                node.handle_out = [-offset[0], -offset[1]];
            }
        }
    }
}

fn should_show_handles(idx: usize, node: &BezierNode, active_node_idx: Option<usize>) -> bool {
    active_node_idx == Some(idx) || node.has_handle_in() || node.has_handle_out()
}

/// Apply a live drag update to a draft Bezier node or handle.
/// Moving a node preserves its relative `handle_in` / `handle_out` offsets.
pub fn apply_draft_target_drag(
    nodes: &mut [BezierNode],
    target: VertexDragTarget,
    cursor_lonlat: [f64; 2],
    break_symmetry: bool,
) {
    match target {
        VertexDragTarget::Node(i) => {
            if let Some(node) = nodes.get_mut(i) {
                node.pos = cursor_lonlat;
            }
        }
        VertexDragTarget::Handle(i, side) => {
            if let Some(node) = nodes.get_mut(i) {
                apply_handle_drag(node, side, cursor_lonlat, break_symmetry);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn hit_test_nodes_with_radius(
    pos: Pos2,
    rect: egui::Rect,
    cam: &CameraState,
    nodes: &[BezierNode],
    active_node_idx: Option<usize>,
    vertex_radius_px: f32,
    handle_radius_px: f32,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) -> Option<VertexDragTarget> {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let vp = camera_view_proj(cam, w, h);
    let gc = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    let mut best_handle: Option<(VertexDragTarget, f32)> = None;
    for (i, node) in nodes.iter().enumerate() {
        if !should_show_handles(i, node, active_node_idx) {
            continue;
        }
        if node.has_handle_in() {
            if let Some(hp) = project_lonlat_with_vp(
                node.pos[0] + node.handle_in[0],
                node.pos[1] + node.handle_in[1],
                rect,
                cam,
                vp,
                gc.as_ref(),
                elevation,
            ) {
                let d = hp.distance(pos);
                if d <= handle_radius_px && best_handle.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best_handle = Some((VertexDragTarget::Handle(i, HandleSide::In), d));
                }
            }
        }
        if node.has_handle_out() {
            if let Some(hp) = project_lonlat_with_vp(
                node.pos[0] + node.handle_out[0],
                node.pos[1] + node.handle_out[1],
                rect,
                cam,
                vp,
                gc.as_ref(),
                elevation,
            ) {
                let d = hp.distance(pos);
                if d <= handle_radius_px && best_handle.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best_handle = Some((VertexDragTarget::Handle(i, HandleSide::Out), d));
                }
            }
        }
    }
    if let Some((target, _)) = best_handle {
        return Some(target);
    }

    let mut best_node: Option<(VertexDragTarget, f32)> = None;
    for (i, node) in nodes.iter().enumerate() {
        if let Some(sp) = project_lonlat_with_vp(
            node.pos[0],
            node.pos[1],
            rect,
            cam,
            vp,
            gc.as_ref(),
            elevation,
        ) {
            let d = sp.distance(pos);
            if d <= vertex_radius_px && best_node.map(|(_, bd)| d < bd).unwrap_or(true) {
                best_node = Some((VertexDragTarget::Node(i), d));
            }
        }
    }
    best_node.map(|(t, _)| t)
}

/// Hit-test visible Bezier handle tips first, then vertex nodes.
#[allow(clippy::too_many_arguments)]
pub fn hit_test_vertices_and_handles(
    pos: Pos2,
    rect: egui::Rect,
    cam: &CameraState,
    nodes: &[BezierNode],
    active_node_idx: Option<usize>,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) -> Option<VertexDragTarget> {
    hit_test_nodes_with_radius(
        pos,
        rect,
        cam,
        nodes,
        active_node_idx,
        VERTEX_HIT_RADIUS_PX,
        HANDLE_HIT_RADIUS_PX,
        projection,
        elevation,
    )
}

/// Hit-test in-progress Pen draft handle tips and vertices within `10px`.
#[allow(clippy::too_many_arguments)]
pub fn hit_test_draft_vertices_and_handles(
    pos: Pos2,
    rect: egui::Rect,
    cam: &CameraState,
    nodes: &[BezierNode],
    active_node_idx: Option<usize>,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) -> Option<VertexDragTarget> {
    hit_test_nodes_with_radius(
        pos,
        rect,
        cam,
        nodes,
        active_node_idx,
        DRAFT_HIT_RADIUS_PX,
        DRAFT_HIT_RADIUS_PX,
        projection,
        elevation,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_handle_pair(
    painter: &Painter,
    rect: egui::Rect,
    cam: &CameraState,
    vp: glam::Mat4,
    gc: Option<&GlobeCamera>,
    elevation: Option<&ElevationField>,
    node: &BezierNode,
    node_idx: usize,
    node_screen: Pos2,
    hover_target: Option<VertexDragTarget>,
) {
    let line_stroke = Stroke::new(1.2_f32, Color32::from_rgba_unmultiplied(229, 160, 77, 185));
    for (side, offset, present) in [
        (HandleSide::In, node.handle_in, node.has_handle_in()),
        (HandleSide::Out, node.handle_out, node.has_handle_out()),
    ] {
        if !present {
            continue;
        }
        if let Some(hp) = project_lonlat_with_vp(
            node.pos[0] + offset[0],
            node.pos[1] + offset[1],
            rect,
            cam,
            vp,
            gc,
            elevation,
        ) {
            painter.line_segment([node_screen, hp], line_stroke);
            let hovered = hover_target == Some(VertexDragTarget::Handle(node_idx, side));
            let r = if hovered { 4.8 } else { 3.6 };
            let fill = if hovered {
                Color32::WHITE
            } else {
                theme::ACCENT_AMBER
            };
            painter.circle_filled(hp, r, fill);
            painter.circle_stroke(hp, r, Stroke::new(1.3_f32, theme::ACCENT_DARK_TEXT));
        }
    }
}

fn draw_vertex_dot(painter: &Painter, sp: Pos2, active: bool, hovered: bool) {
    if active {
        painter.circle_stroke(
            sp,
            7.5,
            Stroke::new(1.5_f32, Color32::from_rgba_unmultiplied(229, 160, 77, 200)),
        );
    }
    let radius = if hovered { 5.6 } else { 4.5 };
    painter.circle_filled(sp, radius, Color32::WHITE);
    painter.circle_stroke(sp, radius, Stroke::new(2.0_f32, theme::ACCENT_AMBER));
}

fn draw_dashed_polyline(painter: &Painter, pts: &[Pos2], stroke: Stroke, dash_px: f32, gap_px: f32) {
    if pts.len() < 2 {
        return;
    }
    let pattern = dash_px + gap_px;
    let mut dist = 0.0_f32;
    for w in pts.windows(2) {
        let a = w[0];
        let b = w[1];
        let seg = a.distance(b);
        if seg < 1e-3 {
            continue;
        }
        let dir = (b - a) / seg;
        let mut s = 0.0_f32;
        while s < seg {
            let phase = (dist + s) % pattern;
            if phase < dash_px {
                let end = (s + (dash_px - phase)).min(seg);
                painter.line_segment([a + dir * s, a + dir * end], stroke);
                s = end;
            } else {
                let end = (s + (pattern - phase)).min(seg);
                s = end;
            }
        }
        dist += seg;
    }
}

/// Simple ear-clipping triangulation for screen-space polygon preview fills.
/// Deduplicates consecutive vertices closer than `1.5 px` (including closing wrap-around)
/// and drops degenerate sliver triangles (`|cross| <= 0.25`).
fn triangulate_screen_polygon(poly: &[Pos2]) -> Vec<[Pos2; 3]> {
    let mut clean: Vec<Pos2> = Vec::with_capacity(poly.len());
    for &p in poly {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        if clean.last().is_none_or(|prev| prev.distance(p) >= 1.5) {
            clean.push(p);
        }
    }
    while clean.len() >= 2 && clean.last().unwrap().distance(clean[0]) < 1.5 {
        clean.pop();
    }
    let n = clean.len();
    if n < 3 {
        return Vec::new();
    }
    let signed_area: f32 = (0..n)
        .map(|i| {
            let a = clean[i];
            let b = clean[(i + 1) % n];
            a.x * b.y - b.x * a.y
        })
        .sum();
    let ccw = signed_area >= 0.0;
    let mut indices: Vec<usize> = (0..n).collect();
    if !ccw {
        indices.reverse();
    }

    let cross = |o: Pos2, a: Pos2, b: Pos2| -> f32 {
        (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x)
    };
    let point_in_tri = |p: Pos2, a: Pos2, b: Pos2, c: Pos2| -> bool {
        let c1 = cross(a, b, p);
        let c2 = cross(b, c, p);
        let c3 = cross(c, a, p);
        c1 >= -1e-4 && c2 >= -1e-4 && c3 >= -1e-4
    };

    let mut tris = Vec::with_capacity(n.saturating_sub(2));
    let mut guard = 0usize;
    while indices.len() > 3 && guard < n * n + 8 {
        guard += 1;
        let len = indices.len();
        let mut clipped = false;
        for i in 0..len {
            let ia = indices[(i + len - 1) % len];
            let ib = indices[i];
            let ic = indices[(i + 1) % len];
            let (a, b, c) = (clean[ia], clean[ib], clean[ic]);
            if cross(a, b, c) <= 0.25 {
                continue;
            }
            let any_inside = indices
                .iter()
                .copied()
                .filter(|&k| k != ia && k != ib && k != ic)
                .any(|k| point_in_tri(clean[k], a, b, c));
            if !any_inside {
                tris.push([a, b, c]);
                indices.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Strip nearly-collinear vertices along dense curved segments so clipping continues.
            for i in 0..len {
                let ia = indices[(i + len - 1) % len];
                let ib = indices[i];
                let ic = indices[(i + 1) % len];
                let area2 = cross(clean[ia], clean[ib], clean[ic]).abs();
                if area2 <= 0.25 {
                    indices.remove(i);
                    clipped = true;
                    break;
                }
            }
        }
        if !clipped {
            break;
        }
    }
    if indices.len() == 3 {
        let (a, b, c) = (clean[indices[0]], clean[indices[1]], clean[indices[2]]);
        if cross(a, b, c).abs() > 0.25 {
            tris.push([a, b, c]);
        }
    }
    tris
}

/// Paint interactive vertex dots and Bezier handle tangents/tips for an editable selected layer.
#[allow(clippy::too_many_arguments)]
pub fn paint_edit_vertices_overlay(
    painter: &Painter,
    rect: egui::Rect,
    cam: &CameraState,
    nodes: &[BezierNode],
    active_node_idx: Option<usize>,
    hover_target: Option<VertexDragTarget>,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) {
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let vp = camera_view_proj(cam, w, h);
    let gc = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    let clipped = painter.with_clip_rect(rect);

    for (i, node) in nodes.iter().enumerate() {
        let Some(sp) = project_lonlat_with_vp(
            node.pos[0],
            node.pos[1],
            rect,
            cam,
            vp,
            gc.as_ref(),
            elevation,
        ) else {
            continue;
        };
        if should_show_handles(i, node, active_node_idx) {
            draw_handle_pair(
                &clipped,
                rect,
                cam,
                vp,
                gc.as_ref(),
                elevation,
                node,
                i,
                sp,
                hover_target,
            );
        }
    }
    for (i, node) in nodes.iter().enumerate() {
        let Some(sp) = project_lonlat_with_vp(
            node.pos[0],
            node.pos[1],
            rect,
            cam,
            vp,
            gc.as_ref(),
            elevation,
        ) else {
            continue;
        };
        let active = active_node_idx == Some(i);
        let hovered = hover_target == Some(VertexDragTarget::Node(i));
        draw_vertex_dot(&clipped, sp, active, hovered);
    }
}

/// Paint real-time Pen tool preview: fill, sampled Bezier stroke, rubber-band preview,
/// vertex dots (with close ring on node 0), and active Bezier handles.
#[allow(clippy::too_many_arguments)]
pub fn paint_pen_overlay(
    painter: &Painter,
    rect: egui::Rect,
    cam: &CameraState,
    draft_nodes: &[BezierNode],
    pen_kind: PenKind,
    cursor_lonlat: Option<[f64; 2]>,
    active_drag_node: Option<usize>,
    hover_target: Option<VertexDragTarget>,
    close_hover: bool,
    projection: ProjectionMode,
    elevation: Option<&ElevationField>,
) {
    if draft_nodes.is_empty() {
        return;
    }
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    let vp = camera_view_proj(cam, w, h);
    let gc = (projection == ProjectionMode::Globe)
        .then(|| GlobeCamera::from_camera(cam, w as f64, h as f64));
    let clipped = painter.with_clip_rect(rect);

    let sampled = sample_bezier_path(draft_nodes, false, DEFAULT_BEZIER_SEGMENTS);
    let screen_pts: Vec<Pos2> = sampled
        .iter()
        .filter_map(|p| project_lonlat_with_vp(p[0], p[1], rect, cam, vp, gc.as_ref(), elevation))
        .collect();

    // Semi-transparent polygon fill preview while drawing >= 3 nodes
    if pen_kind == PenKind::Polygon && screen_pts.len() >= 3 {
        let fill_color = Color32::from_rgba_unmultiplied(229, 160, 77, 46);
        let mut fill_poly = screen_pts.clone();
        if let Some(cur) = cursor_lonlat {
            if !close_hover {
                if let Some(cp) = project_lonlat_with_vp(
                    cur[0],
                    cur[1],
                    rect,
                    cam,
                    vp,
                    gc.as_ref(),
                    elevation,
                ) {
                    fill_poly.push(cp);
                }
            }
        }
        let tris = triangulate_screen_polygon(&fill_poly);
        if !tris.is_empty() {
            let mut mesh = egui::Mesh::default();
            for tri in tris {
                let base = mesh.vertices.len() as u32;
                for v in tri {
                    mesh.colored_vertex(v, fill_color);
                }
                mesh.add_triangle(base, base + 1, base + 2);
            }
            clipped.add(Shape::mesh(mesh));
        }
    }

    // Main sampled curve stroke
    if screen_pts.len() >= 2 {
        clipped.add(Shape::line(
            screen_pts,
            Stroke::new(2.5_f32, theme::ACCENT_AMBER),
        ));
    }

    // Rubber-band preview from last placed node to cursor (or node 0 when hovering to close)
    if active_drag_node.is_none() {
        let target_lonlat = if close_hover && draft_nodes.len() >= 3 {
            Some(draft_nodes[0].pos)
        } else {
            cursor_lonlat
        };
        if let (Some(last), Some(target)) = (draft_nodes.last(), target_lonlat) {
            let rubber_stroke =
                Stroke::new(1.8_f32, Color32::from_rgba_unmultiplied(229, 160, 77, 195));
            let target_node = BezierNode::sharp(target);
            let rubber_pts: Vec<Pos2> = if last.has_handle_out() {
                (0..=16)
                    .filter_map(|s| {
                        let p = eval_cubic_bezier(last, &target_node, s as f64 / 16.0);
                        project_lonlat_with_vp(p[0], p[1], rect, cam, vp, gc.as_ref(), elevation)
                    })
                    .collect()
            } else {
                [last.pos, target]
                    .iter()
                    .filter_map(|p| {
                        project_lonlat_with_vp(p[0], p[1], rect, cam, vp, gc.as_ref(), elevation)
                    })
                    .collect()
            };
            draw_dashed_polyline(&clipped, &rubber_pts, rubber_stroke, 6.0, 4.0);
        }
    }

    // Handle tangents for active/last node and any curved node
    let active_idx = active_drag_node.or_else(|| Some(draft_nodes.len() - 1));
    for (i, node) in draft_nodes.iter().enumerate() {
        if !should_show_handles(i, node, active_idx) {
            continue;
        }
        if let Some(sp) = project_lonlat_with_vp(
            node.pos[0],
            node.pos[1],
            rect,
            cam,
            vp,
            gc.as_ref(),
            elevation,
        ) {
            draw_handle_pair(
                &clipped,
                rect,
                cam,
                vp,
                gc.as_ref(),
                elevation,
                node,
                i,
                sp,
                hover_target,
            );
        }
    }

    // Vertex dots (with close ring on first node when hovering to close a Polygon)
    for (i, node) in draft_nodes.iter().enumerate() {
        let Some(sp) = project_lonlat_with_vp(
            node.pos[0],
            node.pos[1],
            rect,
            cam,
            vp,
            gc.as_ref(),
            elevation,
        ) else {
            continue;
        };
        if i == 0 && close_hover && pen_kind == PenKind::Polygon && draft_nodes.len() >= 3 {
            clipped.circle_filled(sp, 10.0, Color32::from_rgba_unmultiplied(229, 160, 77, 65));
            clipped.circle_stroke(sp, 10.0, Stroke::new(2.0_f32, theme::ACCENT_AMBER));
        }
        let hovered = hover_target == Some(VertexDragTarget::Node(i));
        draw_vertex_dot(&clipped, sp, active_idx == Some(i), hovered);
    }
}

/// Subtle highlight ring for hovered or actively dragged anchored Pin/Text/Image elements.
pub fn paint_anchor_highlight(painter: &Painter, sp: Pos2, dragging: bool) {
    let col = if dragging {
        theme::ACCENT_AMBER
    } else {
        Color32::from_rgba_unmultiplied(229, 160, 77, 175)
    };
    let r = if dragging { 16.0 } else { 15.0 };
    painter.circle_stroke(sp, r, Stroke::new(1.5_f32, col));
    if dragging {
        painter.line_segment(
            [sp + egui::vec2(-20.0, 0.0), sp + egui::vec2(20.0, 0.0)],
            Stroke::new(1.0_f32, col),
        );
        painter.line_segment(
            [sp + egui::vec2(0.0, -20.0), sp + egui::vec2(0.0, 20.0)],
            Stroke::new(1.0_f32, col),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tc_core::project::{PolygonStyle, RouteStyle};

    #[test]
    fn editable_geometry_skips_high_vertex_fetched_borders() {
        let big_ring: Vec<[f64; 2]> = (0..250).map(|i| [i as f64 * 0.1, 0.0]).collect();
        let fetched = LayerKind::Polygon {
            rings: vec![big_ring],
            style: PolygonStyle::default(),
            draw_on_s: None,
            bezier_nodes: Vec::new(),
        };
        assert!(!is_layer_editable_geometry(&fetched));

        let small_manual = LayerKind::Polygon {
            rings: vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0]]],
            style: PolygonStyle::default(),
            draw_on_s: None,
            bezier_nodes: Vec::new(),
        };
        assert!(is_layer_editable_geometry(&small_manual));
        let (nodes, closed) = layer_display_nodes(&small_manual).expect("editable");
        assert!(closed);
        assert_eq!(nodes.len(), 3, "duplicated closing point stripped");
    }

    #[test]
    fn mutate_bezier_nodes_promotes_legacy_route_and_resamples() {
        let mut route = LayerKind::Route {
            points: vec![[0.0, 0.0], [10.0, 0.0]],
            style: RouteStyle::default(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        };
        let ok = mutate_bezier_nodes_and_resample(&mut route, |nodes, closed| {
            assert!(!closed);
            apply_handle_drag(&mut nodes[0], HandleSide::Out, [0.0, 4.0], false);
        });
        assert!(ok);
        match route {
            LayerKind::Route {
                points,
                bezier_nodes,
                ..
            } => {
                assert_eq!(bezier_nodes.len(), 2);
                assert_eq!(bezier_nodes[0].handle_in, [0.0, -4.0]);
                assert_eq!(bezier_nodes[0].handle_out, [0.0, 4.0]);
                assert_eq!(points.len(), 21);
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn apply_handle_drag_breaks_symmetry_when_alt_held() {
        let mut node = BezierNode {
            pos: [10.0, 5.0],
            handle_in: [-2.0, 0.0],
            handle_out: [2.0, 0.0],
        };
        apply_handle_drag(&mut node, HandleSide::Out, [12.0, 9.0], true);
        assert_eq!(node.handle_out, [2.0, 4.0]);
        assert_eq!(node.handle_in, [-2.0, 0.0]);
    }

    #[test]
    fn draft_hit_test_uses_10px_and_prefers_handles_over_vertices() {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let cam = CameraState {
            lon: 0.0,
            lat: 0.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
        };
        let nodes = vec![BezierNode {
            pos: [0.0, 0.0],
            handle_in: [-1.5, 0.0],
            handle_out: [1.5, 0.0],
        }];
        let vp_pos = project_lonlat(0.0, 0.0, rect, &cam, ProjectionMode::Mercator, None).unwrap();
        let hp_out = project_lonlat(1.5, 0.0, rect, &cam, ProjectionMode::Mercator, None).unwrap();

        // 9.5px away from vertex still hits because draft radius is 10px
        let hit_node = hit_test_draft_vertices_and_handles(
            vp_pos + egui::vec2(0.0, 9.5),
            rect,
            &cam,
            &nodes,
            Some(0),
            ProjectionMode::Mercator,
            None,
        );
        assert_eq!(hit_node, Some(VertexDragTarget::Node(0)));

        // 9.5px away from handle tip hits the handle
        let hit_handle = hit_test_draft_vertices_and_handles(
            hp_out + egui::vec2(0.0, 9.5),
            rect,
            &cam,
            &nodes,
            Some(0),
            ProjectionMode::Mercator,
            None,
        );
        assert_eq!(
            hit_handle,
            Some(VertexDragTarget::Handle(0, HandleSide::Out))
        );

        // 11px away misses
        assert_eq!(
            hit_test_draft_vertices_and_handles(
                vp_pos + egui::vec2(0.0, 11.0),
                rect,
                &cam,
                &nodes,
                Some(0),
                ProjectionMode::Mercator,
                None,
            ),
            None
        );
    }

    #[test]
    fn move_draft_vertex_preserves_handles_and_node_count() {
        let mut draft = vec![
            BezierNode {
                pos: [10.0, 5.0],
                handle_in: [-1.0, 0.5],
                handle_out: [1.0, -0.5],
            },
            BezierNode::sharp([14.0, 6.0]),
        ];
        apply_draft_target_drag(&mut draft, VertexDragTarget::Node(0), [12.0, 8.0], false);
        assert_eq!(draft.len(), 2);
        assert_eq!(draft[0].pos, [12.0, 8.0]);
        assert_eq!(draft[0].handle_in, [-1.0, 0.5]);
        assert_eq!(draft[0].handle_out, [1.0, -0.5]);
        assert_eq!(draft[1].pos, [14.0, 6.0]);

        // Handle drag mirrors unless break_symmetry (Alt) is true
        apply_draft_target_drag(
            &mut draft,
            VertexDragTarget::Handle(0, HandleSide::Out),
            [15.0, 10.0],
            false,
        );
        assert_eq!(draft[0].handle_out, [3.0, 2.0]);
        assert_eq!(draft[0].handle_in, [-3.0, -2.0]);

        apply_draft_target_drag(
            &mut draft,
            VertexDragTarget::Handle(0, HandleSide::Out),
            [16.0, 11.0],
            true,
        );
        assert_eq!(draft[0].handle_out, [4.0, 3.0]);
        assert_eq!(draft[0].handle_in, [-3.0, -2.0]);
    }

    #[test]
    fn triangulate_screen_polygon_handles_dense_curved_concave_polygons() {
        let mut poly = Vec::new();
        // Curved concave crescent with duplicate/closely spaced (< 1.5 px) points
        let steps = 40;
        for i in 0..=steps {
            let t = std::f32::consts::PI * (i as f32 / steps as f32);
            let p = egui::pos2(200.0 + 120.0 * t.cos(), 200.0 + 120.0 * t.sin());
            poly.push(p);
            // Inject sub-pixel duplicate right next to every 4th vertex
            if i % 4 == 0 {
                poly.push(p + egui::vec2(0.4, 0.3));
            }
        }
        // Inner concave return arc
        for i in (0..=steps).rev() {
            let t = std::f32::consts::PI * (i as f32 / steps as f32);
            let p = egui::pos2(200.0 + 60.0 * t.cos(), 200.0 + 80.0 * t.sin());
            poly.push(p);
        }
        // Closing point within 1.5 px of start
        poly.push(poly[0] + egui::vec2(0.5, -0.4));

        let tris = triangulate_screen_polygon(&poly);
        assert!(
            tris.len() >= 10,
            "expected healthy fan of triangles for curved concave polygon, got {}",
            tris.len()
        );
        for [a, b, c] in tris {
            for p in [a, b, c] {
                assert!(p.x.is_finite() && p.y.is_finite(), "non-finite vertex {p:?}");
            }
            let cross = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
            assert!(cross > 0.25, "degenerate triangle leaked with |cross|={cross}");
        }
    }
}
