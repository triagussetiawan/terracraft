use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use tc_mcp::protocol::handle_json_line;
use tc_mcp::tools::McpContext;

fn main() {
    let cache_dir = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("cache");
    let ctx = match McpContext::new(cache_dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("terracraft-mcp: failed to initialize runtime: {e}");
            std::process::exit(1);
        }
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = io::BufWriter::new(stdout.lock());
    let mut line = String::new();

    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(resp) = handle_json_line(trimmed, &ctx) {
                    if let Err(e) = writeln!(writer, "{resp}") {
                        eprintln!("terracraft-mcp: stdout write error: {e}");
                        break;
                    }
                    if let Err(e) = writer.flush() {
                        eprintln!("terracraft-mcp: stdout flush error: {e}");
                        break;
                    }
                }
            }
            Err(e) => {
                eprintln!("terracraft-mcp: stdin read error: {e}");
                break;
            }
        }
    }
}
