//! Session memory shared by the agent layer and interfaces.
//!
//! The store keeps named sessions of role-tagged messages, exposes a bounded
//! recent window for context-aware planning and persists atomically to JSON.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use wor_model::now_ms;

/// Default cap on retained messages per session; oldest messages are dropped.
pub const DEFAULT_MAX_MESSAGES: usize = 500;

#[derive(Debug, thiserror::Error)]
pub enum ContextError {
    #[error("context store error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid context store: {0}")]
    Serialization(String),
    #[error("invalid session id: {0}")]
    InvalidSessionId(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Tool,
}

impl std::fmt::Display for MessageRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
            MessageRole::Tool => "tool",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: String,
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    #[serde(default)]
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub message_count: usize,
    pub updated_at_ms: i64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Persisted {
    #[serde(default)]
    sessions: BTreeMap<String, Session>,
}

struct Inner {
    sessions: BTreeMap<String, Session>,
}

/// Thread-safe session store with optional file persistence.
pub struct ContextStore {
    path: Option<PathBuf>,
    max_messages: usize,
    inner: RwLock<Inner>,
}

impl std::fmt::Debug for ContextStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextStore")
            .field("path", &self.path)
            .field("max_messages", &self.max_messages)
            .field("sessions", &self.session_count())
            .finish()
    }
}

impl ContextStore {
    /// Empty, non-persistent store (used in tests and ephemeral cores).
    pub fn in_memory() -> Self {
        Self {
            path: None,
            max_messages: DEFAULT_MAX_MESSAGES,
            inner: RwLock::new(Inner {
                sessions: BTreeMap::new(),
            }),
        }
    }

    /// Open (or create on first save) a persistent store at `path`.
    pub fn open(path: &Path) -> Result<Self, ContextError> {
        let sessions = if path.exists() {
            let text = fs::read_to_string(path).map_err(|source| ContextError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            if text.trim().is_empty() {
                BTreeMap::new()
            } else {
                serde_json::from_str::<Persisted>(&text)
                    .map_err(|e| ContextError::Serialization(e.to_string()))?
                    .sessions
            }
        } else {
            BTreeMap::new()
        };
        Ok(Self {
            path: Some(path.to_path_buf()),
            max_messages: DEFAULT_MAX_MESSAGES,
            inner: RwLock::new(Inner { sessions }),
        })
    }

    /// Override the per-session message cap (builder style, useful in tests).
    pub fn with_max_messages(mut self, max_messages: usize) -> Self {
        self.max_messages = max_messages.max(1);
        self
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn validate_session_id(session_id: &str) -> Result<(), ContextError> {
        let valid = !session_id.is_empty()
            && session_id.len() <= 64
            && session_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
        if valid {
            Ok(())
        } else {
            Err(ContextError::InvalidSessionId(format!(
                "'{session_id}' must be 1-64 characters of letters, digits, '-', '_' or '.'"
            )))
        }
    }

    /// Append a message to a session, creating the session if needed.
    pub fn append(
        &self,
        session_id: &str,
        role: MessageRole,
        content: impl Into<String>,
    ) -> Result<Message, ContextError> {
        self.append_with_metadata(session_id, role, content, None)
    }

    pub fn append_with_metadata(
        &self,
        session_id: &str,
        role: MessageRole,
        content: impl Into<String>,
        metadata: Option<Value>,
    ) -> Result<Message, ContextError> {
        Self::validate_session_id(session_id)?;
        let now = now_ms();
        let message = Message {
            role,
            content: content.into(),
            timestamp_ms: now,
            metadata,
        };
        let snapshot = {
            let mut inner = self
                .inner
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = inner
                .sessions
                .entry(session_id.to_string())
                .or_insert_with(|| Session {
                    id: session_id.to_string(),
                    title: None,
                    created_at_ms: now,
                    updated_at_ms: now,
                    messages: Vec::new(),
                });
            session.messages.push(message.clone());
            if session.messages.len() > self.max_messages {
                let overflow = session.messages.len() - self.max_messages;
                session.messages.drain(0..overflow);
            }
            session.updated_at_ms = now;
            inner.sessions.clone()
        };
        self.persist(&snapshot)?;
        Ok(message)
    }

    /// Set a human-readable title for a session, creating it if needed.
    pub fn set_title(&self, session_id: &str, title: &str) -> Result<(), ContextError> {
        Self::validate_session_id(session_id)?;
        let now = now_ms();
        let snapshot = {
            let mut inner = self
                .inner
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let session = inner
                .sessions
                .entry(session_id.to_string())
                .or_insert_with(|| Session {
                    id: session_id.to_string(),
                    title: None,
                    created_at_ms: now,
                    updated_at_ms: now,
                    messages: Vec::new(),
                });
            session.title = Some(title.to_string());
            session.updated_at_ms = now;
            inner.sessions.clone()
        };
        self.persist(&snapshot)
    }

    pub fn session(&self, session_id: &str) -> Option<Session> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sessions
            .get(session_id)
            .cloned()
    }

    /// Session summaries ordered by most recently updated first.
    pub fn sessions(&self) -> Vec<SessionSummary> {
        let inner = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut summaries: Vec<SessionSummary> = inner
            .sessions
            .values()
            .map(|s| SessionSummary {
                id: s.id.clone(),
                title: s.title.clone(),
                message_count: s.messages.len(),
                updated_at_ms: s.updated_at_ms,
            })
            .collect();
        summaries.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        summaries
    }

    /// The most recent `limit` messages of a session in chronological order.
    pub fn recent(&self, session_id: &str, limit: usize) -> Vec<Message> {
        let inner = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match inner.sessions.get(session_id) {
            Some(session) => {
                let skip = session.messages.len().saturating_sub(limit);
                session.messages.iter().skip(skip).cloned().collect()
            }
            None => Vec::new(),
        }
    }

    pub fn session_count(&self) -> usize {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sessions
            .len()
    }

    pub fn message_count(&self) -> usize {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sessions
            .values()
            .map(|s| s.messages.len())
            .sum()
    }

    /// Remove one session. Returns `true` if it existed.
    pub fn clear_session(&self, session_id: &str) -> Result<bool, ContextError> {
        let (removed, snapshot) = {
            let mut inner = self
                .inner
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let removed = inner.sessions.remove(session_id).is_some();
            (removed, inner.sessions.clone())
        };
        if removed {
            self.persist(&snapshot)?;
        }
        Ok(removed)
    }

    /// Remove all sessions.
    pub fn clear_all(&self) -> Result<(), ContextError> {
        {
            let mut inner = self
                .inner
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner.sessions.clear();
        }
        self.persist(&BTreeMap::new())
    }

    /// Flush the current state to disk (no-op for in-memory stores).
    pub fn save(&self) -> Result<(), ContextError> {
        let snapshot = self
            .inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .sessions
            .clone();
        self.persist(&snapshot)
    }

    fn persist(&self, sessions: &BTreeMap<String, Session>) -> Result<(), ContextError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| ContextError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let persisted = Persisted {
            sessions: sessions.clone(),
        };
        let json = serde_json::to_string_pretty(&persisted)
            .map_err(|e| ContextError::Serialization(e.to_string()))?;
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "context".to_string());
        let tmp = path.with_file_name(format!(".{file_name}.tmp"));
        fs::write(&tmp, json.as_bytes()).map_err(|source| ContextError::Io {
            path: tmp.clone(),
            source,
        })?;
        fs::rename(&tmp, path).map_err(|source| ContextError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_messages_and_summarizes_sessions() {
        let store = ContextStore::in_memory();
        store.append("alpha", MessageRole::User, "hello").unwrap();
        store
            .append("alpha", MessageRole::Assistant, "hi there")
            .unwrap();
        store.append("beta", MessageRole::User, "other").unwrap();

        let session = store.session("alpha").unwrap();
        assert_eq!(session.messages.len(), 2);
        assert_eq!(session.messages[0].role, MessageRole::User);
        assert_eq!(session.messages[1].content, "hi there");

        let recent = store.recent("alpha", 1);
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].content, "hi there");
        assert!(store.recent("missing", 5).is_empty());

        let summaries = store.sessions();
        assert_eq!(summaries.len(), 2);
        assert_eq!(store.session_count(), 2);
        assert_eq!(store.message_count(), 3);
    }

    #[test]
    fn trims_to_max_messages() {
        let store = ContextStore::in_memory().with_max_messages(3);
        for i in 0..5 {
            store
                .append("s", MessageRole::User, format!("m{i}"))
                .unwrap();
        }
        let session = store.session("s").unwrap();
        assert_eq!(session.messages.len(), 3);
        assert_eq!(session.messages[0].content, "m2");
        assert_eq!(session.messages[2].content, "m4");
    }

    #[test]
    fn persists_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context.json");
        {
            let store = ContextStore::open(&path).unwrap();
            store
                .append("work", MessageRole::User, "remember me")
                .unwrap();
            store.set_title("work", "Work session").unwrap();
        }
        let store = ContextStore::open(&path).unwrap();
        let session = store.session("work").unwrap();
        assert_eq!(session.title.as_deref(), Some("Work session"));
        assert_eq!(session.messages[0].content, "remember me");

        assert!(store.clear_session("work").unwrap());
        assert!(!store.clear_session("work").unwrap());
        let reopened = ContextStore::open(&path).unwrap();
        assert!(reopened.session("work").is_none());
    }

    #[test]
    fn rejects_invalid_session_ids() {
        let store = ContextStore::in_memory();
        assert!(matches!(
            store.append("bad id!", MessageRole::User, "x"),
            Err(ContextError::InvalidSessionId(_))
        ));
        assert!(store.append("", MessageRole::User, "x").is_err());
    }
}
