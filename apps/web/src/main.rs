//! `wor-server` – WOR HTTP/JSON API server and static host for the web UI.

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use wor_config::Config;
use wor_core::{Core, VERSION};
use wor_interface::http::{self, HttpConfig};

#[derive(Debug, Default)]
struct Options {
    config: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    addr: Option<String>,
    static_dir: Option<PathBuf>,
    cors_origin: Option<String>,
    check: bool,
    help: bool,
    version: bool,
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    while index < args.len() {
        let arg = &args[index];
        let value = |index: &mut usize, flag: &str| -> Result<String, String> {
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        match arg.as_str() {
            "--config" => options.config = Some(PathBuf::from(value(&mut index, "--config")?)),
            "--data-dir" => {
                options.data_dir = Some(PathBuf::from(value(&mut index, "--data-dir")?))
            }
            "--addr" => options.addr = Some(value(&mut index, "--addr")?),
            "--static-dir" => {
                options.static_dir = Some(PathBuf::from(value(&mut index, "--static-dir")?))
            }
            "--cors-origin" => options.cors_origin = Some(value(&mut index, "--cors-origin")?),
            "--check" => options.check = true,
            "-h" | "--help" => options.help = true,
            "-V" | "--version" => options.version = true,
            other => {
                if let Some(v) = other.strip_prefix("--config=") {
                    options.config = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--data-dir=") {
                    options.data_dir = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--addr=") {
                    options.addr = Some(v.to_string());
                } else if let Some(v) = other.strip_prefix("--static-dir=") {
                    options.static_dir = Some(PathBuf::from(v));
                } else if let Some(v) = other.strip_prefix("--cors-origin=") {
                    options.cors_origin = Some(v.to_string());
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
        r#"wor-server {VERSION} - WOR HTTP/JSON API and web UI server

USAGE:
    wor-server [OPTIONS]

OPTIONS:
    --config <path>       Config file (env: WOR_CONFIG)
    --data-dir <path>     Data directory (env: WOR_DATA_DIR)
    --addr <host:port>    Bind address (default 127.0.0.1:8787; env: WOR_API_ADDR)
    --static-dir <path>   Directory with the built web UI (env: WOR_STATIC_DIR)
    --cors-origin <orig>  Allow cross-origin requests from this origin (env: WOR_CORS_ORIGIN)
    --check               Start, verify the HTTP API end to end, then exit
    -h, --help            Show this help
    -V, --version         Show the version

HTTP API:
    GET  /api/health[?refresh=1]     GET  /api/status
    GET  /api/backends               GET  /api/capabilities
    GET  /api/tasks?limit=N          GET  /api/tasks/{{id}}
    POST /api/tasks[?wait=true]      POST /api/tasks/{{id}}/wait
    POST /api/tasks/{{id}}/cancel     POST /api/commands   {{"input":"status"}}
    GET  /api/events?limit=N

Send `Authorization: Bearer <token>` to act with a token's role. Tokens are
created with `wor token create <name> [--role=viewer|operator|admin]`.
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
        println!("wor-server {VERSION}");
        return Ok(0);
    }

    let mut config = Config::load(options.config.as_deref(), options.data_dir.as_deref())
        .map_err(|e| e.to_string())?;
    if let Some(addr) = &options.addr {
        config.server.addr = addr.clone();
    }
    let bind = config.server.addr.clone();
    let cors_origin = options
        .cors_origin
        .clone()
        .or_else(|| config.server.cors_origin.clone());
    let configured_static = options
        .static_dir
        .clone()
        .or_else(|| config.server.static_dir.clone());
    let static_dir = wor_web::resolve_static_dir(configured_static, None);

    let core = Arc::new(Core::bootstrap(config).map_err(|e| e.to_string())?);
    // Keep the agent runtime alive (the core only holds a weak reference).
    let _agent = wor_agent::attach(&core);
    core.initialize().map_err(|e| e.to_string())?;
    for warning in core.startup_warnings() {
        eprintln!("warning: {warning}");
    }

    if options.check {
        let summary = wor_web::server_check(&core, static_dir)?;
        println!("{summary}");
        core.shutdown().map_err(|e| e.to_string())?;
        return Ok(0);
    }

    let api = wor_core::system_api(&core);
    let http_config = HttpConfig {
        bind,
        static_dir: static_dir.clone(),
        cors_origin,
    };
    let handle = http::spawn(api, http_config).map_err(|e| e.to_string())?;
    println!(
        "WOR {VERSION} server listening on http://{}",
        handle.local_addr()
    );
    match &static_dir {
        Some(dir) => println!("serving web UI from {}", dir.display()),
        None => println!(
            "web UI build not found (API only); build it with `cd apps/web/ui && npm run build`"
        ),
    }
    let _ = std::io::stdout().flush();
    handle.wait().map_err(|e| e.to_string())?;
    core.shutdown().map_err(|e| e.to_string())?;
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
