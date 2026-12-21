use eframe::egui;
use tc_anim::anchor::{camera_view_proj, viewport_scale, world_pixels};
use tc_anim::camera::CameraState;
use tc_geo::projection::{lonlat_to_mercator, mercator_to_lonlat, wrap_lon, MAX_MERCATOR_LAT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawTool {
    Navigate,
    MoveLayer,
    DrawPolygon,
    DrawRoute,
}

pub fn handle_viewport_interactions(
    ui: &egui::Ui,
    rect: egui::Rect,
    response: &egui::Response,
    cam: &mut CameraState,
    tool: DrawTool,
    draft_points: &mut Vec<[f64; 2]>,
) -> bool {
    let mut changed = false;

    // Scroll zoom
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            cam.zoom = (cam.zoom + (scroll as f64) * 0.008).clamp(0.8, 19.0);
            changed = true;
        }
    }

    // Left drag pan (navigate mode) or click to add point (draw mode)
    match tool {
        DrawTool::Navigate => {
            if response.dragged_by(egui::PointerButton::Primary) {
                let d = response.drag_delta();
                let wp = world_pixels(cam.zoom) * viewport_scale(rect.height() as f64);
                let br = (cam.bearing as f64).to_radians();
                let dx_local = (-d.x as f64) * br.cos() - (-d.y as f64) * br.sin();
                let dy_local = (-d.x as f64) * br.sin() + (-d.y as f64) * br.cos();
                let (mx, my) = lonlat_to_mercator(cam.lon, cam.lat);
                let nmx = (mx + dx_local / wp).rem_euclid(1.0);
                let nmy = (my + dy_local / wp).clamp(0.01, 0.99);
                let (nlon, nlat) = mercator_to_lonlat(nmx, nmy);
                cam.lon = wrap_lon(nlon);
                cam.lat = nlat.clamp(-MAX_MERCATOR_LAT, MAX_MERCATOR_LAT);
                changed = true;
            }
        }
        DrawTool::MoveLayer => {
            // Handled directly in app.rs against the selected layer anchor
        }
        DrawTool::DrawPolygon | DrawTool::DrawRoute => {
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    if let Some(lonlat) = screen_to_lonlat(pos, rect, cam) {
                        draft_points.push(lonlat);
                        changed = true;
                    }
                }
            }
        }
    }

    // Right/middle drag to tilt pitch & rotate bearing
    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let d = response.drag_delta();
        cam.bearing = (cam.bearing + d.x as f64 * 0.35).rem_euclid(360.0);
        cam.pitch = (cam.pitch - d.y as f64 * 0.3).clamp(0.0, 75.0);
        changed = true;
    }

    changed
}

/// Exact inverse ray-plane intersection from viewport screen position onto `z = 0` Mercator plane.
pub fn screen_to_lonlat(pos: egui::Pos2, rect: egui::Rect, cam: &CameraState) -> Option<[f64; 2]> {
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
