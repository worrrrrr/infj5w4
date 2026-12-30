//! JSON-lines RPC protocol shared by process and remote backends.
//!
//! One request/response pair per line:
//! `{"id":1,"method":"execute","params":{...}}`

use crate::backend::{Backend, BackendContext, BackendError, BackendErrorKind};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use wor_model::{BackendDescriptor, Task};

pub mod method {
    pub const DESCRIBE: &str = "describe";
    pub const INITIALIZE: &str = "initialize";
    pub const EXECUTE: &str = "execute";
    pub const HEALTH: &str = "health";
    pub const SHUTDOWN: &str = "shutdown";
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest {
    pub id: u64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl RpcRequest {
    pub fn new(id: u64, method: impl Into<String>, params: impl Into<Value>) -> Self {
        Self {
            id,
            method: method.into(),
            params: params.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcError {
    pub code: String,
    pub message: String,
    pub kind: BackendErrorKind,
}

impl RpcError {
    pub fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        kind: BackendErrorKind,
    ) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            kind,
        }
    }
}

impl From<BackendError> for RpcError {
    fn from(err: BackendError) -> Self {
        Self {
            code: err.code().to_string(),
            message: err.message,
            kind: err.kind,
        }
    }
}

impl From<RpcError> for BackendError {
    fn from(err: RpcError) -> Self {
        BackendError::new(err.kind, err.message)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(id: u64, result: impl Into<Value>) -> Self {
        Self {
            id,
            ok: true,
            result: Some(result.into()),
            error: None,
        }
    }

    pub fn err(id: u64, error: RpcError) -> Self {
        Self {
            id,
            ok: false,
            result: None,
            error: Some(error),
        }
    }
}

/// Dispatch one RPC request against an in-process backend. Used by worker
/// processes serving a backend over stdio or TCP.
pub fn handle_rpc_request<B: Backend>(
    backend: &B,
    fallback_ctx: &BackendContext,
    req: &RpcRequest,
) -> RpcResponse {
    match req.method.as_str() {
        method::DESCRIBE => match serde_json::to_value(backend.descriptor()) {
            Ok(value) => RpcResponse::ok(req.id, value),
            Err(err) => RpcResponse::err(
                req.id,
                RpcError::new(
                    "serialize_failed",
                    err.to_string(),
                    BackendErrorKind::Internal,
                ),
            ),
        },
        method::INITIALIZE => {
            let ctx = serde_json::from_value::<BackendContext>(req.params.clone())
                .unwrap_or_else(|_| fallback_ctx.clone());
            match backend.initialize(&ctx) {
                Ok(()) => RpcResponse::ok(req.id, Value::Null),
                Err(err) => RpcResponse::err(req.id, err.into()),
            }
        }
        method::EXECUTE => {
            let task = match serde_json::from_value::<Task>(req.params.clone()) {
                Ok(task) => task,
                Err(err) => {
                    return RpcResponse::err(
                        req.id,
                        RpcError::new(
                            "invalid_input",
                            format!("invalid task payload: {err}"),
                            BackendErrorKind::InvalidInput,
                        ),
                    );
                }
            };
            match backend.execute(&task) {
                Ok(value) => RpcResponse::ok(req.id, value),
                Err(err) => RpcResponse::err(req.id, err.into()),
            }
        }
        method::HEALTH => match serde_json::to_value(backend.health()) {
            Ok(value) => RpcResponse::ok(req.id, value),
            Err(err) => RpcResponse::err(
                req.id,
                RpcError::new(
                    "serialize_failed",
                    err.to_string(),
                    BackendErrorKind::Internal,
                ),
            ),
        },
        method::SHUTDOWN => match backend.shutdown() {
            Ok(()) => RpcResponse::ok(req.id, Value::Null),
            Err(err) => RpcResponse::err(req.id, err.into()),
        },
        other => RpcResponse::err(
            req.id,
            RpcError::new(
                "unknown_method",
                format!("unknown RPC method '{other}'"),
                BackendErrorKind::Unsupported,
            ),
        ),
    }
}

/// Helper for servers: convert a descriptor into an RPC result value.
pub fn descriptor_value(descriptor: &BackendDescriptor) -> Value {
    serde_json::to_value(descriptor).unwrap_or(Value::Null)
}

/// Helper for servers: serialize an RPC response as one JSON line.
pub fn encode_response(response: &RpcResponse) -> String {
    let mut line = serde_json::to_string(response).unwrap_or_else(|_| {
        r#"{"id":0,"ok":false,"error":{"code":"serialize_failed","message":"failed to encode response","kind":"internal"}}"#
            .to_string()
    });
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;
    use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport};

    struct EchoBackend {
        initialized: Mutex<bool>,
    }

    impl Backend for EchoBackend {
        fn descriptor(&self) -> BackendDescriptor {
            BackendDescriptor::new(
                "test.echo",
                "Echo",
                "0.1.0",
                BackendKind::Embedded,
                "echoes input",
                vec![Capability::new("echo.echo").unwrap()],
            )
        }

        fn initialize(&self, _ctx: &BackendContext) -> Result<(), BackendError> {
            *self.initialized.lock().unwrap() = true;
            Ok(())
        }

        fn execute(&self, task: &Task) -> Result<Value, BackendError> {
            if task.capability.as_str() != "echo.echo" {
                return Err(BackendError::unsupported("only echo.echo"));
            }
            Ok(json!({"echo": task.input}))
        }

        fn health(&self) -> HealthReport {
            if *self.initialized.lock().unwrap() {
                HealthReport::healthy("initialized")
            } else {
                HealthReport::degraded("not initialized")
            }
        }
    }

    #[test]
    fn dispatches_all_methods() {
        let backend = EchoBackend {
            initialized: Mutex::new(false),
        };
        let ctx = BackendContext::default();

        let describe =
            handle_rpc_request(&backend, &ctx, &RpcRequest::new(1, "describe", json!({})));
        assert!(describe.ok);
        let descriptor: BackendDescriptor =
            serde_json::from_value(describe.result.unwrap()).unwrap();
        assert_eq!(descriptor.id, "test.echo");

        let health = handle_rpc_request(&backend, &ctx, &RpcRequest::new(2, "health", Value::Null));
        let report: HealthReport = serde_json::from_value(health.result.unwrap()).unwrap();
        assert_eq!(report.state, wor_model::HealthState::Degraded);

        let init = handle_rpc_request(
            &backend,
            &ctx,
            &RpcRequest::new(3, "initialize", serde_json::to_value(&ctx).unwrap()),
        );
        assert!(init.ok);

        let task = Task {
            id: "t1".into(),
            capability: Capability::new("echo.echo").unwrap(),
            input: json!({"msg": "hi"}),
            timeout_ms: Some(1000),
            status: wor_model::TaskStatus::Running,
            backend_id: None,
            output: None,
            error: None,
            created_at_ms: 1,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        };
        let exec = handle_rpc_request(
            &backend,
            &ctx,
            &RpcRequest::new(4, "execute", serde_json::to_value(&task).unwrap()),
        );
        assert_eq!(exec.result, Some(json!({"echo": {"msg": "hi"}})));

        let bad = handle_rpc_request(&backend, &ctx, &RpcRequest::new(5, "nope", Value::Null));
        assert!(!bad.ok);
        assert_eq!(bad.error.unwrap().code, "unknown_method");

        let shutdown =
            handle_rpc_request(&backend, &ctx, &RpcRequest::new(6, "shutdown", Value::Null));
        assert!(shutdown.ok);
    }

    #[test]
    fn encodes_single_line_responses() {
        let encoded = encode_response(&RpcResponse::ok(1, json!({"a": 1})));
        assert!(encoded.ends_with('\n'));
        assert_eq!(encoded.matches('\n').count(), 1);
        let parsed: RpcResponse = serde_json::from_str(encoded.trim()).unwrap();
        assert!(parsed.ok);
    }
}
