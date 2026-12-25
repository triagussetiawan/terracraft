use std::fs;
use std::time::{Duration, SystemTime};
use tc_core::history::HistoryStack;
use tc_core::project::{
    sample_bezier_path, Anchor, AspectRatio, BackgroundMode, BezierNode, CalloutPreset,
    CalloutStyle, Layer, LayerGroup, LayerKind, MapBackground, OrientationMode, PolygonStyle,
    Project, Scene, TextStyle,
};
use tc_core::storage::{
    autosave_path_for, detect_newer_autosave, load_project, save_project_atomic, write_autosave,
    StorageError,
};

#[test]
fn project_roundtrip_json() {
    let project = Project::default_portrait("Kalimantan Demo");
    assert_eq!(project.schema_version, 1);
    assert_eq!(project.meta.aspect, AspectRatio::Portrait9x16);
    assert_eq!(project.meta.width, 1080);
    assert_eq!(project.meta.height, 1920);
    assert_eq!(project.meta.fps, 30);

    let json = serde_json::to_string_pretty(&project).expect("serialize");
    let decoded: Project = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(decoded, project);
}

#[test]
fn history_undo_redo_respects_order_and_clears_redo_on_new_push() {
    let mut stack = HistoryStack::new(10);
    let p0 = Project::default_portrait("v0");
    let p1 = Project::default_portrait("v1");
    let p2 = Project::default_portrait("v2");
    let p3 = Project::default_portrait("v3");

    stack.push(p0.clone(), p1.clone());
    stack.push(p1.clone(), p2.clone());

    let after_undo1 = stack.undo(p2.clone()).expect("undo 1");
    assert_eq!(after_undo1.meta.title, "v1");

    let after_undo2 = stack.undo(after_undo1).expect("undo 2");
    assert_eq!(after_undo2.meta.title, "v0");
    assert!(stack.undo(after_undo2.clone()).is_none());

    let after_redo = stack.redo(after_undo2).expect("redo");
    assert_eq!(after_redo.meta.title, "v1");

    // New push must clear the redo stack
    stack.push(after_redo, p3.clone());
    assert!(stack.redo(p3).is_none());
}

#[test]
fn atomic_save_leaves_no_tmp_file_and_rejects_future_schema() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("demo.terracraft.json");
    let project = Project::default_landscape("Long Video");

    save_project_atomic(&path, &project).expect("save");
    assert!(path.exists());
    assert!(!path.with_extension("tmp").exists());

    let loaded = load_project(&path).expect("load");
    assert_eq!(loaded.meta.width, 1920);
    assert_eq!(loaded.meta.height, 1080);

    let future_json = r#"{"schema_version": 99, "meta": {"title": "Future", "aspect": "9:16", "width": 1080, "height": 1920, "fps": 30}, "settings": {"basemap_id": "esri_world_imagery", "cache_limit_mb": 2048, "draft_preview": true}, "scenes": [], "audio_tracks": []}"#;
    fs::write(&path, future_json).expect("write future");
    let err = load_project(&path).expect_err("should reject schema 99");
    assert!(matches!(err, StorageError::UnsupportedSchema(99)));
}

#[test]
fn autosave_recovery_detects_newer_backup_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("scene.terracraft.json");
    let p = Project::default_portrait("Saved");
    save_project_atomic(&path, &p).expect("save");

    assert!(detect_newer_autosave(&path).is_none());

    std::thread::sleep(Duration::from_millis(50));
    let mut unsaved = p.clone();
    unsaved.meta.title = "Recovered".into();
    let backup = write_autosave(&path, &unsaved).expect("autosave");
    assert_eq!(backup, autosave_path_for(&path));

    // Ensure mtime is strictly newer even on coarse filesystems
    let future = SystemTime::now() + Duration::from_secs(5);
    let _ = fs::File::options()
        .write(true)
        .open(&backup)
        .and_then(|f| f.set_modified(future));

    let found = detect_newer_autosave(&path).expect("should detect autosave");
    assert_eq!(found, backup);
}

#[test]
fn legacy_project_json_without_background_fields_deserializes_with_defaults() {
    let legacy_json = r#"{
        "schema_version": 1,
        "meta": { "title": "Legacy", "aspect": "9:16", "width": 1080, "height": 1920, "fps": 30 },
        "settings": { "basemap_id": "esri_world_imagery", "cache_limit_mb": 2048, "draft_preview": false },
        "scenes": [
            {
                "id": "s1",
                "name": "Scene 1",
                "duration_s": 8.0,
                "camera_keyframes": [],
                "layers": []
            }
        ],
        "audio_tracks": []
    }"#;

    let project: Project = serde_json::from_str(legacy_json).expect("legacy project should load");
    assert_eq!(project.settings.default_background, MapBackground::default());
    assert_eq!(project.settings.default_background.mode, BackgroundMode::Solid);
    assert_eq!(project.settings.default_background.color_top, [20, 42, 68, 255]);
    assert_eq!(project.settings.default_background.color_bottom, [9, 16, 28, 255]);
    assert_eq!(project.settings.default_background.image_path, None);
    assert!((project.settings.default_background.edge_fade - 0.035).abs() < 1e-6);
    assert_eq!(project.scenes[0].background, None);
}

#[test]
fn scene_effective_background_inherits_default_and_respects_override() {
    let mut project = Project::default_portrait("BG Test");
    project.settings.default_background = MapBackground {
        mode: BackgroundMode::Gradient,
        color_top: [10, 20, 30, 255],
        color_bottom: [2, 4, 8, 255],
        image_path: None,
        edge_fade: 0.05,
    };

    assert_eq!(project.scenes[0].background, None);
    assert_eq!(
        project.scenes[0].effective_background(&project.settings),
        &project.settings.default_background
    );

    let new_scene = Scene::default_indonesia("Scene 2");
    assert_eq!(new_scene.background, None);
    assert_eq!(
        new_scene.effective_background(&project.settings),
        &project.settings.default_background
    );

    let custom = MapBackground {
        mode: BackgroundMode::Solid,
        color_top: [200, 100, 50, 255],
        color_bottom: [10, 10, 10, 255],
        image_path: None,
        edge_fade: 0.0,
    };
    project.scenes[0].background = Some(custom.clone());
    assert_eq!(
        project.scenes[0].effective_background(&project.settings),
        &custom
    );
}

#[test]
fn legacy_project_without_map_style_deserializes_to_identity_default() {
    let legacy_json = r#"{
        "schema_version": 1,
        "meta": {
            "title": "Legacy Style Test",
            "aspect": "9:16",
            "width": 1080,
            "height": 1920,
            "fps": 30
        },
        "settings": {
            "basemap_id": "esri_world_imagery",
            "cache_limit_mb": 2048,
            "draft_preview": false
        },
        "scenes": []
    }"#;

    let project: Project = serde_json::from_str(legacy_json).expect("legacy project deserializes");
    assert_eq!(project.settings.map_style, tc_core::project::MapStyle::default());
    assert!(project.settings.map_style.is_identity());
    assert!((project.settings.map_style.brightness - 0.0).abs() < 1e-6);
    assert!((project.settings.map_style.contrast - 1.0).abs() < 1e-6);
    assert!((project.settings.map_style.saturation - 1.0).abs() < 1e-6);
    assert!((project.settings.map_style.sepia - 0.0).abs() < 1e-6);
    assert_eq!(project.settings.map_style.tint_color, [229, 160, 77, 255]);
    assert!((project.settings.map_style.tint_strength - 0.0).abs() < 1e-6);
    assert!((project.settings.map_style.paper_grain - 0.0).abs() < 1e-6);
}

#[test]
fn legacy_polygon_style_without_island_filter_fields_deserializes_with_defaults() {
    let legacy_layer_json = r#"{
        "type": "polygon",
        "rings": [[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]],
        "style": {
            "fill": [255, 118, 128, 72],
            "stroke": [255, 118, 128, 255],
            "stroke_width": 4.0,
            "glow": 10.0,
            "dim_outside": 0.25
        }
    }"#;

    let kind: LayerKind = serde_json::from_str(legacy_layer_json).expect("legacy polygon loads");
    match kind {
        LayerKind::Polygon { rings, style, .. } => {
            assert_eq!(rings.len(), 1);
            assert!(!style.mainland_only);
            assert_eq!(style.min_island_ratio, 0.0);
            assert_eq!(style.dim_outside, 0.25);
        }
        other => panic!("expected Polygon, got {other:?}"),
    }

    let defaults = PolygonStyle::default();
    assert!(!defaults.mainland_only);
    assert_eq!(defaults.min_island_ratio, 0.0);
}

#[test]
fn sample_bezier_path_straight_curved_and_closed_ring() {
    // Straight open segment emits exact endpoints without extra subdivisions.
    let straight = vec![BezierNode::sharp([0.0, 0.0]), BezierNode::sharp([10.0, 0.0])];
    let sampled_straight = sample_bezier_path(&straight, false, 20);
    assert_eq!(sampled_straight, vec![[0.0, 0.0], [10.0, 0.0]]);

    // Curved open segment emits 21 points and midpoint bows upward toward handles.
    let curved = vec![
        BezierNode {
            pos: [0.0, 0.0],
            handle_in: [0.0, 0.0],
            handle_out: [0.0, 4.0],
        },
        BezierNode {
            pos: [10.0, 0.0],
            handle_in: [0.0, 4.0],
            handle_out: [0.0, 0.0],
        },
    ];
    let sampled_curved = sample_bezier_path(&curved, false, 20);
    assert_eq!(sampled_curved.len(), 21);
    assert_eq!(sampled_curved[0], [0.0, 0.0]);
    assert_eq!(sampled_curved[20], [10.0, 0.0]);
    let mid = sampled_curved[10];
    assert!((mid[0] - 5.0).abs() < 1e-6);
    assert!((mid[1] - 3.0).abs() < 1e-6);

    // Closed polygon ring closes cleanly (first == last).
    let tri = vec![
        BezierNode::sharp([0.0, 0.0]),
        BezierNode::sharp([10.0, 0.0]),
        BezierNode::sharp([5.0, 8.0]),
    ];
    let sampled_tri = sample_bezier_path(&tri, true, 20);
    assert_eq!(sampled_tri.len(), 4);
    assert_eq!(sampled_tri.first(), sampled_tri.last());
    assert_eq!(sampled_tri[0], [0.0, 0.0]);

    // Closed curved ring still enforces exact closure.
    let curved_tri = vec![
        BezierNode {
            pos: [0.0, 0.0],
            handle_in: [-1.0, 0.0],
            handle_out: [2.0, 3.0],
        },
        BezierNode::sharp([10.0, 0.0]),
        BezierNode::sharp([5.0, 8.0]),
    ];
    let sampled_ctri = sample_bezier_path(&curved_tri, true, 20);
    // start (1) + seg0 curved (20) + seg1 straight (1) + seg2 curved (20) = 42
    assert_eq!(sampled_ctri.len(), 42);
    assert_eq!(sampled_ctri.first(), sampled_ctri.last());
}

#[test]
fn legacy_polygon_and_route_without_bezier_nodes_deserialize_cleanly() {
    let legacy_poly = r#"{
        "type": "polygon",
        "rings": [[[0.0, 0.0], [5.0, 0.0], [5.0, 5.0], [0.0, 0.0]]],
        "style": {
            "fill": [255, 118, 128, 72],
            "stroke": [255, 118, 128, 255],
            "stroke_width": 4.0
        }
    }"#;
    let poly: LayerKind = serde_json::from_str(legacy_poly).expect("legacy polygon loads");
    match poly {
        LayerKind::Polygon { bezier_nodes, rings, .. } => {
            assert!(bezier_nodes.is_empty());
            assert_eq!(rings[0].len(), 4);
        }
        other => panic!("expected Polygon, got {other:?}"),
    }

    let legacy_route = r#"{
        "type": "route",
        "points": [[106.8, -6.2], [112.7, -7.2]],
        "style": {
            "color": [255, 218, 92, 255],
            "width": 5.0
        }
    }"#;
    let route: LayerKind = serde_json::from_str(legacy_route).expect("legacy route loads");
    match route {
        LayerKind::Route { bezier_nodes, points, .. } => {
            assert!(bezier_nodes.is_empty());
            assert_eq!(points.len(), 2);
        }
        other => panic!("expected Route, got {other:?}"),
    }

    // BezierNode with omitted handles defaults to [0.0, 0.0].
    let node: BezierNode = serde_json::from_str(r#"{"pos": [1.0, 2.0]}"#).expect("node loads");
    assert_eq!(node.handle_in, [0.0, 0.0]);
    assert_eq!(node.handle_out, [0.0, 0.0]);
}

#[test]
fn legacy_scene_and_layer_without_groups_or_parenting_deserialize_cleanly() {
    let legacy_json = r#"{
        "schema_version": 1,
        "meta": { "title": "Legacy Layers", "aspect": "9:16", "width": 1080, "height": 1920, "fps": 30 },
        "settings": { "basemap_id": "esri_world_imagery", "cache_limit_mb": 2048, "draft_preview": false },
        "scenes": [
            {
                "id": "s1",
                "name": "Scene 1",
                "duration_s": 10.0,
                "camera_keyframes": [],
                "layers": [
                    {
                        "id": "l1",
                        "name": "Legacy Pin",
                        "visible": true,
                        "in_s": 0.0,
                        "out_s": 10.0,
                        "kind": {
                            "type": "pin",
                            "label": "Jakarta",
                            "anchor": { "lon": 106.8, "lat": -6.2 },
                            "color": [255, 0, 0, 255],
                            "radius_px": 10.0
                        }
                    }
                ]
            }
        ],
        "audio_tracks": []
    }"#;

    let project: Project = serde_json::from_str(legacy_json).expect("legacy project loads");
    let scene = &project.scenes[0];
    assert!(scene.groups.is_empty());
    assert_eq!(scene.layers.len(), 1);
    assert_eq!(scene.layers[0].group_id, None);
    assert_eq!(scene.layers[0].parent_id, None);
    assert!(scene.is_layer_effectively_visible(&scene.layers[0]));
    assert!(!scene.is_layer_effectively_locked(&scene.layers[0]));
}

#[test]
fn scene_effective_visibility_and_lock_respect_group_overrides() {
    let mut scene = Scene::default_indonesia("Groups");
    let group = LayerGroup::new("Group 1");
    let gid = group.id.clone();

    let mut layer = Layer::new(
        "Label",
        10.0,
        LayerKind::Text {
            text: "Hello".into(),
            anchor: Anchor {
                lon: 110.0,
                lat: -7.0,
                height: 0.0,
                orientation: OrientationMode::Billboard,
                ref_zoom: None,
                scale_with_zoom: false,
                show_shadow: false,
                show_stem: false,
            },
            style: TextStyle::default(),
            path_points: Vec::new(),
        },
    );
    layer.group_id = Some(gid.clone());
    scene.groups.push(group);
    scene.layers.push(layer);

    assert!(scene.is_layer_effectively_visible(&scene.layers[0]));
    assert!(!scene.is_layer_effectively_locked(&scene.layers[0]));

    // Group hidden overrides visible layer
    scene.groups[0].visible = false;
    assert!(!scene.is_layer_effectively_visible(&scene.layers[0]));

    // Group visible but layer hidden stays hidden
    scene.groups[0].visible = true;
    scene.layers[0].visible = false;
    assert!(!scene.is_layer_effectively_visible(&scene.layers[0]));

    // Group locked overrides unlocked layer
    scene.layers[0].visible = true;
    scene.groups[0].locked = true;
    assert!(scene.is_layer_effectively_locked(&scene.layers[0]));

    // Missing/stale group_id falls back to layer's own flags
    scene.layers[0].group_id = Some("nonexistent".into());
    assert!(scene.is_layer_effectively_visible(&scene.layers[0]));
    assert!(!scene.is_layer_effectively_locked(&scene.layers[0]));
}

#[test]
fn would_create_parent_cycle_catches_self_and_indirect_cycles() {
    let make_pin = |name: &str| {
        Layer::new(
            name,
            10.0,
            LayerKind::Pin {
                label: name.into(),
                anchor: Anchor {
                    lon: 100.0,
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
        )
    };

    let mut scene = Scene::default_indonesia("Cycles");
    let a = make_pin("A");
    let mut b = make_pin("B");
    let mut c = make_pin("C");
    let d = make_pin("D");
    b.parent_id = Some(a.id.clone());
    c.parent_id = Some(b.id.clone());

    let (aid, bid, cid, did) = (a.id.clone(), b.id.clone(), c.id.clone(), d.id.clone());
    scene.layers.extend([a, b, c, d]);

    // Self-parenting rejected
    assert!(scene.would_create_parent_cycle(&aid, &aid));
    // Direct cycle A -> B -> A rejected
    assert!(scene.would_create_parent_cycle(&aid, &bid));
    // Indirect cycle A -> C -> B -> A rejected
    assert!(scene.would_create_parent_cycle(&aid, &cid));
    // Valid parenting (D -> C, B -> D, A -> D) allowed
    assert!(!scene.would_create_parent_cycle(&did, &cid));
    assert!(!scene.would_create_parent_cycle(&bid, &did));
    assert!(!scene.would_create_parent_cycle(&aid, &did));
}

#[test]
fn legacy_layer_and_anchor_without_3d_01_fields_deserialize_to_defaults() {
    let json = r#"{
        "id": "legacy-pin",
        "name": "Old Pin",
        "visible": true,
        "in_s": 0.0,
        "out_s": 5.0,
        "kind": {
            "type": "pin",
            "label": "Jakarta",
            "anchor": {
                "lon": 106.8,
                "lat": -6.2,
                "height": 0.0,
                "orientation": "billboard"
            },
            "color": [255, 100, 100, 255],
            "radius_px": 10.0
        }
    }"#;
    let layer: Layer = serde_json::from_str(json).expect("legacy layer deserialize");
    assert_eq!(layer.fade_in_s, 0.0);
    assert_eq!(layer.fade_out_s, 0.0);
    assert_eq!(layer.pop_in_s, 0.0);
    let anchor = layer.anchor().expect("pin anchor");
    assert!(!anchor.show_shadow);
    assert!(!anchor.show_stem);
}

#[test]
fn orientation_mode_standing_3d_serde_round_trip() {
    let mode = OrientationMode::Standing3D;
    let json = serde_json::to_string(&mode).expect("serialize Standing3D");
    assert_eq!(json, "\"standing_3d\"");
    let decoded: OrientationMode = serde_json::from_str(&json).expect("deserialize standing_3d");
    assert_eq!(decoded, OrientationMode::Standing3D);
}

#[test]
fn legacy_scene_without_camera_follow_layer_id_deserializes_to_none() {
    let legacy_json = r#"{
        "schema_version": 1,
        "meta": { "title": "Legacy Follow", "aspect": "9:16", "width": 1080, "height": 1920, "fps": 30 },
        "settings": { "basemap_id": "esri_world_imagery", "cache_limit_mb": 2048, "draft_preview": false },
        "scenes": [
            {
                "id": "s1",
                "name": "Scene 1",
                "duration_s": 10.0,
                "camera_keyframes": [],
                "layers": []
            }
        ],
        "audio_tracks": []
    }"#;
    let project: Project = serde_json::from_str(legacy_json).expect("legacy project loads");
    assert_eq!(project.scenes[0].camera_follow_layer_id, None);
}

#[test]
fn callout_layer_serde_roundtrip_defaults_and_anchor_accessors() {
    let anchor = Anchor {
        lon: 112.75,
        lat: -7.25,
        height: 15.0,
        orientation: OrientationMode::Billboard,
        ref_zoom: Some(6.0),
        scale_with_zoom: false,
        show_shadow: false,
        show_stem: false,
    };

    let mut layer = Layer::new(
        "Majapahit",
        8.0,
        LayerKind::Callout {
            title: "Majapahit".into(),
            subtitle: "1293 - 1527".into(),
            anchor,
            style: CalloutStyle {
                preset: CalloutPreset::Counter,
                counter_start: 1492.0,
                counter_end: 1815.0,
                counter_decimals: 1,
                counter_prefix: "$".into(),
                counter_suffix: "M".into(),
                ..CalloutStyle::default()
            },
        },
    );
    assert_eq!(layer.anchor(), Some(&anchor));
    if let Some(a) = layer.anchor_mut() {
        a.height = 42.0;
    }
    assert_eq!(layer.anchor().unwrap().height, 42.0);

    let json = serde_json::to_string_pretty(&layer).expect("serialize callout");
    let decoded: Layer = serde_json::from_str(&json).expect("deserialize callout");
    assert_eq!(decoded, layer);

    // Minimal Callout JSON omitting defaulted subtitle and style
    let minimal = r#"{
        "type": "callout",
        "title": "Trade Route",
        "anchor": {
            "lon": 100.0,
            "lat": 2.0,
            "height": 0.0,
            "orientation": "billboard"
        }
    }"#;
    let decoded_min: LayerKind = serde_json::from_str(minimal).expect("minimal callout loads");
    match decoded_min {
        LayerKind::Callout {
            title,
            subtitle,
            style,
            ..
        } => {
            assert_eq!(title, "Trade Route");
            assert_eq!(subtitle, "");
            assert_eq!(style, CalloutStyle::default());
        }
        other => panic!("expected Callout, got {other:?}"),
    }

    // Legacy JSON without any Callout layers continues to load cleanly
    let legacy = r#"{
        "schema_version": 1,
        "meta": { "title": "Pre-Callout", "aspect": "16:9", "width": 1920, "height": 1080, "fps": 30 },
        "settings": { "basemap_id": "carto_dark", "cache_limit_mb": 1024, "draft_preview": false },
        "scenes": [{
            "id": "s1",
            "name": "Scene 1",
            "duration_s": 5.0,
            "camera_keyframes": [],
            "layers": [{
                "id": "l1",
                "name": "Old Label",
                "visible": true,
                "in_s": 0.0,
                "out_s": 5.0,
                "kind": {
                    "type": "text",
                    "text": "Java",
                    "anchor": { "lon": 110.0, "lat": -7.5, "height": 0.0, "orientation": "flat_on_map" },
                    "style": { "color": [255,255,255,255], "font_size": 32.0, "stroke_color": [0,0,0,220], "stroke_width": 3.0 }
                }
            }]
        }],
        "audio_tracks": []
    }"#;
    let proj: Project = serde_json::from_str(legacy).expect("legacy project without callout loads");
    assert_eq!(proj.scenes[0].layers.len(), 1);
    assert!(matches!(proj.scenes[0].layers[0].kind, LayerKind::Text { .. }));
}
