use wor_config::ConfigError;
use wor_context::ContextError;
use wor_security::SecurityError;
use wor_storage::StorageError;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("configuration error: {0}")]
    Config(#[from] ConfigError),
    #[error("storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("security error: {0}")]
    Security(#[from] SecurityError),
    #[error("context error: {0}")]
    Context(#[from] ContextError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("system is not initialized")]
    NotInitialized,
    #[error("system is shutting down")]
    ShuttingDown,
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("backend '{0}' is already registered")]
    BackendAlreadyRegistered(String),
    #[error("backend '{0}' not found")]
    BackendNotFound(String),
    #[error("task '{0}' not found")]
    TaskNotFound(String),
    #[error("task '{id}' cannot be cancelled in state '{state}'")]
    TaskNotCancellable { id: String, state: String },
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("internal error: {0}")]
    Internal(String),
}
