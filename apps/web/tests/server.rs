//! End-to-end tests of the `wor-server` binary: the `--check` startup probe
//! and a real long-running server process exercised over TCP.

use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use wor_config::Config;
use wor_core::Core;
use wor_model::Role;

const SERVER: &str = env!("CARGO_BIN_EXE_wor-server");
const VERSION: &str = env!("CARGO_PKG_VERSION");

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(args: &[&str], envs: &[(&str, &str)]) -> Run {
    let mut command = Command::new(SERVER);
    command.args(args);
    // Keep host environment variables out of the test's data directory,
    // then apply the explicit overrides for this invocation.
    command.env_remove("WOR_CONFIG").env_remove("WOR_DATA_DIR");
    command
        .env_remove("WOR_API_ADDR")
        .env_remove("WOR_STATIC_DIR");
    command
        .env_remove("WOR_CORS_ORIGIN")
        .env_remove("WOR_ANONYMOUS_ROLE");
    for (key, value) in envs {
        command.env(key, value);
    }
    let output = command.output().expect("spawn wor-server");
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    }
}

fn ok(args: &[&str], envs: &[(&str, &str)]) -> Run {
    let run = run(args, envs);
    assert_eq!(
        run.code,
        Some(0),
        "wor-server {args:?} failed\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

fn fail(args: &[&str], envs: &[(&str, &str)]) -> Run {
    let run = run(args, envs);
    assert!(
        run.code != Some(0),
        "wor-server {args:?} unexpectedly succeeded\n--- stdout ---\n{}\n--- stderr ---\n{}",
        run.stdout,
        run.stderr
    );
    run
}

struct HttpResponse {
    status: u16,
    head: String,
    body: String,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_ascii_lowercase());
        self.head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .to_ascii_lowercase()
                .eq(prefix.trim_end_matches(':'))
                .then(|| value.trim().to_string())
        })
    }
}

fn request(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).expect("connect to the server process");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some(body) = body {
        head.push_str("Content-Type: application/json\r\n");
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    if let Some(body) = body {
        stream.write_all(body.as_bytes()).unwrap();
    }
    stream.flush().unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (response_head, response_body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("malformed HTTP response: {text:?}"));
    let status: u16 = response_head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("missing status line in {response_head:?}"));
    HttpResponse {
        status,
        head: response_head.to_string(),
        body: response_body.to_string(),
    }
}

fn get(addr: &str, path: &str, token: Option<&str>) -> HttpResponse {
    request(addr, "GET", path, token, None)
}

fn post(addr: &str, path: &str, token: Option<&str>, body: &str) -> HttpResponse {
    request(addr, "POST", path, token, Some(body))
}

fn json_body(response: &HttpResponse) -> Value {
    serde_json::from_str(&response.body).unwrap_or_else(|err| {
        panic!(
            "response body was not JSON ({err}): status {} body {:?}",
            response.status, response.body
        )
    })
}

/// Kills the child process even if an assertion panics.
struct ChildGuard {
    child: Child,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child }
    }

    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

#[test]
fn check_mode_probes_the_api_and_resolves_static_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let data_dir = dir.path().join("data");

    let version = ok(&["--version"], &[]);
    assert_eq!(version.stdout, format!("wor-server {VERSION}"));
    let help = ok(&["--help"], &[]);
    assert!(help.stdout.contains("USAGE:"), "{}", help.stdout);
    assert!(help.stdout.contains("/api/commands"), "{}", help.stdout);
    assert!(help.stdout.contains("--check"), "{}", help.stdout);
    let unknown = fail(&["--bogus"], &[]);
    assert!(
        unknown.stderr.contains("unknown argument"),
        "{}",
        unknown.stderr
    );

    // Default setup: the real HTTP API is started on an ephemeral port and
    // probed over TCP; the bundled UI build is used when it exists.
    let data = data_dir.to_string_lossy().to_string();
    let check = ok(&["--data-dir", &data, "--check"], &[]);
    assert!(check.stdout.contains("server check ok"), "{}", check.stdout);
    assert!(
        check
            .stdout
            .contains("HTTP API healthy at http://127.0.0.1:"),
        "{}",
        check.stdout
    );
    assert!(check.stdout.contains("3 backend(s)"), "{}", check.stdout);
    let bundled_build = Path::new(env!("CARGO_MANIFEST_DIR")).join("ui/build");
    if bundled_build.join("index.html").is_file() {
        assert!(
            check.stdout.contains("web UI served from"),
            "{}",
            check.stdout
        );
        assert!(check.stdout.contains("ui"), "{}", check.stdout);
    } else {
        assert!(check.stdout.contains("API only"), "{}", check.stdout);
    }

    // An explicit static directory wins and is reported in the summary.
    let site = dir.path().join("site");
    fs::create_dir_all(&site).unwrap();
    fs::write(site.join("index.html"), "<html>site</html>").unwrap();
    let site_arg = site.to_string_lossy().to_string();
    let check = ok(
        &["--data-dir", &data, "--static-dir", &site_arg, "--check"],
        &[],
    );
    assert!(
        check
            .stdout
            .contains(&format!("web UI served from {site_arg}")),
        "{}",
        check.stdout
    );

    // A missing explicit directory falls through to the bundled build (or
    // API-only mode) and is never reported as the served directory.
    let missing = dir.path().join("missing-site");
    let missing_arg = missing.to_string_lossy().to_string();
    let fallback = ok(
        &["--data-dir", &data, "--static-dir", &missing_arg, "--check"],
        &[],
    );
    assert!(
        !fallback.stdout.contains("missing-site"),
        "{}",
        fallback.stdout
    );
    assert!(
        fallback.stdout.contains("server check ok"),
        "{}",
        fallback.stdout
    );

    // Static directory from the config file.
    let configured = dir.path().join("configured-site");
    fs::create_dir_all(&configured).unwrap();
    fs::write(configured.join("index.html"), "<html>configured</html>").unwrap();
    let configured_data = dir.path().join("configured-data");
    fs::create_dir_all(&configured_data).unwrap();
    fs::write(
        configured_data.join("config.json"),
        serde_json::to_string_pretty(&json!({
            "server": {"static_dir": configured.to_string_lossy()}
        }))
        .unwrap(),
    )
    .unwrap();
    let configured_arg = configured_data.to_string_lossy().to_string();
    let check = ok(&["--data-dir", &configured_arg, "--check"], &[]);
    assert!(
        check
            .stdout
            .contains(&format!("web UI served from {}", configured.display())),
        "{}",
        check.stdout
    );

    // Environment override (WOR_STATIC_DIR) is honoured too.
    let env_site = dir.path().join("env-site");
    fs::create_dir_all(&env_site).unwrap();
    fs::write(env_site.join("index.html"), "<html>env</html>").unwrap();
    let env_arg = env_site.to_string_lossy().to_string();
    let check = ok(
        &["--data-dir", &data, "--check"],
        &[("WOR_STATIC_DIR", &env_arg)],
    );
    assert!(
        check
            .stdout
            .contains(&format!("web UI served from {env_arg}")),
        "{}",
        check.stdout
    );

    // Startup warnings for broken external backends go to stderr and do not
    // fail the check.
    let warn_data = dir.path().join("warn-data");
    fs::create_dir_all(&warn_data).unwrap();
    fs::write(
        warn_data.join("config.json"),
        serde_json::to_string_pretty(&json!({
            "external_backends": [{
                "id": "remote.down",
                "strategy": "remote",
                "endpoint": "127.0.0.1:1",
                "timeout_ms": 200
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let warn_arg = warn_data.to_string_lossy().to_string();
    let check = ok(&["--data-dir", &warn_arg, "--check"], &[]);
    assert!(check.stdout.contains("server check ok"), "{}", check.stdout);
    assert!(check.stderr.contains("warning:"), "{}", check.stderr);
    assert!(check.stderr.contains("remote.down"), "{}", check.stderr);
}

#[test]
fn server_process_serves_authenticated_api_and_static_site() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let site = root.join("site");
    fs::create_dir_all(site.join("assets")).unwrap();
    fs::write(
        site.join("index.html"),
        "<!doctype html><html><body><div id=\"app\">wor ui test</div></body></html>",
    )
    .unwrap();
    fs::write(site.join("assets/app.js"), "console.log('wor ui test');").unwrap();

    // The data directory uses token-only remote access (anonymous role none).
    fs::write(
        root.join("config.json"),
        serde_json::to_string_pretty(&json!({
            "server": {"static_dir": site.to_string_lossy()}
        }))
        .unwrap(),
    )
    .unwrap();
    // Adjust the security policy before creating tokens in the same data dir.
    let config_path = root.join("config.json");
    let mut config = Config::load(Some(&config_path), Some(root)).unwrap();
    config.security.anonymous_role = "none".to_string();
    config.save().unwrap();
    // Tokens are persisted (hashed) in `security.json`; the plaintext secrets
    // are shown only once, so keep them here for the HTTP checks below.
    let core = Core::bootstrap(Config::load(Some(&config_path), Some(root)).unwrap()).unwrap();
    core.initialize().unwrap();
    let (_admin_record, _admin_token) = core.create_token("admin-http", Role::Admin).unwrap();
    let (_viewer_record, viewer_token) = core.create_token("viewer-http", Role::Viewer).unwrap();
    let (_operator_record, operator_token) =
        core.create_token("operator-http", Role::Operator).unwrap();
    core.shutdown().unwrap();
    drop(core);

    let root_arg = root.to_string_lossy().to_string();
    let site_arg = site.to_string_lossy().to_string();
    let mut child = Command::new(SERVER)
        .arg("--data-dir")
        .arg(&root_arg)
        .arg("--addr")
        .arg("127.0.0.1:0")
        .arg("--static-dir")
        .arg(&site_arg)
        .arg("--cors-origin")
        .arg("http://ui.example.test")
        .env_remove("WOR_CONFIG")
        .env_remove("WOR_DATA_DIR")
        .env_remove("WOR_API_ADDR")
        .env_remove("WOR_STATIC_DIR")
        .env_remove("WOR_CORS_ORIGIN")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn wor-server");
    let stdout = child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);

    let mut listening = String::new();
    reader.read_line(&mut listening).unwrap();
    let addr = listening
        .trim()
        .strip_prefix(&format!("WOR {VERSION} server listening on http://"))
        .unwrap_or_else(|| panic!("unexpected first line: {listening:?}"))
        .to_string();
    assert!(addr.starts_with("127.0.0.1:"), "{addr}");
    let mut serving = String::new();
    reader.read_line(&mut serving).unwrap();
    assert!(
        serving.contains(&format!("serving web UI from {site_arg}")),
        "{serving}"
    );

    let mut server = ChildGuard::new(child);

    // Authentication: no token or a bad token is rejected.
    let anonymous = get(&addr, "/api/status", None);
    assert_eq!(anonymous.status, 401, "{}", anonymous.body);
    assert_eq!(json_body(&anonymous)["error"]["code"], "unauthorized");
    let bogus = get(&addr, "/api/status", Some("wor_deadbeef"));
    assert_eq!(bogus.status, 401);

    // Viewer: read-only.
    let viewer_status = get(&addr, "/api/status", Some(&viewer_token));
    assert_eq!(viewer_status.status, 200, "{}", viewer_status.body);
    let status = json_body(&viewer_status);
    assert_eq!(status["name"], "WOR");
    assert_eq!(status["state"], "running");
    assert_eq!(status["principal"]["name"], "viewer-http");
    assert_eq!(status["principal"]["role"], "viewer");
    assert_eq!(
        viewer_status
            .header("access-control-allow-origin")
            .as_deref(),
        Some("http://ui.example.test")
    );

    let health = get(&addr, "/api/health?refresh=1", Some(&viewer_token));
    assert_eq!(health.status, 200);
    let health = json_body(&health);
    assert_eq!(health["overall"], "healthy");
    assert_eq!(health["backends"].as_array().unwrap().len(), 3);

    let denied = post(
        &addr,
        "/api/tasks",
        Some(&viewer_token),
        r#"{"capability":"math.evaluate","input":{"expression":"6*7"}}"#,
    );
    assert_eq!(denied.status, 403, "{}", denied.body);
    assert_eq!(json_body(&denied)["error"]["code"], "forbidden");

    // Operator: commands and tasks work through the real server process.
    let command = post(
        &addr,
        "/api/commands",
        Some(&operator_token),
        r#"{"input":"run math.evaluate expression=6*7"}"#,
    );
    assert_eq!(command.status, 200, "{}", command.body);
    let command = json_body(&command);
    assert_eq!(command["ok"], true);
    assert_eq!(command["output"], "42");

    let task = post(
        &addr,
        "/api/tasks?wait=true",
        Some(&operator_token),
        r#"{"capability":"math.evaluate","input":{"expression":"6*7"}}"#,
    );
    assert_eq!(task.status, 200, "{}", task.body);
    let task = json_body(&task);
    assert_eq!(task["status"], "succeeded");
    assert_eq!(task["output"]["formatted"], "42");
    assert_eq!(task["requested_by"], "operator-http");
    let task_id = task["id"].as_str().unwrap().to_string();

    let fetched = get(&addr, &format!("/api/tasks/{task_id}"), Some(&viewer_token));
    assert_eq!(fetched.status, 200);
    assert_eq!(json_body(&fetched)["id"], task_id);
    // Two tasks exist: the `run` command above plus the submitted task.
    let listed = get(&addr, "/api/tasks?limit=5", Some(&viewer_token));
    assert_eq!(listed.status, 200);
    let listed = json_body(&listed);
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().any(|t| t["id"] == task_id));
    let events = get(&addr, "/api/events?limit=10", Some(&viewer_token));
    assert_eq!(events.status, 200);
    assert!(!json_body(&events).as_array().unwrap().is_empty());

    // The task is persisted: a separate CLI/core reading the same data dir
    // would find it, and the running server answers for it by id.

    // Static site, SPA fallback and CORS.
    let index = get(&addr, "/", None);
    assert_eq!(index.status, 200);
    assert_eq!(
        index.header("content-type").as_deref(),
        Some("text/html; charset=utf-8")
    );
    assert!(index.body.contains("wor ui test"));
    assert_eq!(
        index.header("access-control-allow-origin").as_deref(),
        Some("http://ui.example.test")
    );
    let spa = get(&addr, "/tasks/overview", None);
    assert_eq!(spa.status, 200);
    assert!(spa.body.contains("wor ui test"));
    let asset = get(&addr, "/assets/app.js", None);
    assert_eq!(asset.status, 200);
    assert_eq!(
        asset.header("content-type").as_deref(),
        Some("text/javascript; charset=utf-8")
    );
    assert!(asset.body.contains("wor ui test"));
    let missing_asset = get(&addr, "/assets/missing.js", None);
    assert_eq!(missing_asset.status, 404);

    // API errors.
    let unknown = get(&addr, "/api/nope", Some(&viewer_token));
    assert_eq!(unknown.status, 404);
    assert_eq!(json_body(&unknown)["error"]["code"], "not_found");
    let wrong_method = get(&addr, "/api/commands", Some(&viewer_token));
    assert_eq!(wrong_method.status, 405);
    assert_eq!(
        json_body(&wrong_method)["error"]["code"],
        "method_not_allowed"
    );
    let malformed = post(&addr, "/api/commands", Some(&operator_token), "{oops");
    assert_eq!(malformed.status, 400);
    assert_eq!(json_body(&malformed)["error"]["code"], "invalid_input");

    // CORS preflight.
    let preflight = request(&addr, "OPTIONS", "/api/status", None, None);
    assert_eq!(preflight.status, 204);
    assert_eq!(
        preflight.header("access-control-allow-origin").as_deref(),
        Some("http://ui.example.test")
    );

    server.stop();

    // A second server cannot bind the same already-used port, but can bind a
    // fresh ephemeral one and see the persisted task from the first process.
    let mut second = ChildGuard::new(
        Command::new(SERVER)
            .arg("--data-dir")
            .arg(&root_arg)
            .arg("--addr")
            .arg("127.0.0.1:0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn second wor-server"),
    );
    let stdout = second.child.stdout.take().unwrap();
    let mut reader = BufReader::new(stdout);
    let mut listening = String::new();
    reader.read_line(&mut listening).unwrap();
    let second_addr = listening
        .trim()
        .strip_prefix(&format!("WOR {VERSION} server listening on http://"))
        .unwrap_or_else(|| panic!("unexpected first line: {listening:?}"))
        .to_string();
    // The second process uses the persisted config (anonymous role none) and
    // the persisted tokens and task.
    let fetched = get(
        &second_addr,
        &format!("/api/tasks/{task_id}"),
        Some(&operator_token),
    );
    assert_eq!(fetched.status, 200, "{}", fetched.body);
    let fetched = json_body(&fetched);
    assert_eq!(fetched["id"], task_id);
    assert_eq!(fetched["status"], "succeeded");
    assert_eq!(fetched["output"]["formatted"], "42");
    second.stop();
}
