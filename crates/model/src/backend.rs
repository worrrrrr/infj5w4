use crate::{Capability, TaskError, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;

/// How a backend is deployed relative to the core process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// Rust trait implementation linked into the same process.
    Embedded,
    /// Independent worker process speaking the JSON-lines RPC protocol.
    Process,
    /// Network service speaking the JSON-lines RPC protocol over TCP.
    Remote,
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BackendKind::Embedded => "embedded",
            BackendKind::Process => "process",
            BackendKind::Remote => "remote",
        })
    }
}

/// Static metadata a backend publishes to the core registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendDescriptor {
    pub id: String,
    pub name: String,
    pub version: String,
    pub kind: BackendKind,
    pub description: String,
    pub capabilities: Vec<Capability>,
}

impl BackendDescriptor {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        version: impl Into<String>,
        kind: BackendKind,
        description: impl Into<String>,
        capabilities: Vec<Capability>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: version.into(),
            kind,
            description: description.into(),
            capabilities,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    Healthy,
    Degraded,
    Unhealthy,
    Unknown,
}

impl HealthState {
    pub fn is_operational(self) -> bool {
        !matches!(self, HealthState::Unhealthy)
    }
}

impl fmt::Display for HealthState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HealthState::Healthy => "healthy",
            HealthState::Degraded => "degraded",
            HealthState::Unhealthy => "unhealthy",
            HealthState::Unknown => "unknown",
        })
    }
}

/// Result of a backend's `health()` probe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthReport {
    pub state: HealthState,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    pub checked_at_ms: i64,
}

impl HealthReport {
    pub fn new(state: HealthState, message: impl Into<String>) -> Self {
        Self {
            state,
            message: message.into(),
            details: None,
            checked_at_ms: now_ms(),
        }
    }

    pub fn healthy(message: impl Into<String>) -> Self {
        Self::new(HealthState::Healthy, message)
    }

    pub fn degraded(message: impl Into<String>) -> Self {
        Self::new(HealthState::Degraded, message)
    }

    pub fn unhealthy(message: impl Into<String>) -> Self {
        Self::new(HealthState::Unhealthy, message)
    }

    pub fn unknown(message: impl Into<String>) -> Self {
        Self::new(HealthState::Unknown, message)
    }

    pub fn with_details(mut self, details: impl Into<Value>) -> Self {
        self.details = Some(details.into());
        self
    }
}

/// Per-backend runtime counters maintained by the core.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendStats {
    pub tasks_total: u64,
    pub tasks_succeeded: u64,
    pub tasks_failed: u64,
    pub last_used_ms: Option<i64>,
}

/// Registry view of one backend, as returned by the API and commands.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendInfo {
    pub descriptor: BackendDescriptor,
    pub state: HealthState,
    pub status_message: String,
    pub last_checked_ms: Option<i64>,
    pub stats: BackendStats,
    pub last_error: Option<TaskError>,
}

/// Compact health entry for a single backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendHealth {
    pub backend_id: String,
    pub name: String,
    pub kind: BackendKind,
    pub state: HealthState,
    pub message: String,
    pub checked_at_ms: Option<i64>,
}

/// Aggregate system health.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemHealth {
    pub overall: HealthState,
    pub backends: Vec<BackendHealth>,
    pub checked_at_ms: i64,
}

/// A capability together with the backends currently offering it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityInfo {
    pub capability: Capability,
    pub backends: Vec<String>,
    /// Backend id configured as preferred for this capability, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_state_operationality() {
        assert!(HealthState::Healthy.is_operational());
        assert!(HealthState::Degraded.is_operational());
        assert!(HealthState::Unknown.is_operational());
        assert!(!HealthState::Unhealthy.is_operational());
    }

    #[test]
    fn backend_kind_round_trips() {
        let descriptor = BackendDescriptor::new(
            "embedded.calc",
            "Calculator",
            "0.1.0",
            BackendKind::Embedded,
            "math",
            vec![Capability::new("math.evaluate").unwrap()],
        );
        let json = serde_json::to_string(&descriptor).unwrap();
        assert!(json.contains("\"kind\":\"embedded\""));
        let back: BackendDescriptor = serde_json::from_str(&json).unwrap();
        assert_eq!(back, descriptor);
    }
}
