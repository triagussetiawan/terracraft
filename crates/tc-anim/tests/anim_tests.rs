use tc_anim::anchor::{
    evaluate_layer_entrance, evaluate_layer_motion, project_anchor, resolve_layer_world_anchor,
    sample_path_at, slice_typewriter_text, LayerMotionMod,
};
use tc_anim::camera::{evaluate_camera, evaluate_scene_camera, CameraState};
use tc_anim::easing::eval_easing;
use tc_core::project::{
    Anchor, CameraKeyframe, EasingKind, EntranceAnim, IdleAnim, Layer, LayerKeyframe, LayerKind,
    OrientationMode, RouteStyle, Scene,
};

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
            projection: None,
            projection_blend_s: 0.5,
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
            projection: None,
            projection_blend_s: 0.5,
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
            projection: None,
            projection_blend_s: 0.5,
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
            projection: None,
            projection_blend_s: 0.5,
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

#[test]
fn evaluate_scene_camera_tracks_follow_path_image_at_midpoint_preserving_zoom_and_pitch() {
    let mut scene = Scene::default_indonesia("Follow Test");
    scene.duration_s = 10.0;
    scene.camera_keyframes = vec![
        CameraKeyframe {
            t: 0.0,
            lon: 90.0,
            lat: -5.0,
            zoom: 6.5,
            pitch: 32.0,
            bearing: 10.0,
            roll: 1.5,
            fov: 48.0,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        },
        CameraKeyframe {
            t: 10.0,
            lon: 90.0,
            lat: -5.0,
            zoom: 8.5,
            pitch: 44.0,
            bearing: 30.0,
            roll: 3.5,
            fov: 52.0,
            ease: EasingKind::Linear,
            projection: None,
            projection_blend_s: 0.5,
        },
    ];

    let route_pts = vec![[100.0, 0.0], [120.0, 10.0]];
    let route = Layer::new(
        "Shipping Lane",
        10.0,
        LayerKind::Route {
            points: route_pts.clone(),
            style: RouteStyle::default(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    );
    let route_id = route.id.clone();

    let ship = Layer::new(
        "Ship",
        10.0,
        LayerKind::Image {
            path: "ship.png".into(),
            anchor: Anchor {
                lon: 100.0,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::FollowPath,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            width_px: 48.0,
            height_px: 48.0,
            path_layer_id: Some(route_id),
        },
    );
    let ship_id = ship.id.clone();

    scene.layers.push(route);
    scene.layers.push(ship);
    scene.camera_follow_layer_id = Some(ship_id);

    // At midpoint t = 5.0 (w = 1.0), camera locks onto route midpoint while preserving zoom/pitch/etc.
    let (expected_pos, _) = sample_path_at(&route_pts, 0.5);
    let cam_mid = evaluate_scene_camera(&scene, 5.0);
    assert!(
        (cam_mid.lon - expected_pos[0]).abs() < 1e-6,
        "expected lon={}, got {}",
        expected_pos[0],
        cam_mid.lon
    );
    assert!(
        (cam_mid.lat - expected_pos[1]).abs() < 1e-6,
        "expected lat={}, got {}",
        expected_pos[1],
        cam_mid.lat
    );
    assert!((cam_mid.zoom - 7.5).abs() < 1e-6);
    assert!((cam_mid.pitch - 38.0).abs() < 1e-6);
    assert!((cam_mid.bearing - 20.0).abs() < 1e-6);
    assert!((cam_mid.roll - 2.5).abs() < 1e-6);
    assert!((cam_mid.fov - 50.0).abs() < 1e-6);

    // At in_s (t = 0.0) and out_s (t = 10.0), smoothstep blend weight is 0.0 -> matches base camera.
    let cam_start = evaluate_scene_camera(&scene, 0.0);
    assert!((cam_start.lon - 90.0).abs() < 1e-6);
    assert!((cam_start.lat - (-5.0)).abs() < 1e-6);

    let cam_end = evaluate_scene_camera(&scene, 10.0);
    assert!((cam_end.lon - 90.0).abs() < 1e-6);
    assert!((cam_end.lat - (-5.0)).abs() < 1e-6);

    // At t = 0.2 (halfway into 0.4s blend-in), smoothstep(0.5) == 0.5.
    let (pos_02, _) = sample_path_at(&route_pts, 0.02);
    let cam_02 = evaluate_scene_camera(&scene, 0.2);
    let exp_lon_02 = 90.0 + (pos_02[0] - 90.0) * 0.5;
    let exp_lat_02 = -5.0 + (pos_02[1] - (-5.0)) * 0.5;
    assert!((cam_02.lon - exp_lon_02).abs() < 1e-6);
    assert!((cam_02.lat - exp_lat_02).abs() < 1e-6);
}

#[test]
fn resolve_layer_world_anchor_handles_keyframes_parent_chain_and_cycles() {
    let mk_pin = |name: &str, lon: f64, lat: f64, h: f64| {
        Layer::new(
            name,
            10.0,
            LayerKind::Pin {
                label: name.into(),
                anchor: Anchor {
                    lon,
                    lat,
                    height: h,
                    orientation: OrientationMode::Billboard,
                    ref_zoom: None,
                    scale_with_zoom: false,
                    show_shadow: false,
                    show_stem: false,
                },
                color: [255, 255, 255, 255],
                radius_px: 8.0,
                marker_style: tc_core::project::PinMarkerStyle::Dot,
                pulse_enabled: false,
                pulse_period_s: tc_core::project::default_pulse_period_s(),
                pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
                pulse_rings: tc_core::project::default_pulse_rings(),
            },
        )
    };

    let mut parent = mk_pin("Parent", 100.0, 0.0, 0.0);
    parent.keyframes = vec![
        LayerKeyframe { t: 0.0, lon: 100.0, lat: 0.0, height: 0.0, scale: 1.0, opacity: 1.0 },
        LayerKeyframe { t: 10.0, lon: 110.0, lat: 4.0, height: 20.0, scale: 1.0, opacity: 1.0 },
    ];
    let mut child = mk_pin("Child", 102.0, -1.0, 5.0);
    child.parent_id = Some(parent.id.clone());

    let layers = vec![parent, child.clone()];
    let resolved = resolve_layer_world_anchor(&layers[1], &layers, 5.0).expect("anchored");
    assert!((resolved.lon - 107.0).abs() < 1e-6);
    assert!((resolved.lat - 1.0).abs() < 1e-6);
    assert!((resolved.height - 15.0).abs() < 1e-6);

    // Cycle safety: A <-> B does not infinite-loop and resolves cleanly.
    let mut a = mk_pin("A", 100.0, 0.0, 0.0);
    let mut b = mk_pin("B", 101.0, 1.0, 0.0);
    a.parent_id = Some(b.id.clone());
    b.parent_id = Some(a.id.clone());
    b.keyframes = vec![
        LayerKeyframe { t: 0.0, lon: 101.0, lat: 1.0, height: 0.0, scale: 1.0, opacity: 1.0 },
        LayerKeyframe { t: 10.0, lon: 103.0, lat: 3.0, height: 0.0, scale: 1.0, opacity: 1.0 },
    ];
    let cyc = vec![a, b];
    let ra = resolve_layer_world_anchor(&cyc[0], &cyc, 5.0).expect("cycle-safe");
    assert!((ra.lon - 101.0).abs() < 1e-6);
    assert!((ra.lat - 1.0).abs() < 1e-6);

    // Non-anchored route returns None.
    let route = Layer::new(
        "Route",
        10.0,
        LayerKind::Route {
            points: vec![[0.0, 0.0], [1.0, 1.0]],
            style: RouteStyle::default(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    );
    assert!(resolve_layer_world_anchor(&route, &[route.clone()], 5.0).is_none());
}

#[test]
fn evaluate_scene_camera_blends_across_antimeridian() {
    let mut scene = Scene::default_indonesia("Antimeridian");
    scene.duration_s = 10.0;
    scene.camera_keyframes = vec![CameraKeyframe {
        t: 0.0,
        lon: 179.0,
        lat: 0.0,
        zoom: 5.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
        ease: EasingKind::Linear,
        projection: None,
        projection_blend_s: 0.5,
    }];
    let pin = Layer::new(
        "Target",
        10.0,
        LayerKind::Pin {
            label: "Target".into(),
            anchor: Anchor {
                lon: -179.0,
                lat: 0.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            color: [255, 255, 255, 255],
            radius_px: 8.0,
            marker_style: tc_core::project::PinMarkerStyle::Dot,
            pulse_enabled: false,
            pulse_period_s: tc_core::project::default_pulse_period_s(),
            pulse_max_radius_px: tc_core::project::default_pulse_max_radius(),
            pulse_rings: tc_core::project::default_pulse_rings(),
        },
    );
    scene.camera_follow_layer_id = Some(pin.id.clone());
    scene.layers.push(pin);

    let cam = evaluate_scene_camera(&scene, 0.2); // smoothstep(0.5) = 0.5
    assert!(cam.lon.abs() > 179.5, "expected wrap near +-180, got {}", cam.lon);
}

#[test]
fn evaluate_projection_handles_sticky_carry_instant_cut_and_smoothstep_crossfade() {
    use tc_anim::camera::{evaluate_projection, ProjectionBlend};
    use tc_core::project::ProjectionMode;

    let kf = |t: f64, projection: Option<ProjectionMode>, projection_blend_s: f64| CameraKeyframe {
        t,
        lon: 110.0,
        lat: 0.0,
        zoom: 4.0,
        pitch: 0.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
        ease: EasingKind::Linear,
        projection,
        projection_blend_s,
    };

    // Empty keyframes -> default projection
    assert_eq!(
        evaluate_projection(&[], ProjectionMode::Globe, 1.0),
        ProjectionBlend::single(ProjectionMode::Globe)
    );

    // Sticky carry-forward: Globe -> None (stays Globe) -> Mercator (0.5s blend)
    let kfs = vec![
        kf(0.0, Some(ProjectionMode::Globe), 0.5),
        kf(2.0, None, 0.5),
        kf(5.0, Some(ProjectionMode::Mercator), 1.0),
    ];

    assert_eq!(
        evaluate_projection(&kfs, ProjectionMode::Mercator, 0.0),
        ProjectionBlend::single(ProjectionMode::Globe)
    );
    assert_eq!(
        evaluate_projection(&kfs, ProjectionMode::Mercator, 2.5),
        ProjectionBlend::single(ProjectionMode::Globe)
    );
    assert_eq!(
        evaluate_projection(&kfs, ProjectionMode::Mercator, 4.0),
        ProjectionBlend::single(ProjectionMode::Globe)
    );

    // Midpoint of [4.0, 5.0] is 4.5 -> smoothstep(0.5) = 0.5
    let mid = evaluate_projection(&kfs, ProjectionMode::Mercator, 4.5);
    assert_eq!(mid.from, ProjectionMode::Globe);
    assert_eq!(mid.to, ProjectionMode::Mercator);
    assert!((mid.blend - 0.5).abs() < 1e-6);
    assert_eq!(mid.dominant(), ProjectionMode::Mercator);
    assert!(mid.is_blending());

    // Early transition uses from as dominant
    let early = evaluate_projection(&kfs, ProjectionMode::Mercator, 4.2);
    assert_eq!(early.from, ProjectionMode::Globe);
    assert_eq!(early.to, ProjectionMode::Mercator);
    assert!(early.blend > 0.0 && early.blend < 0.5);
    assert_eq!(early.dominant(), ProjectionMode::Globe);

    // At and after target keyframe -> single Mercator pass
    assert_eq!(
        evaluate_projection(&kfs, ProjectionMode::Mercator, 5.0),
        ProjectionBlend::single(ProjectionMode::Mercator)
    );
    assert_eq!(
        evaluate_projection(&kfs, ProjectionMode::Mercator, 8.0),
        ProjectionBlend::single(ProjectionMode::Mercator)
    );

    // Instant cut when blend_s == 0.0
    let cut_kfs = vec![
        kf(0.0, None, 0.5),
        kf(3.0, Some(ProjectionMode::Globe), 0.0),
    ];
    assert_eq!(
        evaluate_projection(&cut_kfs, ProjectionMode::Mercator, 2.999),
        ProjectionBlend::single(ProjectionMode::Mercator)
    );
    assert_eq!(
        evaluate_projection(&cut_kfs, ProjectionMode::Mercator, 3.0),
        ProjectionBlend::single(ProjectionMode::Globe)
    );

    // Unsorted keyframes still evaluate chronologically
    let unsorted = vec![
        kf(5.0, Some(ProjectionMode::Mercator), 0.5),
        kf(0.0, Some(ProjectionMode::Globe), 0.5),
    ];
    let umid = evaluate_projection(&unsorted, ProjectionMode::Mercator, 4.75);
    assert_eq!(umid.from, ProjectionMode::Globe);
    assert_eq!(umid.to, ProjectionMode::Mercator);
    assert!((umid.blend - 0.5).abs() < 1e-6);

    // Clamp blend_s to segment duration
    let short_seg = vec![
        kf(0.0, Some(ProjectionMode::Globe), 0.5),
        kf(0.4, Some(ProjectionMode::Mercator), 3.0),
    ];
    let smid = evaluate_projection(&short_seg, ProjectionMode::Mercator, 0.2);
    assert!((smid.blend - 0.5).abs() < 1e-6);
}

#[test]
fn evaluate_layer_motion_presets_and_utf8_typewriter() {
    let base_layer = Layer::new(
        "Test",
        5.0,
        LayerKind::Route {
            points: vec![[100.0, 0.0], [110.0, 2.0]],
            style: RouteStyle::default(),
            draw_on_s: None,
            curved_arc: false,
            bezier_nodes: Vec::new(),
        },
    );
    assert_eq!(
        evaluate_layer_motion(&base_layer, 1.23, 1.5),
        LayerMotionMod::IDENTITY
    );

    // DropIn height decays from 110 -> 0 over anim_in_s
    let mut drop = base_layer.clone();
    drop.in_s = 1.0;
    drop.anim_in_s = 0.8;
    drop.entrance_anim = EntranceAnim::DropIn;
    let m0 = evaluate_layer_motion(&drop, 1.0, 1.0);
    let m_mid = evaluate_layer_motion(&drop, 1.25, 1.0);
    let m_end = evaluate_layer_motion(&drop, 1.8, 1.0);
    assert!((m0.height_add_px - 110.0).abs() < 1e-6);
    assert!(m_mid.height_add_px > 0.0 && m_mid.height_add_px < 110.0);
    assert!(m_end.height_add_px.abs() < 1e-6);

    // Float oscillates smoothly around 0 in [-10, 10]
    let mut floater = base_layer.clone();
    floater.in_s = 0.0;
    floater.idle_anim = IdleAnim::Float;
    floater.idle_speed = 1.0;
    let f0 = evaluate_layer_motion(&floater, 0.0, 1.0);
    let f_peak = evaluate_layer_motion(&floater, 0.5, 1.0);
    let f_trough = evaluate_layer_motion(&floater, 1.5, 1.0);
    assert!(f0.height_add_px.abs() < 1e-6);
    assert!((f_peak.height_add_px - 10.0).abs() < 1e-5);
    assert!((f_trough.height_add_px + 10.0).abs() < 1e-5);

    // PulseGlow oscillates in [0.72, 1.0] with positive glow boost
    let mut pulse = base_layer.clone();
    pulse.in_s = 0.0;
    pulse.idle_anim = IdleAnim::PulseGlow;
    pulse.idle_speed = 1.0;
    let p_peak = evaluate_layer_motion(&pulse, 0.5, 1.0);
    let p_trough = evaluate_layer_motion(&pulse, 1.5, 1.0);
    assert!((p_peak.pulse_mul - 1.0).abs() < 1e-5);
    assert!((p_trough.pulse_mul - 0.72).abs() < 1e-5);
    assert!(p_peak.glow_boost > p_trough.glow_boost && p_trough.glow_boost >= 4.0);

    // WipeLeftToRight goes 0 -> 1 eased
    let mut wipe = base_layer.clone();
    wipe.in_s = 0.0;
    wipe.anim_in_s = 1.0;
    wipe.entrance_anim = EntranceAnim::WipeLeftToRight;
    assert!(evaluate_layer_motion(&wipe, 0.0, 1.0).wipe_frac.abs() < 1e-6);
    let w_mid = evaluate_layer_motion(&wipe, 0.5, 1.0).wipe_frac;
    assert!(w_mid > 0.5 && w_mid < 1.0);
    assert!((evaluate_layer_motion(&wipe, 1.0, 1.0).wipe_frac - 1.0).abs() < 1e-6);

    // SlideUp, SlideLeft, TrackingExpand scale by rs
    let mut su = base_layer.clone();
    su.entrance_anim = EntranceAnim::SlideUp;
    assert!((evaluate_layer_motion(&su, 0.0, 2.0).offset_px[1] - 56.0).abs() < 1e-4);
    assert!(evaluate_layer_motion(&su, 1.0, 2.0).offset_px[1].abs() < 1e-4);

    let mut sl = base_layer.clone();
    sl.entrance_anim = EntranceAnim::SlideLeft;
    assert!((evaluate_layer_motion(&sl, 0.0, 2.0).offset_px[0] - 72.0).abs() < 1e-4);

    let mut tr = base_layer.clone();
    tr.entrance_anim = EntranceAnim::TrackingExpand;
    assert!((evaluate_layer_motion(&tr, 0.0, 2.0).tracking_add_px - 16.0).abs() < 1e-4);
    assert!(evaluate_layer_motion(&tr, 1.0, 2.0).tracking_add_px.abs() < 1e-4);

    // Typewriter UTF-8 safety with multi-byte chars and emoji
    let mut tw = base_layer;
    tw.in_s = 0.0;
    tw.anim_in_s = 1.0;
    tw.entrance_anim = EntranceAnim::Typewriter;
    assert!((evaluate_layer_motion(&tw, 0.4, 1.0).char_frac - 0.4).abs() < 1e-5);
    assert_eq!(slice_typewriter_text("héllo 🌍", 0.0), "");
    assert_eq!(slice_typewriter_text("héllo 🌍", 0.29), "hé");
    assert_eq!(slice_typewriter_text("héllo 🌍", 1.0), "héllo 🌍");
    assert_eq!(slice_typewriter_text("日韓中", 0.34), "日");
    assert_eq!(slice_typewriter_text("日韓中", 0.67), "日韓");
}

#[test]
fn camera_motion_fx_drift_and_shake_are_deterministic_and_bounded() {
    use tc_anim::camera::camera_fx_active_in;
    use tc_core::project::CameraShakeEvent;

    let mut scene = Scene::default_indonesia("MotionFX");
    scene.camera_keyframes = vec![CameraKeyframe {
        t: 0.0,
        lon: 110.0,
        lat: -2.0,
        zoom: 6.0,
        pitch: 15.0,
        bearing: 0.0,
        roll: 0.0,
        fov: 45.0,
        ease: EasingKind::Linear,
        projection: None,
        projection_blend_s: 0.5,
    }];

    let base = evaluate_camera(&scene.camera_keyframes, 1.5);
    assert_eq!(evaluate_scene_camera(&scene, 1.5), base);
    assert!(!camera_fx_active_in(&scene, 1.0, 2.0));

    // Drift varies smoothly and stays proportional to zoom.
    scene.camera_fx.drift_amount = 0.6;
    scene.camera_fx.drift_speed = 0.5;
    let d1 = evaluate_scene_camera(&scene, 0.4);
    let d2 = evaluate_scene_camera(&scene, 0.9);
    assert_ne!(d1, base);
    assert_ne!(d1, d2);
    assert_eq!(d1, evaluate_scene_camera(&scene, 0.4));
    assert!(camera_fx_active_in(&scene, 1.0, 2.0));

    // Higher zoom scales angular drift down so screen-space feel stays gentle.
    let mut zoomed_scene = scene.clone();
    zoomed_scene.camera_keyframes[0].zoom = 10.0;
    let dz = evaluate_scene_camera(&zoomed_scene, 0.4);
    assert!((dz.lon - 110.0).abs() < (d1.lon - 110.0).abs() * 0.25);

    // Impact shake perturbs strictly inside [ev.t, ev.t + ev.duration_s].
    scene.camera_fx.drift_amount = 0.0;
    scene.camera_fx.shakes.push(CameraShakeEvent {
        t: 2.0,
        duration_s: 0.4,
        intensity: 1.0,
    });
    assert_eq!(evaluate_scene_camera(&scene, 1.95), base);
    assert_eq!(evaluate_scene_camera(&scene, 2.45), base);
    assert!(!camera_fx_active_in(&scene, 0.5, 1.9));
    assert!(camera_fx_active_in(&scene, 1.9, 2.1));
    assert!(!camera_fx_active_in(&scene, 2.5, 3.0));

    let s_early = evaluate_scene_camera(&scene, 2.05);
    let s_late = evaluate_scene_camera(&scene, 2.38);
    assert_ne!(s_early, base);
    assert!(
        (s_late.roll - base.roll).abs() + (s_late.lon - base.lon).abs()
            < (s_early.roll - base.roll).abs() + (s_early.lon - base.lon).abs()
    );
}
