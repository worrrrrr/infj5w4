//! Agent teams: run several subagents from one parent session and aggregate
//! their outcomes into a single persisted team record.

use serde::{Deserialize, Serialize};
use wor_core::Core;

const KV_KEY: &str = "teams";
const MAX_RECORDS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamMember {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subagent_id: String,
    pub goal: String,
    pub ok: bool,
    /// `completed` or `failed`.
    pub status: String,
    pub steps: usize,
    pub summary: String,
}

/// One note in a team's shared scratchpad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamScratchEntry {
    pub author: String,
    pub text: String,
    pub created_at_ms: i64,
}

/// Reviewer/synthesis pass over the team's member outcomes and scratchpad.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamSynthesis {
    /// `rule` for the deterministic reviewer, otherwise the AI model id.
    pub reviewer: String,
    pub ok: bool,
    /// `completed`, `partial` or `failed`.
    pub verdict: String,
    pub summary: String,
    #[serde(default)]
    pub findings: Vec<String>,
    #[serde(default)]
    pub recommendations: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamRecord {
    /// Unique team id (`team-...`).
    pub id: String,
    pub parent_session: String,
    pub goals: Vec<String>,
    pub members: Vec<TeamMember>,
    /// `completed`, `partial` or `failed`.
    pub status: String,
    pub ok: bool,
    pub summary: String,
    #[serde(default)]
    pub parallel: bool,
    #[serde(default)]
    pub scratchpad: Vec<TeamScratchEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synthesis: Option<TeamSynthesis>,
    pub created_at_ms: i64,
    pub finished_at_ms: i64,
}

/// Render scratchpad entries as text for prompts and `{{scratchpad}}`
/// placeholder substitution inside member goals.
pub fn render_scratchpad(entries: &[TeamScratchEntry]) -> String {
    if entries.is_empty() {
        return "(empty)".to_string();
    }
    entries
        .iter()
        .map(|entry| format!("[{}] {}", entry.author, entry.text))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn new_id() -> String {
    format!("team-{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

pub fn load(core: &Core) -> Vec<TeamRecord> {
    core.get_state(KV_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(core: &Core, mut list: Vec<TeamRecord>) {
    if list.len() > MAX_RECORDS {
        let excess = list.len() - MAX_RECORDS;
        list.drain(..excess);
    }
    if let Ok(raw) = serde_json::to_string(&list) {
        core.set_state(KV_KEY, &raw);
    }
}

pub fn append(core: &Core, record: &TeamRecord) {
    let mut list = load(core);
    list.push(record.clone());
    save(core, list);
}
