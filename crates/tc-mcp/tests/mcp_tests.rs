use serde_json::{json, Value};
use tc_mcp::protocol::handle_json_line;
use tc_mcp::tools::McpContext;
use tempfile::tempdir;

fn make_ctx(cache_root: &std::path::Path) -> McpContext {
    McpContext::new(cache_root.join("cache")).expect("McpContext")
}

fn call_rpc(ctx: &McpContext, req: Value) -> Value {
    let raw = handle_json_line(&req.to_string(), ctx).expect("expected JSON-RPC response");
    serde_json::from_str(&raw).expect("valid JSON response")
}

fn call_tool(ctx: &McpContext, id: u64, name: &str, args: Value) -> (bool, Value) {
    let resp = call_rpc(
        ctx,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": args
            }
        }),
    );
    let result = resp.get("result").expect("tool call must have result");
    let is_err = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let text = result["content"][0]["text"]
        .as_str()
        .expect("content[0].text string");
    let parsed = serde_json::from_str::<Value>(text).unwrap_or_else(|_| Value::String(text.into()));
    (is_err, parsed)
}

#[test]
fn initialize_and_tools_list_expose_19_brand_neutral_tools() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());

    let init = call_rpc(
        &ctx,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2024-11-05" }
        }),
    );
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(init["result"]["serverInfo"]["name"], "terracraft-mcp");
    assert!(init["result"]["capabilities"]["tools"].is_object());

    let notif = handle_json_line(
        &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        &ctx,
    );
    assert!(notif.is_none());

    let list = call_rpc(
        &ctx,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }),
    );
    let tools = list["result"]["tools"].as_array().expect("tools array");
    let expected_names = [
        "create_project",
        "get_project_summary",
        "set_project_settings",
        "search_location",
        "add_camera_keyframe",
        "add_border_layer",
        "add_label_layer",
        "add_pin_layer",
        "add_route_layer",
        "add_image_layer",
        "add_audio_track",
        "update_or_remove_layer",
        "add_overlay_layer",
        "add_callout_layer",
        "add_historical_border",
        "manage_subtitles",
        "apply_style_preset",
        "render_frame_png",
        "export_mp4",
    ];
    assert_eq!(tools.len(), expected_names.len());

    let actual_names: Vec<&str> = tools
        .iter()
        .map(|t| t["name"].as_str().expect("tool name"))
        .collect();
    for expected in expected_names {
        assert!(
            actual_names.contains(&expected),
            "missing tool '{expected}' in {actual_names:?}"
        );
    }

    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        assert!(
            !name.to_lowercase().contains("terracraft"),
            "tool name '{name}' must be brand-neutral"
        );
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object", "schema type for {name}");
        assert!(schema["properties"].is_object(), "schema properties for {name}");
        assert!(schema["required"].is_array(), "schema required for {name}");
    }
}

#[test]
fn end_to_end_authoring_summary_and_offline_png_render() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("demo.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();
    let png_path = tmp.path().join("frames").join("frame_01.png");
    let png_str = png_path.to_string_lossy().to_string();

    let (is_err, created) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({
            "path": proj_str,
            "title": "MCP Integration Test",
            "aspect": "9:16",
            "fps": 30,
            "duration_s": 12.0,
            "basemap_id": "carto_dark"
        }),
    );
    assert!(!is_err, "create_project failed: {created}");
    assert_eq!(created["width"], 1080);
    assert_eq!(created["height"], 1920);
    assert!(proj_path.exists());

    let (is_err, settings) = call_tool(
        &ctx,
        2,
        "set_project_settings",
        json!({
            "path": proj_str,
            "duration_s": 15.0,
            "background": {
                "mode": "gradient",
                "color_top": [12, 24, 48, 255],
                "color_bottom": [4, 8, 16, 255],
                "edge_fade": 0.05
            }
        }),
    );
    assert!(!is_err, "set_project_settings failed: {settings}");
    assert_eq!(settings["duration_s"], 15.0);

    let (is_err, kf) = call_tool(
        &ctx,
        3,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 2.5,
            "lon": 106.8456,
            "lat": -6.2088,
            "zoom": 7.0,
            "pitch": 20.0,
            "bearing": 12.0,
            "roll": 0.0,
            "ease": "ease_in_out"
        }),
    );
    assert!(!is_err, "add_camera_keyframe failed: {kf}");
    assert_eq!(kf["keyframe_count"], 3);

    // Replace keyframe near 2.5s (within 0.03s) without duplicating
    let (is_err, kf2) = call_tool(
        &ctx,
        4,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 2.51,
            "lon": 107.6191,
            "lat": -6.9175,
            "zoom": 7.5
        }),
    );
    assert!(!is_err, "replace camera keyframe failed: {kf2}");
    assert_eq!(kf2["keyframe_count"], 3);

    let (is_err, label) = call_tool(
        &ctx,
        5,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "Jakarta",
            "lon": 106.8456,
            "lat": -6.2088,
            "in_s": 0.0,
            "out_s": 8.0,
            "font_size": 36.0
        }),
    );
    assert!(!is_err, "add_label_layer failed: {label}");
    let label_id = label["layer_id"].as_str().unwrap().to_string();

    let (is_err, pin) = call_tool(
        &ctx,
        6,
        "add_pin_layer",
        json!({
            "path": proj_str,
            "label": "Bandung",
            "lon": 107.6191,
            "lat": -6.9175,
            "radius_px": 12.0
        }),
    );
    assert!(!is_err, "add_pin_layer failed: {pin}");
    let pin_id = pin["layer_id"].as_str().unwrap().to_string();

    let (is_err, route) = call_tool(
        &ctx,
        7,
        "add_route_layer",
        json!({
            "path": proj_str,
            "name": "JKT-BDG",
            "points": [[106.8456, -6.2088], [107.6191, -6.9175]],
            "dashed": true,
            "arrow_head": true,
            "draw_on_s": [1.0, 4.0]
        }),
    );
    assert!(!is_err, "add_route_layer failed: {route}");
    assert_eq!(route["point_count"], 2);

    let (is_err, summary) = call_tool(
        &ctx,
        8,
        "get_project_summary",
        json!({ "path": proj_str }),
    );
    assert!(!is_err, "get_project_summary failed: {summary}");
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 3);
    assert!(layers[2].get("points").is_none(), "summary should omit raw route coordinates");
    assert_eq!(layers[2]["point_count"], 2);

    let (is_err, updated) = call_tool(
        &ctx,
        9,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": label_id,
            "name": "Jakarta Label",
            "visible": true,
            "in_s": 0.5,
            "out_s": 10.0
        }),
    );
    assert!(!is_err, "update layer failed: {updated}");
    assert_eq!(updated["name"], "Jakarta Label");
    assert_eq!(updated["removed"], false);

    let (is_err, removed) = call_tool(
        &ctx,
        10,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": pin_id,
            "remove": true
        }),
    );
    assert!(!is_err, "remove layer failed: {removed}");
    assert_eq!(removed["removed"], true);

    let (is_err, render) = call_tool(
        &ctx,
        11,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 2.5,
            "output_png": png_str,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    assert_eq!(render["width"], 540);
    assert_eq!(render["height"], 960);

    let png_bytes = std::fs::read(&png_path).expect("rendered PNG must exist");
    assert!(png_bytes.len() > 200, "PNG should be non-empty");
    assert!(
        png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "file must have valid PNG magic header"
    );
}

#[test]
fn invalid_inputs_return_structured_tool_errors() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let missing = tmp.path().join("does_not_exist.terracraft.json");

    let (is_err, err_val) = call_tool(
        &ctx,
        1,
        "get_project_summary",
        json!({ "path": missing.to_string_lossy() }),
    );
    assert!(is_err, "missing file should set isError=true: {err_val}");

    let proj_path = tmp.path().join("valid.terracraft.json");
    let (is_err, _) = call_tool(
        &ctx,
        2,
        "create_project",
        json!({ "path": proj_path.to_string_lossy() }),
    );
    assert!(!is_err);

    let (is_err, err_val) = call_tool(
        &ctx,
        3,
        "update_or_remove_layer",
        json!({
            "path": proj_path.to_string_lossy(),
            "layer_id": "nonexistent-layer-id",
            "remove": true
        }),
    );
    assert!(is_err, "unknown layer_id should set isError=true: {err_val}");

    let (is_err, err_val) = call_tool(
        &ctx,
        4,
        "add_route_layer",
        json!({
            "path": proj_path.to_string_lossy(),
            "points": [[106.0, -6.0]]
        }),
    );
    assert!(is_err, "single-point route should set isError=true: {err_val}");

    let (is_err, _) = call_tool(&ctx, 5, "unknown_tool_name", json!({}));
    assert!(is_err);

    let parse_err: Value =
        serde_json::from_str(&handle_json_line("{not json", &ctx).unwrap()).unwrap();
    assert_eq!(parse_err["error"]["code"], -32700);
}

#[test]
fn border_layer_and_update_persist_island_filter_without_mutating_rings() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("islands.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    // Seed offline boundary cache so add_border_layer never touches the network.
    let cache_dir = tmp.path().join("cache").join("geo").join("boundary_ne");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let rings = vec![
        vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]],
        vec![[20.0, 0.0], [23.0, 0.0], [23.0, 3.0], [20.0, 3.0], [20.0, 0.0]],
        vec![[30.0, 0.0], [30.5, 0.0], [30.5, 1.0], [30.0, 1.0], [30.0, 0.0]],
    ];
    let feature = json!({
        "name": "Test Archipelago",
        "geometry": { "Polygon": rings }
    });
    std::fs::write(
        cache_dir.join("test_archipelago.json"),
        serde_json::to_vec(&feature).unwrap(),
    )
    .unwrap();

    // Verify tool schemas expose both fields.
    let list = call_rpc(
        &ctx,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    for tool_name in ["add_border_layer", "update_or_remove_layer"] {
        let tool = tools.iter().find(|t| t["name"] == tool_name).unwrap();
        let props = &tool["inputSchema"]["properties"];
        assert!(props.get("mainland_only").is_some(), "{tool_name} missing mainland_only");
        assert!(props.get("min_island_ratio").is_some(), "{tool_name} missing min_island_ratio");
    }

    let (is_err, _) = call_tool(&ctx, 2, "create_project", json!({ "path": proj_str }));
    assert!(!is_err);

    // Add border with mainland_only=true and out-of-range ratio (must clamp to 1.0).
    let (is_err, added) = call_tool(
        &ctx,
        3,
        "add_border_layer",
        json!({
            "path": proj_str,
            "query": "test_archipelago",
            "mainland_only": true,
            "min_island_ratio": 1.4
        }),
    );
    assert!(!is_err, "add_border_layer failed: {added}");
    let layer_id = added["layer_id"].as_str().unwrap().to_string();
    assert_eq!(added["ring_count"], 3);
    assert_eq!(added["mainland_only"], true);
    assert_eq!(added["min_island_ratio"], 1.0);

    let saved = tc_core::storage::load_project(&proj_path).unwrap();
    match &saved.scenes[0].layers[0].kind {
        tc_core::project::LayerKind::Polygon { rings: r, style, .. } => {
            assert_eq!(r.len(), 3, "rings must remain untouched on disk");
            assert!(style.mainland_only);
            assert!((style.min_island_ratio - 1.0).abs() < 1e-6);
        }
        other => panic!("expected Polygon, got {other:?}"),
    }

    // Update polygon layer to Major (false, 0.03) and negative clamp test.
    let (is_err, updated) = call_tool(
        &ctx,
        4,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": layer_id,
            "mainland_only": false,
            "min_island_ratio": 0.03
        }),
    );
    assert!(!is_err, "update_or_remove_layer failed: {updated}");
    assert_eq!(updated["mainland_only"], false);
    assert!((updated["min_island_ratio"].as_f64().unwrap() - 0.03).abs() < 1e-6);

    let reloaded = tc_core::storage::load_project(&proj_path).unwrap();
    match &reloaded.scenes[0].layers[0].kind {
        tc_core::project::LayerKind::Polygon { rings: r, style, .. } => {
            assert_eq!(r.len(), 3, "rings must remain untouched after update");
            assert!(!style.mainland_only);
            assert!((style.min_island_ratio - 0.03).abs() < 1e-6);
        }
        other => panic!("expected Polygon, got {other:?}"),
    }

    let (is_err, summary) = call_tool(&ctx, 5, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    assert_eq!(summary["scenes"][0]["layers"][0]["mainland_only"], false);
    assert!((summary["scenes"][0]["layers"][0]["min_island_ratio"].as_f64().unwrap() - 0.03).abs() < 1e-6);
}

#[test]
fn add_image_layer_persists_path_layer_id_and_defaults_to_follow_path() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("follow_route.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    // Schema must expose path_layer_id on add_image_layer only (not add_label_layer).
    let list = call_rpc(
        &ctx,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    let img_tool = tools.iter().find(|t| t["name"] == "add_image_layer").unwrap();
    assert!(img_tool["inputSchema"]["properties"].get("path_layer_id").is_some());
    let lbl_tool = tools.iter().find(|t| t["name"] == "add_label_layer").unwrap();
    assert!(lbl_tool["inputSchema"]["properties"].get("path_layer_id").is_none());

    let (is_err, _) = call_tool(&ctx, 2, "create_project", json!({ "path": proj_str }));
    assert!(!is_err);

    let (is_err, route) = call_tool(
        &ctx,
        3,
        "add_route_layer",
        json!({
            "path": proj_str,
            "name": "Ship Route",
            "points": [[106.8, -6.2], [112.7, -7.2]]
        }),
    );
    assert!(!is_err, "add_route_layer failed: {route}");
    let route_id = route["layer_id"].as_str().unwrap().to_string();

    // With path_layer_id and no orientation -> defaults to follow_path.
    let (is_err, img_auto) = call_tool(
        &ctx,
        4,
        "add_image_layer",
        json!({
            "path": proj_str,
            "image_path": "ship.png",
            "lon": 106.8,
            "lat": -6.2,
            "path_layer_id": route_id
        }),
    );
    assert!(!is_err, "add_image_layer (auto follow_path) failed: {img_auto}");
    assert_eq!(img_auto["path_layer_id"], route_id);
    assert_eq!(img_auto["orientation"], "follow_path");

    // With path_layer_id and explicit orientation -> honors explicit orientation.
    let (is_err, img_explicit) = call_tool(
        &ctx,
        5,
        "add_image_layer",
        json!({
            "path": proj_str,
            "image_path": "ship_flat.png",
            "lon": 106.8,
            "lat": -6.2,
            "path_layer_id": route_id,
            "orientation": "flat_on_map"
        }),
    );
    assert!(!is_err, "add_image_layer (explicit) failed: {img_explicit}");
    assert_eq!(img_explicit["path_layer_id"], route_id);
    assert_eq!(img_explicit["orientation"], "flat_on_map");

    // Without path_layer_id -> defaults to billboard and None.
    let (is_err, img_plain) = call_tool(
        &ctx,
        6,
        "add_image_layer",
        json!({
            "path": proj_str,
            "image_path": "marker.png",
            "lon": 106.8,
            "lat": -6.2
        }),
    );
    assert!(!is_err, "add_image_layer (plain) failed: {img_plain}");
    assert!(img_plain["path_layer_id"].is_null());
    assert_eq!(img_plain["orientation"], "billboard");

    // Empty path_layer_id -> rejected.
    let (is_err, _) = call_tool(
        &ctx,
        7,
        "add_image_layer",
        json!({
            "path": proj_str,
            "image_path": "bad.png",
            "lon": 106.8,
            "lat": -6.2,
            "path_layer_id": "   "
        }),
    );
    assert!(is_err, "blank path_layer_id should return error");

    let saved = tc_core::storage::load_project(&proj_path).unwrap();
    match &saved.scenes[0].layers[1].kind {
        tc_core::project::LayerKind::Image {
            anchor,
            path_layer_id,
            ..
        } => {
            assert_eq!(path_layer_id.as_deref(), Some(route_id.as_str()));
            assert_eq!(anchor.orientation, tc_core::project::OrientationMode::FollowPath);
        }
        other => panic!("expected Image layer, got {other:?}"),
    }
    match &saved.scenes[0].layers[2].kind {
        tc_core::project::LayerKind::Image {
            anchor,
            path_layer_id,
            ..
        } => {
            assert_eq!(path_layer_id.as_deref(), Some(route_id.as_str()));
            assert_eq!(anchor.orientation, tc_core::project::OrientationMode::FlatOnMap);
        }
        other => panic!("expected Image layer, got {other:?}"),
    }
    match &saved.scenes[0].layers[3].kind {
        tc_core::project::LayerKind::Image {
            anchor,
            path_layer_id,
            ..
        } => {
            assert_eq!(*path_layer_id, None);
            assert_eq!(anchor.orientation, tc_core::project::OrientationMode::Billboard);
        }
        other => panic!("expected Image layer, got {other:?}"),
    }
}

#[test]
fn phase2_v15_mcp_parity_tools_and_offline_png_render() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("phase2_v15.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();
    let png_path = tmp.path().join("out").join("v15_frame.png");
    let png_str = png_path.to_string_lossy().to_string();

    // Seed offline historical cache for 1492 AD.
    let hist_dir = tmp.path().join("cache").join("historical");
    std::fs::create_dir_all(&hist_dir).unwrap();
    let sample_1492 = json!({
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "properties": { "NAME": "Majapahit" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[110.0, -8.5], [115.0, -8.5], [115.0, -6.0], [110.0, -6.0], [110.0, -8.5]]]
                }
            },
            {
                "type": "Feature",
                "properties": { "NAME": "Ottoman Empire" },
                "geometry": {
                    "type": "Polygon",
                    "coordinates": [[[26.0, 38.0], [36.0, 38.0], [36.0, 42.0], [26.0, 42.0], [26.0, 38.0]]]
                }
            }
        ]
    });
    std::fs::write(
        hist_dir.join("world_1492.geojson"),
        serde_json::to_vec(&sample_1492).unwrap(),
    )
    .unwrap();

    // 1. Create project
    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({
            "path": proj_str,
            "title": "Phase 2 v1.5 MCP Parity",
            "aspect": "16:9",
            "duration_s": 10.0
        }),
    );
    assert!(!is_err);

    // 2. Apply built-in style preset
    let (is_err, preset_res) = call_tool(
        &ctx,
        2,
        "apply_style_preset",
        json!({
            "path": proj_str,
            "preset_name": "History Dark Gold"
        }),
    );
    assert!(!is_err, "apply_style_preset failed: {preset_res}");
    assert_eq!(preset_res["applied"], "History Dark Gold");
    assert!(preset_res["available_presets"].as_array().unwrap().len() >= 3);

    // Unknown preset returns clean isError=true listing available presets.
    let (is_err, bad_preset) = call_tool(
        &ctx,
        3,
        "apply_style_preset",
        json!({
            "path": proj_str,
            "preset_name": "Nonexistent Preset XYZ"
        }),
    );
    assert!(is_err, "unknown preset must set isError=true");
    let bad_msg = bad_preset.as_str().unwrap_or("");
    assert!(
        bad_msg.contains("History Dark Gold") && bad_msg.contains("Vintage Parchment"),
        "error should list available presets, got: {bad_msg}"
    );

    // 3. Extend settings with map_style + post_fx
    let (is_err, settings_res) = call_tool(
        &ctx,
        4,
        "set_project_settings",
        json!({
            "path": proj_str,
            "map_style": {
                "brightness": -0.05,
                "contrast": 1.18,
                "saturation": 0.65,
                "sepia": 0.15,
                "tint_color": [220, 175, 110, 255],
                "tint_strength": 0.1,
                "paper_grain": 0.04
            },
            "post_fx": {
                "vignette": 0.35,
                "film_grain": 0.03,
                "motion_blur_enabled": true,
                "motion_blur_samples": 6,
                "shutter_angle_deg": 180.0,
                "watermark_corner": "bottom_right",
                "watermark_scale": 0.1,
                "watermark_opacity": 0.7
            }
        }),
    );
    assert!(!is_err, "set_project_settings failed: {settings_res}");
    assert_eq!(settings_res["post_fx"]["motion_blur_samples"], 6);
    assert_eq!(settings_res["post_fx"]["watermark_corner"], "bottom_right");

    // 4. Add historical border (matching year substring "1492" and case-insensitive query)
    let (is_err, hist_res) = call_tool(
        &ctx,
        5,
        "add_historical_border",
        json!({
            "path": proj_str,
            "era_id": "1492",
            "query": "majapahit",
            "draw_on_s": [0.5, 3.0],
            "fade_in_s": 0.3,
            "fade_out_s": 0.4
        }),
    );
    assert!(!is_err, "add_historical_border failed: {hist_res}");
    assert_eq!(hist_res["entity_name"], "Majapahit");
    assert_eq!(hist_res["era"], "1492 AD");
    assert_eq!(hist_res["ring_count"], 1);
    assert!(hist_res["bbox"].as_array().unwrap().len() == 4);

    // Unknown historical entity returns clean isError=true with hint
    let (is_err, hist_miss) = call_tool(
        &ctx,
        6,
        "add_historical_border",
        json!({
            "path": proj_str,
            "era_id": "1492",
            "query": "Atlantis"
        }),
    );
    assert!(is_err);
    assert!(hist_miss.as_str().unwrap_or("").contains("Majapahit"));

    // 5. Add 3D Pin + Label + Image + Route with 3D/Fade/Pop/Parenting/Motion Blur
    let (is_err, pin_res) = call_tool(
        &ctx,
        7,
        "add_pin_layer",
        json!({
            "path": proj_str,
            "label": "Trowulan",
            "lon": 112.38,
            "lat": -7.56,
            "height": 40.0,
            "orientation": "standing_3d",
            "show_shadow": true,
            "show_stem": true,
            "fade_in_s": 0.25,
            "fade_out_s": 0.25,
            "pop_in_s": 0.4,
            "motion_blur": true
        }),
    );
    assert!(!is_err, "add_pin_layer failed: {pin_res}");
    let pin_id = pin_res["layer_id"].as_str().unwrap().to_string();

    let (is_err, _lbl_res) = call_tool(
        &ctx,
        8,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "Capital",
            "lon": 112.4,
            "lat": -7.5,
            "orientation": "standing_3d",
            "show_shadow": true,
            "parent_id": pin_id,
            "motion_blur": true
        }),
    );
    assert!(!is_err, "add_label_layer failed: {_lbl_res}");

    let (is_err, _route_res) = call_tool(
        &ctx,
        9,
        "add_route_layer",
        json!({
            "path": proj_str,
            "name": "Spice Route",
            "points": [[112.38, -7.56], [115.0, -8.5]],
            "fade_in_s": 0.2,
            "fade_out_s": 0.3,
            "motion_blur": true
        }),
    );
    assert!(!is_err, "add_route_layer failed: {_route_res}");

    // 6. Add Callout (Counter preset) parented to pin
    let (is_err, callout_res) = call_tool(
        &ctx,
        10,
        "add_callout_layer",
        json!({
            "path": proj_str,
            "title": "Population",
            "subtitle": "Estimated peak",
            "lon": 112.38,
            "lat": -7.56,
            "preset": "counter",
            "offset_px": [100.0, -80.0],
            "font_size": 26.0,
            "bg_color": [18, 22, 30, 230],
            "accent_color": [229, 160, 77, 255],
            "text_color": [250, 246, 238, 255],
            "counter_start": 100.0,
            "counter_end": 500.0,
            "counter_decimals": 1,
            "counter_prefix": "~",
            "counter_suffix": "k",
            "in_s": 0.0,
            "out_s": 8.0,
            "fade_in_s": 0.2,
            "fade_out_s": 0.3,
            "pop_in_s": 0.35,
            "parent_id": pin_id
        }),
    );
    assert!(!is_err, "add_callout_layer failed: {callout_res}");
    assert_eq!(callout_res["preset"], "counter");
    let callout_id = callout_res["layer_id"].as_str().unwrap().to_string();

    // Update camera_follow_layer_id to pin
    let (is_err, follow_res) = call_tool(
        &ctx,
        11,
        "set_project_settings",
        json!({
            "path": proj_str,
            "camera_follow_layer_id": pin_id
        }),
    );
    assert!(!is_err, "set camera_follow_layer_id failed: {follow_res}");
    assert_eq!(follow_res["camera_follow_layer_id"], pin_id);

    // Reject cyclic parenting on pin -> callout (callout already has parent_id = pin)
    let (is_err, _) = call_tool(
        &ctx,
        12,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": pin_id,
            "parent_id": callout_id
        }),
    );
    assert!(is_err, "cyclic parenting must return isError=true");

    // Update callout shadow/fade/pop/motion_blur cleanly
    let (is_err, upd_res) = call_tool(
        &ctx,
        13,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": callout_id,
            "show_shadow": true,
            "show_stem": true,
            "fade_in_s": 0.4,
            "fade_out_s": 0.5,
            "pop_in_s": 0.3,
            "motion_blur": true
        }),
    );
    assert!(!is_err, "update_or_remove_layer failed: {upd_res}");
    assert_eq!(upd_res["motion_blur"], true);

    // 7. Manage subtitles (add_cue + set_style)
    let (is_err, cue_res) = call_tool(
        &ctx,
        14,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "add_cue",
            "start_s": 0.5,
            "end_s": 4.5,
            "text": "Majapahit reached its golden age."
        }),
    );
    assert!(!is_err, "manage_subtitles add_cue failed: {cue_res}");
    assert_eq!(cue_res["subtitle_count"], 1);

    let (is_err, style_res) = call_tool(
        &ctx,
        15,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "set_style",
            "style": {
                "enabled": true,
                "font_size": 30.0,
                "bottom_margin_pct": 0.12,
                "bg_pill": true
            }
        }),
    );
    assert!(!is_err, "manage_subtitles set_style failed: {style_res}");
    assert_eq!(style_res["subtitle_style"]["font_size"], 30.0);

    // 8. Summary exposes Phase 2 v1.5 fields
    let (is_err, summary) = call_tool(
        &ctx,
        16,
        "get_project_summary",
        json!({ "path": proj_str }),
    );
    assert!(!is_err, "get_project_summary failed: {summary}");
    assert_eq!(summary["subtitle_count"], 1);
    assert_eq!(summary["camera_follow_layer_id"], pin_id);
    assert!(summary["map_style"].is_object());
    assert!(summary["post_fx"].is_object());
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    let callout_sum = layers.iter().find(|l| l["type"] == "callout").expect("callout summary");
    assert_eq!(callout_sum["preset"], "counter");
    assert_eq!(callout_sum["title"], "Population");
    assert_eq!(callout_sum["parent_id"], pin_id);
    assert_eq!(callout_sum["show_shadow"], true);

    // 9. Offline render_frame_png produces valid non-empty PNG
    let (is_err, render) = call_tool(
        &ctx,
        17,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 2.0,
            "output_png": png_str,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("rendered PNG must exist");
    assert!(png_bytes.len() > 200, "PNG should be non-empty");
    assert!(
        png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "file must have valid PNG magic header"
    );

    // 10. Verify import_srt and clear actions on manage_subtitles
    let srt_path = tmp.path().join("sample.srt");
    std::fs::write(
        &srt_path,
        "1\n00:00:01,000 --> 00:00:03,000\nFirst line\n\n2\n00:00:04,000 --> 00:00:06,000\nSecond line\n",
    )
    .unwrap();
    let (is_err, srt_res) = call_tool(
        &ctx,
        18,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "import_srt",
            "srt_path": srt_path.to_string_lossy()
        }),
    );
    assert!(!is_err, "import_srt failed: {srt_res}");
    assert_eq!(srt_res["imported_count"], 2);
    assert_eq!(srt_res["subtitle_count"], 2);

    let (is_err, clr_res) = call_tool(
        &ctx,
        19,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "clear"
        }),
    );
    assert!(!is_err, "clear failed: {clr_res}");
    assert_eq!(clr_res["subtitle_count"], 0);
}

#[test]
fn set_project_settings_supports_globe_projection_atmosphere_and_renders_png() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("globe.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(&ctx, 1, "create_project", json!({ "path": proj_str }));
    assert!(!is_err);

    // Hex color + globe mode
    let (is_err, res) = call_tool(
        &ctx,
        2,
        "set_project_settings",
        json!({
            "path": proj_str,
            "projection": "globe",
            "globe_atmosphere": {
                "enabled": true,
                "color": "#5fa5ff",
                "intensity": 0.75
            }
        }),
    );
    assert!(!is_err, "set_project_settings failed: {res}");
    assert_eq!(res["projection"], "globe");
    assert_eq!(res["globe_atmosphere"]["color"], json!([95, 165, 255, 255]));
    assert!((res["globe_atmosphere"]["intensity"].as_f64().unwrap() - 0.75).abs() < 1e-6);

    // Reflected in get_project_summary
    let (is_err, summary) = call_tool(&ctx, 3, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    assert_eq!(summary["projection"], "globe");
    assert_eq!(summary["globe_atmosphere"]["enabled"], true);
    assert_eq!(summary["settings"]["projection"], "globe");

    // Set camera to whole-globe zoom and render offline PNG cleanly
    let (is_err, _) = call_tool(
        &ctx,
        4,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 0.0,
            "lon": 114.5,
            "lat": -2.0,
            "zoom": 1.5
        }),
    );
    assert!(!is_err);

    let png_path = tmp.path().join("globe_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        5,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 0.0,
            "output_png": png_path.to_string_lossy(),
            "width": 160,
            "height": 160,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "globe render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("globe PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn add_camera_keyframe_per_keyframe_projection_roundtrips_and_renders_crossfade() {
    let tmp = tempfile::tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("glb02_proj.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "title": "GLB-02 MCP", "aspect": "9:16" }),
    );
    assert!(!is_err);

    // KF at 0.0 inherits mercator, KF at 2.0 switches to globe with 0.4s blend
    let (is_err, _) = call_tool(
        &ctx,
        2,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 0.0,
            "lon": 114.5,
            "lat": -2.0,
            "zoom": 1.5,
            "projection": "inherit"
        }),
    );
    assert!(!is_err);

    let (is_err, kf_res) = call_tool(
        &ctx,
        3,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 2.0,
            "lon": 114.5,
            "lat": -2.0,
            "zoom": 1.5,
            "projection": "globe",
            "projection_blend_s": 0.4
        }),
    );
    assert!(!is_err, "add_camera_keyframe failed: {kf_res}");
    assert_eq!(kf_res["projection"], "globe");
    assert_eq!(kf_res["projection_blend_s"], 0.4);

    // Invalid projection returns structured error
    let (is_err, _) = call_tool(
        &ctx,
        4,
        "add_camera_keyframe",
        json!({
            "path": proj_str,
            "t": 4.0,
            "lon": 114.5,
            "lat": -2.0,
            "zoom": 1.5,
            "projection": "bogus"
        }),
    );
    assert!(is_err);

    // Summary surfaces overridden projection on KF at t=2.0
    let (is_err, summary) = call_tool(&ctx, 5, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err);
    let kfs = summary["scenes"][0]["camera_keyframes"].as_array().unwrap();
    let kf_at_0 = kfs.iter().find(|k| (k["t"].as_f64().unwrap() - 0.0).abs() < 1e-6).unwrap();
    let kf_at_2 = kfs.iter().find(|k| (k["t"].as_f64().unwrap() - 2.0).abs() < 1e-6).unwrap();
    assert!(kf_at_0.get("projection").is_none(), "inherited KF should omit projection");
    assert_eq!(kf_at_2["projection"], "globe");
    assert!((kf_at_2["projection_blend_s"].as_f64().unwrap() - 0.4).abs() < 1e-6);

    // Render mid-transition frame at t = 1.8 (midpoint of [1.6, 2.0])
    let png_path = tmp.path().join("crossfade_mid.png");
    let (is_err, render) = call_tool(
        &ctx,
        6,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 1.8,
            "output_png": png_path.to_string_lossy(),
            "width": 160,
            "height": 160,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "mid-transition render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("crossfade PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn set_project_settings_supports_terrain_summary_and_renders_png() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("trn01_proj.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "title": "TRN-01 MCP", "aspect": "16:9" }),
    );
    assert!(!is_err);

    let (is_err, res) = call_tool(
        &ctx,
        2,
        "set_project_settings",
        json!({
            "path": proj_str,
            "terrain": {
                "enabled": true,
                "relief_3d": true,
                "exaggeration": 2.5,
                "hillshade_strength": 0.7,
                "sun_azimuth_deg": 300.0,
                "sun_altitude_deg": 40.0
            }
        }),
    );
    assert!(!is_err, "set_project_settings terrain failed: {res}");

    let (is_err, summary) = call_tool(&ctx, 3, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    assert_eq!(summary["terrain"]["enabled"], true);
    assert_eq!(summary["terrain"]["relief_3d"], true);
    assert!((summary["terrain"]["exaggeration"].as_f64().unwrap() - 2.5).abs() < 1e-5);
    assert!((summary["terrain"]["hillshade_strength"].as_f64().unwrap() - 0.7).abs() < 1e-5);
    assert!((summary["terrain"]["sun_azimuth_deg"].as_f64().unwrap() - 300.0).abs() < 1e-5);
    assert!((summary["terrain"]["sun_altitude_deg"].as_f64().unwrap() - 40.0).abs() < 1e-5);
    assert_eq!(summary["settings"]["terrain"]["enabled"], true);

    let png_path = tmp.path().join("terrain_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        4,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 0.0,
            "output_png": png_path.to_string_lossy(),
            "width": 160,
            "height": 90,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "terrain render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("terrain PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn font_family_parity_across_label_callout_update_subtitles_and_render_png() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("vis01_proj.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    // Ensure tool count remains 18 and schemas expose font_family where specified.
    let list = call_rpc(
        &ctx,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 19, "must expose 19 MCP tools");

    for tname in ["add_label_layer", "add_callout_layer", "update_or_remove_layer"] {
        let tool = tools.iter().find(|t| t["name"] == tname).unwrap();
        assert!(
            tool["inputSchema"]["properties"].get("font_family").is_some(),
            "{tname} missing font_family"
        );
    }
    let sub_tool = tools.iter().find(|t| t["name"] == "manage_subtitles").unwrap();
    assert!(
        sub_tool["inputSchema"]["properties"]["style"]["properties"]
            .get("font_family")
            .is_some(),
        "manage_subtitles style missing font_family"
    );

    let (is_err, _) = call_tool(
        &ctx,
        2,
        "create_project",
        json!({ "path": proj_str, "title": "VIS-01 MCP", "aspect": "16:9" }),
    );
    assert!(!is_err);

    // Invalid font_family must fail cleanly on all 4 entry points.
    let (is_err, _) = call_tool(
        &ctx,
        3,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "Bad",
            "lon": 114.5,
            "lat": 0.0,
            "font_family": "comic_sans"
        }),
    );
    assert!(is_err, "invalid font_family on add_label_layer must error");

    let (is_err, _) = call_tool(
        &ctx,
        4,
        "add_callout_layer",
        json!({
            "path": proj_str,
            "title": "Bad",
            "lon": 114.5,
            "lat": 0.0,
            "font_family": "papyrus"
        }),
    );
    assert!(is_err, "invalid font_family on add_callout_layer must error");

    let (is_err, _) = call_tool(
        &ctx,
        5,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "set_style",
            "style": { "font_family": "invalid_font" }
        }),
    );
    assert!(is_err, "invalid font_family on manage_subtitles must error");

    // Valid font_family on label, callout, update, and subtitles.
    let (is_err, lbl) = call_tool(
        &ctx,
        6,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "Majapahit",
            "lon": 114.5,
            "lat": 0.0,
            "font_family": "serif"
        }),
    );
    assert!(!is_err, "add_label_layer failed: {lbl}");
    let lbl_id = lbl["layer_id"].as_str().unwrap().to_string();

    let (is_err, cal) = call_tool(
        &ctx,
        7,
        "add_callout_layer",
        json!({
            "path": proj_str,
            "title": "1815",
            "subtitle": "Tambora",
            "lon": 118.0,
            "lat": -8.25,
            "preset": "era_badge",
            "font_family": "condensed"
        }),
    );
    assert!(!is_err, "add_callout_layer failed: {cal}");
    let cal_id = cal["layer_id"].as_str().unwrap().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        8,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": lbl_id,
            "font_family": "invalid"
        }),
    );
    assert!(is_err, "invalid font_family on update_or_remove_layer must error");

    let (is_err, upd) = call_tool(
        &ctx,
        9,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": lbl_id,
            "font_family": "mono"
        }),
    );
    assert!(!is_err, "update_or_remove_layer label failed: {upd}");
    assert_eq!(upd["font_family"], "mono");

    let (is_err, upd_cal) = call_tool(
        &ctx,
        10,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": cal_id,
            "font_family": "serif"
        }),
    );
    assert!(!is_err, "update_or_remove_layer callout failed: {upd_cal}");
    assert_eq!(upd_cal["font_family"], "serif");

    let (is_err, _) = call_tool(
        &ctx,
        11,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "add_cue",
            "start_s": 0.0,
            "end_s": 3.0,
            "text": "1815 TerraCraft"
        }),
    );
    assert!(!is_err);

    let (is_err, sub_res) = call_tool(
        &ctx,
        12,
        "manage_subtitles",
        json!({
            "path": proj_str,
            "action": "set_style",
            "style": { "font_family": "condensed" }
        }),
    );
    assert!(!is_err, "manage_subtitles set_style failed: {sub_res}");
    assert_eq!(sub_res["subtitle_style"]["font_family"], "condensed");

    let (is_err, summary) = call_tool(&ctx, 13, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    assert_eq!(summary["subtitle_style"]["font_family"], "condensed");
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    let lbl_sum = layers.iter().find(|l| l["id"] == lbl_id).unwrap();
    let cal_sum = layers.iter().find(|l| l["id"] == cal_id).unwrap();
    assert_eq!(lbl_sum["font_family"], "mono");
    assert_eq!(cal_sum["font_family"], "serif");

    let png_path = tmp.path().join("vis01_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        14,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 1.0,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("vis01 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn vis02_hatch_and_pulse_mcp_roundtrip_and_render_png() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("vis02.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    // Seed offline boundary cache so add_border_layer never touches the network.
    let cache_dir = tmp.path().join("cache").join("geo").join("boundary_ne");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let feature = json!({
        "name": "Disputed Zone",
        "geometry": {
            "Polygon": [[[110.0, -3.0], [118.0, -3.0], [118.0, 3.0], [110.0, 3.0], [110.0, -3.0]]]
        }
    });
    std::fs::write(
        cache_dir.join("disputed_zone.json"),
        serde_json::to_vec(&feature).unwrap(),
    )
    .unwrap();

    // Verify tool count remains 18 and schemas expose hatch & pulse fields.
    let list = call_rpc(
        &ctx,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    );
    let tools = list["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 19);
    for tool_name in ["add_border_layer", "update_or_remove_layer"] {
        let props = &tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .unwrap()["inputSchema"]["properties"];
        for k in [
            "hatch_enabled",
            "hatch_angle_deg",
            "hatch_spacing_px",
            "hatch_width_px",
            "hatch_color",
        ] {
            assert!(props.get(k).is_some(), "{tool_name} missing {k}");
        }
    }
    for tool_name in ["add_pin_layer", "update_or_remove_layer"] {
        let props = &tools
            .iter()
            .find(|t| t["name"] == tool_name)
            .unwrap()["inputSchema"]["properties"];
        for k in [
            "pulse_enabled",
            "pulse_period_s",
            "pulse_max_radius_px",
            "pulse_rings",
        ] {
            assert!(props.get(k).is_some(), "{tool_name} missing {k}");
        }
    }

    let (is_err, created) = call_tool(
        &ctx,
        2,
        "create_project",
        json!({ "path": proj_str, "title": "VIS-02 Test", "aspect": "16:9", "fps": 30 }),
    );
    assert!(!is_err, "create_project failed: {created}");

    let (is_err, border) = call_tool(
        &ctx,
        3,
        "add_border_layer",
        json!({
            "path": proj_str,
            "query": "disputed_zone",
            "hatch_enabled": true,
            "hatch_angle_deg": 60.0,
            "hatch_spacing_px": 10.0,
            "hatch_width_px": 2.5,
            "hatch_color": [229, 160, 77, 200]
        }),
    );
    assert!(!is_err, "add_border_layer failed: {border}");
    assert_eq!(border["hatch_enabled"], true);
    assert_eq!(border["hatch_angle_deg"], 60.0);
    assert_eq!(border["hatch_color"], json!([229, 160, 77, 200]));
    let poly_id = border["layer_id"].as_str().unwrap().to_string();

    let (is_err, pin) = call_tool(
        &ctx,
        4,
        "add_pin_layer",
        json!({
            "path": proj_str,
            "label": "Capital",
            "lon": 114.0,
            "lat": 0.0,
            "color": [255, 100, 100, 255],
            "pulse_enabled": true,
            "pulse_period_s": 1.2,
            "pulse_max_radius_px": 48.0,
            "pulse_rings": 3
        }),
    );
    assert!(!is_err, "add_pin_layer failed: {pin}");
    assert_eq!(pin["pulse_enabled"], true);
    assert_eq!(pin["pulse_rings"], 3);
    let pin_id = pin["layer_id"].as_str().unwrap().to_string();

    // Update both layers and verify clamping & persistence.
    let (is_err, upd_poly) = call_tool(
        &ctx,
        5,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": poly_id,
            "hatch_angle_deg": 135.0,
            "hatch_spacing_px": 14.0
        }),
    );
    assert!(!is_err, "update_or_remove_layer poly failed: {upd_poly}");
    assert_eq!(upd_poly["hatch_enabled"], true);
    assert_eq!(upd_poly["hatch_angle_deg"], 135.0);
    assert_eq!(upd_poly["hatch_spacing_px"], 14.0);

    let (is_err, upd_pin) = call_tool(
        &ctx,
        6,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": pin_id,
            "pulse_period_s": 2.0,
            "pulse_rings": 4
        }),
    );
    assert!(!is_err, "update_or_remove_layer pin failed: {upd_pin}");
    assert_eq!(upd_pin["pulse_enabled"], true);
    assert_eq!(upd_pin["pulse_period_s"], 2.0);
    assert_eq!(upd_pin["pulse_rings"], 4);

    let (is_err, summary) = call_tool(&ctx, 7, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    let poly_sum = layers.iter().find(|l| l["id"] == poly_id).unwrap();
    let pin_sum = layers.iter().find(|l| l["id"] == pin_id).unwrap();
    assert_eq!(poly_sum["hatch_angle_deg"], 135.0);
    assert_eq!(pin_sum["pulse_rings"], 4);

    let png_path = tmp.path().join("vis02_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        8,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 0.4,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("vis02 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn set_project_settings_depth_haze_hex_and_rgba_surface_and_render() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("vis03.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "title": "VIS-03 Depth Haze" }),
    );
    assert!(!is_err);

    // Hex color
    let (is_err, upd) = call_tool(
        &ctx,
        2,
        "set_project_settings",
        json!({
            "path": proj_str,
            "post_fx": {
                "depth_haze": 0.75,
                "depth_haze_color": "#b4cdeb"
            }
        }),
    );
    assert!(!is_err, "set_project_settings hex failed: {upd}");
    assert_eq!(upd["post_fx"]["depth_haze"], 0.75);
    assert_eq!(upd["post_fx"]["depth_haze_color"], json!([180, 205, 235, 255]));

    // RGBA color & summary check
    let (is_err, upd2) = call_tool(
        &ctx,
        3,
        "set_project_settings",
        json!({
            "path": proj_str,
            "post_fx": {
                "depth_haze": 0.6,
                "depth_haze_color": [200, 215, 240, 255]
            }
        }),
    );
    assert!(!is_err, "set_project_settings rgba failed: {upd2}");

    let (is_err, summary) = call_tool(&ctx, 4, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    let fx = &summary["post_fx"];
    assert!((fx["depth_haze"].as_f64().unwrap() - 0.6).abs() < 1e-5);
    assert_eq!(fx["depth_haze_color"], json!([200, 215, 240, 255]));

    let png_path = tmp.path().join("vis03_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        5,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 6.0,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("vis03 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn ani01_route_label_motion_presets_roundtrip_and_render() {
    let tools = tc_mcp::tools::tool_definitions();
    assert_eq!(tools.as_array().unwrap().len(), 19, "must expose 19 MCP tools");

    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("ani01.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "title": "ANI-01 Motion Presets", "duration_s": 8.0 }),
    );
    assert!(!is_err);

    // Route with marching ants, casing, glow, chevrons, and comet pulse
    let (is_err, route) = call_tool(
        &ctx,
        2,
        "add_route_layer",
        json!({
            "path": proj_str,
            "name": "Silk Sea Lane",
            "points": [[106.8, -6.2], [114.5, -2.0], [119.4, -5.1]],
            "dashed": true,
            "dash_speed_px_s": 48.0,
            "casing_width": 2.0,
            "casing_color": [10, 14, 20, 220],
            "glow": 8.0,
            "chevron_enabled": true,
            "chevron_spacing_px": 36.0,
            "chevron_speed_px_s": 42.0,
            "comet_enabled": true,
            "comet_period_s": 2.0,
            "comet_color": [255, 250, 220, 255]
        }),
    );
    assert!(!is_err, "add_route_layer failed: {route}");
    let route_id = route["layer_id"].as_str().unwrap().to_string();
    assert_eq!(route["dash_speed_px_s"], 48.0);
    assert_eq!(route["chevron_enabled"], true);
    assert_eq!(route["comet_enabled"], true);

    // Label with typewriter entrance
    let (is_err, lbl) = call_tool(
        &ctx,
        3,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "NUSANTARA",
            "lon": 114.5,
            "lat": -1.5,
            "entrance_anim": "typewriter",
            "anim_in_s": 1.2
        }),
    );
    assert!(!is_err, "add_label_layer failed: {lbl}");
    let lbl_id = lbl["layer_id"].as_str().unwrap().to_string();

    // Update route with pulse_glow idle preset
    let (is_err, upd) = call_tool(
        &ctx,
        4,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": route_id,
            "idle_anim": "pulse_glow",
            "idle_speed": 1.5,
            "chevron_speed_px_s": -50.0
        }),
    );
    assert!(!is_err, "update_or_remove_layer failed: {upd}");
    assert_eq!(upd["idle_anim"], "pulse_glow");
    assert_eq!(upd["idle_speed"], 1.5);
    assert_eq!(upd["chevron_speed_px_s"], -50.0);

    // Verify summary surfaces new fields cleanly
    let (is_err, summary) = call_tool(&ctx, 5, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    let route_sum = layers.iter().find(|l| l["id"] == route_id).unwrap();
    let lbl_sum = layers.iter().find(|l| l["id"] == lbl_id).unwrap();
    assert_eq!(route_sum["idle_anim"], "pulse_glow");
    assert_eq!(route_sum["dash_speed_px_s"], 48.0);
    assert_eq!(route_sum["comet_enabled"], true);
    assert_eq!(lbl_sum["entrance_anim"], "typewriter");
    assert_eq!(lbl_sum["anim_in_s"], 1.2);

    // Render frame via render_frame_png
    let png_path = tmp.path().join("ani01_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        6,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 0.6,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("ani01 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn vis04_border_flag_lift_and_new_callout_presets_roundtrip_and_render() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("vis04.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    // Seed a cached flag PNG so offline render_frame_png loads it cleanly.
    let flag_path = tc_tiles::flags::flag_cache_path(ctx.tiles.cache_dir(), "id").unwrap();
    std::fs::create_dir_all(flag_path.parent().unwrap()).unwrap();
    let mut flag_pm = tiny_skia::Pixmap::new(16, 10).unwrap();
    for y in 0..10u32 {
        for x in 0..16u32 {
            let idx = ((y * 16 + x) * 4) as usize;
            let px = if y < 5 {
                [220u8, 30, 30, 255]
            } else {
                [250u8, 250, 250, 255]
            };
            flag_pm.data_mut()[idx..idx + 4].copy_from_slice(&px);
        }
    }
    flag_pm.save_png(&flag_path).unwrap();

    let (is_err, created) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({
            "path": proj_str,
            "title": "VIS-04 MCP Test",
            "aspect": "16:9",
            "fps": 30,
            "duration_s": 6.0
        }),
    );
    assert!(!is_err, "create_project failed: {created}");

    // Add border layer using offline Natural Earth 10m with flag_code + lift_px
    let (is_err, border) = call_tool(
        &ctx,
        2,
        "add_border_layer",
        json!({
            "path": proj_str,
            "query": "Indonesia",
            "flag_code": "ID",
            "fill_image_opacity": 0.9,
            "lift_px": 14.0,
            "lift_side_color": [20, 30, 48, 240],
            "lift_shadow": 0.75
        }),
    );
    assert!(!is_err, "add_border_layer failed: {border}");
    assert_eq!(border["flag_code"], "id");
    assert_eq!(border["lift_px"], 14.0);
    let border_id = border["layer_id"].as_str().unwrap().to_string();

    // Update border lift & opacity
    let (is_err, upd_border) = call_tool(
        &ctx,
        3,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": border_id,
            "lift_px": 18.0,
            "fill_image_opacity": 0.8
        }),
    );
    assert!(!is_err, "update border failed: {upd_border}");
    assert_eq!(upd_border["lift_px"], 18.0);
    assert!((upd_border["fill_image_opacity"].as_f64().unwrap() - 0.8).abs() < 1e-5);

    // Add all 4 new callout presets
    let mut callout_ids = Vec::new();
    for (id_offset, (preset, title)) in [
        ("flag_card", "Indonesia"),
        ("stat_bar", "Comparison"),
        ("bracket_stamp", "1945"),
        ("pill_tag", "Capital"),
    ]
    .iter()
    .enumerate()
    {
        let (is_err, res) = call_tool(
            &ctx,
            10 + id_offset as u64,
            "add_callout_layer",
            json!({
                "path": proj_str,
                "title": title,
                "subtitle": "Detail",
                "lon": 110.0 + id_offset as f64 * 4.0,
                "lat": -2.0,
                "preset": preset,
                "flag_code": "id",
                "stat_a_label": "Alpha",
                "stat_a_value": 80.0,
                "stat_b_label": "Beta",
                "stat_b_value": 35.0,
                "stat_b_color": [90, 170, 255, 255]
            }),
        );
        assert!(!is_err, "add_callout_layer {preset} failed: {res}");
        assert_eq!(res["preset"], *preset);
        callout_ids.push((res["layer_id"].as_str().unwrap().to_string(), *preset));
    }

    // Verify summary surfaces new fields cleanly
    let (is_err, summary) = call_tool(&ctx, 20, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    let b_sum = layers.iter().find(|l| l["id"] == border_id).unwrap();
    assert_eq!(b_sum["flag_code"], "id");
    assert_eq!(b_sum["lift_px"], 18.0);
    for (cid, preset) in &callout_ids {
        let c_sum = layers.iter().find(|l| l["id"] == *cid).unwrap();
        assert_eq!(c_sum["preset"], *preset);
    }
    let stat_sum = layers
        .iter()
        .find(|l| l["preset"] == "stat_bar")
        .unwrap();
    assert_eq!(stat_sum["stat_a_label"], "Alpha");
    assert_eq!(stat_sum["stat_a_value"], 80.0);
    assert_eq!(stat_sum["stat_b_label"], "Beta");
    assert_eq!(stat_sum["stat_b_value"], 35.0);

    // Offline render_frame_png succeeds and outputs a valid PNG
    let png_path = tmp.path().join("vis04_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        21,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 2.5,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("vis04 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn vis05_mcp_parity_overlay_curved_label_pin_graticule_and_render() {
    let tmp = tempdir().unwrap();
    let ctx = make_ctx(tmp.path());
    let proj_path = tmp.path().join("vis05.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, _) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "aspect": "16:9", "duration_s": 8.0 }),
    );
    assert!(!is_err);

    let (is_err, settings) = call_tool(
        &ctx,
        2,
        "set_project_settings",
        json!({
            "path": proj_str,
            "graticule": {
                "enabled": true,
                "step_deg": 15.0,
                "color": "#aaccff80",
                "width_px": 1.5
            },
            "camera_fx": {
                "drift_amount": 0.4,
                "drift_speed": 0.5,
                "shakes": [{ "t": 2.0, "duration_s": 0.4, "intensity": 0.9 }]
            }
        }),
    );
    assert!(!is_err, "set_project_settings failed: {settings}");
    assert_eq!(settings["graticule"]["enabled"], true);
    assert_eq!(settings["camera_fx"]["shakes"].as_array().unwrap().len(), 1);

    let (is_err, lbl) = call_tool(
        &ctx,
        3,
        "add_label_layer",
        json!({
            "path": proj_str,
            "text": "JAVA SEA",
            "lon": 112.0,
            "lat": -5.0,
            "font_family": "serif",
            "letter_spacing": 5.0,
            "path_points": [[108.0, -5.5], [112.0, -4.5], [116.0, -5.2]]
        }),
    );
    assert!(!is_err, "curved add_label_layer failed: {lbl}");
    assert_eq!(lbl["path_point_count"], 3);
    assert_eq!(lbl["letter_spacing"], 5.0);

    let (is_err, pin) = call_tool(
        &ctx,
        4,
        "add_pin_layer",
        json!({
            "path": proj_str,
            "label": "Strait",
            "lon": 114.5,
            "lat": 0.5,
            "marker_style": "target_reticle"
        }),
    );
    assert!(!is_err, "target_reticle add_pin_layer failed: {pin}");
    assert_eq!(pin["marker_style"], "target_reticle");

    let (is_err, ov) = call_tool(
        &ctx,
        5,
        "add_overlay_layer",
        json!({
            "path": proj_str,
            "title": "Chapter I",
            "subtitle": "The Spice Islands",
            "preset": "chapter_title",
            "x_pct": 0.5,
            "y_pct": 0.25,
            "width_pct": 0.5,
            "in_s": 0.5,
            "out_s": 5.0,
            "font_family": "condensed",
            "entrance_anim": "slide_up",
            "fade_in_s": 0.25
        }),
    );
    assert!(!is_err, "add_overlay_layer failed: {ov}");
    let ov_id = ov["layer_id"].as_str().unwrap().to_string();
    assert_eq!(ov["preset"], "chapter_title");

    // Update overlay preset & title via update_or_remove_layer
    let (is_err, ov_up) = call_tool(
        &ctx,
        6,
        "update_or_remove_layer",
        json!({
            "path": proj_str,
            "layer_id": ov_id,
            "preset": "fact_box",
            "title": "Key Fact"
        }),
    );
    assert!(!is_err, "update overlay failed: {ov_up}");

    let (is_err, summary) = call_tool(&ctx, 7, "get_project_summary", json!({ "path": proj_str }));
    assert!(!is_err, "summary failed: {summary}");
    assert_eq!(summary["graticule"]["enabled"], true);
    assert_eq!(summary["camera_fx"]["shakes"].as_array().unwrap().len(), 1);
    let layers = summary["scenes"][0]["layers"].as_array().unwrap();
    assert_eq!(layers[0]["path_point_count"], 3);
    assert_eq!(layers[1]["marker_style"], "target_reticle");
    assert_eq!(layers[2]["type"], "overlay2d");
    assert_eq!(layers[2]["preset"], "fact_box");

    // Offline render_frame_png succeeds and produces a valid PNG
    let png_path = tmp.path().join("vis05_frame.png");
    let (is_err, render) = call_tool(
        &ctx,
        8,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 2.1,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("vis05 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn add_border_layer_creates_route_for_river_linestring_and_renders() {
    let tmp = tempdir().unwrap();
    let cache_root = tmp.path();
    let boundary_cache = cache_root.join("cache").join("geo").join("boundary_ne");
    std::fs::create_dir_all(&boundary_cache).unwrap();

    // Seed a cached LineString river boundary ("Nile River")
    let nile_feat = json!({
        "name": "Nile",
        "geometry": {
            "LineString": [
                [32.5, 15.6],
                [32.6, 22.0],
                [31.2, 30.0]
            ]
        }
    });
    std::fs::write(
        boundary_cache.join("nile_river.json"),
        serde_json::to_vec(&nile_feat).unwrap(),
    )
    .unwrap();

    // Seed a cached Polygon water boundary ("Java Sea")
    let java_sea_feat = json!({
        "name": "Java Sea",
        "geometry": {
            "Polygon": [[
                [106.0, -6.0],
                [114.0, -6.0],
                [114.0, -3.5],
                [106.0, -3.5],
                [106.0, -6.0]
            ]]
        }
    });
    std::fs::write(
        boundary_cache.join("java_sea.json"),
        serde_json::to_vec(&java_sea_feat).unwrap(),
    )
    .unwrap();

    let ctx = make_ctx(cache_root);
    let proj_path = tmp.path().join("geo02.terracraft.json");
    let proj_str = proj_path.to_string_lossy().to_string();

    let (is_err, created) = call_tool(
        &ctx,
        1,
        "create_project",
        json!({ "path": proj_str, "title": "GEO-02 Test", "aspect": "16:9", "duration_s": 8.0 }),
    );
    assert!(!is_err, "create_project failed: {created}");

    let (is_err, _) = call_tool(
        &ctx,
        2,
        "add_camera_keyframe",
        json!({ "path": proj_str, "t": 0.0, "lon": 32.0, "lat": 22.0, "zoom": 4.0 }),
    );
    assert!(!is_err);

    let (is_err, river) = call_tool(
        &ctx,
        3,
        "add_border_layer",
        json!({
            "path": proj_str,
            "query": "Nile River",
            "draw_on_s": [0.0, 2.5],
            "fade_in_s": 0.3,
            "fade_out_s": 0.4,
            "motion_blur": true
        }),
    );
    assert!(!is_err, "add_border_layer(Nile River) failed: {river}");
    assert_eq!(river["kind"], "route");
    assert_eq!(river["arrow_head"], false);
    assert_eq!(river["color"], json!([72, 180, 255, 255]));
    assert_eq!(river["width"], 4.0);

    let (is_err, sea) = call_tool(
        &ctx,
        4,
        "add_border_layer",
        json!({ "path": proj_str, "query": "Java Sea" }),
    );
    assert!(!is_err, "add_border_layer(Java Sea) failed: {sea}");
    assert_eq!(sea["kind"], "polygon");

    let saved: tc_core::project::Project = tc_core::storage::load_project(&proj_path).unwrap();
    let layers = &saved.scenes[0].layers;
    assert_eq!(layers.len(), 2);

    match &layers[0].kind {
        tc_core::project::LayerKind::Route {
            points,
            style,
            draw_on_s,
            ..
        } => {
            assert_eq!(points.len(), 3);
            assert!(!style.arrow_head);
            assert_eq!(style.color, [72, 180, 255, 255]);
            assert!((style.width - 4.0).abs() < 1e-6);
            assert_eq!(*draw_on_s, Some((0.0, 2.5)));
        }
        other => panic!("expected Route for river, got {other:?}"),
    }
    assert!((layers[0].fade_in_s - 0.3).abs() < 1e-6);
    assert!((layers[0].fade_out_s - 0.4).abs() < 1e-6);
    assert!(layers[0].motion_blur);

    match &layers[1].kind {
        tc_core::project::LayerKind::Polygon { style, .. } => {
            assert_eq!(style.fill, [56, 152, 236, 95]);
            assert_eq!(style.stroke, [96, 192, 255, 255]);
        }
        other => panic!("expected Polygon for Java Sea, got {other:?}"),
    }

    let png_path = tmp.path().join("geo02_river.png");
    let (is_err, render) = call_tool(
        &ctx,
        5,
        "render_frame_png",
        json!({
            "path": proj_str,
            "t": 2.0,
            "output_png": png_path.to_string_lossy(),
            "width": 320,
            "height": 180,
            "fetch_online_tiles": false
        }),
    );
    assert!(!is_err, "render_frame_png failed: {render}");
    let png_bytes = std::fs::read(&png_path).expect("geo02 PNG must exist");
    assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}
