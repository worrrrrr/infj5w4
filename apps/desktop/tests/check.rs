//! End-to-end tests of the `wor-desktop` binary in headless `--check` mode.
//!
//! The interactive window is not opened (there is no display server in CI);
//! the check path still bootstraps the real core, attaches the real agent,
//! builds the desktop app state and exercises the command and agent paths.

use serde_json::Value;
use std::fs;
use std::path::Path;
use std::process::Command;

const DESKTOP: &str = env!("CARGO_BIN_EXE_wor-desktop");
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    fn json(&self) -> Value {
        serde_json::from_str(&self.stdout).unwrap_or_else(|err| {
            panic!(
                "stdout was not JSON: {err}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                self.stdout, self.stderr
            )
        })
    }
}

fn run(args: &[&str]) -> Run {
    let output = Command::new(DESKTOP)
        .args(args)
        .env_remove("WOR_CONFIG")
        .env_remove("WOR_DATA_DIR")
        .output()
        .expect("spawn wor-desktop");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

fn ok(args: &[&str]) -> Run {
    let run = run(args);
    assert_eq!(
        run.code,
        Some(0),
        "wor-desktop {args:?} failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

fn fail(args: &[&str]) -> Run {
    let run = run(args);
    assert!(
        run.code != Some(0),
        "wor-desktop {args:?} unexpectedly succeeded\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

fn data_dir_arg(dir: &Path) -> String {
    dir.to_string_lossy().to_string()
}

#[test]
fn help_version_and_argument_errors() {
    let version = ok(&["--version"]);
    assert_eq!(version.stdout, format!("wor-desktop {VERSION}"));
    let version = ok(&["-V"]);
    assert_eq!(version.stdout, format!("wor-desktop {VERSION}"));

    let help = ok(&["--help"]);
    assert!(help.stdout.contains("USAGE:"), "{}", help.stdout);
    assert!(help.stdout.contains("--check"), "{}", help.stdout);
    assert!(help.stdout.contains("--data-dir"), "{}", help.stdout);
    assert!(help.stdout.contains("--config"), "{}", help.stdout);
    assert!(help.stdout.contains("--json"), "{}", help.stdout);
    assert!(
        help.stdout.contains("Overview | Backends"),
        "{}",
        help.stdout
    );
    assert!(help.stdout.contains("Command | Agent"), "{}", help.stdout);
    let help = ok(&["-h"]);
    assert!(help.stdout.contains("USAGE:"), "{}", help.stdout);

    let unknown = fail(&["--bogus"]);
    assert!(
        unknown.stderr.contains("unknown argument"),
        "{}",
        unknown.stderr
    );
    assert!(unknown.stderr.contains("--bogus"), "{}", unknown.stderr);
    let missing = fail(&["--data-dir"]);
    assert!(
        missing.stderr.contains("missing value"),
        "{}",
        missing.stderr
    );
    let missing = fail(&["--config"]);
    assert!(
        missing.stderr.contains("missing value"),
        "{}",
        missing.stderr
    );
}

#[test]
fn headless_check_runs_the_real_core_and_agent_paths() {
    let dir = tempfile::tempdir().unwrap();
    let data = data_dir_arg(dir.path());

    let report = ok(&["--check", "--data-dir", &data]);
    assert!(
        report
            .stdout
            .starts_with(&format!("WOR {VERSION} desktop ready: 4 backend(s), ")),
        "{}",
        report.stdout
    );
    assert!(
        report.stdout.contains("capability(ies)"),
        "{}",
        report.stdout
    );
    // The headless agent run executes one math task.
    assert!(report.stdout.contains("1 task(s)"), "{}", report.stdout);
    assert!(report.stdout.contains("1 session(s)"), "{}", report.stdout);
    assert!(
        !report.stdout.contains("startup warning"),
        "{}",
        report.stdout
    );
    assert!(report.stderr.is_empty(), "{}", report.stderr);

    // The check persisted the agent session into the data directory.
    let context = fs::read_to_string(dir.path().join("context.json")).unwrap();
    let context: Value = serde_json::from_str(&context).unwrap();
    assert!(
        context.to_string().contains("desktop"),
        "expected the desktop session to be persisted: {context}"
    );
    assert!(dir.path().join("wor.redb").is_file());

    // A second check sees the task, events and session persisted by the first.
    let second = ok(&["--data-dir", &data, "--check"]);
    assert!(second.stdout.contains("WOR "), "{}", second.stdout);
    assert!(second.stdout.contains("backend(s)"), "{}", second.stdout);
    assert!(
        second.stdout.contains("1 task(s)") || second.stdout.contains("2 task(s)"),
        "{}",
        second.stdout
    );
    assert!(second.stdout.contains("desktop ready"), "{}", second.stdout);

    // The --json form carries the same information in machine-readable shape.
    let json = ok(&["--check", "--json", "--data-dir", &data]).json();
    assert_eq!(json["ok"], true);
    assert_eq!(json["version"], VERSION);
    assert_eq!(json["backends"], 4);
    assert!(
        json["capabilities"].as_u64().unwrap() >= 6,
        "expected at least 6 capabilities: {json}"
    );
    let summary = json["summary"].as_str().unwrap();
    assert!(summary.contains("desktop ready"), "{summary}");
    assert!(summary.contains("4 backend(s)"), "{summary}");

    // --config=path syntax works and points at a custom config file.
    let custom = tempfile::tempdir().unwrap();
    let config_path = custom.path().join("custom.json");
    let custom_data = custom.path().join("data");
    fs::write(
        &config_path,
        serde_json::to_string_pretty(&serde_json::json!({
            "logging": {"level": "debug"}
        }))
        .unwrap(),
    )
    .unwrap();
    let config_arg = config_path.to_string_lossy().to_string();
    let custom_data_arg = custom_data.to_string_lossy().to_string();
    let check = ok(&[
        "--config",
        &config_arg,
        "--data-dir",
        &custom_data_arg,
        "--check",
    ]);
    assert!(check.stdout.contains("desktop ready"), "{}", check.stdout);
    assert!(config_path.is_file());
    assert!(custom_data.join("wor.redb").is_file());
}

#[test]
fn headless_check_reports_broken_external_backends_as_warnings() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "external_backends": [
                {"id": "remote.down", "strategy": "remote", "endpoint": "127.0.0.1:1", "timeout_ms": 200},
                {"id": "process.missing", "strategy": "process", "endpoint": "definitely-not-a-real-worker.exe", "timeout_ms": 200}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let data = data_dir_arg(dir.path());
    let check = ok(&["--check", "--data-dir", &data]);
    assert!(check.stdout.contains("desktop ready"), "{}", check.stdout);
    assert!(check.stdout.contains("4 backend(s)"), "{}", check.stdout);
    assert!(
        check.stdout.contains("2 startup warning(s)"),
        "{}",
        check.stdout
    );
    assert!(check.stderr.contains("warning:"), "{}", check.stderr);
    assert!(check.stderr.contains("remote.down"), "{}", check.stderr);
    assert!(check.stderr.contains("process.missing"), "{}", check.stderr);

    let json = ok(&["--check", "--json", "--data-dir", &data]).json();
    assert_eq!(json["ok"], true);
    assert_eq!(json["backends"], 4);
    assert!(
        json["summary"]
            .as_str()
            .unwrap()
            .contains("2 startup warning(s)"),
        "{json}"
    );
}

#[test]
fn invalid_configuration_fails_cleanly_before_starting() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("config.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "logging": {"level": "loud"}
        }))
        .unwrap(),
    )
    .unwrap();
    let data = data_dir_arg(dir.path());
    let failed = fail(&["--check", "--data-dir", &data]);
    assert!(failed.stderr.contains("error:"), "{}", failed.stderr);
    assert!(failed.stdout.is_empty(), "{}", failed.stdout);

    let malformed_config = dir.path().join("malformed.json");
    fs::write(&malformed_config, "{not json").unwrap();
    let malformed_arg = malformed_config.to_string_lossy().to_string();
    let failed = fail(&["--check", "--config", &malformed_arg, "--data-dir", &data]);
    assert!(failed.stderr.contains("error:"), "{}", failed.stderr);
    assert!(failed.stdout.is_empty(), "{}", failed.stdout);
}

#[test]
fn check_workspace_serves_the_built_web_ui_from_the_desktop_shell() {
    let data = tempfile::tempdir().unwrap();
    let ui = tempfile::tempdir().unwrap();
    fs::write(
        ui.path().join("index.html"),
        "<!doctype html><html><head><script src=\"/_app/immutable/start.js\"></script></head><body><div id=\"app\"></div></body></html>",
    )
    .unwrap();
    let data_arg = data_dir_arg(data.path());
    let ui_arg = data_dir_arg(ui.path());
    let check = ok(&[
        "--check-workspace",
        "--data-dir",
        &data_arg,
        "--static-dir",
        &ui_arg,
    ]);
    assert!(
        check.stdout.contains("desktop workspace ready"),
        "{}",
        check.stdout
    );
    assert!(check.stdout.contains(ui_arg.as_str()), "{}", check.stdout);
    assert!(check.stdout.contains("4 backends"), "{}", check.stdout);

    let json = ok(&[
        "--check-workspace",
        "--json",
        "--data-dir",
        &data_arg,
        "--static-dir",
        &ui_arg,
    ])
    .json();
    assert_eq!(json["ok"], true);
    assert!(
        json["workspace"]
            .as_str()
            .unwrap()
            .contains("desktop workspace ready")
    );

    let help = ok(&["--help"]);
    assert!(help.stdout.contains("--check-workspace"), "{}", help.stdout);
    assert!(help.stdout.contains("--static-dir"), "{}", help.stdout);
    assert!(help.stdout.contains("--egui"), "{}", help.stdout);
}
