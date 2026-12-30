//! Test-only RPC worker executable for the process-backend integration tests.
//!
//! Serves one real backend over stdin/stdout using the same JSON-lines
//! protocol as `wor-worker`, so the test can observe a persistent worker
//! process, a hard crash, respawn, and domain errors without mocks.

use serde_json::{Value, json};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;
use wor_interface::rpc::{
    RpcError, RpcRequest, RpcResponse, encode_response, handle_rpc_request, method,
};
use wor_interface::{Backend, BackendContext, BackendError, BackendErrorKind};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

struct FixtureEchoBackend;

impl Backend for FixtureEchoBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            "embedded.fixture",
            "Fixture Echo",
            "0.1.0",
            BackendKind::Embedded,
            "echo backend served by a separate worker process",
            vec![Capability::new("fixture.echo").expect("valid capability")],
        )
    }

    fn initialize(&self, _ctx: &BackendContext) -> Result<(), BackendError> {
        Ok(())
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        if task.capability.as_str() != "fixture.echo" {
            return Err(BackendError::unsupported("only fixture.echo is supported"));
        }
        if task.input.get("crash").and_then(Value::as_bool) == Some(true) {
            // Simulate a worker that dies mid-request (no RPC reply is sent).
            std::process::exit(7);
        }
        if task.input.get("fail").and_then(Value::as_bool) == Some(true) {
            return Err(BackendError::execution(
                "fixture reported a domain failure on purpose",
            ));
        }
        Ok(json!({
            "echo": task.input,
            "pid": std::process::id(),
        }))
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("fixture worker is ready")
    }
}

fn main() -> ExitCode {
    let backend = FixtureEchoBackend;
    let fallback_ctx = BackendContext::default();
    let stdin = io::stdin();
    let stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(err) => {
                eprintln!("fixture worker could not read stdin: {err}");
                return ExitCode::from(74);
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        let request = match serde_json::from_str::<RpcRequest>(&line) {
            Ok(request) => request,
            Err(err) => {
                let response = RpcResponse::err(
                    0,
                    RpcError::new(
                        "invalid_request",
                        format!("invalid JSON request: {err}"),
                        BackendErrorKind::InvalidInput,
                    ),
                );
                if write_line(&stdout, &response).is_err() {
                    return ExitCode::from(74);
                }
                continue;
            }
        };
        let is_shutdown = request.method == method::SHUTDOWN;
        let response = handle_rpc_request(&backend, &fallback_ctx, &request);
        if write_line(&stdout, &response).is_err() {
            return ExitCode::from(74);
        }
        if is_shutdown {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn write_line(stdout: &io::Stdout, response: &RpcResponse) -> io::Result<()> {
    let mut handle = stdout.lock();
    handle.write_all(encode_response(response).as_bytes())?;
    handle.flush()
}
