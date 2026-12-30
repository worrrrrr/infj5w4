//! `wor-desktop` – native WOR desktop application (eframe/egui).
//!
//! `--check` runs the startup path headlessly (no window or display server):
//! it bootstraps the core, attaches the agent, builds the UI state and
//! exercises the command and agent paths, then exits with a one-line summary.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use wor_config::Config;
use wor_core::{Core, VERSION};

#[derive(Debug, Default)]
struct Options {
    config: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    check: bool,
    json: bool,
    help: bool,
    version: bool,
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let mut take = |flag: &str| -> Result<String, String> {
            index += 1;
            args.get(index)
                .cloned()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match arg.as_str() {
            "--config" => options.config = Some(PathBuf::from(take("--config")?)),
            "--data-dir" => options.data_dir = Some(PathBuf::from(take("--data-dir")?)),
            "--check" => options.check = true,
            "--json" => options.json = true,
            "-h" | "--help" => options.help = true,
            "-V" | "--version" => options.version = true,
            other => {
                if let Some(v) = other.strip_prefix("--config=") {
                    options.config = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--data-dir=") {
                    options.data_dir = Some(PathBuf::from(v));
                } else {
                    return Err(format!("unknown argument '{other}' (try --help)"));
                }
            }
        }
        index += 1;
    }
    Ok(options)
}

fn print_usage() {
    println!(
        r#"wor-desktop {VERSION} - WOR native desktop application

USAGE:
    wor-desktop [OPTIONS]

OPTIONS:
    --config <path>     Config file (env: WOR_CONFIG)
    --data-dir <path>   Data directory (env: WOR_DATA_DIR)
    --check             Run a headless startup check (no window) and exit
    --json              With --check, print the summary as JSON
    -h, --help          Show this help
    -V, --version       Show the version

TABS:
    Overview | Backends | Capabilities | Tasks | Events | Command | Agent
"#
    );
}

fn run() -> Result<i32, String> {
    let options = parse_args(std::env::args().skip(1).collect())?;
    if options.help {
        print_usage();
        return Ok(0);
    }
    if options.version {
        println!("wor-desktop {VERSION}");
        return Ok(0);
    }

    let config = Config::load(options.config.as_deref(), options.data_dir.as_deref())
        .map_err(|e| e.to_string())?;
    let core = Arc::new(Core::bootstrap(config).map_err(|e| e.to_string())?);
    // The agent runtime is kept alive here; the core holds only a weak reference.
    let agent = wor_agent::attach(&core);
    core.initialize().map_err(|e| e.to_string())?;
    for warning in core.startup_warnings() {
        eprintln!("warning: {warning}");
    }

    if options.check {
        let summary = wor_desktop::headless_report(&core, &agent)?;
        if options.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "summary": summary,
                    "version": VERSION,
                    "backends": core.backends().len(),
                    "capabilities": core.capabilities().len(),
                }))
                .unwrap_or_else(|_| summary.clone())
            );
        } else {
            println!("{summary}");
        }
        core.shutdown().map_err(|e| e.to_string())?;
        return Ok(0);
    }

    let result = wor_desktop::run(Arc::clone(&core), Arc::clone(&agent)).map_err(|e| e.to_string());
    let shutdown = core.shutdown().map_err(|e| e.to_string());
    result?;
    shutdown?;
    Ok(0)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(1)
        }
    }
}
