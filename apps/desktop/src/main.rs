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
    static_dir: Option<PathBuf>,
    check: bool,
    check_workspace: bool,
    serve_workspace: bool,
    update_check: bool,
    manifest: Option<String>,
    addr: String,
    egui: bool,
    json: bool,
    help: bool,
    version: bool,
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options {
        addr: "127.0.0.1:0".to_string(),
        ..Options::default()
    };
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
            "--static-dir" => options.static_dir = Some(PathBuf::from(take("--static-dir")?)),
            "--addr" => options.addr = take("--addr")?,
            "--check" => options.check = true,
            "--check-workspace" => options.check_workspace = true,
            "--serve-workspace" => options.serve_workspace = true,
            "--update-check" => options.update_check = true,
            "--manifest" => options.manifest = Some(take("--manifest")?),
            "--egui" => options.egui = true,
            "--json" => options.json = true,
            "-h" | "--help" => options.help = true,
            "-V" | "--version" => options.version = true,
            other => {
                if let Some(v) = other.strip_prefix("--config=") {
                    options.config = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--data-dir=") {
                    options.data_dir = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--static-dir=") {
                    options.static_dir = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--addr=") {
                    options.addr = v.to_string();
                } else if let Some(v) = other.strip_prefix("--manifest=") {
                    options.manifest = Some(v.to_string());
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
    --static-dir <path> Built web UI directory (default: apps/web/ui/build)
    --check             Run a headless core/agent check (no window) and exit
    --check-workspace   Headless check of the desktop workspace shell (server + UI) and exit
    --serve-workspace   Run the embedded workspace server without a window (headless UI tests)
    --update-check      Check the release manifest for a newer version (no window) and exit
    --manifest <url>    Release manifest JSON for --update-check (env: WOR_UPDATE_MANIFEST_URL)
    --addr <host:port>  Bind address for --serve-workspace (default 127.0.0.1:0 = ephemeral)
    --egui              Use the legacy egui interface instead of the workspace window
    --json              With --check/--check-workspace, print JSON
    -h, --help          Show this help
    -V, --version       Show the version

WORKSPACE (default):
    Native window (WebView2 / WebKitGTK / WKWebView) hosting the WOR workspace UI
    (Workspace chat, Reading, Command, Tasks, Files, Automations, Terminal).

LEGACY EGUI TABS (--egui):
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

    if options.update_check {
        let line = match options
            .manifest
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(url) => format!("update check --manifest={url}"),
            None => "update check".to_string(),
        };
        let ctx = wor_command::CommandContext::local();
        let response = core.execute_line(&ctx, &line);
        if options.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": response.ok,
                    "output": response.output,
                    "data": response.data,
                    "version": VERSION,
                }))
                .unwrap_or_else(|_| response.output.clone())
            );
        } else {
            println!("{}", response.output);
        }
        core.shutdown().map_err(|e| e.to_string())?;
        return Ok(if response.ok { 0 } else { 1 });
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

    if options.check_workspace {
        let summary = wor_desktop::workspace_report(&core, options.static_dir.clone())?;
        if options.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "ok": true,
                    "workspace": summary,
                    "version": VERSION,
                }))
                .unwrap_or_else(|_| summary.clone())
            );
        } else {
            println!("{summary}");
        }
        core.shutdown().map_err(|e| e.to_string())?;
        return Ok(0);
    }

    if options.serve_workspace {
        let result = wor_desktop::serve_workspace(
            Arc::clone(&core),
            options.static_dir.clone(),
            &options.addr,
        );
        let shutdown = core.shutdown().map_err(|e| e.to_string());
        result?;
        shutdown?;
        return Ok(0);
    }

    let result = if options.egui {
        wor_desktop::run(Arc::clone(&core), Arc::clone(&agent)).map_err(|e| e.to_string())
    } else {
        wor_desktop::run_workspace(Arc::clone(&core), options.static_dir.clone())
    };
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
