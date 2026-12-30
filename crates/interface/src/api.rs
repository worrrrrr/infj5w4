//! Interface-agnostic system API.
//!
//! Every frontend (HTTP server, SvelteKit UI through HTTP, native desktop and
//! tests) talks to the same operations exposed here. The core is the single
//! implementation; frontends contain no business logic of their own.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use wor_event::Event;
use wor_model::{
    BackendInfo, CapabilityInfo, CommandResponse, Principal, SystemHealth, Task, TaskRequest,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiErrorBody {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApiError {
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("method not allowed: {0}")]
    MethodNotAllowed(String),
    #[error("service unavailable: {0}")]
    Unavailable(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl ApiError {
    pub fn status_code(&self) -> u16 {
        match self {
            ApiError::Unauthorized(_) => 401,
            ApiError::Forbidden(_) => 403,
            ApiError::NotFound(_) => 404,
            ApiError::InvalidInput(_) => 400,
            ApiError::MethodNotAllowed(_) => 405,
            ApiError::Unavailable(_) => 503,
            ApiError::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            ApiError::Unauthorized(_) => "unauthorized",
            ApiError::Forbidden(_) => "forbidden",
            ApiError::NotFound(_) => "not_found",
            ApiError::InvalidInput(_) => "invalid_input",
            ApiError::MethodNotAllowed(_) => "method_not_allowed",
            ApiError::Unavailable(_) => "unavailable",
            ApiError::Internal(_) => "internal",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ApiError::Unauthorized(m)
            | ApiError::Forbidden(m)
            | ApiError::NotFound(m)
            | ApiError::InvalidInput(m)
            | ApiError::MethodNotAllowed(m)
            | ApiError::Unavailable(m)
            | ApiError::Internal(m) => m.clone(),
        }
    }

    pub fn body(&self) -> ApiErrorBody {
        ApiErrorBody {
            code: self.code().to_string(),
            message: self.message(),
        }
    }
}

/// The single capability surface shared by all WOR interfaces.
pub trait SystemApi: Send + Sync {
    /// Resolve an optional bearer token into a principal. Implementations
    /// apply the configured anonymous role when no token is presented.
    fn authenticate(&self, token: Option<&str>) -> Result<Principal, ApiError>;

    /// Human-readable + machine-readable system overview.
    fn status(&self, principal: &Principal) -> Result<Value, ApiError>;

    /// Current system health; `refresh` re-probes every backend first.
    fn health(&self, principal: &Principal, refresh: bool) -> Result<SystemHealth, ApiError>;

    fn backends(&self, principal: &Principal) -> Result<Vec<BackendInfo>, ApiError>;

    fn capabilities(&self, principal: &Principal) -> Result<Vec<CapabilityInfo>, ApiError>;

    /// Execute one WOR command line (the shared command language used by
    /// the CLI, TUI, desktop and web console).
    fn execute_line(&self, principal: &Principal, input: &str)
    -> Result<CommandResponse, ApiError>;

    fn submit_task(&self, principal: &Principal, request: TaskRequest) -> Result<Task, ApiError>;

    /// Wait for a task to reach a terminal state. Returns the current state
    /// when the wait times out.
    fn wait_task(
        &self,
        principal: &Principal,
        id: &str,
        timeout_ms: Option<u64>,
    ) -> Result<Task, ApiError>;

    fn get_task(&self, principal: &Principal, id: &str) -> Result<Option<Task>, ApiError>;

    fn list_tasks(&self, principal: &Principal, limit: usize) -> Result<Vec<Task>, ApiError>;

    fn cancel_task(&self, principal: &Principal, id: &str) -> Result<Task, ApiError>;

    /// Persisted events, oldest first, limited to the newest `limit`.
    fn events(&self, principal: &Principal, limit: usize) -> Result<Vec<Event>, ApiError>;
}
