//! Shared contracts and interfaces.
//!
//! * [`backend`] – the execution contract every backend implements.
//! * [`api`] – the interface-agnostic `SystemApi` implemented by the core and
//!   consumed by every frontend (HTTP server, web UI, desktop, tests).
//! * [`rpc`] – the JSON-lines protocol used by process and remote backends.
//! * [`http`] – a dependency-free HTTP/JSON bridge exposing `SystemApi`.

pub mod api;
pub mod backend;
pub mod http;
pub mod rpc;

pub use api::{ApiError, SystemApi};
pub use backend::{Backend, BackendContext, BackendError, BackendErrorKind};
