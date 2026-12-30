//! Dependency-free HTTP/JSON bridge for [`SystemApi`].
//!
//! The server is intentionally small: one request per connection, JSON
//! responses, optional static-file hosting for the built SvelteKit UI, and
//! optional bearer-token authentication delegated to the core.

use crate::api::{ApiError, SystemApi};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wor_model::{Permission, TaskRequest};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const JSON_CONTENT_TYPE: &str = "application/json; charset=utf-8";

/// One connected collaboration window/client (SSE subscriber).
#[derive(Debug, Clone, Serialize)]
struct CollabClient {
    client: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
    connected_at_ms: i64,
}

struct CollabSubscriber {
    client: String,
    session: Option<String>,
    connected_at_ms: i64,
    sender: Sender<(String, Value)>,
}

#[derive(Default)]
struct CollabState {
    next_id: u64,
    subscribers: Vec<CollabSubscriber>,
}

/// In-process hub for real-time multi-window collaboration: presence tracking
/// and SSE fan-out of command/session events.
#[derive(Clone, Default)]
struct CollaborationHub {
    state: Arc<Mutex<CollabState>>,
}

impl CollaborationHub {
    fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CollabState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn presence_list(state: &CollabState, session: Option<&str>) -> Vec<CollabClient> {
        state
            .subscribers
            .iter()
            .filter(|sub| match session {
                Some(wanted) => sub.session.as_deref() == Some(wanted),
                None => true,
            })
            .map(|sub| CollabClient {
                client: sub.client.clone(),
                session: sub.session.clone(),
                connected_at_ms: sub.connected_at_ms,
            })
            .collect()
    }

    fn send_all(state: &mut CollabState, event: &str, data: &Value) {
        state
            .subscribers
            .retain(|sub| sub.sender.send((event.to_string(), data.clone())).is_ok());
    }

    fn broadcast_presence(&self, state: &mut CollabState) {
        let clients = Self::presence_list(state, None);
        let payload = json!({
            "clients": clients,
            "count": clients.len(),
            "timestamp_ms": wor_model::now_ms(),
        });
        Self::send_all(state, "presence", &payload);
    }

    fn register(
        &self,
        client: Option<&str>,
        session: Option<&str>,
    ) -> (String, Receiver<(String, Value)>, Vec<CollabClient>) {
        let mut state = self.lock();
        state.next_id += 1;
        let client = client
            .map(str::trim)
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 64
                    && value
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
            })
            .map(str::to_string)
            .unwrap_or_else(|| format!("client-{}", state.next_id));
        // Replace a previous connection with the same client id (EventSource reconnect).
        state.subscribers.retain(|sub| sub.client != client);
        let (sender, receiver) = mpsc::channel();
        state.subscribers.push(CollabSubscriber {
            client: client.clone(),
            session: session.map(str::to_string),
            connected_at_ms: wor_model::now_ms(),
            sender,
        });
        let presence = Self::presence_list(&state, None);
        let payload = json!({
            "clients": presence,
            "count": presence.len(),
            "timestamp_ms": wor_model::now_ms(),
        });
        Self::send_all(&mut state, "presence", &payload);
        (client, receiver, presence)
    }

    fn unregister(&self, client: &str) {
        let mut state = self.lock();
        let before = state.subscribers.len();
        state.subscribers.retain(|sub| sub.client != client);
        if state.subscribers.len() != before {
            self.broadcast_presence(&mut state);
        }
    }

    fn broadcast(&self, event: &str, data: &Value) {
        let mut state = self.lock();
        Self::send_all(&mut state, event, data);
    }

    fn presence(&self, session: Option<&str>) -> Vec<CollabClient> {
        let state = self.lock();
        Self::presence_list(&state, session)
    }
}

#[derive(Debug, Clone)]
pub struct HttpConfig {
    pub bind: String,
    pub static_dir: Option<PathBuf>,
    pub cors_origin: Option<String>,
}

impl HttpConfig {
    pub fn new(bind: impl Into<String>) -> Self {
        Self {
            bind: bind.into(),
            static_dir: None,
            cors_origin: None,
        }
    }

    pub fn with_static_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.static_dir = Some(dir.into());
        self
    }

    pub fn with_cors_origin(mut self, origin: Option<String>) -> Self {
        self.cors_origin = origin;
        self
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("HTTP server I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("could not resolve bind address '{0}'")]
    InvalidBind(String),
    #[error("HTTP server thread panicked")]
    Panicked,
    #[error("bad request: {0}")]
    BadRequest(String),
}

/// Handle to a running HTTP server. Dropping it signals the accept loop to
/// stop; `shutdown` additionally joins the thread.
pub struct ServerHandle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl ServerHandle {
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stop accepting new connections and wait for the accept loop to exit.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }

    /// Block until the accept loop exits.
    pub fn wait(mut self) -> Result<(), HttpError> {
        if let Some(handle) = self.join.take() {
            handle.join().map_err(|_| HttpError::Panicked)?;
        }
        Ok(())
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Start the HTTP server on a background thread.
pub fn spawn(api: Arc<dyn SystemApi>, config: HttpConfig) -> Result<ServerHandle, HttpError> {
    let addr = config
        .bind
        .to_socket_addrs()
        .map_err(|_| HttpError::InvalidBind(config.bind.clone()))?
        .next()
        .ok_or_else(|| HttpError::InvalidBind(config.bind.clone()))?;
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(true)?;
    let local_addr = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop);
    let bind_for_thread = config.bind.clone();
    let hub = CollaborationHub::new();
    let join = thread::Builder::new()
        .name("wor-http".to_string())
        .spawn(move || {
            accept_loop(listener, api, config, stop_for_thread, bind_for_thread, hub);
        })
        .map_err(HttpError::Io)?;
    Ok(ServerHandle {
        addr: local_addr,
        stop,
        join: Some(join),
    })
}

/// Run the HTTP server on the current thread until the process is stopped.
pub fn serve(api: Arc<dyn SystemApi>, config: HttpConfig) -> Result<(), HttpError> {
    let handle = spawn(api, config)?;
    handle.wait()
}

fn accept_loop(
    listener: TcpListener,
    api: Arc<dyn SystemApi>,
    config: HttpConfig,
    stop: Arc<AtomicBool>,
    bind: String,
    hub: CollaborationHub,
) {
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _peer)) => {
                let api = Arc::clone(&api);
                let config = config.clone();
                let hub = hub.clone();
                let stop = Arc::clone(&stop);
                let _ = thread::Builder::new()
                    .name("wor-http-conn".to_string())
                    .spawn(move || handle_connection(stream, api, config, hub, stop));
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(_err) => {
                // Transient accept failure (e.g. descriptor exhaustion):
                // back off briefly instead of killing the server.
                thread::sleep(Duration::from_millis(50));
                if bind.is_empty() {
                    break;
                }
            }
        }
    }
}

struct HttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_request(stream: &mut TcpStream) -> Result<Option<HttpRequest>, HttpError> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(None);
    }
    if request_line.len() > 8192 {
        return Err(HttpError::BadRequest("request line too long".into()));
    }
    let mut parts = request_line
        .trim_end_matches(['\r', '\n'])
        .split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| HttpError::BadRequest("missing method".into()))?
        .to_ascii_uppercase();
    let target = parts
        .next()
        .ok_or_else(|| HttpError::BadRequest("missing target".into()))?;
    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let path = percent_decode(raw_path);
    if !path.starts_with('/') {
        return Err(HttpError::BadRequest("target must start with '/'".into()));
    }
    let mut query = HashMap::new();
    for pair in raw_query.split('&').filter(|p| !p.is_empty()) {
        match pair.split_once('=') {
            Some((k, v)) => {
                query.insert(percent_decode(k), percent_decode(v));
            }
            None => {
                query.insert(percent_decode(pair), String::new());
            }
        }
    }

    let mut headers = HashMap::new();
    let mut header_bytes = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        header_bytes += n;
        if header_bytes > MAX_HEADER_BYTES {
            return Err(HttpError::BadRequest("headers too large".into()));
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }

    let content_length = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_length > MAX_BODY_BYTES {
        return Err(HttpError::BadRequest("request body too large".into()));
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }

    Ok(Some(HttpRequest {
        method,
        path,
        query,
        headers,
        body,
    }))
}

fn handle_connection(
    mut stream: TcpStream,
    api: Arc<dyn SystemApi>,
    config: HttpConfig,
    hub: CollaborationHub,
    stop: Arc<AtomicBool>,
) {
    // On Windows an accepted socket can inherit the listener's non-blocking
    // mode; blocking mode is required for read_line to wait for headers.
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let request = match read_request(&mut stream) {
        Ok(Some(request)) => request,
        Ok(None) => return,
        Err(err) => {
            let body = json!({"error": {"code": "bad_request", "message": err.to_string()}});
            let bytes = serde_json::to_vec(&body).unwrap_or_default();
            let _ = write_response(&mut stream, 400, JSON_CONTENT_TYPE, &bytes, &config);
            return;
        }
    };

    if request.method == "OPTIONS" {
        let _ = write_response(&mut stream, 204, "text/plain", &[], &config);
        return;
    }

    if request.method == "GET"
        && !request.path.starts_with("/api")
        && let Some(root) = config.static_dir.as_deref()
    {
        let (status, content_type, body) = serve_static(&request.path, root);
        let _ = write_response(&mut stream, status, &content_type, &body, &config);
        return;
    }

    // Real-time collaboration endpoints (SSE stream, presence, shared draft).
    if request.method == "POST" && request.path == "/api/collaboration/draft" {
        let (status, value) = match api.authenticate(collab_token(&request)) {
            Ok(principal) => {
                if !principal.can(Permission::Read) {
                    (
                        403,
                        json!({"error": {"code": "forbidden", "message": "read permission required"}}),
                    )
                } else {
                    match serde_json::from_slice::<Value>(&request.body) {
                        Ok(body) => {
                            let text = body
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            if text.chars().count() > 4000 {
                                (
                                    413,
                                    json!({"error": {"code": "payload_too_large", "message": "draft text exceeds 4000 characters"}}),
                                )
                            } else {
                                let client = body
                                    .get("client")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|value| !value.is_empty() && value.len() <= 64)
                                    .unwrap_or("anonymous")
                                    .to_string();
                                let session = body
                                    .get("session")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|value| !value.is_empty() && value.len() <= 80)
                                    .map(str::to_string);
                                let updated_at_ms = wor_model::now_ms();
                                hub.broadcast(
                                    "draft",
                                    &json!({
                                        "client": client,
                                        "session": session,
                                        "text": text,
                                        "updated_at_ms": updated_at_ms,
                                    }),
                                );
                                (
                                    200,
                                    json!({
                                        "ok": true,
                                        "client": client,
                                        "session": session,
                                        "chars": text.chars().count(),
                                        "updated_at_ms": updated_at_ms,
                                    }),
                                )
                            }
                        }
                        Err(err) => (
                            400,
                            json!({"error": {"code": "bad_request", "message": format!("invalid draft JSON: {err}")}}),
                        ),
                    }
                }
            }
            Err(err) => (
                err.status_code(),
                json!({"error": {"code": err.code(), "message": err.message()}}),
            ),
        };
        let body = serde_json::to_vec(&value).unwrap_or_default();
        let _ = write_response(&mut stream, status, JSON_CONTENT_TYPE, &body, &config);
        return;
    }
    if request.method == "GET" && request.path == "/api/collaboration/stream" {
        handle_collab_stream(stream, &*api, &config, &hub, &stop, &request);
        return;
    }
    if request.method == "GET" && request.path == "/api/collaboration/presence" {
        let token = collab_token(&request);
        let (status, value) = match api.authenticate(token) {
            Ok(principal) => {
                if !principal.can(Permission::Read) {
                    (
                        403,
                        json!({"error": {"code": "forbidden", "message": "read permission required"}}),
                    )
                } else {
                    let session = request
                        .query
                        .get("session")
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty());
                    let clients = hub.presence(session);
                    (200, json!({"clients": clients, "count": clients.len()}))
                }
            }
            Err(err) => (
                err.status_code(),
                json!({"error": {"code": err.code(), "message": err.message()}}),
            ),
        };
        let body = serde_json::to_vec(&value).unwrap_or_default();
        let _ = write_response(&mut stream, status, JSON_CONTENT_TYPE, &body, &config);
        return;
    }

    let routed = route(&*api, &request);
    if request.method == "POST"
        && request.path == "/api/commands"
        && let Ok((_, value)) = &routed
        && let Ok(parsed) = serde_json::from_slice::<Value>(&request.body)
    {
        let line = parsed
            .get("input")
            .or_else(|| parsed.get("command"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let command = line.split_whitespace().next().unwrap_or("").to_string();
        let session = extract_session_flag(line);
        let origin_client = request
            .headers
            .get("x-wor-client")
            .map(|value| value.trim())
            .filter(|value| !value.is_empty() && value.len() <= 64)
            .map(str::to_string);
        hub.broadcast(
            "command",
            &json!({
                "command": command,
                "session": session,
                "client": origin_client,
                "ok": value.get("ok").and_then(Value::as_bool).unwrap_or(false),
                "timestamp_ms": wor_model::now_ms(),
            }),
        );
    }
    let (status, body) = match routed {
        Ok((status, value)) => (
            status,
            serde_json::to_vec(&value).unwrap_or_else(|_| b"null".to_vec()),
        ),
        Err(err) => (
            err.status_code(),
            serde_json::to_vec(&json!({"error": {"code": err.code(), "message": err.message()}}))
                .unwrap_or_default(),
        ),
    };
    let _ = write_response(&mut stream, status, JSON_CONTENT_TYPE, &body, &config);
}

fn collab_token(req: &HttpRequest) -> Option<&str> {
    if let Some(token) = req
        .headers
        .get("authorization")
        .and_then(|header| bearer_token(header))
    {
        return Some(token);
    }
    req.query
        .get("token")
        .map(String::as_str)
        .filter(|value| !value.is_empty())
}

/// Extract `--session=<name>` (quoted or bare) from a command line.
fn extract_session_flag(line: &str) -> Option<String> {
    let marker = "--session=";
    let start = line.find(marker)? + marker.len();
    let rest = &line[start..];
    let value = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next().unwrap_or("")
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    let value = value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn write_sse(stream: &mut TcpStream, event: &str, data: &Value) -> std::io::Result<()> {
    let payload = format!("event: {event}\ndata: {data}\n\n");
    stream.write_all(payload.as_bytes())?;
    stream.flush()
}

fn handle_collab_stream(
    mut stream: TcpStream,
    api: &dyn SystemApi,
    config: &HttpConfig,
    hub: &CollaborationHub,
    stop: &Arc<AtomicBool>,
    request: &HttpRequest,
) {
    let principal = match api.authenticate(collab_token(request)) {
        Ok(principal) => principal,
        Err(err) => {
            let body = serde_json::to_vec(
                &json!({"error": {"code": err.code(), "message": err.message()}}),
            )
            .unwrap_or_default();
            let _ = write_response(
                &mut stream,
                err.status_code(),
                JSON_CONTENT_TYPE,
                &body,
                config,
            );
            return;
        }
    };
    if !principal.can(Permission::Read) {
        let body = serde_json::to_vec(
            &json!({"error": {"code": "forbidden", "message": "read permission required"}}),
        )
        .unwrap_or_default();
        let _ = write_response(&mut stream, 403, JSON_CONTENT_TYPE, &body, config);
        return;
    }
    let session = request
        .query
        .get("session")
        .map(|value| value.trim())
        .filter(|value| !value.is_empty() && value.len() <= 80)
        .map(str::to_string);
    let (client, receiver, presence) = hub.register(
        request.query.get("client").map(String::as_str),
        session.as_deref(),
    );
    let mut head = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\nX-Accel-Buffering: no\r\n",
    );
    if let Some(origin) = &config.cors_origin {
        head.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\n"));
        head.push_str("Vary: Origin\r\n");
    }
    head.push_str("\r\n");
    if stream
        .write_all(head.as_bytes())
        .and_then(|_| stream.flush())
        .is_err()
    {
        hub.unregister(&client);
        return;
    }
    let hello = json!({
        "client": client,
        "session": session,
        "connected_at_ms": wor_model::now_ms(),
        "count": presence.len(),
        "presence": presence,
    });
    if write_sse(&mut stream, "hello", &hello).is_err() {
        hub.unregister(&client);
        return;
    }
    let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut last_ping = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match receiver.recv_timeout(Duration::from_millis(250)) {
            Ok((event, data)) => {
                if write_sse(&mut stream, &event, &data).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                // Probe the connection with a periodic SSE comment so dead
                // clients are detected even when nothing is broadcast.
                if last_ping.elapsed() >= Duration::from_secs(3) {
                    if stream
                        .write_all(b": ping\n\n")
                        .and_then(|_| stream.flush())
                        .is_err()
                    {
                        break;
                    }
                    last_ping = Instant::now();
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    hub.unregister(&client);
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    config: &HttpConfig,
) -> std::io::Result<()> {
    let reason = status_reason(status);
    let mut head = String::new();
    head.push_str(&format!("HTTP/1.1 {status} {reason}\r\n"));
    head.push_str(&format!("Content-Type: {content_type}\r\n"));
    head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    head.push_str("Connection: close\r\n");
    if content_type.starts_with("application/json") {
        head.push_str("Cache-Control: no-store\r\n");
    } else if status == 200 {
        head.push_str("Cache-Control: no-cache\r\n");
    }
    if let Some(origin) = &config.cors_origin {
        head.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\n"));
        head.push_str("Vary: Origin\r\n");
        head.push_str("Access-Control-Allow-Headers: authorization, content-type\r\n");
        head.push_str("Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        202 => "Accepted",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn route(api: &dyn SystemApi, req: &HttpRequest) -> Result<(u16, Value), ApiError> {
    let token = req
        .headers
        .get("authorization")
        .and_then(|h| bearer_token(h));
    let principal = api.authenticate(token)?;

    let segments: Vec<&str> = req
        .path
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    match (req.method.as_str(), segments.as_slice()) {
        ("GET", ["api", "health"]) => {
            let refresh = req.query.get("refresh").map(|v| truthy(v)).unwrap_or(false);
            let health = api.health(&principal, refresh)?;
            Ok((200, to_value(&health)?))
        }
        ("GET", ["api", "status"]) => {
            let status = api.status(&principal)?;
            Ok((200, status))
        }
        ("GET", ["api", "backends"]) => {
            let backends = api.backends(&principal)?;
            Ok((200, to_value(&backends)?))
        }
        ("GET", ["api", "capabilities"]) => {
            let capabilities = api.capabilities(&principal)?;
            Ok((200, to_value(&capabilities)?))
        }
        ("GET", ["api", "tasks"]) => {
            let limit = query_limit(req, "limit", 20, 200);
            let tasks = api.list_tasks(&principal, limit)?;
            Ok((200, to_value(&tasks)?))
        }
        ("POST", ["api", "tasks"]) => {
            let request: TaskRequest = parse_body(&req.body)?;
            let submitted = api.submit_task(&principal, request)?;
            let wait = req.query.get("wait").map(|v| truthy(v)).unwrap_or(false);
            if wait {
                let wait_ms = submitted
                    .timeout_ms
                    .map(|t| t.saturating_add(5_000))
                    .unwrap_or(65_000);
                let done = api.wait_task(&principal, &submitted.id, Some(wait_ms))?;
                Ok((200, to_value(done)?))
            } else {
                Ok((202, to_value(submitted)?))
            }
        }
        ("GET", ["api", "tasks", id]) => match api.get_task(&principal, id)? {
            Some(task) => Ok((200, to_value(task)?)),
            None => Err(ApiError::NotFound(format!("task '{id}' not found"))),
        },
        ("POST", ["api", "tasks", id, "wait"]) => {
            let wait_ms = wait_timeout(req)?;
            let task = api.wait_task(&principal, id, Some(wait_ms))?;
            Ok((200, to_value(task)?))
        }
        ("POST", ["api", "tasks", id, "cancel"]) => {
            let task = api.cancel_task(&principal, id)?;
            Ok((200, to_value(task)?))
        }
        ("POST", ["api", "commands"]) => {
            #[derive(serde::Deserialize)]
            struct CommandBody {
                input: String,
            }
            let body: CommandBody = parse_body(&req.body)?;
            let response = api.execute_line(&principal, &body.input)?;
            Ok((200, to_value(response)?))
        }
        ("GET", ["api", "events"]) => {
            let limit = query_limit(req, "limit", 50, 1000);
            let events = api.events(&principal, limit)?;
            Ok((200, to_value(events)?))
        }
        _ => {
            if is_known_api_path(&segments) {
                Err(ApiError::MethodNotAllowed(format!(
                    "{} is not allowed for {}",
                    req.method, req.path
                )))
            } else {
                Err(ApiError::NotFound(format!("no route for {}", req.path)))
            }
        }
    }
}

fn is_known_api_path(segments: &[&str]) -> bool {
    matches!(
        segments,
        [
            "api",
            "health" | "status" | "backends" | "capabilities" | "tasks" | "commands" | "events"
        ] | ["api", "tasks", _]
            | ["api", "tasks", _, "wait" | "cancel"]
    )
}

fn bearer_token(header: &str) -> Option<&str> {
    let header = header.trim();
    let (scheme, token) = header.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") {
        let token = token.trim();
        if token.is_empty() { None } else { Some(token) }
    } else {
        None
    }
}

fn truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn query_limit(req: &HttpRequest, key: &str, default: usize, max: usize) -> usize {
    req.query
        .get(key)
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(default)
        .clamp(1, max)
}

fn wait_timeout(req: &HttpRequest) -> Result<u64, ApiError> {
    if let Some(value) = req.query.get("timeout_ms") {
        return value
            .parse::<u64>()
            .map(|v| v.clamp(1, 600_000))
            .map_err(|_| ApiError::InvalidInput("timeout_ms must be a positive integer".into()));
    }
    if !req.body.is_empty() {
        let body: Value = serde_json::from_slice(&req.body)
            .map_err(|e| ApiError::InvalidInput(format!("invalid JSON body: {e}")))?;
        if let Some(value) = body.get("timeout_ms").and_then(|v| v.as_u64()) {
            return Ok(value.clamp(1, 600_000));
        }
    }
    Ok(60_000)
}

fn parse_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, ApiError> {
    if body.is_empty() {
        return Err(ApiError::InvalidInput("request body is required".into()));
    }
    serde_json::from_slice(body)
        .map_err(|err| ApiError::InvalidInput(format!("invalid JSON body: {err}")))
}

fn to_value<T: Serialize>(value: T) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|err| ApiError::Internal(err.to_string()))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn serve_static(path: &str, root: &Path) -> (u16, String, Vec<u8>) {
    let not_found = || {
        (
            404u16,
            "text/plain; charset=utf-8".to_string(),
            b"not found".to_vec(),
        )
    };
    let Ok(root_canon) = fs::canonicalize(root) else {
        return not_found();
    };
    let relative = path.trim_start_matches('/');
    if relative.contains('\0') || relative.contains('\\') {
        return not_found();
    }
    let index = root_canon.join("index.html");

    if relative.is_empty() {
        return read_static_file(&index, &root_canon);
    }
    let rel_path = Path::new(relative);
    if rel_path
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return not_found();
    }
    let candidate = root_canon.join(rel_path);
    if candidate.is_file() {
        return read_static_file(&candidate, &root_canon);
    }
    // SPA fallback: unknown extension-less routes serve index.html.
    if !relative.contains('.') && index.is_file() {
        return read_static_file(&index, &root_canon);
    }
    not_found()
}

fn read_static_file(path: &Path, root: &Path) -> (u16, String, Vec<u8>) {
    let Ok(canon) = fs::canonicalize(path) else {
        return (
            404,
            "text/plain; charset=utf-8".to_string(),
            b"not found".to_vec(),
        );
    };
    if !canon.starts_with(root) {
        return (
            404,
            "text/plain; charset=utf-8".to_string(),
            b"not found".to_vec(),
        );
    }
    match fs::read(&canon) {
        Ok(bytes) => {
            let content_type = content_type_for(&canon);
            (200, content_type.to_string(), bytes)
        }
        Err(_) => (
            404,
            "text/plain; charset=utf-8".to_string(),
            b"not found".to_vec(),
        ),
    }
}

fn content_type_for(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "txt" | "robots" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::SystemApi;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use wor_event::{Event, EventKind};
    use wor_model::{
        BackendInfo, Capability, CapabilityInfo, HealthState, Principal, Role, SystemHealth, Task,
        TaskError, TaskStatus,
    };

    struct FakeApi {
        tasks: Mutex<Vec<Task>>,
        events: Mutex<Vec<Event>>,
    }

    impl FakeApi {
        fn new() -> Self {
            Self {
                tasks: Mutex::new(Vec::new()),
                events: Mutex::new(vec![
                    Event::new(EventKind::SystemStarted, "test", json!({})),
                    Event::new(EventKind::TaskQueued, "test", json!({"n": 2})),
                ]),
            }
        }
    }

    impl SystemApi for FakeApi {
        fn authenticate(&self, token: Option<&str>) -> Result<Principal, ApiError> {
            match token {
                Some("secret") => Ok(Principal::token("tok_1", "tester", Role::Admin)),
                Some(_) => Err(ApiError::Unauthorized("invalid token".into())),
                None => Ok(Principal::anonymous(Role::Viewer)),
            }
        }

        fn status(&self, _p: &Principal) -> Result<Value, ApiError> {
            Ok(json!({"name": "WOR", "mode": "autonomous"}))
        }

        fn health(&self, _p: &Principal, _refresh: bool) -> Result<SystemHealth, ApiError> {
            Ok(SystemHealth {
                overall: HealthState::Healthy,
                backends: vec![],
                checked_at_ms: 1,
            })
        }

        fn backends(&self, _p: &Principal) -> Result<Vec<BackendInfo>, ApiError> {
            Ok(vec![])
        }

        fn capabilities(&self, _p: &Principal) -> Result<Vec<CapabilityInfo>, ApiError> {
            Ok(vec![CapabilityInfo {
                capability: Capability::new("math.evaluate").unwrap(),
                backends: vec!["embedded.calc".into()],
                preferred: None,
            }])
        }

        fn execute_line(
            &self,
            p: &Principal,
            input: &str,
        ) -> Result<wor_model::CommandResponse, ApiError> {
            if input == "status" {
                Ok(wor_model::CommandResponse::ok_data("WOR", self.status(p)?))
            } else if input.starts_with("chat ") {
                Ok(wor_model::CommandResponse::ok_data(
                    "chat-ok",
                    json!({"reply": "ok"}),
                ))
            } else {
                Ok(wor_model::CommandResponse::err(format!(
                    "unknown command '{input}'"
                )))
            }
        }

        fn submit_task(&self, p: &Principal, request: TaskRequest) -> Result<Task, ApiError> {
            if !p.can(wor_model::Permission::Execute) {
                return Err(ApiError::Forbidden("execute permission required".into()));
            }
            let now = wor_model::now_ms();
            let task = Task {
                id: format!("t{}", self.tasks.lock().unwrap().len() + 1),
                capability: request.capability,
                input: request.input,
                timeout_ms: request.timeout_ms.or(Some(30_000)),
                status: TaskStatus::Succeeded,
                backend_id: Some("embedded.calc".into()),
                output: Some(json!({"value": 4.0})),
                error: None,
                created_at_ms: now,
                started_at_ms: Some(now),
                finished_at_ms: Some(now),
                requested_by: Some(p.name.clone()),
            };
            self.tasks.lock().unwrap().push(task.clone());
            Ok(task)
        }

        fn wait_task(
            &self,
            _p: &Principal,
            id: &str,
            _timeout_ms: Option<u64>,
        ) -> Result<Task, ApiError> {
            self.tasks
                .lock()
                .unwrap()
                .iter()
                .find(|t| t.id == id)
                .cloned()
                .ok_or_else(|| ApiError::NotFound(format!("task '{id}' not found")))
        }

        fn get_task(&self, _p: &Principal, id: &str) -> Result<Option<Task>, ApiError> {
            Ok(self
                .tasks
                .lock()
                .unwrap()
                .iter()
                .find(|t| t.id == id)
                .cloned())
        }

        fn list_tasks(&self, _p: &Principal, limit: usize) -> Result<Vec<Task>, ApiError> {
            let tasks = self.tasks.lock().unwrap();
            Ok(tasks.iter().rev().take(limit).cloned().collect())
        }

        fn cancel_task(&self, _p: &Principal, id: &str) -> Result<Task, ApiError> {
            let mut tasks = self.tasks.lock().unwrap();
            let task = tasks
                .iter_mut()
                .find(|t| t.id == id)
                .ok_or_else(|| ApiError::NotFound(format!("task '{id}' not found")))?;
            task.status = TaskStatus::Cancelled;
            task.error = Some(TaskError::new("cancelled", "cancelled by user"));
            Ok(task.clone())
        }

        fn events(&self, _p: &Principal, limit: usize) -> Result<Vec<Event>, ApiError> {
            let events = self.events.lock().unwrap();
            let skip = events.len().saturating_sub(limit);
            Ok(events.iter().skip(skip).cloned().collect())
        }
    }

    fn request(
        addr: SocketAddr,
        method: &str,
        target: &str,
        token: Option<&str>,
        body: Option<&str>,
    ) -> (u16, HashMap<String, String>, String) {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let body = body.unwrap_or("");
        let mut raw = format!(
            "{method} {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n",
            body.len()
        );
        if let Some(token) = token {
            raw.push_str(&format!("Authorization: Bearer {token}\r\n"));
        }
        if !body.is_empty() {
            raw.push_str("Content-Type: application/json\r\n");
        }
        raw.push_str("\r\n");
        raw.push_str(body);
        stream.write_all(raw.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, payload) = response.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        let status = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        (status, headers, payload.to_string())
    }

    fn start(cors: bool, static_dir: Option<PathBuf>) -> (ServerHandle, SocketAddr) {
        let api = FakeApi::new();
        api.tasks.lock().unwrap().push(Task {
            id: "t0".into(),
            capability: Capability::new("math.evaluate").unwrap(),
            input: json!({}),
            timeout_ms: None,
            status: TaskStatus::Failed,
            backend_id: None,
            output: None,
            error: Some(TaskError::new("x", "y")),
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        });
        let mut config = HttpConfig::new("127.0.0.1:0");
        if cors {
            config = config.with_cors_origin(Some("http://localhost:5173".into()));
        }
        if let Some(dir) = static_dir {
            config = config.with_static_dir(dir);
        }
        let handle = spawn(Arc::new(api), config).unwrap();
        let addr = handle.local_addr();
        (handle, addr)
    }

    #[test]
    fn serves_read_routes_with_anonymous_viewer() {
        let (server, addr) = start(false, None);

        let (status, _, body) = request(addr, "GET", "/api/health", None, None);
        assert_eq!(status, 200);
        let json: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["overall"], "healthy");

        let (status, _, body) = request(addr, "GET", "/api/capabilities", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("math.evaluate"));

        let (status, _, body) = request(addr, "GET", "/api/status", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("autonomous"));

        let (status, _, body) = request(addr, "GET", "/api/events?limit=1", None, None);
        assert_eq!(status, 200);
        let events: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(events.as_array().unwrap().len(), 1);
        assert_eq!(events[0]["kind"], "task_queued");

        let (status, _, body) = request(addr, "GET", "/api/tasks?limit=5", None, None);
        assert_eq!(status, 200);
        let tasks: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(tasks.as_array().unwrap().len(), 1);

        server.shutdown();
    }

    #[test]
    fn enforces_authentication_and_permissions() {
        let (server, addr) = start(false, None);

        // Anonymous viewer cannot submit tasks.
        let (status, _, body) = request(
            addr,
            "POST",
            "/api/tasks",
            None,
            Some(r#"{"capability":"math.evaluate","input":{"expression":"2+2"}}"#),
        );
        assert_eq!(status, 403);
        assert!(body.contains("forbidden"));
        assert!(body.contains("execute permission"));

        // Invalid token is rejected even for read routes.
        let (status, _, _) = request(addr, "GET", "/api/status", Some("wrong"), None);
        assert_eq!(status, 401);

        // Admin token can submit; wait=true returns the completed task.
        let (status, _, body) = request(
            addr,
            "POST",
            "/api/tasks?wait=true",
            Some("secret"),
            Some(r#"{"capability":"math.evaluate","input":{"expression":"2+2"}}"#),
        );
        assert_eq!(status, 200);
        let task: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(task["status"], "succeeded");

        let (status, _, body) = request(addr, "GET", "/api/tasks/t0", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("math.evaluate"));

        let (status, _, body) = request(addr, "POST", "/api/tasks/t0/cancel", Some("secret"), None);
        assert_eq!(status, 200);
        assert!(body.contains("cancelled"));

        server.shutdown();
    }

    #[test]
    fn routes_commands_and_reports_errors() {
        let (server, addr) = start(false, None);

        let (status, _, body) = request(
            addr,
            "POST",
            "/api/commands",
            None,
            Some(r#"{"input":"status"}"#),
        );
        assert_eq!(status, 200);
        let json: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(json["ok"], true);
        assert!(body.contains("WOR"));

        // Command failures are normal command responses (HTTP 200, ok=false).
        let (status, _, body) = request(
            addr,
            "POST",
            "/api/commands",
            None,
            Some(r#"{"input":"nope"}"#),
        );
        assert_eq!(status, 200);
        assert!(body.contains("\"ok\":false"));

        let (status, _, body) = request(addr, "POST", "/api/commands", None, Some("{not json"));
        assert_eq!(status, 400);
        assert!(body.contains("invalid_input"));

        let (status, _, body) = request(addr, "POST", "/api/tasks", Some("secret"), None);
        assert_eq!(status, 400);
        assert!(body.contains("request body is required"));

        let (status, _, _) = request(addr, "GET", "/api/nope", None, None);
        assert_eq!(status, 404);

        let (status, _, body) = request(addr, "DELETE", "/api/tasks", None, None);
        assert_eq!(status, 405);
        assert!(body.contains("method_not_allowed"));

        let (status, _, _) = request(addr, "GET", "/api/tasks/missing", None, None);
        assert_eq!(status, 404);

        server.shutdown();
    }

    #[test]
    fn serves_static_files_safely_and_cors() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("index.html"), "<h1>WOR UI</h1>").unwrap();
        fs::write(dir.path().join("app.js"), "console.log('wor')").unwrap();
        fs::write(dir.path().join("secret.txt"), "top-secret").unwrap();
        let (server, addr) = start(true, Some(dir.path().to_path_buf()));

        let (status, headers, body) = request(addr, "GET", "/", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("WOR UI"));
        assert_eq!(
            headers.get("content-type").unwrap(),
            "text/html; charset=utf-8"
        );
        assert_eq!(
            headers.get("access-control-allow-origin").unwrap(),
            "http://localhost:5173"
        );

        let (status, _, body) = request(addr, "GET", "/app.js", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("console.log"));

        // Unknown SPA route falls back to index.html.
        let (status, _, body) = request(addr, "GET", "/dashboard", None, None);
        assert_eq!(status, 200);
        assert!(body.contains("WOR UI"));

        // Path traversal and encoded traversal never escape the root.
        let (status, _, _) = request(addr, "GET", "/../secret.txt", None, None);
        assert_eq!(status, 404);
        let (status, _, _) = request(addr, "GET", "/%2e%2e/secret.txt", None, None);
        assert_eq!(status, 404);

        // Preflight requests succeed without authentication.
        let (status, headers, _) = request(addr, "OPTIONS", "/api/tasks", None, None);
        assert_eq!(status, 204);
        assert_eq!(
            headers.get("access-control-allow-origin").unwrap(),
            "http://localhost:5173"
        );

        server.shutdown();
    }

    #[test]
    fn percent_decoding_and_helpers() {
        assert_eq!(percent_decode("/api/tasks/a%20b"), "/api/tasks/a b");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(bearer_token("Bearer abc"), Some("abc"));
        assert_eq!(bearer_token("bearer  xyz "), Some("xyz"));
        assert_eq!(bearer_token("Basic abc"), None);
        assert!(truthy("TRUE"));
        assert!(!truthy("0"));
        let _ = BTreeMap::<String, String>::new();
    }

    struct SseStream {
        reader: BufReader<TcpStream>,
        buf: String,
    }

    fn open_sse(addr: SocketAddr, target: &str) -> SseStream {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let request = format!(
            "GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\nAccept: text/event-stream\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).unwrap();
            assert!(read > 0, "SSE handshake closed early");
            head.push_str(&line);
            if line == "\r\n" || line == "\n" {
                break;
            }
        }
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(
            head.to_ascii_lowercase().contains("text/event-stream"),
            "{head}"
        );
        SseStream {
            reader,
            buf: String::new(),
        }
    }

    impl SseStream {
        fn next_event(&mut self) -> (String, Value) {
            loop {
                if let Some(position) = self.buf.find("\n\n") {
                    let block = self.buf[..position].to_string();
                    self.buf.drain(..position + 2);
                    let mut event = String::new();
                    let mut data = String::new();
                    for line in block.lines() {
                        if let Some(rest) = line.strip_prefix("event: ") {
                            event = rest.trim().to_string();
                        } else if let Some(rest) = line.strip_prefix("data: ") {
                            data.push_str(rest);
                        }
                    }
                    if event.is_empty() {
                        continue;
                    }
                    return (
                        event,
                        serde_json::from_str(&data).expect("SSE data must be JSON"),
                    );
                }
                let mut chunk = [0u8; 4096];
                let read = self.reader.read(&mut chunk).expect("SSE read failed");
                assert!(read > 0, "SSE stream closed unexpectedly");
                self.buf.push_str(&String::from_utf8_lossy(&chunk[..read]));
            }
        }

        fn wait_event(&mut self, name: &str) -> Value {
            for _ in 0..30 {
                let (event, data) = self.next_event();
                if event == name {
                    return data;
                }
            }
            panic!("SSE event '{name}' was not received");
        }

        fn wait_presence_count(&mut self, expected: u64) -> Value {
            for _ in 0..30 {
                let data = self.wait_event("presence");
                if data["count"].as_u64() == Some(expected) {
                    return data;
                }
            }
            panic!("SSE presence count {expected} was not received");
        }
    }

    #[test]
    fn collaboration_stream_broadcasts_presence_drafts_and_commands() {
        let (handle, addr) = start(false, None);
        let mut first = open_sse(
            addr,
            "/api/collaboration/stream?client=win-a&session=room-1",
        );
        let hello = first.wait_event("hello");
        assert_eq!(hello["client"], "win-a");
        assert_eq!(hello["session"], "room-1");
        assert_eq!(hello["count"], 1);
        assert_eq!(hello["presence"][0]["client"], "win-a");
        let presence_one = first.wait_presence_count(1);
        assert_eq!(presence_one["clients"][0]["session"], "room-1");

        let mut second = open_sse(
            addr,
            "/api/collaboration/stream?client=win-b&session=room-1",
        );
        let hello_b = second.wait_event("hello");
        assert_eq!(hello_b["client"], "win-b");
        assert_eq!(hello_b["count"], 2);
        second.wait_presence_count(2);
        let presence_two = first.wait_presence_count(2);
        let clients = presence_two["clients"].as_array().unwrap();
        assert!(clients.iter().any(|client| client["client"] == "win-a"));
        assert!(clients.iter().any(|client| client["client"] == "win-b"));

        let (status, _, body) = request(
            addr,
            "GET",
            "/api/collaboration/presence?session=room-1",
            None,
            None,
        );
        assert_eq!(status, 200);
        let snapshot: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(snapshot["count"], 2);
        assert_eq!(snapshot["clients"].as_array().unwrap().len(), 2);

        // Draft broadcast endpoint.
        let (status, _, body) = request(
            addr,
            "POST",
            "/api/collaboration/draft",
            None,
            Some(r#"{"client":"win-a","session":"room-1","text":"shared draft"}"#),
        );
        assert_eq!(status, 200, "{body}");
        let draft_a = first.wait_event("draft");
        assert_eq!(draft_a["text"], "shared draft");
        assert_eq!(draft_a["client"], "win-a");
        assert_eq!(draft_a["session"], "room-1");
        let draft_b = second.wait_event("draft");
        assert_eq!(draft_b["text"], "shared draft");

        // A command executed by any client is fanned out with its session.
        let (status, _, _) = request(
            addr,
            "POST",
            "/api/commands",
            None,
            Some(r#"{"input":"chat cross-window hello --session=room-1"}"#),
        );
        assert_eq!(status, 200);
        let command_a = first.wait_event("command");
        assert_eq!(command_a["command"], "chat");
        assert_eq!(command_a["session"], "room-1");
        assert_eq!(command_a["ok"], true);
        let command_b = second.wait_event("command");
        assert_eq!(command_b["session"], "room-1");
        assert_eq!(command_b["command"], "chat");

        let (status, _, _) = request(
            addr,
            "POST",
            "/api/commands",
            None,
            Some(r#"{"input":"status"}"#),
        );
        assert_eq!(status, 200);
        let status_event = first.wait_event("command");
        assert_eq!(status_event["command"], "status");
        assert!(status_event["session"].is_null());

        // Closing the second window drops it from presence for the first.
        drop(second);
        let (status, _, _) = request(
            addr,
            "POST",
            "/api/commands",
            None,
            Some(r#"{"input":"status"}"#),
        );
        assert_eq!(status, 200);
        let presence_left = first.wait_presence_count(1);
        assert_eq!(presence_left["clients"][0]["client"], "win-a");
        let (status, _, body) = request(addr, "GET", "/api/collaboration/presence", None, None);
        assert_eq!(status, 200);
        let final_snapshot: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(final_snapshot["count"], 1);

        // Invalid token is rejected before opening the stream.
        let (status, _, _) = request(
            addr,
            "GET",
            "/api/collaboration/stream?token=wrong",
            None,
            None,
        );
        assert_eq!(status, 401);
        drop(first);
        handle.shutdown();
    }
}
