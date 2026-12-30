//! Server-side helpers for the WOR web frontend.
//!
//! The actual HTTP/JSON bridge lives in `wor-interface::http`; this crate
//! wires it to the built SvelteKit UI and provides a headless startup check
//! used by `wor-server --check` and integration tests.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::Duration;
use wor_core::Core;
use wor_interface::http::{self, HttpConfig};

/// Decide which directory (if any) to serve static web assets from.
///
/// Priority: explicit CLI path, configured `server.static_dir`, then the
/// SvelteKit build output shipped next to this crate (`apps/web/ui/build`).
pub fn resolve_static_dir(
    explicit: Option<PathBuf>,
    configured: Option<PathBuf>,
) -> Option<PathBuf> {
    for candidate in [explicit, configured] {
        match candidate {
            Some(dir) if dir.is_dir() => return Some(dir),
            Some(_) => {}
            None => {}
        }
    }
    let bundled = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui/build");
    bundled.is_dir().then_some(bundled)
}

/// Minimal HTTP/1.1 GET over loopback, used only for startup checks and tests.
pub fn http_get(
    addr: SocketAddr,
    path: &str,
    bearer: Option<&str>,
) -> Result<(u16, String), String> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let auth = bearer
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nAccept: application/json\r\n{auth}Connection: close\r\n\r\n"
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

/// Headless end-to-end startup check: start the real HTTP server on an
/// ephemeral loopback port, call the JSON API over TCP, and shut down.
pub fn server_check(core: &Core, static_dir: Option<PathBuf>) -> Result<String, String> {
    let api = wor_core::system_api(core);
    let mut config = HttpConfig::new("127.0.0.1:0");
    if let Some(dir) = &static_dir {
        config = config.with_static_dir(dir.clone());
    }
    let handle =
        http::spawn(api, config).map_err(|e| format!("failed to start HTTP server: {e}"))?;
    let addr = handle.local_addr();

    let result = (|| -> Result<String, String> {
        let (status, body) = http_get(addr, "/api/health?refresh=1", None)?;
        if status != 200 {
            return Err(format!("/api/health returned HTTP {status}: {body}"));
        }
        let health: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| format!("/api/health returned invalid JSON: {e}"))?;
        if health.get("overall").is_none() || health.get("backends").is_none() {
            return Err(format!("/api/health response is missing fields: {body}"));
        }

        let (status, body) = http_get(addr, "/api/status", None)?;
        if status != 200 {
            return Err(format!("/api/status returned HTTP {status}: {body}"));
        }
        let status_json: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| format!("/api/status returned invalid JSON: {e}"))?;
        if status_json.get("name").and_then(|v| v.as_str()) != Some("WOR") {
            return Err(format!("/api/status did not identify WOR: {body}"));
        }

        let (status, body) = http_get(addr, "/api/capabilities", None)?;
        if status != 200 {
            return Err(format!("/api/capabilities returned HTTP {status}: {body}"));
        }
        let capabilities: serde_json::Value = serde_json::from_str(&body)
            .map_err(|e| format!("/api/capabilities returned invalid JSON: {e}"))?;
        let capability_count = capabilities
            .as_array()
            .map(Vec::len)
            .or_else(|| {
                capabilities
                    .get("capabilities")
                    .and_then(|v| v.as_array())
                    .map(Vec::len)
            })
            .unwrap_or(0);

        if let Some(dir) = &static_dir {
            if !dir.is_dir() {
                return Err(format!(
                    "static directory '{}' does not exist",
                    dir.display()
                ));
            }
        }

        let backend_count = health
            .get("backends")
            .and_then(|v| v.as_array())
            .map(Vec::len)
            .unwrap_or(0);
        Ok(format!(
            "WOR {} server check ok: HTTP API healthy at http://{} with {} backend(s) and {} capability(ies){}",
            wor_core::VERSION,
            addr,
            backend_count,
            capability_count,
            match &static_dir {
                Some(dir) => format!(", web UI served from {}", dir.display()),
                None => " (web UI build not found; API only)".to_string(),
            }
        ))
    })();

    handle.shutdown();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_core(dir: &std::path::Path) -> Arc<Core> {
        let mut config = wor_config::Config::default();
        config.data_dir = dir.join("data");
        config.path = Some(config.data_dir.join("config.json"));
        config.scheduler.workers = 2;
        let core = Arc::new(Core::bootstrap(config).unwrap());
        let _agent = wor_agent::attach(&core);
        core.initialize().unwrap();
        core
    }

    #[test]
    fn static_dir_resolution_prefers_existing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let explicit = dir.path().join("explicit");
        let configured = dir.path().join("configured");
        std::fs::create_dir_all(&explicit).unwrap();
        std::fs::create_dir_all(&configured).unwrap();
        assert_eq!(
            resolve_static_dir(Some(explicit.clone()), Some(configured.clone())),
            Some(explicit)
        );
        // A missing explicit directory falls through to the configured one.
        assert_eq!(
            resolve_static_dir(Some(dir.path().join("missing")), Some(configured.clone())),
            Some(configured)
        );
        // With neither valid, only the bundled build (if present) or None.
        let none = resolve_static_dir(Some(dir.path().join("missing")), None);
        assert!(none.is_none() || none.unwrap().ends_with("ui/build"));
    }

    #[test]
    fn server_check_exercises_the_real_http_api() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path());
        let static_dir = dir.path().join("static");
        std::fs::create_dir_all(&static_dir).unwrap();
        std::fs::write(static_dir.join("index.html"), "<html>WOR test</html>").unwrap();

        let summary = server_check(&core, Some(static_dir.clone())).unwrap();
        assert!(summary.contains("server check ok"), "{summary}");
        assert!(summary.contains("3 backend(s)"), "{summary}");
        assert!(summary.contains("capability(ies)"), "{summary}");
        assert!(summary.contains("web UI served from"), "{summary}");

        // API-only mode when no build directory exists.
        let summary = server_check(&core, None).unwrap();
        assert!(summary.contains("API only"), "{summary}");

        // Direct helper sanity: 200 for health, 404 for unknown paths.
        let api = wor_core::system_api(&core);
        let handle = http::spawn(
            api,
            HttpConfig::new("127.0.0.1:0").with_static_dir(static_dir.clone()),
        )
        .unwrap();
        let addr = handle.local_addr();
        let (status, body) = http_get(addr, "/api/status", None).unwrap();
        assert_eq!(status, 200);
        assert!(body.contains("\"WOR\""));
        let (status, body) = http_get(addr, "/", None).unwrap();
        assert_eq!(status, 200);
        assert!(body.contains("WOR test"));
        let (status, body) = http_get(addr, "/api/nope", None).unwrap();
        assert_eq!(status, 404);
        assert!(body.contains("not_found") || body.contains("error"));
        let (status, body) = http_get(addr, "/api/commands?x=1", None).unwrap();
        // GET on a POST-only route is a method error.
        assert_eq!(status, 405);
        assert!(body.contains("error"));
        handle.shutdown();
        core.shutdown().unwrap();
    }

    #[test]
    fn failed_check_reports_missing_static_dir() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path());
        let missing = dir.path().join("nope");
        let err = server_check(&core, Some(missing)).unwrap_err();
        assert!(err.contains("does not exist"), "{err}");
        core.shutdown().unwrap();
    }
}
