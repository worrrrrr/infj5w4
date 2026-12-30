//! Message-level feedback (thumbs up / down) persisted per session message.

use serde::{Deserialize, Serialize};
use wor_model::now_ms;

/// Feedback attached to one message in a session (by message index).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackRecord {
    pub session: String,
    pub index: usize,
    /// `up` or `down`.
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub created_at_ms: i64,
}

pub fn canonical_value(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "up" | "good" | "positive" | "+1" | "thumbs_up" | "like" => Some("up"),
        "down" | "bad" | "negative" | "-1" | "thumbs_down" | "dislike" => Some("down"),
        _ => None,
    }
}

pub fn record(session: &str, index: usize, value: &str, note: Option<String>) -> FeedbackRecord {
    FeedbackRecord {
        session: session.to_string(),
        index,
        value: value.to_string(),
        note,
        created_at_ms: now_ms(),
    }
}
