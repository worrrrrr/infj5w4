//! Native desktop workspace shell.
//!
//! Starts the in-process HTTP API + static host for the built WOR web UI on a
//! loopback port and opens it inside a native desktop window backed by the OS
//! WebView (WebView2 on Windows, WebKitGTK on Linux, WKWebView on macOS).
//! This mirrors how modern agent desktops (OpenCode Desktop, DeepSeek
//! Harness) ship a native window around their Svelte client.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoop};
use tao::window::WindowBuilder;
use wor_core::{Core, VERSION, system_api};
use wor_interface::http::{self, HttpConfig, ServerHandle};
use wry::WebViewBuilder;

const WINDOW_TITLE: &str = "WOR · AI Workspace";

/// Locate the built web UI directory.
///
/// Priority: explicit path, `WOR_STATIC_DIR`, a `ui` folder next to the
/// executable, the SvelteKit build inside the repository, then `./build`.
pub fn resolve_ui_dir(explicit: Option<PathBuf>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = explicit {
        candidates.push(dir);
    }
    if let Ok(dir) = std::env::var("WOR_STATIC_DIR")
        && !dir.trim().is_empty()
    {
        candidates.push(PathBuf::from(dir));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        candidates.push(parent.join("ui"));
        candidates.push(parent.join("web/ui/build"));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("web")
            .join("ui")
            .join("build"),
    );
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("apps/web/ui/build"));
        candidates.push(cwd.join("build"));
    }
    candidates
        .into_iter()
        .find(|dir| dir.join("index.html").is_file())
}

fn http_get(addr: SocketAddr, path: &str) -> Result<(u16, String), String> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: text/html,application/json\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("failed to send request: {e}"))?;
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read response: {e}"))?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response: {:.80}", text))?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line: {head}"))?;
    Ok((status, body.to_string()))
}

/// Start the embedded API + static server for the workspace UI.
pub fn start_workspace_server(
    core: &Arc<Core>,
    explicit_ui: Option<PathBuf>,
) -> Result<(ServerHandle, SocketAddr, PathBuf), String> {
    start_workspace_server_on(core, explicit_ui, "127.0.0.1:0")
}

/// Like [`start_workspace_server`] with an explicit bind address.
pub fn start_workspace_server_on(
    core: &Arc<Core>,
    explicit_ui: Option<PathBuf>,
    bind: &str,
) -> Result<(ServerHandle, SocketAddr, PathBuf), String> {
    let ui_dir = resolve_ui_dir(explicit_ui).ok_or_else(|| {
        "web UI build not found: run `npm run build` in apps/web/ui or set WOR_STATIC_DIR"
            .to_string()
    })?;
    let api = system_api(core.as_ref());
    let config = HttpConfig::new(bind).with_static_dir(ui_dir.clone());
    let handle = http::spawn(api, config)
        .map_err(|e| format!("failed to start workspace HTTP server: {e}"))?;
    let addr = handle.local_addr();
    Ok((handle, addr, ui_dir))
}

/// Run the desktop workspace server without opening a window. Used for
/// headless UI tests and debugging; blocks until the process is terminated.
pub fn serve_workspace(
    core: Arc<Core>,
    explicit_ui: Option<PathBuf>,
    bind: &str,
) -> Result<(), String> {
    let (_server, addr, ui_dir) = start_workspace_server_on(&core, explicit_ui, bind)?;
    let url = format!("http://{addr}/");
    println!(
        "WOR desktop workspace server listening on {url} (ui {})",
        ui_dir.display()
    );
    let _ = std::io::Write::flush(&mut std::io::stdout());
    eprintln!("WOR desktop workspace server (headless) at {url}");
    loop {
        std::thread::park();
    }
}

/// Headless check that the desktop workspace server serves the built UI and
/// API. Returns a one-line summary without creating a window.
pub fn workspace_report(core: &Arc<Core>, explicit_ui: Option<PathBuf>) -> Result<String, String> {
    let (server, addr, ui_dir) = start_workspace_server(core, explicit_ui)?;
    let result = (|| -> Result<String, String> {
        let (status, body) = http_get(addr, "/")?;
        if status != 200 {
            return Err(format!("GET / returned HTTP {status}"));
        }
        let lower = body.to_ascii_lowercase();
        if !lower.contains("<!doctype html") || !lower.contains("_app/") {
            return Err("GET / did not return the built WOR web UI index.html".to_string());
        }
        let (status, body) = http_get(addr, "/api/status")?;
        if status != 200 {
            return Err(format!("GET /api/status returned HTTP {status}: {body}"));
        }
        let value: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| format!("GET /api/status returned invalid JSON: {e}"))?;
        if value.get("name").and_then(|v| v.as_str()) != Some("WOR") {
            return Err("GET /api/status did not identify WOR".to_string());
        }
        let backends = value["backends"]["total"].as_u64().unwrap_or(0);
        let capabilities = value["capabilities"].as_u64().unwrap_or(0);
        Ok(format!(
            "WOR {VERSION} desktop workspace ready: ui at {}, api http://{addr} ({backends} backends, {capabilities} capabilities)",
            ui_dir.display()
        ))
    })();
    server.shutdown();
    result
}

/// Launch the native desktop window hosting the WOR workspace UI.
///
/// This function diverges into the platform event loop, so it only returns
/// (with an error) if the window or webview cannot be created.
pub fn run_workspace(core: Arc<Core>, explicit_ui: Option<PathBuf>) -> Result<(), String> {
    let (server, addr, ui_dir) = start_workspace_server(&core, explicit_ui)?;
    let url = format!("http://{addr}/");
    eprintln!("WOR desktop workspace: {url} (ui {})", ui_dir.display());

    let event_loop = EventLoop::new();
    let window = WindowBuilder::new()
        .with_title(WINDOW_TITLE)
        .with_inner_size(LogicalSize::new(1440.0, 900.0))
        .with_min_inner_size(LogicalSize::new(960.0, 640.0))
        .build(&event_loop)
        .map_err(|e| format!("failed to create desktop window: {e}"))?;
    let webview = WebViewBuilder::new()
        .with_url(&url)
        .build(&window)
        .map_err(|e| format!("failed to create desktop webview: {e}"))?;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        if let Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } = event
        {
            *control_flow = ControlFlow::Exit;
        }
        // Keep the window, webview and embedded server alive for the lifetime
        // of the event loop.
        let _ = (&window, &webview, &server, Path::new(&url));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_ui_dir_priority() {
        let dir = tempfile::tempdir().unwrap();
        let explicit = dir.path().join("explicit-ui");
        std::fs::create_dir_all(&explicit).unwrap();
        // A directory without index.html is not accepted as the UI root; the
        // resolver falls back to the repository build when present.
        assert_ne!(
            resolve_ui_dir(Some(explicit.clone())),
            Some(explicit.clone())
        );
        std::fs::write(explicit.join("index.html"), "<!doctype html>").unwrap();
        assert_eq!(resolve_ui_dir(Some(explicit.clone())), Some(explicit));
        let missing = dir.path().join("missing");
        assert_ne!(resolve_ui_dir(Some(missing.clone())), Some(missing));
    }
}
