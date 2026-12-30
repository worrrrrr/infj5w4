//! `wor` – command line interface for WOR.
//!
//! The CLI is a thin frontend over the core: it parses process arguments,
//! bootstraps the core, and either forwards the remaining arguments to the
//! shared command language (`execute_argv`) or starts a long-running frontend
//! (`tui`, `serve`).

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use wor_command::CommandContext;
use wor_config::Config;
use wor_core::{Core, VERSION};
use wor_interface::http::{self, HttpConfig};
use wor_model::CommandResponse;

#[derive(Debug, Default)]
struct Options {
    config: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    addr: Option<String>,
    json: bool,
    help: bool,
    version: bool,
    rest: Vec<String>,
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut index = 0;
    let mut positional_only = false;
    while index < args.len() {
        let arg = &args[index];
        if !positional_only {
            let mut take_value = |flag: &str| -> Result<String, String> {
                index += 1;
                args.get(index)
                    .cloned()
                    .ok_or_else(|| format!("missing value for {flag}"))
            };
            match arg.as_str() {
                "--" => {
                    positional_only = true;
                    index += 1;
                    continue;
                }
                "--json" => {
                    options.json = true;
                    index += 1;
                    continue;
                }
                "--config" => {
                    options.config = Some(PathBuf::from(take_value("--config")?));
                    index += 1;
                    continue;
                }
                "--data-dir" => {
                    options.data_dir = Some(PathBuf::from(take_value("--data-dir")?));
                    index += 1;
                    continue;
                }
                "--addr" => {
                    options.addr = Some(take_value("--addr")?);
                    index += 1;
                    continue;
                }
                _ => {}
            }
            if let Some(value) = arg.strip_prefix("--config=") {
                options.config = Some(PathBuf::from(value));
                index += 1;
                continue;
            }
            if let Some(value) = arg.strip_prefix("--data-dir=") {
                options.data_dir = Some(PathBuf::from(value));
                index += 1;
                continue;
            }
            if let Some(value) = arg.strip_prefix("--addr=") {
                options.addr = Some(value.to_string());
                index += 1;
                continue;
            }
            if options.rest.is_empty() && matches!(arg.as_str(), "-h" | "--help") {
                options.help = true;
                index += 1;
                continue;
            }
            if options.rest.is_empty() && matches!(arg.as_str(), "-V" | "--version") {
                options.version = true;
                index += 1;
                continue;
            }
        }
        options.rest.push(arg.clone());
        index += 1;
    }
    Ok(options)
}

fn print_usage() {
    println!(
        r#"WOR {VERSION} - modular orchestration system

USAGE:
    wor [GLOBAL OPTIONS] <command> [arguments...]
    wor [GLOBAL OPTIONS] tui
    wor [GLOBAL OPTIONS] serve [--addr host:port]

GLOBAL OPTIONS:
    --config <path>     Use an explicit config file (env: WOR_CONFIG)
    --data-dir <path>   Use an explicit data directory (env: WOR_DATA_DIR)
    --json              Print the command's structured data as JSON
    -h, --help          Show this help
    -V, --version       Show the version

COMMANDS:
    help [command]                      List commands or describe one
    status | health [--refresh]         System overview and backend health
    backends | capabilities            Inspect registered backends/capabilities
    run <capability> [input...]         Execute a capability synchronously
    submit <capability> [input...]      Queue a capability in the background
    task list|show|wait|cancel ...      Inspect and control tasks
    events [--limit=N]                  Show recent events
    config show|get|set|init|path ...   Inspect or update configuration
    token create|list|revoke ...        Manage API tokens (admin)
    memory sessions|show|clear ...      Inspect or clear agent memory
    ask <goal> [--session=name]         Plan and execute a goal with the agent
    plan <goal>                         Show the agent's plan without executing
    version | whoami                    Version and current principal
    tui                                 Interactive terminal interface (scripted when piped)
    serve                               Start the HTTP/JSON API and web UI server

EXAMPLES:
    wor run math.evaluate expression=6*7
    wor run astro.sun '{{"date":"2024-04-08"}}'
    wor ask "what is the moon phase on 2024-04-08?"
    wor config set ai.command my-planner --json
"#
    );
}

fn print_response(response: &CommandResponse, json: bool) {
    if json {
        let value = if !response.data.is_null() {
            response.data.clone()
        } else {
            serde_json::json!({"ok": response.ok, "output": response.output})
        };
        match serde_json::to_string_pretty(&value) {
            Ok(text) => println!("{text}"),
            Err(_) => println!("{value}"),
        }
        return;
    }
    if response.output.is_empty() {
        return;
    }
    if response.ok {
        println!("{}", response.output);
    } else {
        eprintln!("{}", response.output);
    }
}

fn run_serve(core: &Arc<Core>, addr_override: Option<&str>) -> Result<(), String> {
    let config = core.config();
    let bind = addr_override
        .map(str::to_string)
        .unwrap_or_else(|| config.server.addr.clone());
    let http_config = HttpConfig {
        bind,
        static_dir: config.server.static_dir.clone().or_else(|| {
            // Best-effort: use the built web UI next to the repository if present.
            let candidate =
                std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web/ui/build");
            candidate.is_dir().then_some(candidate)
        }),
        cors_origin: config.server.cors_origin.clone(),
    };
    let api = wor_core::system_api(core);
    let handle = http::spawn(api, http_config).map_err(|e| e.to_string())?;
    println!(
        "WOR {VERSION} server listening on http://{}",
        handle.local_addr()
    );
    let _ = std::io::stdout().flush();
    handle.wait().map_err(|e| e.to_string())
}

fn run() -> Result<i32, String> {
    let options = parse_args(std::env::args().skip(1).collect())?;
    if options.help {
        print_usage();
        return Ok(0);
    }
    if options.version {
        println!("wor {VERSION}");
        return Ok(0);
    }

    let mut config = Config::load(options.config.as_deref(), options.data_dir.as_deref())
        .map_err(|e| e.to_string())?;
    if let Some(addr) = &options.addr {
        config.server.addr = addr.clone();
    }
    let core = Arc::new(Core::bootstrap(config).map_err(|e| e.to_string())?);
    // Keep the returned runtime alive for the lifetime of the process; the
    // core holds only a weak reference back to the agent.
    let _agent = wor_agent::attach(&core);
    core.initialize().map_err(|e| e.to_string())?;
    for warning in core.startup_warnings() {
        eprintln!("warning: {warning}");
    }

    let mut exit_code = 0;
    match options.rest.first().map(String::as_str) {
        None => print_usage(),
        Some("tui") => {
            if let Err(err) = wor_console::run_console(&core) {
                eprintln!("error: {err}");
                exit_code = 1;
            }
        }
        Some("serve") => {
            if let Err(err) = run_serve(&core, options.addr.as_deref()) {
                eprintln!("error: {err}");
                exit_code = 1;
            }
        }
        Some(_) => {
            let mut response = core.execute_argv(&CommandContext::local(), &options.rest);
            // A one-shot CLI process cannot keep working after it exits, so a
            // `submit` would otherwise be drained as cancelled during
            // shutdown. Wait for the submitted task and report its outcome.
            if options.rest.first().map(String::as_str) == Some("submit")
                && response.ok
                && let Some(id) = response
                    .data
                    .get("id")
                    .and_then(|value| value.as_str())
                    .map(str::to_string)
            {
                match core.wait_task(&id, None) {
                    Ok(task) => {
                        let ok = task.status == wor_model::TaskStatus::Succeeded;
                        let detail = if ok {
                            "succeeded".to_string()
                        } else {
                            let error = task
                                .error
                                .as_ref()
                                .map(|e| format!("{}: {}", e.code, e.message))
                                .unwrap_or_else(|| "unknown error".to_string());
                            format!("{} — {}", task.status, error)
                        };
                        response.output = format!("{} ({}) — {}", task.id, task.capability, detail);
                        response.ok = ok;
                        if let Ok(value) = serde_json::to_value(&task) {
                            response.data = value;
                        }
                    }
                    Err(err) => {
                        response.ok = false;
                        response.output = format!("error: {err}");
                    }
                }
            }
            print_response(&response, options.json);
            if !response.ok {
                exit_code = 1;
            }
        }
    }

    if let Err(err) = core.shutdown() {
        eprintln!("warning: shutdown reported: {err}");
    }
    Ok(exit_code)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_global_options_in_any_position() {
        let parsed = parse_args(args(&[
            "--data-dir",
            "/tmp/d",
            "run",
            "math.evaluate",
            "--json",
            "expression=1+1",
            "--addr=127.0.0.1:0",
            "--",
            "--not-a-global",
        ]))
        .unwrap();
        assert_eq!(parsed.data_dir, Some(PathBuf::from("/tmp/d")));
        assert_eq!(parsed.addr.as_deref(), Some("127.0.0.1:0"));
        assert!(parsed.json);
        assert_eq!(
            parsed.rest,
            vec![
                "run".to_string(),
                "math.evaluate".to_string(),
                "expression=1+1".to_string(),
                "--not-a-global".to_string()
            ]
        );

        let parsed = parse_args(args(&["--config=/tmp/c.json", "-h"])).unwrap();
        assert_eq!(parsed.config, Some(PathBuf::from("/tmp/c.json")));
        assert!(parsed.help);
        let parsed = parse_args(args(&["-V", "--json"])).unwrap();
        assert!(parsed.version && parsed.json);
        assert!(parse_args(args(&["--config"])).is_err());
        assert!(parse_args(args(&["--data-dir"])).is_err());
        // -h after a command is that command's flag, not the global help.
        let parsed = parse_args(args(&["run", "-h"])).unwrap();
        assert!(!parsed.help);
        assert_eq!(parsed.rest, vec!["run".to_string(), "-h".to_string()]);
    }
}
