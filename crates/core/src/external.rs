//! Process and remote backend adapters.
//!
//! Both adapters speak the JSON-lines RPC protocol from `wor_interface::rpc`.
//! * Process backend: long-lived worker child process over stdin/stdout.
//! * Remote backend: one TCP request/response per call (stateless server).
//!
//! Failures are reported as [`BackendError`]s; the core isolates them so a
//! dead worker or unreachable service never crashes the system.

use serde_json::Value;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use wor_config::ExternalBackendConfig;
use wor_interface::rpc::{RpcError, RpcRequest, RpcResponse, method as rpc_method};
use wor_interface::{Backend, BackendContext, BackendError, BackendErrorKind};
use wor_model::{BackendDescriptor, BackendKind, HealthReport, Task};

fn rpc_encode<T: serde::Serialize>(value: &T) -> Result<String, BackendError> {
    let mut line = serde_json::to_string(value)
        .map_err(|e| BackendError::internal(format!("failed to encode RPC message: {e}")))?;
    line.push('\n');
    Ok(line)
}

/// Build the configured external backend by discovering it at bootstrap.
pub fn build_external(cfg: &ExternalBackendConfig) -> Result<Arc<dyn Backend>, String> {
    let timeout = Duration::from_millis(cfg.timeout_ms.unwrap_or(2_000).clamp(100, 60_000));
    match cfg.strategy.as_str() {
        "process" => {
            let backend = ProcessBackend::discover(&cfg.id, &cfg.endpoint, &cfg.args, timeout)?;
            Ok(Arc::new(backend))
        }
        "remote" => {
            let backend = RemoteBackend::discover(&cfg.id, &cfg.endpoint, timeout)?;
            Ok(Arc::new(backend))
        }
        other => Err(format!("unknown external backend strategy '{other}'")),
    }
}

use std::sync::Arc;

// ---------------------------------------------------------------------------
// Process backend
// ---------------------------------------------------------------------------

type WorkerLine = Result<String, String>;

struct ChildIo {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<WorkerLine>,
    next_id: u64,
    _reader: Option<JoinHandle<()>>,
}

impl ChildIo {
    fn spawn(endpoint: &Path, args: &[String]) -> Result<Self, String> {
        let mut command = Command::new(endpoint);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command
            .spawn()
            .map_err(|e| format!("failed to start worker '{}': {e}", endpoint.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "worker stdin was not piped".to_string())?;
        let stdout: ChildStdout = child
            .stdout
            .take()
            .ok_or_else(|| "worker stdout was not piped".to_string())?;
        let (tx, rx) = channel();
        let reader = thread::Builder::new()
            .name("wor-process-backend-reader".to_string())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) => break,
                        Ok(_) => {
                            if tx.send(Ok(line)).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = tx.send(Err(err.to_string()));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| format!("failed to spawn worker reader thread: {e}"))?;
        Ok(Self {
            child,
            stdin,
            rx,
            next_id: 1,
            _reader: Some(reader),
        })
    }
}

impl Drop for ChildIo {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Backend backed by an independent worker process (JSON-lines over stdio).
pub struct ProcessBackend {
    descriptor: BackendDescriptor,
    endpoint: PathBuf,
    args: Vec<String>,
    timeout: Duration,
    state: Mutex<Option<ChildIo>>,
}

impl ProcessBackend {
    /// Spawn the worker once to query its descriptor, keeping the process
    /// alive for subsequent `initialize`/`execute` calls.
    pub fn discover(
        id: &str,
        endpoint: &str,
        args: &[String],
        timeout: Duration,
    ) -> Result<Self, String> {
        let mut backend = Self {
            descriptor: BackendDescriptor::new(
                id.to_string(),
                id.to_string(),
                env!("CARGO_PKG_VERSION"),
                BackendKind::Process,
                "process backend",
                Vec::new(),
            ),
            endpoint: PathBuf::from(endpoint),
            args: args.to_vec(),
            timeout,
            state: Mutex::new(None),
        };
        let value = backend
            .call(rpc_method::DESCRIBE, Value::Null)
            .map_err(|e| e.message)?;
        let mut descriptor: BackendDescriptor = serde_json::from_value(value)
            .map_err(|e| format!("worker returned an invalid descriptor: {e}"))?;
        if !id.trim().is_empty() {
            descriptor.id = id.to_string();
        }
        descriptor.kind = BackendKind::Process;
        backend.descriptor = descriptor;
        Ok(backend)
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, BackendError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.is_none() {
            match ChildIo::spawn(&self.endpoint, &self.args) {
                Ok(io) => *guard = Some(io),
                Err(err) => {
                    return Err(BackendError::unavailable(format!(
                        "process backend '{}': {err}",
                        self.descriptor.id
                    )));
                }
            }
        }
        let io = guard.as_mut().expect("worker was spawned above");
        let id = io.next_id;
        io.next_id += 1;
        let request = RpcRequest::new(id, method, params);
        let line = rpc_encode(&request)?;

        let outcome: Result<RpcResponse, String> = (|| {
            io.stdin
                .write_all(line.as_bytes())
                .and_then(|_| io.stdin.flush())
                .map_err(|e| format!("write failed: {e}"))?;
            match io.rx.recv_timeout(self.timeout) {
                Ok(Ok(response_line)) => serde_json::from_str::<RpcResponse>(response_line.trim())
                    .map_err(|e| format!("invalid response: {e}")),
                Ok(Err(err)) => Err(format!("read failed: {err}")),
                Err(RecvTimeoutError::Timeout) => Err(format!(
                    "no response within {} ms",
                    self.timeout.as_millis()
                )),
                Err(RecvTimeoutError::Disconnected) => Err("worker process exited".to_string()),
            }
        })();

        match outcome {
            Ok(response) if response.ok => Ok(response.result.unwrap_or(Value::Null)),
            Ok(response) => {
                let err = response.error.unwrap_or_else(|| {
                    RpcError::new(
                        "unknown",
                        "worker returned an error without details",
                        BackendErrorKind::Internal,
                    )
                });
                Err(BackendError::from(err))
            }
            Err(message) => {
                // Transport failure: kill the worker so the next call respawns.
                let _ = guard.take();
                Err(BackendError::unavailable(format!(
                    "process backend '{}': {message}",
                    self.descriptor.id
                )))
            }
        }
    }
}

impl Backend for ProcessBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn initialize(&self, ctx: &BackendContext) -> Result<(), BackendError> {
        let params = serde_json::to_value(ctx)
            .map_err(|e| BackendError::internal(format!("failed to encode context: {e}")))?;
        self.call(rpc_method::INITIALIZE, params).map(|_| ())
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        let params = serde_json::to_value(task)
            .map_err(|e| BackendError::internal(format!("failed to encode task: {e}")))?;
        self.call(rpc_method::EXECUTE, params)
    }

    fn health(&self) -> HealthReport {
        match self.call(rpc_method::HEALTH, Value::Null) {
            Ok(value) => serde_json::from_value(value)
                .unwrap_or_else(|e| HealthReport::unhealthy(format!("invalid health report: {e}"))),
            Err(err) => HealthReport::unhealthy(err.message),
        }
    }

    fn shutdown(&self) -> Result<(), BackendError> {
        let result = self.call(rpc_method::SHUTDOWN, Value::Null).map(|_| ());
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(mut io) = guard.take() {
            // Give the worker a moment to exit after its shutdown reply.
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            loop {
                match io.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if std::time::Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    _ => break,
                }
            }
        }
        result
    }
}

// ---------------------------------------------------------------------------
// Remote backend
// ---------------------------------------------------------------------------

fn remote_call(
    addr: &str,
    timeout: Duration,
    method: &str,
    params: Value,
) -> Result<Value, BackendError> {
    let socket_addr = addr
        .to_socket_addrs()
        .map_err(|e| BackendError::unavailable(format!("invalid remote address '{addr}': {e}")))?
        .next()
        .ok_or_else(|| BackendError::unavailable(format!("could not resolve '{addr}'")))?;
    let mut stream = TcpStream::connect_timeout(&socket_addr, timeout).map_err(|e| {
        BackendError::unavailable(format!("cannot connect to remote backend at {addr}: {e}"))
    })?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|_| stream.set_write_timeout(Some(timeout)))
        .map_err(|e| BackendError::unavailable(format!("socket setup failed: {e}")))?;

    let request = RpcRequest::new(1, method, params);
    let line = rpc_encode(&request)?;
    stream
        .write_all(line.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| BackendError::unavailable(format!("failed to send request to {addr}: {e}")))?;

    let mut reader = BufReader::new(stream);
    let mut response_line = String::new();
    reader.read_line(&mut response_line).map_err(|e| {
        BackendError::unavailable(format!("failed to read response from {addr}: {e}"))
    })?;
    if response_line.trim().is_empty() {
        return Err(BackendError::unavailable(format!(
            "remote backend at {addr} closed the connection"
        )));
    }
    let response: RpcResponse = serde_json::from_str(response_line.trim())
        .map_err(|e| BackendError::unavailable(format!("invalid response from {addr}: {e}")))?;
    if response.ok {
        Ok(response.result.unwrap_or(Value::Null))
    } else {
        let err = response.error.unwrap_or_else(|| {
            RpcError::new(
                "unknown",
                "remote backend returned an error without details",
                BackendErrorKind::Internal,
            )
        });
        Err(BackendError::from(err))
    }
}

/// Backend backed by a network service speaking the JSON-lines RPC protocol.
pub struct RemoteBackend {
    descriptor: BackendDescriptor,
    addr: String,
    timeout: Duration,
}

impl RemoteBackend {
    pub fn discover(id: &str, addr: &str, timeout: Duration) -> Result<Self, String> {
        let value =
            remote_call(addr, timeout, rpc_method::DESCRIBE, Value::Null).map_err(|e| e.message)?;
        let mut descriptor: BackendDescriptor = serde_json::from_value(value)
            .map_err(|e| format!("remote backend returned an invalid descriptor: {e}"))?;
        if !id.trim().is_empty() {
            descriptor.id = id.to_string();
        }
        descriptor.kind = BackendKind::Remote;
        Ok(Self {
            descriptor,
            addr: addr.to_string(),
            timeout,
        })
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, BackendError> {
        remote_call(&self.addr, self.timeout, method, params)
    }
}

impl Backend for RemoteBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn initialize(&self, ctx: &BackendContext) -> Result<(), BackendError> {
        let params = serde_json::to_value(ctx)
            .map_err(|e| BackendError::internal(format!("failed to encode context: {e}")))?;
        self.call(rpc_method::INITIALIZE, params).map(|_| ())
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        let params = serde_json::to_value(task)
            .map_err(|e| BackendError::internal(format!("failed to encode task: {e}")))?;
        self.call(rpc_method::EXECUTE, params)
    }

    fn health(&self) -> HealthReport {
        match self.call(rpc_method::HEALTH, Value::Null) {
            Ok(value) => serde_json::from_value(value)
                .unwrap_or_else(|e| HealthReport::unhealthy(format!("invalid health report: {e}"))),
            Err(err) => HealthReport::unhealthy(err.message),
        }
    }

    fn shutdown(&self) -> Result<(), BackendError> {
        self.call(rpc_method::SHUTDOWN, Value::Null).map(|_| ())
    }
}
