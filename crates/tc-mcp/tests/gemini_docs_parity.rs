use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use tc_core::project::AudioRole;
use tc_core::storage::load_project;
use tc_mcp::protocol::handle_json_line;
use tc_mcp::tools::McpContext;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn gemini_sample_project_deserializes_with_relative_audio_and_asset_paths() {
    let sample_path = workspace_root()
        .join("docs")
        .join("gemini-workflow")
        .join("sample_project.json");
    let project = load_project(&sample_path)
        .expect("docs/gemini-workflow/sample_project.json must deserialize cleanly");

    assert_eq!(project.schema_version, tc_core::project::CURRENT_SCHEMA_VERSION);
    assert!(!project.scenes.is_empty());
    assert!(!project.subtitles.is_empty());
    assert_eq!(project.audio_tracks.len(), 3);

    let roles: Vec<AudioRole> = project.audio_tracks.iter().map(|t| t.role).collect();
    assert!(roles.contains(&AudioRole::Voiceover));
    assert!(roles.contains(&AudioRole::Bgm));
    assert!(roles.contains(&AudioRole::Sfx));

    for track in &project.audio_tracks {
        let s = track.path.to_string_lossy();
        assert!(
            s.starts_with("audio/") && !s.contains('\\'),
            "expected forward-slash relative audio/ path, got {s}"
        );
    }

    if let Some(ref wm) = project.settings.post_fx.watermark_path {
        let s = wm.to_string_lossy();
        assert!(
            s.starts_with("assets/") && !s.contains('\\'),
            "expected relative assets/ watermark path, got {s}"
        );
    }
}

#[test]
fn gemini_mcp_tools_schema_matches_live_tools_list() {
    let schema_path = workspace_root()
        .join("docs")
        .join("gemini-workflow")
        .join("mcp_tools_schema.json");
    let raw = std::fs::read_to_string(&schema_path)
        .expect("docs/gemini-workflow/mcp_tools_schema.json must exist");
    let dumped: Vec<serde_json::Value> =
        serde_json::from_str(&raw).expect("mcp_tools_schema.json must be a JSON array");

    let tmp = tempfile::tempdir().unwrap();
    let ctx = McpContext::new(tmp.path().join("cache")).unwrap();
    let resp_line = handle_json_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#,
        &ctx,
    )
    .expect("tools/list must return a response");
    let resp: serde_json::Value = serde_json::from_str(&resp_line).unwrap();
    let live_tools = resp["result"]["tools"].as_array().unwrap();

    assert_eq!(dumped.len(), 19, "expected 19 MCP tools in schema dump");
    assert_eq!(dumped.len(), live_tools.len());

    let dumped_names: BTreeSet<String> = dumped
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    let live_names: BTreeSet<String> = live_tools
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(dumped_names, live_names);
}
