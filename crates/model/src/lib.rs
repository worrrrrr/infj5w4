//! Domain models shared by every WOR component.
//!
//! This crate is deliberately dependency-light (serde + thiserror only) so
//! that backends, interfaces and the core can all agree on one vocabulary
//! without depending on each other.

mod backend;
mod capability;
mod principal;
mod task;

pub use backend::{
    BackendDescriptor, BackendHealth, BackendInfo, BackendKind, BackendStats, CapabilityInfo,
    HealthReport, HealthState, SystemHealth,
};
pub use capability::{Capability, CapabilityError};
pub use principal::{Permission, Principal, Role};
pub use task::{CommandResponse, Task, TaskError, TaskRequest, TaskStatus};

/// Current wall-clock time in milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
