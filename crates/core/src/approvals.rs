//! Tool-level approvals: when a session's approval mode is `ask`, mutating
//! tools (`shell.exec`, `files.write`) must be explicitly allowed or denied
//! before they run. Requests are persisted so the UI can review them.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use wor_model::now_ms;

pub const DEFAULT_MODE: &str = "auto";
pub const APPROVAL_CAPABILITIES: &[&str] = &["shell.exec", "files.write"];

/// One pending or resolved tool approval request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolApproval {
    pub id: String,
    pub session: String,
    pub capability: String,
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_by: Option<String>,
    pub created_at_ms: i64,
    /// `pending`, `allowed` or `denied`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_output: Option<String>,
}

/// Whether `capability` needs approval when the session mode is `ask`.
pub fn requires_approval(capability: &str) -> bool {
    APPROVAL_CAPABILITIES.contains(&capability)
}

pub fn canonical_mode(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" | "off" | "none" | "allow" => Some("auto"),
        "ask" | "prompt" | "manual" => Some("ask"),
        _ => None,
    }
}

pub fn new_id() -> String {
    format!("apr-{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

pub fn describe() -> Value {
    json!({
        "default_mode": DEFAULT_MODE,
        "modes": ["auto", "ask"],
        "approval_capabilities": APPROVAL_CAPABILITIES,
    })
}

/// Create a pending approval request value (not yet stored).
pub fn pending_request(
    session: &str,
    capability: &str,
    input: Value,
    requested_by: Option<String>,
) -> ToolApproval {
    ToolApproval {
        id: new_id(),
        session: session.to_string(),
        capability: capability.to_string(),
        input,
        requested_by,
        created_at_ms: now_ms(),
        status: "pending".to_string(),
        resolved_at_ms: None,
        result_ok: None,
        result_output: None,
    }
}

/// Keep the approval list bounded: all pending rows plus the newest resolved.
pub fn prune(list: &mut Vec<ToolApproval>, max_resolved: usize) {
    let mut resolved_indices: Vec<usize> = list
        .iter()
        .enumerate()
        .filter(|(_, item)| item.status != "pending")
        .map(|(index, _)| index)
        .collect();
    if resolved_indices.len() <= max_resolved {
        return;
    }
    resolved_indices.sort_by_key(|&index| list[index].created_at_ms);
    let remove_count = resolved_indices.len() - max_resolved;
    let mut to_remove: Vec<usize> = resolved_indices.into_iter().take(remove_count).collect();
    to_remove.sort_unstable_by(|a, b| b.cmp(a));
    for index in to_remove {
        list.remove(index);
    }
}
