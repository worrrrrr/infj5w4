//! End-to-end tests of the network-facing boundaries of the core:
//!
//! * the HTTP/JSON API (`wor_interface::http`) mounted on top of `SystemApi`,
//! * out-of-process backends: a remote TCP backend and a process backend
//!   served by a real worker executable (`wor-rpc-worker-fixture`).
//!
//! Everything talks over real sockets/pipes; only the remote fixture backend
//! is a small in-test backend, and it still speaks the real RPC protocol.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use wor_command::CommandContext;
use wor_config::{Config, ExternalBackendConfig};
use wor_core::Core;
use wor_interface::http::{HttpConfig, ServerHandle, spawn};
use wor_interface::rpc::{RpcRequest, encode_response, handle_rpc_request};
use wor_interface::{Backend, BackendContext, BackendError};
use wor_model::{
    BackendKind, Capability, HealthState, SystemHealth, Task, TaskRequest, TaskStatus,
};

const WORKER_FIXTURE: &str = env!("CARGO_BIN_EXE_wor-rpc-worker-fixture");

fn test_config(dir: &std::path::Path) -> Config {
    let data_dir = dir.join("data");
    let mut config = Config {
        data_dir: data_dir.clone(),
        path: Some(data_dir.join("config.json")),
        ..Default::default()
    };
    config.scheduler.workers = 2;
    config.scheduler.task_timeout_ms = 8_000;
    config
}

fn cap(name: &str) -> Capability {
    Capability::new(name).expect("valid capability")
}

// ---------------------------------------------------------------------------
// Minimal HTTP client
// ---------------------------------------------------------------------------

struct HttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|err| {
            panic!(
                "response (status {}) was not JSON: {err}: {}",
                self.status,
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }
}

fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> HttpResponse {
    let mut stream = TcpStream::connect(addr).expect("connect to HTTP server");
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
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .unwrap_or_else(|| {
            panic!(
                "response had no header terminator: {}",
                String::from_utf8_lossy(&raw)
            )
        });
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().expect("status line");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("invalid status line: {status_line}"));
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    HttpResponse {
        status,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

fn get(addr: SocketAddr, path: &str, token: Option<&str>) -> HttpResponse {
    request(addr, "GET", path, token, None)
}

fn post(addr: SocketAddr, path: &str, token: Option<&str>, body: &str) -> HttpResponse {
    request(addr, "POST", path, token, Some(body))
}

fn start_http(core: &Core, config: HttpConfig) -> ServerHandle {
    spawn(wor_core::system_api(core), config).expect("HTTP server starts")
}

fn error_code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or("")
}

// ---------------------------------------------------------------------------
// Fixtures for the external backend tests
// ---------------------------------------------------------------------------

struct RemoteEchoBackend;

impl Backend for RemoteEchoBackend {
    fn descriptor(&self) -> wor_model::BackendDescriptor {
        wor_model::BackendDescriptor::new(
            "embedded.remote.echo",
            "Remote Echo",
            "0.1.0",
            BackendKind::Embedded,
            "echo backend served over TCP",
            vec![cap("echo.remote")],
        )
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        if task.capability.as_str() != "echo.remote" {
            return Err(BackendError::unsupported("only echo.remote is supported"));
        }
        Ok(json!({"echo": task.input, "via": "rpc"}))
    }

    fn health(&self) -> wor_model::HealthReport {
        wor_model::HealthReport::healthy("remote fixture ready")
    }
}

/// Tiny stateless TCP RPC server: one request line per connection.
struct RpcTestServer {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl RpcTestServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind RPC test server");
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop);
        let join = thread::spawn(move || {
            let backend = RemoteEchoBackend;
            let ctx = BackendContext::default();
            while !stop_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _peer)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let Ok(clone) = stream.try_clone() else {
                            continue;
                        };
                        let mut reader = BufReader::new(clone);
                        let mut line = String::new();
                        match reader.read_line(&mut line) {
                            Ok(n) if n > 0 => {
                                if let Ok(request) = serde_json::from_str::<RpcRequest>(line.trim())
                                {
                                    let response = handle_rpc_request(&backend, &ctx, &request);
                                    let _ = stream.write_all(encode_response(&response).as_bytes());
                                    let _ = stream.flush();
                                }
                            }
                            _ => {}
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            stop,
            join: Some(join),
        }
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for RpcTestServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn external(
    id: &str,
    strategy: &str,
    endpoint: &str,
    enabled: bool,
    timeout_ms: Option<u64>,
) -> ExternalBackendConfig {
    ExternalBackendConfig {
        id: id.to_string(),
        strategy: strategy.to_string(),
        endpoint: endpoint.to_string(),
        args: Vec::new(),
        enabled,
        timeout_ms,
    }
}

// ---------------------------------------------------------------------------
// HTTP API tests
// ---------------------------------------------------------------------------

#[test]
fn http_api_serves_health_status_commands_and_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let handle = start_http(&core, HttpConfig::new("127.0.0.1:0"));
    let addr = handle.local_addr();

    // Status and health.
    let status = get(addr, "/api/status", None);
    assert_eq!(status.status, 200);
    assert_eq!(
        status.header("content-type"),
        Some("application/json; charset=utf-8")
    );
    let status = status.json();
    assert_eq!(status["name"], "WOR");
    assert_eq!(status["state"], "running");
    assert_eq!(status["mode"], "autonomous");
    assert_eq!(status["backends"]["total"], 5);
    assert_eq!(status["backends"]["healthy"], 5);
    // Without a token the default anonymous role (operator) applies over HTTP.
    assert_eq!(status["principal"]["name"], "anonymous");
    assert_eq!(status["principal"]["role"], "operator");
    assert_eq!(status["principal"]["source"], "anonymous");
    assert!(status["startup_warnings"].as_array().unwrap().is_empty());

    let health = get(addr, "/api/health?refresh=1", None);
    assert_eq!(health.status, 200);
    let health: SystemHealth = serde_json::from_value(health.json()).unwrap();
    assert_eq!(health.overall, HealthState::Healthy);
    assert_eq!(health.backends.len(), 5);
    assert!(
        health
            .backends
            .iter()
            .all(|b| b.state == HealthState::Healthy)
    );

    // Backends and capabilities.
    let backends = get(addr, "/api/backends", None).json();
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
    let capabilities = get(addr, "/api/capabilities", None).json();
    let caps = capabilities.as_array().unwrap();
    let math = caps
        .iter()
        .find(|c| c["capability"] == "math.evaluate")
        .expect("math.evaluate capability listed");
    assert_eq!(math["backends"], json!(["embedded.calc"]));
    assert!(caps.iter().any(|c| c["capability"] == "astro.moon"));
    assert!(caps.iter().any(|c| c["capability"] == "shell.exec"));

    // A shared-language command executed through HTTP.
    let command = post(
        addr,
        "/api/commands",
        None,
        r#"{"input":"run math.evaluate expression=6*7"}"#,
    );
    assert_eq!(command.status, 200);
    let command = command.json();
    assert_eq!(command["ok"], true);
    assert_eq!(command["output"], "42");

    let unknown = post(
        addr,
        "/api/commands",
        None,
        r#"{"input":"no such command"}"#,
    );
    assert_eq!(unknown.status, 200);
    let unknown = unknown.json();
    assert_eq!(unknown["ok"], false);
    assert!(
        unknown["output"]
            .as_str()
            .unwrap()
            .contains("unknown command")
    );

    // Submitting a task returns 202 with the queued/running task.
    let submitted = post(
        addr,
        "/api/tasks",
        None,
        r#"{"capability":"math.evaluate","input":{"expression":"6 * 7"}}"#,
    );
    assert_eq!(submitted.status, 202);
    let submitted = submitted.json();
    let task_id = submitted["id"].as_str().unwrap().to_string();
    assert!(task_id.starts_with("task-"), "{task_id}");
    assert_eq!(task_id.len(), "task-".len() + 12);
    assert_eq!(submitted["capability"], "math.evaluate");
    assert_eq!(submitted["requested_by"], "anonymous");

    // Waiting for it returns the completed task.
    let waited = post(
        addr,
        &format!("/api/tasks/{task_id}/wait?timeout_ms=10000"),
        None,
        "",
    );
    assert_eq!(waited.status, 200);
    let waited = waited.json();
    assert_eq!(waited["status"], "succeeded");
    assert_eq!(waited["backend_id"], "embedded.calc");
    assert_eq!(waited["output"]["formatted"], "42");

    // `?wait=true` on submission returns 200 with a terminal task.
    let synchronous = post(
        addr,
        "/api/tasks?wait=true",
        None,
        r#"{"capability":"astro.sun","input":{"date":"2024-04-08"}}"#,
    );
    assert_eq!(synchronous.status, 200);
    let synchronous = synchronous.json();
    assert_eq!(synchronous["status"], "succeeded");
    assert_eq!(synchronous["output"]["sun"]["sign"], "Aries");

    // Task listing, lookup and a domain failure.
    let failing = post(
        addr,
        "/api/tasks?wait=true",
        None,
        r#"{"capability":"math.evaluate","input":{"expression":"1 / 0"}}"#,
    );
    assert_eq!(failing.status, 200);
    let failing = failing.json();
    assert_eq!(failing["status"], "failed");
    assert_eq!(failing["error"]["code"], "execution_failed");
    assert!(
        failing["error"]["message"]
            .as_str()
            .unwrap()
            .contains("division by zero")
    );

    // Four tasks in total: the command above plus the three POSTed tasks.
    let listed = get(addr, "/api/tasks?limit=10", None).json();
    let tasks = listed.as_array().unwrap();
    assert_eq!(tasks.len(), 4);
    assert!(
        tasks
            .iter()
            .any(|t| t["id"] == task_id && t["status"] == "succeeded")
    );
    assert!(tasks.iter().any(|t| t["status"] == "failed"));
    let single = get(addr, &format!("/api/tasks/{task_id}"), None);
    assert_eq!(single.status, 200);
    assert_eq!(single.json()["id"], task_id);
    assert_eq!(single.json()["status"], "succeeded");

    // Events.
    let events = get(addr, "/api/events?limit=5", None).json();
    let events = events.as_array().unwrap();
    assert_eq!(events.len(), 5);
    assert!(
        events
            .iter()
            .all(|e| e["kind"].is_string() && e["timestamp_ms"].is_i64())
    );
    let all_events = get(addr, "/api/events?limit=500", None).json();
    assert!(
        all_events
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "task_failed")
    );

    // Errors: unknown task, malformed body, unknown route, wrong method.
    let missing = get(addr, "/api/tasks/task_missing", None);
    assert_eq!(missing.status, 404);
    assert_eq!(error_code(&missing.json()), "not_found");

    let malformed = post(addr, "/api/tasks", None, "{not json");
    assert_eq!(malformed.status, 400);
    assert_eq!(error_code(&malformed.json()), "invalid_input");

    let empty = post(addr, "/api/commands", None, "");
    assert_eq!(empty.status, 400);
    assert_eq!(error_code(&empty.json()), "invalid_input");

    let no_route = get(addr, "/api/does-not-exist", None);
    assert_eq!(no_route.status, 404);
    assert_eq!(error_code(&no_route.json()), "not_found");

    let wrong_method = get(addr, "/api/commands", None);
    assert_eq!(wrong_method.status, 405);
    assert_eq!(error_code(&wrong_method.json()), "method_not_allowed");

    let wrong_method = request(addr, "DELETE", "/api/status", None, None);
    assert_eq!(wrong_method.status, 405);
    assert_eq!(error_code(&wrong_method.json()), "method_not_allowed");

    handle.shutdown();
    core.shutdown().unwrap();
}

#[test]
fn http_auth_roles_cors_and_static_files() {
    let dir = tempfile::tempdir().unwrap();
    let static_dir = dir.path().join("site");
    fs::create_dir_all(static_dir.join("assets")).unwrap();
    fs::write(
        static_dir.join("index.html"),
        "<!doctype html><title>WOR test</title><div id=\"app\">hello</div>",
    )
    .unwrap();
    fs::write(
        static_dir.join("assets/app.js"),
        "console.log('wor test asset');",
    )
    .unwrap();
    // A secret next to (not inside) the static root must never be served.
    fs::write(dir.path().join("secret.txt"), "top secret").unwrap();

    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let (_, admin_token) = core
        .create_token("admin-ci", wor_model::Role::Admin)
        .unwrap();
    let (_, viewer_token) = core
        .create_token("viewer-ci", wor_model::Role::Viewer)
        .unwrap();
    let (_, operator_token) = core
        .create_token("operator-ci", wor_model::Role::Operator)
        .unwrap();
    let revoked = core
        .create_token("revoked-ci", wor_model::Role::Admin)
        .unwrap();
    core.revoke_token(&revoked.0.id).unwrap();

    let http = start_http(
        &core,
        HttpConfig::new("127.0.0.1:0")
            .with_static_dir(&static_dir)
            .with_cors_origin(Some("https://console.example.test".to_string())),
    );
    let addr = http.local_addr();

    // Default anonymous role is operator, but this test switches to `none`
    // so every API call needs a token. (`/api/status` picks up live config.)
    core.set_config_value("security.anonymous_role", "none")
        .unwrap();

    let anonymous = get(addr, "/api/status", None);
    assert_eq!(anonymous.status, 401);
    assert_eq!(error_code(&anonymous.json()), "unauthorized");
    assert!(
        anonymous.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("token")
    );

    let bogus = get(addr, "/api/status", Some("wor_not-a-real-token"));
    assert_eq!(bogus.status, 401);
    let revoked_secret = revoked.1;
    let revoked_response = get(addr, "/api/status", Some(&revoked_secret));
    assert_eq!(revoked_response.status, 401);

    // Viewer can read, but cannot submit tasks or run commands.
    let viewer_status = get(addr, "/api/status", Some(&viewer_token));
    assert_eq!(viewer_status.status, 200);
    let body = viewer_status.json();
    assert_eq!(body["principal"]["name"], "viewer-ci");
    assert_eq!(body["principal"]["role"], "viewer");
    assert_eq!(body["principal"]["source"], "token");

    let denied = post(
        addr,
        "/api/tasks",
        Some(&viewer_token),
        r#"{"capability":"math.evaluate","input":{"expression":"1 + 1"}}"#,
    );
    assert_eq!(denied.status, 403);
    assert_eq!(error_code(&denied.json()), "forbidden");
    assert!(
        denied.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("execute")
    );

    // Commands are readable by viewers, but privileged commands are refused
    // by the core's own permission checks inside the command response.
    let viewer_command = post(
        addr,
        "/api/commands",
        Some(&viewer_token),
        r#"{"input":"run math.evaluate expression=1+1"}"#,
    );
    assert_eq!(viewer_command.status, 200);
    let viewer_command = viewer_command.json();
    assert_eq!(viewer_command["ok"], false);
    assert!(
        viewer_command["output"]
            .as_str()
            .unwrap()
            .contains("permission denied"),
        "{viewer_command}"
    );
    let viewer_read = post(
        addr,
        "/api/commands",
        Some(&viewer_token),
        r#"{"input":"status"}"#,
    );
    assert_eq!(viewer_read.status, 200);
    assert_eq!(viewer_read.json()["ok"], true);
    assert_eq!(viewer_read.json()["data"]["principal"]["role"], "viewer");

    // Operator can execute tasks and run commands.
    let operator_task = post(
        addr,
        "/api/tasks?wait=true",
        Some(&operator_token),
        r#"{"capability":"math.evaluate","input":{"expression":"2 + 2"}}"#,
    );
    assert_eq!(operator_task.status, 200);
    let operator_task = operator_task.json();
    assert_eq!(operator_task["status"], "succeeded");
    assert_eq!(operator_task["requested_by"], "operator-ci");

    let operator_command = post(
        addr,
        "/api/commands",
        Some(&operator_token),
        r#"{"input":"run math.evaluate expression=3*3"}"#,
    );
    assert_eq!(operator_command.status, 200);
    assert_eq!(operator_command.json()["output"], "9");

    // Admin can manage tokens through the shared command language...
    let token_command = post(
        addr,
        "/api/commands",
        Some(&admin_token),
        r#"{"input":"token create dashboard --role=operator"}"#,
    );
    assert_eq!(token_command.status, 200);
    assert_eq!(token_command.json()["ok"], true);
    // ...but operators cannot.
    let denied_token = post(
        addr,
        "/api/commands",
        Some(&operator_token),
        r#"{"input":"token list"}"#,
    );
    assert_eq!(denied_token.status, 200);
    assert_eq!(denied_token.json()["ok"], false);

    // Token auth also gates the static site? No: static files are public
    // assets and are served without touching the API.
    let index = get(addr, "/", None);
    assert_eq!(index.status, 200);
    assert_eq!(
        index.header("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert!(index.text().contains("WOR test"));
    assert_eq!(
        index.header("access-control-allow-origin"),
        Some("https://console.example.test")
    );
    assert_eq!(index.header("cache-control"), Some("no-cache"));

    let asset = get(addr, "/assets/app.js", None);
    assert_eq!(asset.status, 200);
    assert_eq!(
        asset.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert!(asset.text().contains("wor test asset"));

    // SPA fallback for extension-less client-side routes.
    let spa = get(addr, "/tasks/overview", None);
    assert_eq!(spa.status, 200);
    assert!(spa.text().contains("WOR test"));

    // Missing assets and traversal attempts do not leak files.
    for path in [
        "/assets/missing.js",
        "/../secret.txt",
        "/%2e%2e/secret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/..%5csecret.txt",
    ] {
        let response = get(addr, path, Some(&admin_token));
        assert_eq!(response.status, 404, "path {path} should not be served");
        assert!(
            !response.text().contains("top secret"),
            "path {path} leaked a file"
        );
    }

    // CORS preflight.
    let preflight = request(addr, "OPTIONS", "/api/status", None, None);
    assert_eq!(preflight.status, 204);
    assert_eq!(
        preflight.header("access-control-allow-origin"),
        Some("https://console.example.test")
    );
    assert!(
        preflight
            .header("access-control-allow-methods")
            .unwrap()
            .contains("POST")
    );

    // API error responses carry CORS headers too, and never get cached.
    let anonymous = get(addr, "/api/status", None);
    assert_eq!(anonymous.status, 401);
    assert_eq!(
        anonymous.header("access-control-allow-origin"),
        Some("https://console.example.test")
    );
    assert_eq!(anonymous.header("cache-control"), Some("no-store"));
    let body = anonymous.json();
    assert_eq!(body["error"]["code"], "unauthorized");
    assert!(!body["error"]["message"].as_str().unwrap().is_empty());

    http.shutdown();
    core.shutdown().unwrap();
}

// ---------------------------------------------------------------------------
// Remote backend tests
// ---------------------------------------------------------------------------

#[test]
fn remote_backend_executes_over_rpc_and_isolates_failures() {
    let dir = tempfile::tempdir().unwrap();
    let mut rpc = RpcTestServer::start();
    let remote_addr = rpc.addr.to_string();

    let mut config = test_config(dir.path());
    let missing = dir.path().join("no-such-worker.exe");
    config.external_backends = vec![
        external("remote.echo", "remote", &remote_addr, true, Some(2_000)),
        // Unreachable remote service: must become a startup warning.
        external("remote.down", "remote", "127.0.0.1:1", true, Some(300)),
        // Missing worker executable: must become a startup warning.
        external(
            "process.missing",
            "process",
            &missing.to_string_lossy(),
            true,
            Some(1_000),
        ),
        // Disabled entries are ignored completely.
        external("remote.disabled", "remote", &remote_addr, false, None),
    ];
    let core = Core::bootstrap(config).unwrap();

    let ids: Vec<String> = core
        .backends()
        .into_iter()
        .map(|b| b.descriptor.id)
        .collect();
    assert_eq!(
        ids,
        vec![
            "embedded.astro",
            "embedded.browser",
            "embedded.calc",
            "embedded.files",
            "embedded.shell",
            "remote.echo"
        ]
    );
    let warnings = core.startup_warnings();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("remote.down")));
    assert!(warnings.iter().any(|w| w.contains("process.missing")));
    assert!(
        warnings
            .iter()
            .all(|w| !w.contains("remote.disabled") && !w.contains("remote.echo"))
    );

    let remote = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "remote.echo")
        .unwrap();
    assert_eq!(remote.descriptor.kind, BackendKind::Remote);
    assert_eq!(remote.descriptor.name, "Remote Echo");
    assert_eq!(remote.descriptor.capabilities, vec![cap("echo.remote")]);
    assert!(remote.stats.tasks_total == 0);

    core.initialize().unwrap();

    // The remote backend participates in capabilities and routing.
    let caps = core.capabilities();
    let echo_cap = caps
        .iter()
        .find(|c| c.capability.as_str() == "echo.remote")
        .expect("echo.remote listed");
    assert_eq!(echo_cap.backends, vec!["remote.echo"]);

    let first = core
        .execute_task(
            TaskRequest::new(cap("echo.remote"), json!({"msg": "over tcp"})),
            Some("remote-test".into()),
        )
        .unwrap();
    assert_eq!(first.status, TaskStatus::Succeeded, "{:?}", first.error);
    assert_eq!(first.backend_id.as_deref(), Some("remote.echo"));
    assert_eq!(first.output.as_ref().unwrap()["echo"]["msg"], "over tcp");
    assert_eq!(first.output.as_ref().unwrap()["via"], "rpc");

    // The same backend can be driven through the shared command language.
    // External capabilities require the session to be switched to full_access
    // (workspace_write blocks them by default).
    let ctx = CommandContext::local();
    let blocked = core.execute_line(&ctx, r#"run echo.remote {"msg":"blocked"}"#);
    assert!(!blocked.ok);
    assert!(
        blocked.output.contains("blocked by workspace_write"),
        "{}",
        blocked.output
    );
    let ack = core.execute_line(&ctx, "permission set full_access --confirm");
    assert!(ack.ok, "{}", ack.output);
    let line = core.execute_line(&ctx, r#"run echo.remote {"msg":"from command"}"#);
    assert!(line.ok, "{}", line.output);
    assert!(line.output.contains("from command"), "{}", line.output);

    let health = core.health(true);
    let remote_health = health
        .backends
        .iter()
        .find(|b| b.backend_id == "remote.echo")
        .unwrap();
    assert_eq!(remote_health.state, HealthState::Healthy);
    assert_eq!(health.overall, HealthState::Healthy);

    // Take the remote service down: the task fails cleanly and marks the
    // backend unhealthy; other backends keep working.
    rpc.stop();
    let failed = core
        .execute_task(
            TaskRequest::new(cap("echo.remote"), json!({"msg": "while down"})),
            None,
        )
        .unwrap();
    assert_eq!(failed.status, TaskStatus::Failed);
    assert_eq!(failed.backend_id.as_deref(), Some("remote.echo"));
    let error = failed.error.expect("task failed with an error");
    assert_eq!(error.code, "unavailable");
    assert!(error.message.contains(&remote_addr), "{}", error.message);

    let health = core.health(false);
    let remote_health = health
        .backends
        .iter()
        .find(|b| b.backend_id == "remote.echo")
        .unwrap();
    assert_eq!(remote_health.state, HealthState::Unhealthy);
    assert!(remote_health.message.contains(&remote_addr));
    assert_eq!(health.overall, HealthState::Degraded);

    // A refresh confirms the backend is still down.
    let refreshed = core.health(true);
    assert_eq!(
        refreshed
            .backends
            .iter()
            .find(|b| b.backend_id == "remote.echo")
            .unwrap()
            .state,
        HealthState::Unhealthy
    );
    assert_eq!(refreshed.overall, HealthState::Degraded);

    // With no operational provider, new requests fail fast without hanging.
    let fast_fail = core
        .execute_task(
            TaskRequest::new(cap("echo.remote"), json!({"msg": "again"})),
            None,
        )
        .unwrap();
    assert_eq!(fast_fail.status, TaskStatus::Failed);
    let error = fast_fail.error.expect("task failed with an error");
    assert_eq!(error.code, "unavailable");
    assert!(
        error.message.contains("no operational backend"),
        "{}",
        error.message
    );

    // Unrelated capabilities are unaffected by the remote outage.
    let math = core
        .execute_task(
            TaskRequest::new(cap("math.evaluate"), json!({"expression": "6 * 7"})),
            None,
        )
        .unwrap();
    assert_eq!(math.status, TaskStatus::Succeeded);
    assert_eq!(math.output.as_ref().unwrap()["formatted"], "42");

    // Health events recorded the outage.
    let events = core.events(500).unwrap();
    assert!(events.iter().any(|event| {
        event.kind.as_str() == "backend_health_changed"
            && event.data["backend_id"] == "remote.echo"
            && event.data["state"] == "unhealthy"
    }));
    let health_events = events
        .iter()
        .filter(|event| {
            event.kind.as_str() == "backend_health_changed"
                && event.data["backend_id"] == "remote.echo"
        })
        .count();
    assert!(health_events >= 1);

    core.shutdown().unwrap();
}

// ---------------------------------------------------------------------------
// Process backend tests
// ---------------------------------------------------------------------------

#[test]
fn process_backend_runs_worker_crashes_and_respawns() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path());
    config.external_backends = vec![external(
        "process.fixture",
        "process",
        WORKER_FIXTURE,
        true,
        Some(5_000),
    )];
    let core = Core::bootstrap(config).unwrap();
    assert!(
        core.startup_warnings().is_empty(),
        "{:?}",
        core.startup_warnings()
    );

    let process = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "process.fixture")
        .expect("process backend registered");
    assert_eq!(process.descriptor.kind, BackendKind::Process);
    assert_eq!(process.descriptor.name, "Fixture Echo");
    assert_eq!(process.descriptor.capabilities, vec![cap("fixture.echo")]);

    core.initialize().unwrap();

    let echo = |input: Value| {
        core.execute_task(
            TaskRequest::new(cap("fixture.echo"), input),
            Some("process-test".into()),
        )
        .unwrap()
    };

    // A normal call goes over stdio to the worker process.
    let first = echo(json!({"msg": "one"}));
    assert_eq!(first.status, TaskStatus::Succeeded, "{:?}", first.error);
    assert_eq!(first.backend_id.as_deref(), Some("process.fixture"));
    let output = first.output.as_ref().unwrap();
    assert_eq!(output["echo"]["msg"], "one");
    let pid_one = output["pid"].as_u64().expect("worker reports its pid");
    assert_ne!(
        pid_one,
        std::process::id() as u64,
        "must run out of process"
    );

    // The worker process is persistent across calls.
    let second = echo(json!({"msg": "two"}));
    assert_eq!(second.status, TaskStatus::Succeeded);
    assert_eq!(second.output.as_ref().unwrap()["echo"]["msg"], "two");
    assert_eq!(
        second.output.as_ref().unwrap()["pid"].as_u64(),
        Some(pid_one)
    );

    // Domain errors are returned by the worker without killing it.
    let domain_error = echo(json!({"fail": true}));
    assert_eq!(domain_error.status, TaskStatus::Failed);
    let error = domain_error.error.clone().unwrap();
    assert_eq!(error.code, "execution_failed");
    assert!(
        error.message.contains("domain failure"),
        "{}",
        error.message
    );
    let health = core.health(false);
    let state = health
        .backends
        .iter()
        .find(|b| b.backend_id == "process.fixture")
        .unwrap();
    assert_eq!(state.state, HealthState::Healthy);
    let after_error = echo(json!({"msg": "still alive"}));
    assert_eq!(after_error.status, TaskStatus::Succeeded);
    assert_eq!(
        after_error.output.as_ref().unwrap()["pid"].as_u64(),
        Some(pid_one)
    );

    // A hard worker crash fails that task, marks the backend unhealthy and
    // leaves the rest of the system running.
    let crashed = echo(json!({"crash": true}));
    assert_eq!(crashed.status, TaskStatus::Failed);
    let error = crashed.error.clone().unwrap();
    assert_eq!(error.code, "unavailable");
    assert!(
        error.message.contains("worker process exited"),
        "{}",
        error.message
    );
    let health = core.health(false);
    assert_eq!(
        health
            .backends
            .iter()
            .find(|b| b.backend_id == "process.fixture")
            .unwrap()
            .state,
        HealthState::Unhealthy
    );

    // While unhealthy, routing refuses new work for its capability only.
    let skipped = echo(json!({"msg": "skipped"}));
    assert_eq!(skipped.status, TaskStatus::Failed);
    assert_eq!(skipped.error.as_ref().unwrap().code, "unavailable");
    assert!(
        skipped
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("no operational backend")
    );
    let math = core
        .execute_task(
            TaskRequest::new(cap("math.evaluate"), json!({"expression": "1 + 1"})),
            None,
        )
        .unwrap();
    assert_eq!(math.status, TaskStatus::Succeeded);

    // A health refresh respawns the worker, which recovers the backend.
    let refreshed = core.health(true);
    let state = refreshed
        .backends
        .iter()
        .find(|b| b.backend_id == "process.fixture")
        .unwrap();
    assert_eq!(state.state, HealthState::Healthy, "{}", state.message);
    let recovered = echo(json!({"msg": "after respawn"}));
    assert_eq!(
        recovered.status,
        TaskStatus::Succeeded,
        "{:?}",
        recovered.error
    );
    let output = recovered.output.as_ref().unwrap();
    assert_eq!(output["echo"]["msg"], "after respawn");
    let pid_two = output["pid"].as_u64().unwrap();
    assert_ne!(
        pid_two, pid_one,
        "a fresh worker process should serve calls"
    );

    // The persistent runtime stats reflect the completed calls.
    let info = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "process.fixture")
        .unwrap();
    assert_eq!(info.stats.tasks_total, 6);
    assert_eq!(info.stats.tasks_succeeded, 4);
    assert_eq!(info.stats.tasks_failed, 2);
    assert!(info.stats.last_used_ms.is_some());

    // External capabilities need full_access for command-language runs.
    let ctx = CommandContext::local();
    let ack = core.execute_line(&ctx, "permission set full_access --confirm");
    assert!(ack.ok, "{}", ack.output);
    core.shutdown().unwrap();

    // Shutdown stopped routing; the core reports the stopped state.
    let after = core.execute_line(&ctx, "run fixture.echo msg=late");
    assert!(!after.ok);
    assert!(after.output.contains("shutting down"), "{}", after.output);
}
