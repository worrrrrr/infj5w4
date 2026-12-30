//! Subagents: independent child sessions that run a goal on their own
//! conversation history and report a structured result back to the parent.

use serde::{Deserialize, Serialize};
use wor_core::Core;

const KV_KEY: &str = "subagents";
const MAX_RECORDS: usize = 100;

/// Persisted record of one subagent run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubagentRecord {
    /// Unique subagent id, also used as its child session id (`sub-...`).
    pub id: String,
    pub session: String,
    pub parent_session: String,
    pub goal: String,
    /// `completed` or `failed`.
    pub status: String,
    pub ok: bool,
    pub summary: String,
    pub steps: usize,
    pub created_at_ms: i64,
    pub finished_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub fn new_id() -> String {
    format!("sub-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

pub fn load(core: &Core) -> Vec<SubagentRecord> {
    core.get_state(KV_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(core: &Core, mut list: Vec<SubagentRecord>) {
    if list.len() > MAX_RECORDS {
        let excess = list.len() - MAX_RECORDS;
        list.drain(..excess);
    }
    if let Ok(raw) = serde_json::to_string(&list) {
        core.set_state(KV_KEY, &raw);
    }
}

pub fn append(core: &Core, record: &SubagentRecord) {
    let mut list = load(core);
    list.push(record.clone());
    save(core, list);
}
