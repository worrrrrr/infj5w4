//! `wor-worker` – standalone backend worker process.
//!
//! Serves the shell backend over the WOR JSON-lines RPC protocol on
//! stdin/stdout. The core launches this binary through a `process` external
//! backend entry, e.g.:
//!
//! ```json
//! {"id":"process.shell","strategy":"process","endpoint":"path/to/wor-worker","enabled":true}
//! ```
//!
//! The process is isolated from the core: if it exits, hangs or misbehaves,
//! only that backend is affected and the core can respawn it.

use std::io::{self, BufRead, BufWriter, Write};
use std::path::PathBuf;
use wor_command::ShellBackend;
use wor_interface::rpc::{self, RpcError, RpcRequest, RpcResponse};
use wor_interface::{BackendContext, BackendErrorKind};
use wor_model::BackendKind;

fn main() {
    let backend = ShellBackend::custom("process.shell", BackendKind::Process, "Shell worker");
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let data_dir = std::env::var_os("WOR_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| cwd.clone());
    let fallback_ctx = BackendContext {
        data_dir,
        work_dir: cwd,
    };

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(line) => line,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request = match serde_json::from_str::<RpcRequest>(trimmed) {
            Ok(request) => request,
            Err(err) => {
                let response = RpcResponse::err(
                    0,
                    RpcError::new(
                        "invalid_request",
                        format!("invalid RPC request: {err}"),
                        BackendErrorKind::InvalidInput,
                    ),
                );
                if out
                    .write_all(rpc::encode_response(&response).as_bytes())
                    .and_then(|_| out.flush())
                    .is_err()
                {
                    break;
                }
                continue;
            }
        };
        let is_shutdown = request.method == rpc::method::SHUTDOWN;
        let response = rpc::handle_rpc_request(&backend, &fallback_ctx, &request);
        if out
            .write_all(rpc::encode_response(&response).as_bytes())
            .and_then(|_| out.flush())
            .is_err()
        {
            break;
        }
        if is_shutdown {
            break;
        }
    }
}
