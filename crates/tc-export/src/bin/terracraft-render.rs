use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;
use tc_core::storage::load_project;
use tc_export::mp4::{export_project_mp4, ExportSettings};
use tc_tiles::cache::DiskTileCache;
use tc_tiles::fetcher::TileManager;

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, PartialEq, Eq)]
enum ParsedAction {
    Run(CliArgs),
    Version,
    Help,
}

#[derive(Debug, PartialEq, Eq)]
struct CliArgs {
    project: PathBuf,
    output: PathBuf,
    crf: u8,
    cache_dir: PathBuf,
    offline: bool,
}

fn project_parent_dir(project_path: &std::path::Path) -> PathBuf {
    match project_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

fn parse_args<I>(args: I) -> Result<ParsedAction, String>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter();
    let mut project: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut crf: u8 = 18;
    let mut cache_dir: Option<PathBuf> = None;
    let mut offline = false;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--version" | "-V" => return Ok(ParsedAction::Version),
            "--help" | "-h" => return Ok(ParsedAction::Help),
            "--project" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "Missing value for --project".to_string())?;
                project = Some(PathBuf::from(val));
            }
            "--output" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "Missing value for --output".to_string())?;
                output = Some(PathBuf::from(val));
            }
            "--crf" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "Missing value for --crf".to_string())?;
                crf = val
                    .parse::<u8>()
                    .map_err(|_| format!("Invalid --crf value '{val}' (expected 0..=51)"))?;
                if crf > 51 {
                    return Err(format!("Invalid --crf value '{val}' (expected 0..=51)"));
                }
            }
            "--cache-dir" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "Missing value for --cache-dir".to_string())?;
                cache_dir = Some(PathBuf::from(val));
            }
            "--offline" => offline = true,
            other => return Err(format!("Unknown argument: {other}")),
        }
    }

    let project = project.ok_or_else(|| "Missing required argument: --project <path>".to_string())?;
    let output = output.ok_or_else(|| "Missing required argument: --output <path>".to_string())?;
    let base_dir = project_parent_dir(&project);
    let cache_dir = cache_dir.unwrap_or_else(|| base_dir.join("cache"));

    Ok(ParsedAction::Run(CliArgs {
        project,
        output,
        crf,
        cache_dir,
        offline,
    }))
}

fn print_usage() {
    eprintln!(
        "Usage: terracraft-render --project <path> --output <path> [--crf <0..51>] [--cache-dir <path>] [--offline] [--version]"
    );
}

fn is_finalizing_phase(scene_name: &str) -> bool {
    scene_name.starts_with("Finalizing tiles")
}

fn format_progress_line(
    current_frame: u64,
    total_frames: u64,
    scene_name: &str,
    elapsed_s: Option<f64>,
) -> String {
    match elapsed_s {
        Some(secs) if secs > 0.001 && current_frame > 0 => {
            let fps = current_frame as f64 / secs;
            let remaining = total_frames.saturating_sub(current_frame) as f64;
            let eta_s = if fps > 0.001 {
                (remaining / fps).round() as u64
            } else {
                0
            };
            format!("[{current_frame}/{total_frames}] {scene_name} ({fps:.1} fps, ETA {eta_s}s)")
        }
        _ => format!("[{current_frame}/{total_frames}] {scene_name}"),
    }
}

fn main() -> ExitCode {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(raw_args) {
        Ok(ParsedAction::Version) => {
            println!("terracraft-render {VERSION}");
            return ExitCode::SUCCESS;
        }
        Ok(ParsedAction::Help) => {
            print_usage();
            return ExitCode::SUCCESS;
        }
        Ok(ParsedAction::Run(a)) => a,
        Err(msg) => {
            eprintln!("Error: {msg}");
            print_usage();
            return ExitCode::from(2);
        }
    };

    let project = match load_project(&args.project) {
        Ok(p) => p,
        Err(e) => {
            eprintln!(
                "Error loading project '{}': {e}",
                args.project.to_string_lossy()
            );
            return ExitCode::FAILURE;
        }
    };

    let base_dir = project_parent_dir(&args.project);
    let tiles = TileManager::new(
        DiskTileCache::new(args.cache_dir.join("tiles"), 2048 * 1024 * 1024),
        4,
    );
    let mut settings = ExportSettings::default_for(args.output.clone());
    settings.crf = args.crf;
    settings.fetch_online_tiles = !args.offline;
    settings.asset_base_dir = Some(base_dir);

    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("Error initializing async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mut last_finalizing: Option<bool> = None;
    let mut last_scene = String::new();
    let mut render_start: Option<Instant> = None;
    let res = rt.block_on(export_project_mp4(
        &project,
        &tiles,
        &settings,
        cancel,
        |p| {
            let finalizing = is_finalizing_phase(&p.scene_name);
            let phase_changed = last_finalizing != Some(finalizing);
            let scene_changed = !finalizing && p.scene_name != last_scene;
            let should_print = if finalizing {
                phase_changed
                    || p.current_frame == 1
                    || p.current_frame == p.total_frames
                    || p.current_frame % 25 == 0
            } else {
                phase_changed
                    || scene_changed
                    || p.current_frame == 1
                    || p.current_frame == p.total_frames
                    || p.current_frame % 10 == 0
            };
            if !finalizing && render_start.is_none() {
                render_start = Some(Instant::now());
            }
            if should_print {
                let elapsed_s = if finalizing {
                    None
                } else {
                    render_start.map(|t| t.elapsed().as_secs_f64())
                };
                println!(
                    "{}",
                    format_progress_line(p.current_frame, p.total_frames, &p.scene_name, elapsed_s)
                );
                let _ = io::stdout().flush();
                last_finalizing = Some(finalizing);
                if !finalizing {
                    last_scene = p.scene_name;
                }
            }
        },
    ));

    match res {
        Ok(()) => {
            println!("Done: {}", args.output.to_string_lossy());
            let _ = io::stdout().flush();
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Render failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parse_args_supports_all_flags_and_defaults() {
        let action = parse_args(vec_s(&[
            "--project",
            "work/project.json",
            "--output",
            "out/video.mp4",
        ]))
        .unwrap();
        assert_eq!(
            action,
            ParsedAction::Run(CliArgs {
                project: PathBuf::from("work/project.json"),
                output: PathBuf::from("out/video.mp4"),
                crf: 18,
                cache_dir: PathBuf::from("work").join("cache"),
                offline: false,
            })
        );

        let action2 = parse_args(vec_s(&[
            "--project",
            "project.json",
            "--output",
            "video.mp4",
            "--crf",
            "23",
            "--cache-dir",
            "/tmp/tc_cache",
            "--offline",
        ]))
        .unwrap();
        assert_eq!(
            action2,
            ParsedAction::Run(CliArgs {
                project: PathBuf::from("project.json"),
                output: PathBuf::from("video.mp4"),
                crf: 23,
                cache_dir: PathBuf::from("/tmp/tc_cache"),
                offline: true,
            })
        );
    }

    #[test]
    fn parse_args_handles_version_and_missing_required_flags() {
        assert_eq!(parse_args(vec_s(&["--version"])).unwrap(), ParsedAction::Version);
        assert!(parse_args(vec_s(&["--output", "out.mp4"])).is_err());
        assert!(parse_args(vec_s(&["--project", "p.json"])).is_err());
        assert!(parse_args(vec_s(&[
            "--project",
            "p.json",
            "--output",
            "o.mp4",
            "--crf",
            "99",
        ]))
        .is_err());
    }

    #[test]
    fn format_progress_line_includes_fps_and_eta_when_elapsed_provided() {
        assert_eq!(
            format_progress_line(90, 900, "Scene 1", Some(5.0)),
            "[90/900] Scene 1 (18.0 fps, ETA 45s)"
        );
        assert_eq!(
            format_progress_line(1, 50, "Finalizing tiles (1/50)", None),
            "[1/50] Finalizing tiles (1/50)"
        );
        assert!(is_finalizing_phase("Finalizing tiles (12/100)"));
        assert!(!is_finalizing_phase("Scene 1"));
    }
}
