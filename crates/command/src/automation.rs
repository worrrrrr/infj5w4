//! Headless browser automation over the Chrome DevTools Protocol.
//!
//! A short-lived Chromium browser (Edge/Chrome) is launched with `--headless=new`
//! and a throwaway profile, attached to over a minimal WebSocket client, driven
//! through a scripted list of actions (navigate, eval, click, fill, wait, ...)
//! and always torn down afterwards.

use base64::Engine as _;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wor_interface::BackendError;

const MAX_ACTIONS: usize = 50;
const MAX_EVAL_CHARS: usize = 120_000;
const MAX_SELECTOR_CHARS: usize = 500;

/// Serialize headless browser launches inside this process. Each session picks
/// a free debugging port, starts Chromium and tears it down again; running two
/// sessions concurrently can race on the ephemeral port hand-off (the OS may
/// reuse a just-closed port before Chromium binds it), which surfaced as an
/// intermittent browser-launch failure when tests ran in parallel.
static BROWSER_LAUNCH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Locate a Chromium-based browser for headless automation.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("WOR_BROWSER_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if cfg!(target_os = "windows") {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(&local).join("Microsoft/Edge/Application/msedge.exe"));
            candidates.push(PathBuf::from(&local).join("Google/Chrome/Application/chrome.exe"));
        }
        for root in ["C:/Program Files (x86)", "C:/Program Files"] {
            candidates.push(PathBuf::from(root).join("Microsoft/Edge/Application/msedge.exe"));
            candidates.push(PathBuf::from(root).join("Google/Chrome/Application/chrome.exe"));
        }
    } else if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
        candidates.push(PathBuf::from(
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ));
        candidates.push(PathBuf::from(
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ));
    } else {
        for path in [
            "/usr/bin/google-chrome",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/microsoft-edge",
        ] {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

struct BrowserSession {
    child: Child,
    profile: PathBuf,
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for _ in 0..8 {
            if fs::remove_dir_all(&self.profile).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

fn free_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|err| format!("bind failed: {err}"))?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|err| format!("local addr failed: {err}"))
}

fn launch_browser(deadline: Instant) -> Result<(BrowserSession, String), String> {
    let browser_path = find_browser().ok_or_else(|| {
        "no Chromium browser found for browser automation (set WOR_BROWSER_PATH)".to_string()
    })?;
    let port = free_port()?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let profile =
        std::env::temp_dir().join(format!("wor-automation-{}-{nonce}", std::process::id()));
    fs::create_dir_all(&profile)
        .map_err(|err| format!("cannot create browser profile dir: {err}"))?;
    let mut command = Command::new(&browser_path);
    command
        .arg("--headless=new")
        .arg(format!("--remote-debugging-port={port}"))
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg("--remote-allow-origins=*")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-gpu")
        .arg("--disable-extensions")
        .arg("--disable-background-networking")
        .arg("--disable-sync")
        .arg("--disable-default-apps")
        .arg("--mute-audio")
        .arg("--hide-scrollbars")
        .arg("--window-size=1280,900")
        .arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|err| format!("failed to launch headless browser: {err}"))?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(600))
        .build();
    let list_url = format!("http://127.0.0.1:{port}/json/list");
    let startup_deadline = deadline.min(Instant::now() + Duration::from_secs(12));
    let mut ws_url: Option<String> = None;
    loop {
        if let Ok(response) = agent.get(&list_url).call()
            && let Ok(targets) = response.into_json::<Value>()
            && let Some(list) = targets.as_array()
        {
            for target in list {
                if target.get("type").and_then(Value::as_str) == Some("page")
                    && let Some(url) = target.get("webSocketDebuggerUrl").and_then(Value::as_str)
                {
                    ws_url = Some(url.to_string());
                    break;
                }
            }
        }
        if ws_url.is_some() {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let _ = fs::remove_dir_all(&profile);
            return Err(format!(
                "headless browser exited before exposing CDP (status: {status})"
            ));
        }
        if Instant::now() >= startup_deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = fs::remove_dir_all(&profile);
            return Err("timed out waiting for headless browser CDP endpoint".to_string());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let session = BrowserSession { child, profile };
    Ok((session, ws_url.expect("ws url set")))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn pseudo_random_bytes(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut counter = 0u64;
    while out.len() < len {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let mut hasher = Sha256::new();
        hasher.update(now.to_le_bytes());
        hasher.update(std::process::id().to_le_bytes());
        hasher.update(counter.to_le_bytes());
        out.extend_from_slice(&hasher.finalize());
        counter += 1;
    }
    out.truncate(len);
    out
}

struct WsClient {
    stream: TcpStream,
    buf: Vec<u8>,
    fragments: Vec<u8>,
}

impl WsClient {
    fn connect(ws_url: &str, timeout: Duration) -> Result<Self, String> {
        let rest = ws_url
            .strip_prefix("ws://")
            .ok_or_else(|| format!("unsupported websocket url: {ws_url}"))?;
        let (host_port, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        let addr = if host_port.contains(':') {
            host_port.to_string()
        } else {
            format!("{host_port}:80")
        };
        let mut stream =
            TcpStream::connect(&addr).map_err(|err| format!("websocket connect failed: {err}"))?;
        stream.set_read_timeout(Some(timeout)).ok();
        stream.set_write_timeout(Some(timeout)).ok();
        let key = base64::engine::general_purpose::STANDARD.encode(pseudo_random_bytes(16));
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|err| format!("websocket handshake write failed: {err}"))?;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            if let Some(index) = find_subslice(&buf, b"\r\n\r\n") {
                break index + 4;
            }
            if buf.len() > 32 * 1024 {
                return Err("websocket handshake response too large".to_string());
            }
            let read = stream
                .read(&mut chunk)
                .map_err(|err| format!("websocket handshake read failed: {err}"))?;
            if read == 0 {
                return Err("websocket handshake connection closed".to_string());
            }
            buf.extend_from_slice(&chunk[..read]);
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let status_line = headers.lines().next().unwrap_or("").to_string();
        if !status_line.contains(" 101") {
            return Err(format!("websocket handshake rejected: {status_line}"));
        }
        let leftover = buf.split_off(header_end);
        Ok(Self {
            stream,
            buf: leftover,
            fragments: Vec::new(),
        })
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let mask = pseudo_random_bytes(4);
        if payload.len() < 126 {
            frame.push(0x80 | payload.len() as u8);
        } else if payload.len() <= 65_535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        for (index, byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask[index % 4]);
        }
        self.stream
            .write_all(&frame)
            .map_err(|err| format!("websocket write failed: {err}"))?;
        self.stream
            .flush()
            .map_err(|err| format!("websocket flush failed: {err}"))
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes())
    }

    fn read_message(&mut self, deadline: Instant) -> Result<String, String> {
        loop {
            if let Some(message) = self.parse_buffered()? {
                return Ok(message);
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("timed out waiting for browser response".to_string());
            }
            let wait = deadline
                .saturating_duration_since(now)
                .min(Duration::from_millis(250))
                .max(Duration::from_millis(20));
            self.stream.set_read_timeout(Some(wait)).ok();
            let mut chunk = [0u8; 16 * 1024];
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("browser websocket closed".to_string()),
                Ok(read) => self.buf.extend_from_slice(&chunk[..read]),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(err) => return Err(format!("websocket read failed: {err}")),
            }
        }
    }

    /// Parse one complete frame from the buffer if available.
    fn parse_buffered(&mut self) -> Result<Option<String>, String> {
        if self.buf.len() < 2 {
            return Ok(None);
        }
        let first = self.buf[0];
        let second = self.buf[1];
        let fin = first & 0x80 != 0;
        let opcode = first & 0x0f;
        let masked = second & 0x80 != 0;
        let length_code = second & 0x7f;
        let mut offset = 2usize;
        let payload_len: usize = match length_code {
            0..=125 => length_code as usize,
            126 => {
                if self.buf.len() < offset + 2 {
                    return Ok(None);
                }
                let len = u16::from_be_bytes([self.buf[offset], self.buf[offset + 1]]) as usize;
                offset += 2;
                len
            }
            127 => {
                if self.buf.len() < offset + 8 {
                    return Ok(None);
                }
                let mut bytes = [0u8; 8];
                bytes.copy_from_slice(&self.buf[offset..offset + 8]);
                offset += 8;
                u64::from_be_bytes(bytes) as usize
            }
            _ => unreachable!(),
        };
        let mask = if masked {
            if self.buf.len() < offset + 4 {
                return Ok(None);
            }
            let mask = [
                self.buf[offset],
                self.buf[offset + 1],
                self.buf[offset + 2],
                self.buf[offset + 3],
            ];
            offset += 4;
            Some(mask)
        } else {
            None
        };
        if self.buf.len() < offset + payload_len {
            return Ok(None);
        }
        let mut payload = self.buf[offset..offset + payload_len].to_vec();
        self.buf.drain(..offset + payload_len);
        if let Some(mask) = mask {
            for (index, byte) in payload.iter_mut().enumerate() {
                *byte ^= mask[index % 4];
            }
        }
        match opcode {
            0x1 | 0x2 => {
                if fin {
                    Ok(Some(String::from_utf8_lossy(&payload).into_owned()))
                } else {
                    self.fragments = payload;
                    Ok(None)
                }
            }
            0x0 => {
                self.fragments.extend_from_slice(&payload);
                if fin {
                    let data = std::mem::take(&mut self.fragments);
                    Ok(Some(String::from_utf8_lossy(&data).into_owned()))
                } else {
                    Ok(None)
                }
            }
            0x8 => Err("browser closed the websocket".to_string()),
            0x9 => {
                self.send_frame(0xA, &payload)?;
                Ok(None)
            }
            0xA => Ok(None),
            _ => Ok(None),
        }
    }
}

struct Cdp {
    ws: WsClient,
    next_id: i64,
    events: Vec<Value>,
}

impl Cdp {
    fn connect(ws_url: &str, timeout: Duration) -> Result<Self, String> {
        Ok(Self {
            ws: WsClient::connect(ws_url, timeout)?,
            next_id: 0,
            events: Vec::new(),
        })
    }

    fn call(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let message = json!({"id": id, "method": method, "params": params});
        self.ws.send_text(&message.to_string())?;
        loop {
            let raw = self.ws.read_message(deadline)?;
            let value: Value =
                serde_json::from_str(&raw).map_err(|err| format!("invalid CDP message: {err}"))?;
            if value.get("id").and_then(Value::as_i64) == Some(id) {
                if let Some(error) = value.get("error") {
                    return Err(format!("CDP {method} failed: {error}"));
                }
                return Ok(value.get("result").cloned().unwrap_or(Value::Null));
            }
            if value.get("method").is_some() {
                self.events.push(value);
            }
        }
    }

    fn wait_for_event(
        &mut self,
        method: &str,
        from_index: usize,
        deadline: Instant,
    ) -> Result<(), String> {
        loop {
            if self.events[from_index..]
                .iter()
                .any(|event| event.get("method").and_then(Value::as_str) == Some(method))
            {
                return Ok(());
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(format!("timed out waiting for browser event {method}"));
            }
            let remaining = deadline.saturating_duration_since(now);
            let raw = match self
                .ws
                .read_message(now + remaining.min(Duration::from_millis(500)))
            {
                Ok(raw) => raw,
                Err(err)
                    if err.contains("timed out waiting for browser response")
                        && Instant::now() < deadline =>
                {
                    continue;
                }
                Err(err) => return Err(err),
            };
            let value: Value =
                serde_json::from_str(&raw).map_err(|err| format!("invalid CDP message: {err}"))?;
            if value.get("method").is_some() {
                self.events.push(value);
            }
        }
    }
}

fn truncate_chars(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        text
    } else {
        let mut out: String = text.chars().take(max).collect();
        out.push_str("\n…[truncated]");
        out
    }
}

fn evaluate(cdp: &mut Cdp, expression: &str, deadline: Instant) -> Result<Value, String> {
    let result = cdp.call(
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true,
            "userGesture": true
        }),
        deadline,
    )?;
    if let Some(details) = result.get("exceptionDetails") {
        let description = details
            .get("exception")
            .and_then(|exception| exception.get("description"))
            .and_then(Value::as_str)
            .or_else(|| details.get("text").and_then(Value::as_str))
            .unwrap_or("JavaScript evaluation failed");
        return Err(description.to_string());
    }
    let remote = result.get("result").cloned().unwrap_or(Value::Null);
    if remote.get("type").and_then(Value::as_str) == Some("undefined") {
        return Ok(Value::Null);
    }
    Ok(remote.get("value").cloned().unwrap_or(Value::Null))
}

fn selector_js(selector: &str) -> Result<String, String> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Err("selector must not be empty".to_string());
    }
    if selector.chars().count() > MAX_SELECTOR_CHARS {
        return Err("selector is too long".to_string());
    }
    serde_json::to_string(selector).map_err(|err| format!("invalid selector: {err}"))
}

fn require_string<'a>(
    action: &'a Value,
    field: &str,
    action_type: &str,
) -> Result<&'a str, String> {
    action
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("action '{action_type}' requires a string field '{field}'"))
}

fn action_kind(action: &Value, index: usize) -> Result<&str, String> {
    let kind = action
        .get("type")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if kind.is_empty() {
        return Err(format!("action {index} is missing a string field 'type'"));
    }
    Ok(kind)
}

fn element_center(cdp: &mut Cdp, selector: &str, deadline: Instant) -> Result<(f64, f64), String> {
    let sel = selector_js(selector)?;
    let expression = format!(
        "(() => {{
            const el = document.querySelector({sel});
            if (!el) throw new Error('element not found: ' + {sel});
            el.scrollIntoView({{block: 'center', inline: 'center'}});
            const rect = el.getBoundingClientRect();
            if (rect.width <= 0 || rect.height <= 0) throw new Error('element is not visible: ' + {sel});
            return {{x: rect.left + rect.width / 2, y: rect.top + rect.height / 2}};
        }})()"
    );
    let point = evaluate(cdp, &expression, deadline)?;
    let x = point
        .get("x")
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("cannot resolve position for selector '{selector}'"))?;
    let y = point
        .get("y")
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("cannot resolve position for selector '{selector}'"))?;
    Ok((x, y))
}

fn dispatch_click(cdp: &mut Cdp, selector: &str, deadline: Instant) -> Result<(), String> {
    let (x, y) = element_center(cdp, selector, deadline)?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({"type": "mouseMoved", "x": x, "y": y}),
        deadline,
    )?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({
            "type": "mousePressed",
            "x": x,
            "y": y,
            "button": "left",
            "buttons": 1,
            "clickCount": 1
        }),
        deadline,
    )?;
    cdp.call(
        "Input.dispatchMouseEvent",
        json!({
            "type": "mouseReleased",
            "x": x,
            "y": y,
            "button": "left",
            "buttons": 0,
            "clickCount": 1
        }),
        deadline,
    )?;
    Ok(())
}

fn dispatch_fill(
    cdp: &mut Cdp,
    selector: &str,
    value: &str,
    deadline: Instant,
) -> Result<(), String> {
    let sel = selector_js(selector)?;
    let focus = format!(
        "(() => {{
            const el = document.querySelector({sel});
            if (!el) throw new Error('element not found: ' + {sel});
            el.scrollIntoView({{block: 'center', inline: 'center'}});
            el.focus();
            const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
            const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
            if (setter) setter.call(el, ''); else el.value = '';
            el.dispatchEvent(new Event('input', {{bubbles: true}}));
            return true;
        }})()"
    );
    evaluate(cdp, &focus, deadline)?;
    if !value.is_empty() {
        cdp.call("Input.insertText", json!({"text": value}), deadline)?;
    }
    evaluate(
        cdp,
        "(() => { const el = document.activeElement; if (el) el.dispatchEvent(new Event('change', {bubbles: true})); return true; })()",
        deadline,
    )?;
    Ok(())
}

fn run_action(
    cdp: &mut Cdp,
    action: &Value,
    index: usize,
    deadline: Instant,
) -> Result<Value, String> {
    let kind = action_kind(action, index)?;
    match kind {
        "eval" => {
            let expression = require_string(action, "expression", kind)?;
            if expression.trim().is_empty() {
                return Err("action 'eval' requires a non-empty expression".to_string());
            }
            let value = evaluate(cdp, expression, deadline)?;
            let value = match value {
                Value::String(text) => Value::String(truncate_chars(text, MAX_EVAL_CHARS)),
                other => other,
            };
            Ok(json!({"type": "eval", "index": index, "ok": true, "value": value}))
        }
        "click" => {
            let selector = require_string(action, "selector", kind)?;
            dispatch_click(cdp, selector, deadline)?;
            std::thread::sleep(Duration::from_millis(80));
            Ok(json!({"type": "click", "index": index, "ok": true, "selector": selector}))
        }
        "fill" => {
            let selector = require_string(action, "selector", kind)?;
            let value = action.get("value").and_then(Value::as_str).unwrap_or("");
            dispatch_fill(cdp, selector, value, deadline)?;
            std::thread::sleep(Duration::from_millis(60));
            Ok(json!({"type": "fill", "index": index, "ok": true, "selector": selector}))
        }
        "wait" => {
            let ms = action
                .get("ms")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .min(5_000);
            let now = Instant::now();
            if now >= deadline {
                return Err("action 'wait' exceeded the task timeout".to_string());
            }
            std::thread::sleep(
                Duration::from_millis(ms).min(deadline.saturating_duration_since(now)),
            );
            Ok(json!({"type": "wait", "index": index, "ok": true, "ms": ms}))
        }
        "wait_for" => {
            let selector = require_string(action, "selector", kind)?;
            let sel = selector_js(selector)?;
            let timeout_ms = action
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(5_000)
                .min(30_000);
            let wait_deadline = deadline.min(Instant::now() + Duration::from_millis(timeout_ms));
            let expression = format!("Boolean(document.querySelector({sel}))");
            loop {
                let found = evaluate(cdp, &expression, deadline)
                    .map(|value| value.as_bool().unwrap_or(false))
                    .unwrap_or(false);
                if found {
                    break;
                }
                if Instant::now() >= wait_deadline {
                    return Err(format!(
                        "wait_for timed out after {timeout_ms}ms for selector '{selector}'"
                    ));
                }
                std::thread::sleep(Duration::from_millis(80));
            }
            Ok(json!({"type": "wait_for", "index": index, "ok": true, "selector": selector}))
        }
        "text" => {
            let value = evaluate(
                cdp,
                "document.body ? document.body.innerText : ''",
                deadline,
            )?;
            let text = value.as_str().unwrap_or("").to_string();
            Ok(json!({
                "type": "text",
                "index": index,
                "ok": true,
                "value": truncate_chars(text, MAX_EVAL_CHARS)
            }))
        }
        "html" => {
            let value = evaluate(
                cdp,
                "document.documentElement ? document.documentElement.outerHTML : ''",
                deadline,
            )?;
            let text = value.as_str().unwrap_or("").to_string();
            Ok(json!({
                "type": "html",
                "index": index,
                "ok": true,
                "value": truncate_chars(text, MAX_EVAL_CHARS)
            }))
        }
        "title" => {
            let value = evaluate(cdp, "document.title", deadline)?;
            Ok(json!({"type": "title", "index": index, "ok": true, "value": value}))
        }
        "url" => {
            let value = evaluate(cdp, "location.href", deadline)?;
            Ok(json!({"type": "url", "index": index, "ok": true, "value": value}))
        }
        other => Err(format!(
            "unsupported action type '{other}': supported eval, click, fill, wait, wait_for, text, html, title, url"
        )),
    }
}

/// Validate and execute a `browser.automate` task payload.
pub fn automate(input: &Value, timeout_ms: Option<u64>) -> Result<Value, BackendError> {
    let raw_url = input
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if raw_url.is_empty() {
        return Err(BackendError::invalid_input(
            "input must contain a non-empty string field 'url'",
        ));
    }
    let lower = raw_url.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(BackendError::invalid_input(
            "url must start with http:// or https://",
        ));
    }
    let actions = input
        .get("actions")
        .and_then(Value::as_array)
        .ok_or_else(|| BackendError::invalid_input("input must contain an 'actions' array"))?;
    if actions.is_empty() {
        return Err(BackendError::invalid_input(
            "'actions' must contain at least one action",
        ));
    }
    if actions.len() > MAX_ACTIONS {
        return Err(BackendError::invalid_input(format!(
            "'actions' supports at most {MAX_ACTIONS} steps"
        )));
    }
    // Validate action shapes up front before starting a browser.
    for (index, action) in actions.iter().enumerate() {
        let kind = action_kind(action, index).map_err(BackendError::invalid_input)?;
        match kind {
            "eval" => {
                let expression = require_string(action, "expression", kind)
                    .map_err(BackendError::invalid_input)?;
                if expression.trim().is_empty() {
                    return Err(BackendError::invalid_input(
                        "action 'eval' requires a non-empty expression",
                    ));
                }
            }
            "click" | "wait_for" | "text" | "html" | "title" | "url" => {
                if kind == "click" || kind == "wait_for" {
                    require_string(action, "selector", kind)
                        .map_err(BackendError::invalid_input)?;
                }
            }
            "fill" => {
                require_string(action, "selector", kind).map_err(BackendError::invalid_input)?;
                if let Some(value) = action.get("value")
                    && !value.is_string()
                {
                    return Err(BackendError::invalid_input(
                        "action 'fill' requires 'value' to be a string",
                    ));
                }
            }
            "wait" => {}
            other => {
                return Err(BackendError::invalid_input(format!(
                    "unsupported action type '{other}': supported eval, click, fill, wait, wait_for, text, html, title, url"
                )));
            }
        }
    }
    let timeout_ms = timeout_ms.unwrap_or(20_000).clamp(3_000, 60_000);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let _launch_guard = BROWSER_LAUNCH_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (session, ws_url) = launch_browser(deadline).map_err(BackendError::execution)?;
    let result = (|| -> Result<Value, String> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let mut cdp = Cdp::connect(&ws_url, remaining)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        cdp.ws.stream.set_read_timeout(Some(remaining)).ok();
        cdp.call("Page.enable", json!({}), deadline)?;
        cdp.call("Runtime.enable", json!({}), deadline)?;
        let event_mark = cdp.events.len();
        let navigation = cdp.call("Page.navigate", json!({"url": raw_url}), deadline)?;
        if let Some(error) = navigation
            .get("errorText")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            return Err(format!("navigation to {raw_url} failed: {error}"));
        }
        cdp.wait_for_event("Page.loadEventFired", event_mark, deadline)?;
        let mut results = Vec::with_capacity(actions.len());
        for (index, action) in actions.iter().enumerate() {
            if Instant::now() >= deadline {
                return Err(
                    "browser automation timed out before completing all actions".to_string()
                );
            }
            results.push(run_action(&mut cdp, action, index, deadline)?);
        }
        let final_url = evaluate(&mut cdp, "location.href", deadline)?
            .as_str()
            .unwrap_or("")
            .to_string();
        let title = evaluate(&mut cdp, "document.title", deadline)?
            .as_str()
            .unwrap_or("")
            .to_string();
        let text = evaluate(
            &mut cdp,
            "document.body ? document.body.innerText : ''",
            deadline,
        )?
        .as_str()
        .unwrap_or("")
        .to_string();
        Ok(json!({
            "url": raw_url,
            "final_url": final_url,
            "title": title,
            "action_count": results.len(),
            "actions": results,
            "text": truncate_chars(text, MAX_EVAL_CHARS),
        }))
    })();
    drop(session);
    result.map_err(BackendError::execution)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn serve_pages() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            for _ in 0..12 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let body = "<!doctype html><html><head><title>Automation Page</title></head><body>\
                    <h1 id=\"head\">Hello automation</h1>\
                    <input id=\"name\" />\
                    <button id=\"go\" onclick=\"document.getElementById('out').textContent = 'hello ' + document.getElementById('name').value\">Go</button>\
                    <div id=\"out\">idle</div>\
                    <script>window.__loaded = true; setTimeout(() => { document.getElementById('late').textContent = 'late-ready'; }, 150);</script>\
                    <div id=\"late\"></div></body></html>";
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (format!("http://{addr}/"), handle)
    }

    #[test]
    fn validates_automation_requests_before_launching() {
        let err = automate(&json!({}), Some(5_000)).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        let err = automate(
            &json!({"url": "file:///etc/passwd", "actions": []}),
            Some(5_000),
        )
        .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        let err = automate(
            &json!({"url": "http://127.0.0.1:1/", "actions": []}),
            Some(5_000),
        )
        .unwrap_err();
        assert!(
            err.message.contains("at least one action"),
            "{}",
            err.message
        );
        let err = automate(
            &json!({"url": "http://127.0.0.1:1/", "actions": [{"type": "fly"}]}),
            Some(5_000),
        )
        .unwrap_err();
        assert!(
            err.message.contains("unsupported action type"),
            "{}",
            err.message
        );
        let err = automate(
            &json!({"url": "http://127.0.0.1:1/", "actions": [{"type": "click"}]}),
            Some(5_000),
        )
        .unwrap_err();
        assert!(err.message.contains("selector"), "{}", err.message);
        let err = automate(
            &json!({"url": "http://127.0.0.1:1/", "actions": [{"type": "eval", "expression": "  "}]}),
            Some(5_000),
        )
        .unwrap_err();
        assert!(err.message.contains("expression"), "{}", err.message);
        let err = automate(
            &json!({"url": "http://127.0.0.1:1/", "actions": [{"type": "fill", "selector": "#a", "value": 5}]}),
            Some(5_000),
        )
        .unwrap_err();
        assert!(err.message.contains("value"), "{}", err.message);
    }

    #[test]
    fn drives_headless_browser_eval_fill_click_and_wait_for() {
        if find_browser().is_none() {
            eprintln!("SKIP drives_headless_browser: no Chromium browser found");
            return;
        }
        let (url, handle) = serve_pages();
        let output = automate(
            &json!({
                "url": url,
                "actions": [
                    {"type": "eval", "expression": "window.__loaded === true"},
                    {"type": "eval", "expression": "document.title"},
                    {"type": "fill", "selector": "#name", "value": "WOR"},
                    {"type": "click", "selector": "#go"},
                    {"type": "eval", "expression": "document.querySelector('#out').textContent"},
                    {"type": "wait_for", "selector": "#late", "timeout_ms": 2000},
                    {"type": "wait", "ms": 250},
                    {"type": "text"},
                    {"type": "title"},
                    {"type": "url"}
                ]
            }),
            Some(40_000),
        )
        .expect("browser automation should succeed");
        assert_eq!(output["title"], "Automation Page", "{output}");
        assert_eq!(output["action_count"], 10);
        let actions = output["actions"].as_array().unwrap();
        assert_eq!(actions[0]["value"], true, "{output}");
        assert_eq!(actions[1]["value"], "Automation Page");
        assert_eq!(actions[4]["value"], "hello WOR", "{output}");
        assert!(
            actions[7]["value"]
                .as_str()
                .unwrap_or("")
                .contains("Hello automation"),
            "{output}"
        );
        assert_eq!(actions[8]["value"], "Automation Page");
        let text = output["text"].as_str().unwrap();
        assert!(text.contains("Hello automation"), "{text}");
        assert!(text.contains("hello WOR"), "{text}");
        assert!(
            text.contains("late-ready")
                || actions[7]["value"]
                    .as_str()
                    .unwrap_or("")
                    .contains("late-ready"),
            "late content missing: {text:?}"
        );
        assert!(
            output["final_url"]
                .as_str()
                .unwrap()
                .starts_with("http://127.0.0.1:")
        );
        drop(handle);
    }

    #[test]
    fn reports_javascript_errors_and_missing_elements() {
        if find_browser().is_none() {
            eprintln!("SKIP reports_javascript_errors: no Chromium browser found");
            return;
        }
        let (url, _handle) = serve_pages();
        let err = automate(
            &json!({
                "url": url,
                "actions": [{"type": "eval", "expression": "throw new Error('boom-js')"}]
            }),
            Some(40_000),
        )
        .unwrap_err();
        assert!(err.message.contains("boom-js"), "{}", err.message);
        let err = automate(
            &json!({
                "url": url,
                "actions": [{"type": "click", "selector": "#missing"}]
            }),
            Some(40_000),
        )
        .unwrap_err();
        assert!(err.message.contains("element not found"), "{}", err.message);
    }
}
