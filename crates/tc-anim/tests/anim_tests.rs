use tc_anim::anchor::{evaluate_layer_entrance, project_anchor, sample_path_at};
use tc_anim::camera::{evaluate_camera, CameraState};
use tc_anim::easing::eval_easing;
use tc_core::project::{Anchor, CameraKeyframe, EasingKind, OrientationMode};

#[test]
fn easing_endpoints_and_monotonic_presets() {
    for kind in [
        EasingKind::Linear,
        EasingKind::EaseIn,
        EasingKind::EaseOut,
        EasingKind::EaseInOut,
        EasingKind::SmoothFlyTo,
        EasingKind::CubicBezier([0.25, 0.1, 0.25, 1.0]),
    ] {
        assert!((eval_easing(kind, 0.0)).abs() < 1e-6);
        assert!((eval_easing(kind, 1.0) - 1.0).abs() < 1e-6);
        let mid = eval_easing(kind, 0.5);
        assert!(mid >= 0.0 && mid <= 1.0);
    }
}

#[test]
fn camera_interp_wraps_across_antimeridian_and_bearing_350_to_10() {
    let kfs = vec![
        CameraKeyframe {
            t: 0.0,
            lon: 179.0,
            lat: 0.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 350.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::Linear,
        },
        CameraKeyframe {
            t: 2.0,
            lon: -179.0,
            lat: 0.0,
            zoom: 5.0,
            pitch: 0.0,
            bearing: 10.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::Linear,
        },
    ];
    let mid = evaluate_camera(&kfs, 1.0);
    assert!(mid.lon.abs() > 179.5 || mid.lon.abs() == 180.0, "got lon={}", mid.lon);
    assert!(mid.bearing.abs() < 1e-4 || (mid.bearing - 360.0).abs() < 1e-4, "got bearing={}", mid.bearing);
}

#[test]
fn smooth_fly_to_zooms_out_at_midpoint_for_distant_targets() {
    let kfs = vec![
        CameraKeyframe {
            t: 0.0,
            lon: 106.8,
            lat: -6.2,
            zoom: 8.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::SmoothFlyTo,
        },
        CameraKeyframe {
            t: 4.0,
            lon: 135.0,
            lat: 35.0,
            zoom: 8.0,
            pitch: 0.0,
            bearing: 0.0,
            roll: 0.0,
            fov: 45.0,
            ease: EasingKind::SmoothFlyTo,
        },
    ];
    let mid = evaluate_camera(&kfs, 2.0);
    assert!(mid.zoom < 7.5, "expected zoom dip at midpoint, got {}", mid.zoom);
}

#[test]
fn anchor_stays_locked_at_screen_center_when_camera_tilts_and_rotates() {
    for pitch in [0.0, 30.0, 50.0] {
        for bearing in [0.0, 45.0, 180.0] {
            let cam = CameraState {
                lon: 114.5,
                lat: 1.4,
                zoom: 6.0,
                pitch,
                bearing,
                roll: 0.0,
                fov: 45.0,
            };
            let anchor = Anchor {
                lon: 114.5,
                lat: 1.4,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            };
            let tx = project_anchor(&cam, &anchor, None, 1080.0, 1920.0).expect("visible");
            assert!(
                (tx.screen_pos.x - 540.0).abs() < 1.5 && (tx.screen_pos.y - 960.0).abs() < 1.5,
                "pitch={pitch} bearing={bearing} got {:?}",
                tx.screen_pos
            );
        }
    }
}

#[test]
fn follow_path_heading_tracks_east_and_north_segments() {
    let pts = vec![[110.0, 0.0], [112.0, 0.0], [112.0, 2.0]];
    let (_, h_east) = sample_path_at(&pts, 0.25);
    assert!(h_east.abs() < 0.05, "expected east ~0 rad, got {h_east}");
    let (_, h_north) = sample_path_at(&pts, 0.75);
    assert!((h_north - (-std::f64::consts::FRAC_PI_2)).abs() < 0.05, "expected north ~-pi/2, got {h_north}");
}

#[test]
fn cardinal_directions_project_east_right_and_north_up() {
    let cam = CameraState {
        lon: 114.5,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
    };
    let proj = |lon: f64, lat: f64| {
        project_anchor(
            &cam,
            &Anchor {
                lon,
                lat,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            None,
            1080.0,
            1920.0,
        )
        .expect("visible")
        .screen_pos
    };
    let east = proj(116.5, 0.0);
    let west = proj(112.5, 0.0);
    let north = proj(114.5, 2.0);
    let south = proj(114.5, -2.0);

    assert!(east.x > 540.0, "east should be right of center, got {east:?}");
    assert!(west.x < 540.0, "west should be left of center, got {west:?}");
    assert!(north.y < 960.0, "north should be above center, got {north:?}");
    assert!(south.y > 960.0, "south should be below center, got {south:?}");
}

#[test]
fn standing_3d_project_anchor_returns_finite_transform_at_pitch_0_and_45() {
    for pitch in [0.0, 45.0] {
        let cam = CameraState {
            lon: 114.5,
            lat: 0.0,
            zoom: 5.0,
            pitch,
            bearing: 20.0,
            roll: 5.0,
            fov: 45.0,
        };
        let anchor = Anchor {
            lon: 116.0,
            lat: 1.0,
            height: 40.0,
            orientation: OrientationMode::Standing3D,
            ref_zoom: None,
            scale_with_zoom: false,
            show_shadow: true,
            show_stem: true,
        };
        let tx = project_anchor(&cam, &anchor, None, 1080.0, 1920.0).expect("visible");
        assert!(tx.screen_pos.is_finite());
        assert!(tx.scale.is_finite() && tx.scale > 0.0);
        assert!(tx.rotation_rad.is_finite());
        assert!(tx.depth.is_finite());
    }
}

#[test]
fn evaluate_layer_entrance_handles_fades_pop_in_overshoot_and_passthrough() {
    // Zero-duration passthrough
    let (op0, sc0) = evaluate_layer_entrance(1.0, 6.0, 0.0, 0.0, 0.0, 3.0);
    assert_eq!((op0, sc0), (1.0, 1.0));

    // Fade-in midpoint ~0.5
    let (op_in, sc_in) = evaluate_layer_entrance(1.0, 6.0, 2.0, 1.0, 0.0, 2.0);
    assert!((op_in - 0.5).abs() < 1e-4, "expected fade-in mid ~0.5, got {op_in}");
    assert_eq!(sc_in, 1.0);

    // Fade-out midpoint ~0.5
    let (op_out, _) = evaluate_layer_entrance(1.0, 6.0, 1.0, 2.0, 0.0, 5.0);
    assert!((op_out - 0.5).abs() < 1e-4, "expected fade-out mid ~0.5, got {op_out}");

    // Pop-in overshoot near u = 0.65 and settle to 1.0 at u = 1.0
    let (_, sc_start) = evaluate_layer_entrance(1.0, 6.0, 0.0, 0.0, 1.0, 1.0);
    assert!(sc_start.abs() < 1e-4, "expected pop-in start ~0.0, got {sc_start}");
    let (_, sc_peak) = evaluate_layer_entrance(1.0, 6.0, 0.0, 0.0, 1.0, 1.65);
    assert!(sc_peak > 1.0, "expected pop-in overshoot > 1.0 near u=0.65, got {sc_peak}");
    let (_, sc_end) = evaluate_layer_entrance(1.0, 6.0, 0.0, 0.0, 1.0, 2.0);
    assert!((sc_end - 1.0).abs() < 1e-4, "expected pop-in settle ~1.0, got {sc_end}");
}
