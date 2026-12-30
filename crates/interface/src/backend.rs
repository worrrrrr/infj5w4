//! The common backend contract.
//!
//! A backend owns an independent execution capability. It is initialized by
//! the core, receives tasks, reports health and can be shut down. Backends
//! never call each other or the core: the core orchestrates everything.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use wor_model::{BackendDescriptor, HealthReport, Task};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendErrorKind {
    /// The caller supplied invalid input.
    InvalidInput,
    /// The backend does not implement the requested capability.
    Unsupported,
    /// The operation was attempted but failed (e.g. non-zero domain result).
    Execution,
    /// The backend is unreachable or a required resource is missing.
    Unavailable,
    /// Unexpected internal failure; the core marks the backend unhealthy.
    Internal,
}

impl BackendErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            BackendErrorKind::InvalidInput => "invalid_input",
            BackendErrorKind::Unsupported => "unsupported",
            BackendErrorKind::Execution => "execution_failed",
            BackendErrorKind::Unavailable => "unavailable",
            BackendErrorKind::Internal => "internal",
        }
    }

    /// Kinds that indicate the backend itself may be broken.
    pub fn marks_unhealthy(self) -> bool {
        matches!(
            self,
            BackendErrorKind::Unavailable | BackendErrorKind::Internal
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
pub struct BackendError {
    pub kind: BackendErrorKind,
    pub message: String,
}

impl BackendError {
    pub fn new(kind: BackendErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::InvalidInput, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Unsupported, message)
    }

    pub fn execution(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Execution, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Unavailable, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(BackendErrorKind::Internal, message)
    }

    pub fn code(&self) -> &'static str {
        self.kind.code()
    }
}

/// Runtime environment handed to a backend during initialization.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendContext {
    /// Directory owned by WOR for durable backend data.
    pub data_dir: PathBuf,
    /// Working directory used for user-facing operations (e.g. shell).
    pub work_dir: PathBuf,
}

/// The contract implemented by embedded, process and remote backends.
///
/// All methods take `&self` so the core can keep backends behind `Arc` and
/// invoke them from scheduler threads; backends use interior mutability when
/// they need state.
pub trait Backend: Send + Sync {
    /// Static metadata: id, name, version, deployment kind and capabilities.
    fn descriptor(&self) -> BackendDescriptor;

    /// Prepare the backend. Failure marks only this backend unhealthy.
    fn initialize(&self, _ctx: &BackendContext) -> Result<(), BackendError> {
        Ok(())
    }

    /// Execute a task routed to this backend.
    fn execute(&self, task: &Task) -> Result<Value, BackendError>;

    /// Probe current health. Must not panic or block indefinitely.
    fn health(&self) -> HealthReport {
        HealthReport::healthy("ok")
    }

    /// Release resources. Called once during core shutdown.
    fn shutdown(&self) -> Result<(), BackendError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_kinds_have_stable_codes() {
        assert_eq!(BackendError::invalid_input("x").code(), "invalid_input");
        assert_eq!(BackendError::unsupported("x").code(), "unsupported");
        assert_eq!(BackendError::execution("x").code(), "execution_failed");
        assert_eq!(BackendError::unavailable("x").code(), "unavailable");
        assert_eq!(BackendError::internal("x").code(), "internal");
        assert!(BackendErrorKind::Unavailable.marks_unhealthy());
        assert!(!BackendErrorKind::InvalidInput.marks_unhealthy());
    }
}
