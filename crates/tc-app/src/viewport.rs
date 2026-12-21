use eframe::egui;
use tc_anim::anchor::{lonlat_to_local_world, world_pixels};
use tc_anim::camera::CameraState;
use tc_geo::projection::{lonlat_to_mercator, mercator_to_lonlat, wrap_lon, MAX_MERCATOR_LAT};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawTool {
    Navigate,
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
                let wp = world_pixels(cam.zoom);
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
        DrawTool::DrawPolygon | DrawTool::DrawRoute => {
            if response.clicked() {
                if let Some(pos) = response.interact_pointer_pos() {
                    let lonlat = screen_to_lonlat_approx(pos, rect, cam);
                    draft_points.push(lonlat);
                    changed = true;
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

    let _ = lonlat_to_local_world;
    changed
}

fn screen_to_lonlat_approx(pos: egui::Pos2, rect: egui::Rect, cam: &CameraState) -> [f64; 2] {
    let wp = world_pixels(cam.zoom);
    let dx = (pos.x - rect.center().x) as f64;
    let dy = (pos.y - rect.center().y) as f64;
    let br = (cam.bearing as f64).to_radians();
    let rx = dx * br.cos() - dy * br.sin();
    let ry = dx * br.sin() + dy * br.cos();
    let (mx, my) = lonlat_to_mercator(cam.lon, cam.lat);
    let (lon, lat) = mercator_to_lonlat((mx + rx / wp).rem_euclid(1.0), (my + ry / wp).clamp(0.01, 0.99));
    [lon, lat]
}
