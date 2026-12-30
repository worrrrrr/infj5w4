//! Embedded browser backend: fetches HTTP(S) resources for the Browser
//! sidebar and returns metadata, readable text and raw content. No JavaScript
//! is executed; the backend is a bounded, timeout-guarded HTTP fetcher.

use serde_json::{Value, json};
use std::io::Read;
use std::time::Duration;
use wor_interface::{Backend, BackendError};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

pub const BROWSER_FETCH_CAPABILITY: &str = "browser.fetch";
pub const BROWSER_AUTOMATE_CAPABILITY: &str = "browser.automate";

const MAX_FETCH_BYTES: usize = 1024 * 1024;
const DEFAULT_FETCH_BYTES: usize = 256 * 1024;
const MAX_TEXT_CHARS: usize = 120_000;

/// Embedded backend that fetches web pages for the Browser side panel.
pub struct BrowserBackend {
    descriptor: BackendDescriptor,
}

impl BrowserBackend {
    pub fn embedded() -> Self {
        Self::custom("embedded.browser", BackendKind::Embedded, "Browser")
    }

    pub fn custom(id: &str, kind: BackendKind, name: &str) -> Self {
        Self {
            descriptor: BackendDescriptor::new(
                id,
                name,
                env!("CARGO_PKG_VERSION"),
                kind,
                "Fetches HTTP(S) pages and drives a headless Chromium browser (navigate, eval JS, click, fill, wait, extract text)",
                vec![
                    Capability::new(BROWSER_FETCH_CAPABILITY).expect("valid built-in capability"),
                    Capability::new(BROWSER_AUTOMATE_CAPABILITY)
                        .expect("valid built-in capability"),
                ],
            ),
        }
    }
}

impl Backend for BrowserBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        if task.capability.as_str() == BROWSER_AUTOMATE_CAPABILITY {
            return crate::automation::automate(&task.input, task.timeout_ms);
        }
        if task.capability.as_str() != BROWSER_FETCH_CAPABILITY {
            return Err(BackendError::unsupported(format!(
                "{} only supports {BROWSER_FETCH_CAPABILITY} and {BROWSER_AUTOMATE_CAPABILITY}",
                self.descriptor.id
            )));
        }
        let raw_url = task
            .input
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
        let max_bytes = task
            .input
            .get("max_bytes")
            .and_then(Value::as_u64)
            .map(|value| (value as usize).clamp(1, MAX_FETCH_BYTES))
            .unwrap_or(DEFAULT_FETCH_BYTES);
        let timeout_ms = task
            .input
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .or(task.timeout_ms)
            .unwrap_or(15_000)
            .clamp(1_000, 60_000);
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_millis(timeout_ms))
            .build();
        let response = match agent.get(raw_url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(code, response)) => {
                let content_type = response.header("content-type").unwrap_or("").to_string();
                let final_url = response.get_url().to_string();
                let mut bytes = Vec::new();
                let _ = response
                    .into_reader()
                    .take((max_bytes + 1) as u64)
                    .read_to_end(&mut bytes);
                let truncated = bytes.len() > max_bytes;
                bytes.truncate(max_bytes);
                let content = String::from_utf8_lossy(&bytes).into_owned();
                let (title, text, binary) = analyze(&content, &content_type);
                return Ok(json!({
                    "url": raw_url,
                    "final_url": final_url,
                    "status": code,
                    "content_type": content_type,
                    "title": title,
                    "content": content,
                    "text": limit_chars(text),
                    "binary": binary,
                    "truncated": truncated,
                    "bytes": bytes.len(),
                }));
            }
            Err(err) => {
                return Err(BackendError::execution(format!(
                    "browser fetch failed: {err}"
                )));
            }
        };
        let status = response.status();
        let content_type = response.header("content-type").unwrap_or("").to_string();
        let final_url = response.get_url().to_string();
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take((max_bytes + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|err| {
                BackendError::execution(format!("failed to read response body: {err}"))
            })?;
        let truncated = bytes.len() > max_bytes;
        bytes.truncate(max_bytes);
        let (title, text, binary) = analyze(&String::from_utf8_lossy(&bytes), &content_type);
        let content = if binary {
            String::new()
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        Ok(json!({
            "url": raw_url,
            "final_url": final_url,
            "status": status,
            "content_type": content_type,
            "title": title,
            "content": content,
            "text": limit_chars(text),
            "binary": binary,
            "truncated": truncated,
            "bytes": bytes.len(),
        }))
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("browser fetch available")
    }
}

fn is_html(content_type: &str, content: &str) -> bool {
    let content_type = content_type.to_ascii_lowercase();
    if content_type.contains("html") || content_type.contains("xml") {
        return true;
    }
    let head = content.trim_start().to_ascii_lowercase();
    head.starts_with("<!doctype html") || head.starts_with("<html")
}

fn decode_entities(text: &str) -> String {
    text.replace("&nbsp;", " ")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// Extract `<title>` (HTML) and readable text, or return the plain content.
fn analyze(content: &str, content_type: &str) -> (String, String, bool) {
    let sample = &content.as_bytes()[..content.len().min(8192)];
    if sample.contains(&0) {
        return (String::new(), String::new(), true);
    }
    if !is_html(content_type, content) {
        return (String::new(), content.to_string(), false);
    }
    let lower = content.to_ascii_lowercase();
    let title = if let Some(start) = lower.find("<title") {
        let after = &content[start..];
        if let Some(open) = after.find('>') {
            let rest = &after[open + 1..];
            if let Some(end) = rest.to_ascii_lowercase().find("</title") {
                decode_entities(rest[..end].trim())
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    // Strip scripts/styles then tags to produce readable text.
    let mut cleaned = String::with_capacity(content.len());
    let mut rest = content;
    loop {
        let lower = rest.to_ascii_lowercase();
        let start = match (lower.find("<script"), lower.find("<style")) {
            (Some(script), Some(style)) => Some(script.min(style)),
            (Some(script), None) => Some(script),
            (None, Some(style)) => Some(style),
            (None, None) => None,
        };
        let Some(start) = start else {
            cleaned.push_str(rest);
            break;
        };
        cleaned.push_str(&rest[..start]);
        let tag = if lower[start..].starts_with("<script") {
            "</script"
        } else {
            "</style"
        };
        if let Some(end) = lower[start..].find(tag) {
            let after = &rest[start + end..];
            if let Some(close) = after.find('>') {
                rest = &after[close + 1..];
            } else {
                break;
            }
        } else {
            break;
        }
    }
    let mut text = String::new();
    let mut in_tag = false;
    let mut last_was_space = false;
    for ch in cleaned.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !last_was_space {
                    text.push(' ');
                    last_was_space = true;
                }
            }
            '>' => in_tag = false,
            _ if in_tag => {}
            '\n' | '\r' | '\t' | ' ' => {
                if !last_was_space {
                    text.push(' ');
                    last_was_space = true;
                }
            }
            other => {
                text.push(other);
                last_was_space = false;
            }
        }
    }
    (title, decode_entities(text.trim()), false)
}

fn limit_chars(text: String) -> String {
    if text.chars().count() <= MAX_TEXT_CHARS {
        text
    } else {
        let mut out: String = text.chars().take(MAX_TEXT_CHARS).collect();
        out.push_str("\n…[truncated]");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;
    use wor_model::{TaskRequest, TaskStatus};

    fn fetch_task(input: Value) -> Task {
        let request = TaskRequest::new(Capability::new(BROWSER_FETCH_CAPABILITY).unwrap(), input);
        Task {
            id: "browser-test".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: Some(10_000),
            status: TaskStatus::Running,
            backend_id: Some("embedded.browser".into()),
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    fn serve_once(status: &'static str, content_type: &'static str, body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim().is_empty() {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        format!("http://{addr}/")
    }

    #[test]
    fn fetches_html_page_and_extracts_title_and_text() {
        let url = serve_once(
            "200 OK",
            "text/html; charset=utf-8",
            "<!doctype html><html><head><title>WOR &amp; Test Page</title><style>.x{color:red}</style></head><body><h1>Hello browser</h1><script>alert(1)</script><p>Second line</p></body></html>",
        );
        let backend = BrowserBackend::embedded();
        let output = backend.execute(&fetch_task(json!({"url": url}))).unwrap();
        assert_eq!(output["status"], 200);
        assert_eq!(output["title"], "WOR & Test Page");
        assert_eq!(output["binary"], false);
        assert_eq!(output["truncated"], false);
        let text = output["text"].as_str().unwrap();
        assert!(text.contains("Hello browser"), "{text}");
        assert!(text.contains("Second line"), "{text}");
        assert!(!text.contains("alert"), "{text}");
        assert!(!text.contains("color:red"), "{text}");
        assert!(output["content"].as_str().unwrap().contains("<h1>"));
    }

    #[test]
    fn returns_plain_text_json_and_truncates() {
        let url = serve_once("200 OK", "text/plain", "plain body 12345");
        let backend = BrowserBackend::embedded();
        let output = backend
            .execute(&fetch_task(json!({"url": url, "max_bytes": 5})))
            .unwrap();
        assert_eq!(output["content"], "plain");
        assert_eq!(output["truncated"], true);
        assert_eq!(output["text"], "plain");
        assert_eq!(output["bytes"], 5);

        let url = serve_once(
            "404 Not Found",
            "text/html",
            "<title>Missing</title>not here",
        );
        let output = backend.execute(&fetch_task(json!({"url": url}))).unwrap();
        assert_eq!(output["status"], 404);
        assert_eq!(output["title"], "Missing");
        assert!(output["text"].as_str().unwrap().contains("not here"));
    }

    #[test]
    fn rejects_invalid_urls_and_capability() {
        let backend = BrowserBackend::embedded();
        for bad in ["", "file:///etc/passwd", "ftp://example.test/", "not a url"] {
            let err = backend
                .execute(&fetch_task(json!({"url": bad})))
                .unwrap_err();
            assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        }
        let err = backend.execute(&fetch_task(json!({}))).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        let mut task = fetch_task(json!({"url": "http://127.0.0.1:1/"}));
        task.capability = Capability::new("math.evaluate").unwrap();
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Unsupported);
        assert_eq!(backend.descriptor().id, "embedded.browser");
        assert_eq!(backend.descriptor().capabilities.len(), 2);
        let mut task = fetch_task(json!({"url": "http://127.0.0.1:1/"}));
        task.capability = Capability::new(BROWSER_AUTOMATE_CAPABILITY).unwrap();
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
    }
}
