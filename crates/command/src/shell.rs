use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use wor_interface::{Backend, BackendError};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

pub const SHELL_CAPABILITY: &str = "shell.exec";

/// Embedded backend that executes shell scripts with captured output and a
/// hard timeout. The same implementation can be served by a worker process
/// via [`ShellBackend::custom`].
pub struct ShellBackend {
    descriptor: BackendDescriptor,
}

impl ShellBackend {
    pub fn embedded() -> Self {
        Self::custom("embedded.shell", BackendKind::Embedded, "Shell")
    }

    pub fn custom(id: &str, kind: BackendKind, name: &str) -> Self {
        Self {
            descriptor: BackendDescriptor::new(
                id,
                name,
                env!("CARGO_PKG_VERSION"),
                kind,
                "Executes shell commands with captured stdout/stderr and a timeout",
                vec![Capability::new(SHELL_CAPABILITY).expect("valid built-in capability")],
            ),
        }
    }
}

impl Backend for ShellBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        if task.capability.as_str() != SHELL_CAPABILITY {
            return Err(BackendError::unsupported(format!(
                "{} only supports {SHELL_CAPABILITY}",
                self.descriptor.id
            )));
        }
        let script = task
            .input
            .get("command")
            .or_else(|| task.input.get("script"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                BackendError::invalid_input(
                    "input must contain a string field 'command' (alias: 'script')",
                )
            })?;
        if script.trim().is_empty() {
            return Err(BackendError::invalid_input("command must not be empty"));
        }

        let timeout_ms = task
            .input
            .get("timeout_ms")
            .and_then(Value::as_u64)
            .or(task.timeout_ms)
            .unwrap_or(30_000);
        if timeout_ms == 0 {
            return Err(BackendError::invalid_input(
                "timeout_ms must be greater than 0",
            ));
        }

        let cwd = resolve_cwd(task.input.get("cwd").and_then(Value::as_str))?;

        let mut process = shell_command(script);
        process
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = process
            .spawn()
            .map_err(|e| BackendError::execution(format!("failed to start shell: {e}")))?;

        // Drain pipes on background threads so large outputs cannot deadlock
        // the child while we wait for exit.
        let stdout_reader = child.stdout.take().map(|mut pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        });
        let stderr_reader = child.stderr.take().map(|mut pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = pipe.read_to_end(&mut buf);
                buf
            })
        });

        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(BackendError::execution(format!(
                        "failed while waiting for command: {err}"
                    )));
                }
            }
        };

        let Some(status) = status else {
            // Do not join the pipe readers here: a grandchild process spawned
            // by the shell may still hold the pipes open after we kill the
            // direct child. The reader threads exit on their own once the
            // pipes close, and the timeout is reported immediately.
            return Err(BackendError::execution(format!(
                "command timed out after {timeout_ms} ms"
            )));
        };
        let stdout = collect(stdout_reader);
        let stderr = collect(stderr_reader);

        Ok(json!({
            "exit_code": status.code(),
            "success": status.success(),
            "stdout": stdout,
            "stderr": stderr,
            "cwd": cwd.display().to_string(),
        }))
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("shell available")
    }
}

fn collect(handle: Option<thread::JoinHandle<Vec<u8>>>) -> String {
    handle
        .and_then(|h| h.join().ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

fn resolve_cwd(raw: Option<&str>) -> Result<PathBuf, BackendError> {
    let base = std::env::current_dir()
        .map_err(|e| BackendError::execution(format!("cannot determine working directory: {e}")))?;
    let cwd = match raw {
        Some(dir) => {
            let path = Path::new(dir);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                base.join(path)
            }
        }
        None => base,
    };
    if !cwd.is_dir() {
        return Err(BackendError::invalid_input(format!(
            "working directory '{}' does not exist",
            cwd.display()
        )));
    }
    Ok(cwd)
}

#[cfg(windows)]
fn shell_command(script: &str) -> ProcessCommand {
    let mut cmd = ProcessCommand::new("cmd");
    cmd.args(["/D", "/S", "/C", script]);
    cmd
}

#[cfg(not(windows))]
fn shell_command(script: &str) -> ProcessCommand {
    let mut cmd = ProcessCommand::new("sh");
    cmd.args(["-c", script]);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;
    use wor_model::{TaskRequest, TaskStatus};

    fn shell_task(script: &str, timeout_ms: Option<u64>) -> Task {
        let request = TaskRequest::new(
            Capability::new(SHELL_CAPABILITY).unwrap(),
            json!({"command": script}),
        );
        Task {
            id: "test-task".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: timeout_ms.or(Some(10_000)),
            status: TaskStatus::Running,
            backend_id: Some("embedded.shell".into()),
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    #[test]
    fn executes_commands_and_captures_output() {
        let backend = ShellBackend::embedded();
        #[cfg(windows)]
        let script = "echo hello && echo oops 1>&2";
        #[cfg(not(windows))]
        let script = "echo hello && echo oops 1>&2";
        let output = backend.execute(&shell_task(script, None)).unwrap();
        assert_eq!(output["success"], true);
        assert_eq!(output["exit_code"], 0);
        let stdout = output["stdout"].as_str().unwrap();
        let stderr = output["stderr"].as_str().unwrap();
        assert!(stdout.contains("hello"), "stdout was {stdout:?}");
        assert!(stderr.contains("oops"), "stderr was {stderr:?}");
    }

    #[test]
    fn reports_nonzero_exit_as_output_not_transport_error() {
        let backend = ShellBackend::embedded();
        #[cfg(windows)]
        let script = "exit /b 3";
        #[cfg(not(windows))]
        let script = "exit 3";
        let output = backend.execute(&shell_task(script, None)).unwrap();
        assert_eq!(output["success"], false);
        assert_eq!(output["exit_code"], 3);
    }

    #[test]
    fn rejects_bad_input() {
        let backend = ShellBackend::embedded();
        let mut task = shell_task("echo hi", None);
        task.input = json!({});
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);

        let mut task = shell_task("echo hi", None);
        task.input = json!({"command": "echo hi", "cwd": "/definitely/not/a/dir"});
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);

        let mut task = shell_task("echo hi", None);
        task.capability = Capability::new("math.evaluate").unwrap();
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Unsupported);
    }

    #[test]
    fn enforces_command_timeout() {
        let backend = ShellBackend::embedded();
        #[cfg(windows)]
        let script = "ping -n 6 127.0.0.1 > nul";
        #[cfg(not(windows))]
        let script = "sleep 5";
        let started = Instant::now();
        let err = backend.execute(&shell_task(script, Some(200))).unwrap_err();
        assert!(err.message.contains("timed out"), "unexpected error: {err}");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "timeout took too long: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn descriptor_identifies_capability() {
        let descriptor = ShellBackend::embedded().descriptor();
        assert_eq!(descriptor.id, "embedded.shell");
        assert_eq!(descriptor.kind, BackendKind::Embedded);
        assert_eq!(descriptor.capabilities[0].as_str(), SHELL_CAPABILITY);
    }
}
