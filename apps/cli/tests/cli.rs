//! End-to-end tests of the `wor` CLI binary and the `wor-worker` process
//! backend. Every test spawns the real executable with its own data directory
//! and asserts on exit codes, stdout/stderr and persisted state.

use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const WOR: &str = env!("CARGO_BIN_EXE_wor");
const WORKER: &str = env!("CARGO_BIN_EXE_wor-worker");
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

fn run(dir: &Path, args: &[&str]) -> Run {
    let output = Command::new(WOR)
        .arg("--data-dir")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn wor");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

fn ok(dir: &Path, args: &[&str]) -> Run {
    let run = run(dir, args);
    assert_eq!(
        run.code,
        Some(0),
        "wor {args:?} failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

fn fail(dir: &Path, args: &[&str]) -> Run {
    let run = run(dir, args);
    assert!(
        run.code != Some(0),
        "wor {args:?} unexpectedly succeeded\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

#[test]
fn help_version_and_overview_commands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let version = ok(root, &["-V"]);
    assert_eq!(version.stdout, format!("wor {VERSION}"));
    let version = ok(root, &["--version"]);
    assert_eq!(version.stdout, format!("wor {VERSION}"));

    let help = ok(root, &["--help"]);
    assert!(help.stdout.contains("USAGE:"), "{}", help.stdout);
    assert!(
        help.stdout.contains("wor [GLOBAL OPTIONS] <command>"),
        "{}",
        help.stdout
    );
    assert!(help.stdout.contains("ask <goal>"), "{}", help.stdout);
    for flag in ["--config", "--data-dir", "--json", "--help", "--version"] {
        assert!(help.stdout.contains(flag), "missing {flag} in help");
    }

    // No arguments prints usage and exits successfully.
    let bare = ok(root, &[]);
    assert!(bare.stdout.contains("USAGE:"), "{}", bare.stdout);

    // The command language itself is available through `help`.
    let commands = ok(root, &["help"]);
    assert!(
        commands.stdout.contains("WOR commands:"),
        "{}",
        commands.stdout
    );
    for name in [
        "ask", "plan", "run", "submit", "status", "config", "token", "memory",
    ] {
        assert!(commands.stdout.contains(name), "help is missing {name}");
    }
    let run_help = ok(root, &["help", "run"]);
    assert!(
        run_help.stdout.contains("run <capability>"),
        "{}",
        run_help.stdout
    );
    let missing = fail(root, &["help", "not-a-command"]);
    assert!(
        missing.stderr.contains("unknown command"),
        "{}",
        missing.stderr
    );

    let version_cmd = ok(root, &["version"]);
    assert_eq!(version_cmd.stdout, format!("WOR {VERSION}"));
    let version_json = ok(root, &["version", "--json"]).json();
    assert_eq!(version_json["name"], "WOR");
    assert_eq!(version_json["version"], VERSION);

    let whoami = ok(root, &["whoami"]);
    assert!(whoami.stdout.contains("local"), "{}", whoami.stdout);
    assert!(whoami.stdout.contains("admin"), "{}", whoami.stdout);
    let whoami_json = ok(root, &["whoami", "--json"]).json();
    assert_eq!(whoami_json["name"], "local");
    assert_eq!(whoami_json["role"], "admin");
    assert_eq!(whoami_json["source"], "local");

    // Human-readable overview.
    let status = ok(root, &["status"]);
    assert!(
        status
            .stdout
            .contains(&format!("WOR {VERSION} (running, autonomous)")),
        "{}",
        status.stdout
    );
    assert!(
        status.stdout.contains("backends: 5 total (healthy 5"),
        "{}",
        status.stdout
    );
    assert!(
        status
            .stdout
            .contains("principal: local (admin, via local)"),
        "{}",
        status.stdout
    );
    assert!(
        status
            .stdout
            .contains(&format!("data dir: {}", root.display())),
        "{}",
        status.stdout
    );

    // Machine-readable overview.
    let status = ok(root, &["--json", "status"]).json();
    assert_eq!(status["name"], "WOR");
    assert_eq!(status["version"], VERSION);
    assert_eq!(status["state"], "running");
    assert_eq!(status["mode"], "autonomous");
    assert_eq!(status["initialized"], true);
    assert_eq!(status["backends"]["total"], 5);
    assert_eq!(status["backends"]["healthy"], 5);
    assert_eq!(status["backends"]["unhealthy"], 0);
    assert!(status["scheduler"]["workers"].as_u64().unwrap() >= 1);
    assert_eq!(status["principal"]["name"], "local");
    assert_eq!(status["principal"]["role"], "admin");
    assert_eq!(
        status["data_dir"].as_str(),
        Some(root.to_string_lossy().as_ref())
    );
    assert_eq!(
        status["config_path"].as_str(),
        Some(root.join("config.json").to_string_lossy().as_ref())
    );
    assert_eq!(status["ai"]["enabled"], false);
    assert!(status["startup_warnings"].as_array().unwrap().is_empty());

    let backends = ok(root, &["backends"]);
    assert!(
        backends.stdout.contains("embedded.astro"),
        "{}",
        backends.stdout
    );
    assert!(
        backends.stdout.contains("embedded.calc"),
        "{}",
        backends.stdout
    );
    assert!(
        backends.stdout.contains("embedded.shell"),
        "{}",
        backends.stdout
    );
    let backends = ok(root, &["backends", "--json"]).json();
    let ids: Vec<&str> = backends
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["descriptor"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![
            "embedded.astro",
            "embedded.browser",
            "embedded.calc",
            "embedded.files",
            "embedded.shell"
        ]
    );
    assert!(
        backends
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["descriptor"]["kind"] == "embedded")
    );

    let caps = ok(root, &["capabilities"]);
    assert!(caps.stdout.contains("math.evaluate"), "{}", caps.stdout);
    assert!(caps.stdout.contains("astro.chart"), "{}", caps.stdout);
    assert!(caps.stdout.contains("shell.exec"), "{}", caps.stdout);
    let caps = ok(root, &["caps", "--json"]).json();
    assert!(
        caps.as_array().unwrap().iter().any(
            |c| c["capability"] == "math.evaluate" && c["backends"] == json!(["embedded.calc"])
        )
    );

    let health = ok(root, &["health", "--refresh"]);
    assert!(
        health.stdout.starts_with("overall: healthy"),
        "{}",
        health.stdout
    );
    assert!(health.stdout.contains("embedded.calc"), "{}", health.stdout);
    let health = ok(root, &["health", "--json"]).json();
    assert_eq!(health["overall"], "healthy");
    assert_eq!(health["backends"].as_array().unwrap().len(), 5);

    let events = ok(root, &["events", "--limit=5", "--json"]).json();
    let events = events.as_array().unwrap();
    assert!(events.len() <= 5 && !events.is_empty());
    assert!(
        events.iter().any(|e| e["kind"] == "system_started"),
        "{events:?}"
    );
}

#[test]
fn run_math_shell_and_json_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Key=value input.
    let math = ok(root, &["run", "math.evaluate", "expression=6*7"]);
    assert_eq!(math.stdout, "42");
    assert_eq!(math.stderr, "");

    // A JSON object literal passed as one argument (no key=value parsing).
    let math = ok(
        root,
        &["run", "math.evaluate", r#"{"expression": "sqrt(81)"}"#],
    );
    assert_eq!(math.stdout, "9");

    // Non-scalar outputs render as pretty JSON.
    let astro = ok(root, &["run", "astro.sun", "date=2024-04-08"]);
    assert!(
        astro.stdout.contains(r#""sign": "Aries""#),
        "{}",
        astro.stdout
    );

    // --json returns the full task record.
    let task = ok(root, &["--json", "run", "math.evaluate", "expression=6*7"]).json();
    assert_eq!(task["capability"], "math.evaluate");
    assert_eq!(task["status"], "succeeded");
    assert_eq!(task["backend_id"], "embedded.calc");
    assert_eq!(task["requested_by"], "local");
    assert_eq!(task["output"]["formatted"], "42");
    assert!(task["id"].as_str().unwrap().starts_with("task-"));
    assert!(task["error"].is_null());

    // Backend errors fail the task and the process exits non-zero.
    let div_zero = fail(root, &["run", "math.evaluate", "expression=1/0"]);
    assert_eq!(div_zero.stdout, "");
    assert!(div_zero.stderr.contains("failed"), "{}", div_zero.stderr);
    assert!(
        div_zero.stderr.contains("division by zero"),
        "{}",
        div_zero.stderr
    );

    let div_zero = fail(root, &["--json", "run", "math.evaluate", "expression=1/0"]);
    let data = div_zero.json();
    assert_eq!(data["status"], "failed");
    assert_eq!(data["error"]["code"], "execution_failed");
    assert!(
        data["error"]["message"]
            .as_str()
            .unwrap()
            .contains("division by zero")
    );

    // Unknown capabilities, malformed input and unknown commands are errors.
    let unknown_cap = fail(root, &["run", "does.not.exist"]);
    assert!(
        unknown_cap.stderr.contains("does.not.exist"),
        "{}",
        unknown_cap.stderr
    );
    let bad_input = fail(root, &["run", "math.evaluate", "{not json"]);
    assert!(bad_input.stderr.contains("error"), "{}", bad_input.stderr);
    let bad_json = fail(
        root,
        &["run", "math.evaluate", "expression=1+1", "--timeout=0"],
    );
    assert!(bad_json.stderr.contains("timeout"), "{}", bad_json.stderr);
    let unknown_command = fail(root, &["frobnicate"]);
    assert!(
        unknown_command.stderr.contains("unknown command"),
        "{}",
        unknown_command.stderr
    );
    let missing_arg = fail(root, &["run"]);
    assert!(
        missing_arg.stderr.contains("usage"),
        "{}",
        missing_arg.stderr
    );

    // Shell execution, including non-zero exits reported as data.
    let shell = ok(
        root,
        &["run", "shell.exec", r#"{"command":"echo cli-shell-ok"}"#],
    );
    assert!(shell.stdout.contains("cli-shell-ok"), "{}", shell.stdout);
    assert!(
        shell.stdout.contains(r#""success": true"#),
        "{}",
        shell.stdout
    );
    let shell = ok(
        root,
        &[
            "--json",
            "run",
            "shell.exec",
            r#"{"command":"echo cli-shell-ok"}"#,
        ],
    )
    .json();
    assert_eq!(shell["status"], "succeeded");
    assert_eq!(shell["backend_id"], "embedded.shell");
    assert_eq!(shell["output"]["success"], true);
    assert!(
        shell["output"]["stdout"]
            .as_str()
            .unwrap()
            .contains("cli-shell-ok")
    );

    let shell_nonzero = ok(
        root,
        &["--json", "run", "shell.exec", r#"{"command":"exit 3"}"#],
    )
    .json();
    assert_eq!(shell_nonzero["status"], "succeeded");
    assert_eq!(shell_nonzero["output"]["success"], false);
    assert_eq!(shell_nonzero["output"]["exit_code"], 3);

    // Asynchronous submit / wait / show through the command language.
    let submitted = ok(
        root,
        &["submit", "math.evaluate", "expression=6*7", "--json"],
    )
    .json();
    let id = submitted["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("task-"), "{id}");
    let waited = ok(root, &["task", "wait", &id, "--json"]).json();
    assert_eq!(waited["id"], id);
    assert_eq!(waited["status"], "succeeded");
    assert_eq!(waited["output"]["formatted"], "42");

    let shown = ok(root, &["task", "show", &id, "--json"]).json();
    assert_eq!(shown["id"], id);
    assert_eq!(shown["status"], "succeeded");
    let listed = ok(root, &["tasks", "--limit=10", "--json"]).json();
    let listed = listed.as_array().unwrap();
    assert!(
        listed.len() >= 8,
        "expected several persisted tasks, got {}",
        listed.len()
    );
    assert!(listed.iter().any(|t| t["id"] == id));
    assert!(listed.iter().any(|t| t["status"] == "failed"));
    let missing = fail(root, &["task", "show", "task-doesnotexist"]);
    assert!(missing.stderr.contains("not found"), "{}", missing.stderr);

    // Tasks persist across process invocations (redb storage).
    let shown_again = ok(root, &["task", "show", &id]).json();
    assert_eq!(shown_again["status"], "succeeded");
    let events = ok(root, &["events", "--limit=1000", "--json"]).json();
    let kinds: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"task_succeeded"));
    assert!(kinds.contains(&"task_failed"));
}

#[test]
fn agent_ask_plan_and_memory_work_autonomously() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    // Rule-based planning and execution without any AI configuration.
    let asked = ok(root, &["ask", "calculate", "6", "*", "7"]);
    assert!(
        asked.stdout.contains("Plan (rules planner, 1 step)"),
        "{}",
        asked.stdout
    );
    assert!(asked.stdout.contains("succeeded: 42"), "{}", asked.stdout);

    let report = ok(
        root,
        &["ask", "calculate 6 * 7", "--session=cli-check", "--json"],
    )
    .json();
    assert_eq!(report["ok"], true);
    assert_eq!(report["goal"], "calculate 6 * 7");
    assert_eq!(report["session"], "cli-check");
    assert_eq!(report["plan"]["planner"], "rules");
    assert_eq!(report["plan"]["steps"][0]["capability"], "math.evaluate");
    assert_eq!(report["plan"]["steps"][0]["input"]["expression"], "6 * 7");
    assert_eq!(report["steps"][0]["ok"], true);
    assert_eq!(report["steps"][0]["status"], "succeeded");
    assert_eq!(report["steps"][0]["output"]["formatted"], "42");
    assert!(
        report["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 42")
    );

    // Plan without executing.
    let plan = ok(
        root,
        &[
            "plan",
            "calculate 1 + 2 and moon phase on 2024-04-08",
            "--json",
        ],
    )
    .json();
    assert_eq!(plan["planner"], "rules");
    assert_eq!(plan["steps"].as_array().unwrap().len(), 2);
    assert_eq!(plan["steps"][0]["capability"], "math.evaluate");
    assert_eq!(plan["steps"][1]["capability"], "astro.moon");
    assert_eq!(plan["steps"][1]["input"]["date"], "2024-04-08");
    assert!(plan["unresolved"].as_array().unwrap().is_empty());
    let text_plan = ok(root, &["plan", "calculate 1 + 2"]);
    assert!(
        text_plan.stdout.contains("Plan (rules planner, 1 step)"),
        "{}",
        text_plan.stdout
    );

    // Completely unplannable goals fail cleanly.
    let unplannable = fail(root, &["ask", "tell me a joke"]);
    assert!(
        unplannable.stderr.contains("planning failed"),
        "{}",
        unplannable.stderr
    );
    assert!(
        unplannable.stderr.contains("tell me a joke"),
        "{}",
        unplannable.stderr
    );
    let no_steps_text = fail(root, &["plan", "tell me a joke"]);
    assert!(
        no_steps_text.stderr.contains("No executable steps"),
        "{}",
        no_steps_text.stderr
    );
    assert!(no_steps_text.stdout.is_empty());
    let no_steps = fail(root, &["--json", "plan", "tell me a joke"]);
    let no_steps_json = no_steps.json();
    assert_eq!(no_steps_json["steps"].as_array().unwrap().len(), 0);
    assert_eq!(no_steps_json["unresolved"][0], "tell me a joke");

    // Partially plannable goals run what they can and still exit non-zero.
    let partial = fail(
        root,
        &["ask", "calculate 6 * 7 and tell me a joke", "--json"],
    )
    .json();
    assert_eq!(partial["ok"], false);
    assert_eq!(partial["plan"]["steps"].as_array().unwrap().len(), 1);
    assert_eq!(partial["plan"]["unresolved"][0], "tell me a joke");
    assert_eq!(partial["steps"][0]["ok"], true);
    assert_eq!(partial["steps"][0]["output"]["formatted"], "42");
    assert!(
        partial["summary"]
            .as_str()
            .unwrap()
            .contains("Unresolved: tell me a joke")
    );

    // Memory persists per session across process invocations.
    let sessions = ok(root, &["memory", "sessions", "--json"]).json();
    let ids: Vec<&str> = sessions
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"cli-check"), "{ids:?}");
    assert!(ids.contains(&"default"), "{ids:?}");

    let shown = ok(root, &["memory", "show", "cli-check", "--json"]).json();
    assert_eq!(shown["id"], "cli-check");
    let messages = shown["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[0]["role"], "user");
    assert_eq!(messages[0]["content"], "calculate 6 * 7");
    assert_eq!(messages[1]["role"], "assistant");
    assert!(messages[1]["content"].as_str().unwrap().contains("42"));
    let text_show = ok(root, &["memory", "show", "cli-check"]);
    assert!(
        text_show.stdout.contains("calculate 6 * 7"),
        "{}",
        text_show.stdout
    );

    // Second goal in the same session appends to the conversation.
    let second = ok(
        root,
        &["ask", "calculate 1 + 1", "--session=cli-check", "--json"],
    )
    .json();
    assert_eq!(second["ok"], true);
    assert_eq!(second["steps"][0]["output"]["formatted"], "2");
    let shown = ok(root, &["memory", "show", "cli-check", "--json"]).json();
    assert_eq!(shown["messages"].as_array().unwrap().len(), 4);

    // Clear one session, then everything.
    ok(root, &["memory", "clear", "cli-check"]);
    let sessions = ok(root, &["memory", "sessions", "--json"]).json();
    let ids: Vec<&str> = sessions
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(!ids.contains(&"cli-check"));
    assert!(ids.contains(&"default"));
    ok(root, &["memory", "clear", "--all"]);
    let sessions = ok(root, &["memory", "sessions", "--json"]).json();
    assert!(sessions.as_array().unwrap().is_empty());
    let missing = fail(root, &["memory", "show", "cli-check"]);
    assert!(
        missing.stderr.contains("not found") || missing.stderr.contains("no session"),
        "{}",
        missing.stderr
    );
}

#[test]
fn config_and_tokens_are_validated_and_persisted() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();

    let path = ok(root, &["config", "path"]);
    assert_eq!(path.stdout, root.join("config.json").to_string_lossy());
    let path_json = ok(root, &["config", "path", "--json"]).json();
    assert_eq!(
        path_json["path"].as_str(),
        Some(root.join("config.json").to_string_lossy().as_ref())
    );

    let shown = ok(root, &["config", "show", "--json"]).json();
    assert_eq!(shown["logging"]["level"], "info");
    assert_eq!(shown["ai"]["enabled"], false);
    assert_eq!(shown["security"]["anonymous_role"], "operator");
    assert_eq!(shown["routing"]["preferred"], json!({}));
    assert_eq!(shown["external_backends"], json!([]));
    let text_show = ok(root, &["config", "show"]);
    assert!(
        text_show.stdout.contains("\"scheduler\""),
        "{}",
        text_show.stdout
    );

    let workers = ok(root, &["config", "get", "scheduler.workers", "--json"]).json();
    assert_eq!(workers["key"], "scheduler.workers");
    assert!(workers["value"].as_u64().unwrap() >= 1);

    // A missing config file means defaults; `config init` writes it out.
    assert!(!root.join("config.json").exists());
    let init = ok(root, &["config", "init"]);
    assert!(
        init.stdout.contains("wrote configuration"),
        "{}",
        init.stdout
    );
    assert!(root.join("config.json").is_file());

    // Validated set persists immediately and every new process sees it.
    let set = ok(root, &["config", "set", "logging.level", "debug"]);
    assert_eq!(set.stdout, "logging.level = debug");
    let file = fs::read_to_string(root.join("config.json")).unwrap();
    assert!(file.contains("\"debug\""), "{file}");
    let get = ok(root, &["config", "get", "logging.level"]);
    assert_eq!(get.stdout, "debug");

    ok(root, &["config", "set", "ai.enabled", "true"]);
    let status = ok(root, &["status", "--json"]).json();
    assert_eq!(status["mode"], "ai-assisted");
    assert_eq!(status["ai"]["enabled"], true);
    ok(root, &["config", "set", "ai.enabled", "false"]);
    let status = ok(root, &["status", "--json"]).json();
    assert_eq!(status["mode"], "autonomous");

    // Routing preference is accepted and reflected in capabilities.
    ok(
        root,
        &[
            "config",
            "set",
            "routing.preferred.math.evaluate",
            "embedded.calc",
        ],
    );
    let caps = ok(root, &["capabilities", "--json"]).json();
    let math = caps
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["capability"] == "math.evaluate")
        .unwrap();
    assert_eq!(math["preferred"], "embedded.calc");

    // Validation failures leave the file and live config untouched.
    let before = fs::read_to_string(root.join("config.json")).unwrap();
    let bad_workers = fail(root, &["config", "set", "scheduler.workers", "0"]);
    assert!(
        bad_workers.stderr.contains("error"),
        "{}",
        bad_workers.stderr
    );
    let bad_level = fail(root, &["config", "set", "logging.level", "loud"]);
    assert!(bad_level.stderr.contains("error"), "{}", bad_level.stderr);
    let unknown_key = fail(root, &["config", "set", "no.such.key", "1"]);
    assert!(
        unknown_key.stderr.contains("unknown config key"),
        "{}",
        unknown_key.stderr
    );
    let unknown_get = fail(root, &["config", "get", "no.such.key"]);
    assert!(
        unknown_get.stderr.contains("unknown config key"),
        "{}",
        unknown_get.stderr
    );
    let bad_role = fail(root, &["config", "set", "security.anonymous_role", "root"]);
    assert!(bad_role.stderr.contains("error"), "{}", bad_role.stderr);
    assert_eq!(
        fs::read_to_string(root.join("config.json")).unwrap(),
        before
    );

    // Tokens: secret shown once, only its hash is stored.
    let created = ok(
        root,
        &["token", "create", "ci", "--role=operator", "--json"],
    )
    .json();
    let record = &created["record"];
    let token_id = record["id"].as_str().unwrap().to_string();
    let secret = created["token"].as_str().unwrap().to_string();
    assert!(token_id.starts_with("tok_"), "{token_id}");
    assert_eq!(record["name"], "ci");
    assert_eq!(record["role"], "operator");
    assert!(secret.starts_with("wor_"), "unexpected token prefix");
    assert_eq!(secret.len(), 4 + 64);
    assert!(secret[4..].chars().all(|c| c.is_ascii_hexdigit()));

    let security_json = fs::read_to_string(root.join("security.json")).unwrap();
    assert!(
        !security_json.contains(&secret),
        "plaintext token leaked to disk"
    );
    assert!(security_json.contains(&token_id), "{security_json}");
    assert!(security_json.contains("token_hash"), "{security_json}");
    // The stored hash is the SHA-256 of the secret, not the secret itself.
    assert_eq!(security_json.matches(&secret).count(), 0);

    // Listing never reveals secrets and shows only metadata.
    let listed = ok(root, &["token", "list", "--json"]).json();
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], token_id);
    assert!(listed[0].get("token").is_none());
    assert!(!ok(root, &["token", "list"]).stdout.contains(&secret));

    let viewer = ok(
        root,
        &["token", "create", "dash", "--role=viewer", "--json"],
    )
    .json();
    assert_eq!(viewer["record"]["role"], "viewer");
    let bad_role = fail(root, &["token", "create", "bad", "--role=root"]);
    assert!(
        bad_role.stderr.contains("invalid role"),
        "{}",
        bad_role.stderr
    );
    let missing_name = fail(root, &["token", "create"]);
    assert!(
        missing_name.stderr.contains("usage"),
        "{}",
        missing_name.stderr
    );

    // Revocation removes the record and its hash; unknown ids are an error.
    let revoked = ok(root, &["token", "revoke", &token_id, "--json"]).json();
    assert_eq!(revoked["id"], token_id);
    let listed = ok(root, &["token", "list", "--json"]).json();
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["name"], "dash");
    let security_json = fs::read_to_string(root.join("security.json")).unwrap();
    assert!(!security_json.contains(&token_id), "{security_json}");
    let missing = fail(root, &["token", "revoke", "tok_missing"]);
    assert!(missing.stderr.contains("not found"), "{}", missing.stderr);
}

#[test]
fn process_backend_worker_serves_shell_over_rpc() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config = json!({
        "external_backends": [{
            "id": "process.shell",
            "strategy": "process",
            "endpoint": WORKER,
            "args": [],
            "enabled": true,
            "timeout_ms": 10_000
        }],
        "routing": {"preferred": {"shell.exec": "process.shell"}}
    });
    fs::write(
        root.join("config.json"),
        serde_json::to_string_pretty(&config).unwrap(),
    )
    .unwrap();

    // The worker process is discovered at startup and exposed as a backend.
    let backends = ok(root, &["backends", "--json"]).json();
    let worker = backends
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["descriptor"]["id"] == "process.shell")
        .expect("process.shell backend registered");
    assert_eq!(worker["descriptor"]["kind"], "process");
    assert_eq!(worker["descriptor"]["name"], "Shell worker");
    assert_eq!(worker["descriptor"]["capabilities"], json!(["shell.exec"]));

    let health = ok(root, &["health", "--refresh", "--json"]).json();
    let worker_health = health["backends"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["backend_id"] == "process.shell")
        .unwrap();
    assert_eq!(worker_health["state"], "healthy", "{worker_health}");

    // The routing preference sends shell work to the worker process.
    let caps = ok(root, &["capabilities", "--json"]).json();
    let shell_cap = caps
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["capability"] == "shell.exec")
        .unwrap();
    assert_eq!(
        shell_cap["backends"],
        json!(["embedded.shell", "process.shell"])
    );
    assert_eq!(shell_cap["preferred"], "process.shell");

    let task = ok(
        root,
        &[
            "--json",
            "run",
            "shell.exec",
            r#"{"command":"echo worker-ready"}"#,
        ],
    )
    .json();
    assert_eq!(task["status"], "succeeded", "{task}");
    assert_eq!(task["backend_id"], "process.shell");
    assert_eq!(task["output"]["success"], true);
    assert!(
        task["output"]["stdout"]
            .as_str()
            .unwrap()
            .contains("worker-ready"),
        "{task}"
    );

    // A second call goes to a freshly spawned worker process as well (each
    // one-shot CLI invocation owns its core); persistent stats are covered by
    // the core integration tests.
    let task = ok(
        root,
        &[
            "--json",
            "run",
            "shell.exec",
            r#"{"command":"echo second-call"}"#,
        ],
    )
    .json();
    assert_eq!(task["status"], "succeeded");
    assert_eq!(task["backend_id"], "process.shell");
    assert!(
        task["output"]["stdout"]
            .as_str()
            .unwrap()
            .contains("second-call")
    );

    // A missing worker executable is a startup warning, never a fatal error.
    let broken = tempfile::tempdir().unwrap();
    let missing_exe = broken.path().join("does-not-exist-worker.exe");
    let config = json!({
        "external_backends": [{
            "id": "process.missing",
            "strategy": "process",
            "endpoint": missing_exe,
            "enabled": true,
            "timeout_ms": 500
        }]
    });
    fs::write(
        broken.path().join("config.json"),
        serde_json::to_string_pretty(&config).unwrap(),
    )
    .unwrap();
    let degraded = ok(broken.path(), &["run", "math.evaluate", "expression=1+1"]);
    assert_eq!(degraded.stdout, "2");
    assert!(degraded.stderr.contains("warning:"), "{}", degraded.stderr);
    assert!(
        degraded.stderr.contains("process.missing"),
        "{}",
        degraded.stderr
    );
    let status = ok(broken.path(), &["status", "--json"]).json();
    assert_eq!(status["backends"]["total"], 5);
    assert_eq!(status["startup_warnings"].as_array().unwrap().len(), 1);
    assert!(
        status["startup_warnings"][0]
            .as_str()
            .unwrap()
            .contains("process.missing")
    );
}

#[test]
fn tui_runs_scripted_when_stdin_is_not_a_terminal() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(WOR)
        .arg("--data-dir")
        .arg(dir.path())
        .arg("tui")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wor tui");
    {
        let stdin = child.stdin.as_mut().unwrap();
        stdin
            .write_all(
                b"# a comment line is ignored\n\nversion\nrun math.evaluate expression=6*7\nask calculate 6 * 7\nbogus\nexit\n",
            )
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stdout.contains("wor> version"), "{stdout}");
    assert!(stdout.contains(&format!("WOR {VERSION}")), "{stdout}");
    assert!(
        stdout.contains("wor> run math.evaluate expression=6*7"),
        "{stdout}"
    );
    assert!(stdout.contains("\n42\n"), "{stdout}");
    assert!(stdout.contains("Plan (rules planner, 1 step)"), "{stdout}");
    assert!(stdout.contains("succeeded: 42"), "{stdout}");
    assert!(stdout.contains("unknown command 'bogus'"), "{stdout}");
    // Comments, blank lines and the exit command are not echoed/executed.
    assert!(!stdout.contains("wor> exit"), "{stdout}");
    assert!(!stdout.contains("a comment line"), "{stdout}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn serve_starts_the_http_api_on_an_ephemeral_port() {
    let dir = tempfile::tempdir().unwrap();
    let mut child: Child = Command::new(WOR)
        .arg("--data-dir")
        .arg(dir.path())
        .arg("--addr")
        .arg("127.0.0.1:0")
        .arg("serve")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wor serve");
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut addr = None;
    for _ in 0..5 {
        line.clear();
        let n = reader.read_line(&mut line).expect("read serve output");
        assert!(n > 0, "server exited before printing its address");
        if let Some(rest) = line.trim().strip_prefix("WOR ")
            && let Some((_, url)) = rest.split_once("listening on http://")
        {
            addr = Some(url.to_string());
            break;
        }
    }
    let addr = addr.unwrap_or_else(|| panic!("no listening line in serve output: {line:?}"));

    // The API answers over TCP.
    let mut stream = TcpStream::connect(&addr).expect("connect to wor serve");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    stream
        .write_all(
            format!(
                "GET /api/status HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
    assert!(response.contains("\"name\":\"WOR\""), "{response}");
    assert!(response.contains("\"state\":\"running\""), "{response}");

    let _ = child.kill();
    let _ = child.wait();
}
