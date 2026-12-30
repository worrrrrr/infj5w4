//! In-process event bus with bounded history.
//!
//! Events are the only cross-cutting notification mechanism in WOR. Core
//! publishes lifecycle, task and backend events; interfaces subscribe for
//! live updates or read persisted history from storage.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use uuid::Uuid;
use wor_model::now_ms;

/// Every event kind emitted by the system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    SystemStarting,
    SystemStarted,
    SystemStopping,
    SystemStopped,
    SystemWarning,
    BackendRegistered,
    BackendInitialized,
    BackendInitFailed,
    BackendHealthChanged,
    BackendShutdown,
    BackendShutdownFailed,
    TaskQueued,
    TaskStarted,
    TaskSucceeded,
    TaskFailed,
    TaskCancelled,
    ConfigUpdated,
    TokenCreated,
    TokenRevoked,
    AgentPlanCreated,
    AgentRunCompleted,
    AgentRunFailed,
    MemoryUpdated,
    ScheduleTriggered,
    PermissionUpdated,
    ApprovalRequested,
    ApprovalResolved,
    FeedbackRecorded,
    SubagentStarted,
    SubagentCompleted,
    SubagentFailed,
    TeamStarted,
    TeamCompleted,
    TeamFailed,
    WorktreeCreated,
    WorktreeRemoved,
    SkillUpdated,
    PluginUpdated,
    SettingsUpdated,
    McpUpdated,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::SystemStarting => "system_starting",
            EventKind::SystemStarted => "system_started",
            EventKind::SystemStopping => "system_stopping",
            EventKind::SystemStopped => "system_stopped",
            EventKind::SystemWarning => "system_warning",
            EventKind::BackendRegistered => "backend_registered",
            EventKind::BackendInitialized => "backend_initialized",
            EventKind::BackendInitFailed => "backend_init_failed",
            EventKind::BackendHealthChanged => "backend_health_changed",
            EventKind::BackendShutdown => "backend_shutdown",
            EventKind::BackendShutdownFailed => "backend_shutdown_failed",
            EventKind::TaskQueued => "task_queued",
            EventKind::TaskStarted => "task_started",
            EventKind::TaskSucceeded => "task_succeeded",
            EventKind::TaskFailed => "task_failed",
            EventKind::TaskCancelled => "task_cancelled",
            EventKind::ConfigUpdated => "config_updated",
            EventKind::TokenCreated => "token_created",
            EventKind::TokenRevoked => "token_revoked",
            EventKind::AgentPlanCreated => "agent_plan_created",
            EventKind::AgentRunCompleted => "agent_run_completed",
            EventKind::AgentRunFailed => "agent_run_failed",
            EventKind::MemoryUpdated => "memory_updated",
            EventKind::ScheduleTriggered => "schedule_triggered",
            EventKind::PermissionUpdated => "permission_updated",
            EventKind::ApprovalRequested => "approval_requested",
            EventKind::ApprovalResolved => "approval_resolved",
            EventKind::FeedbackRecorded => "feedback_recorded",
            EventKind::SubagentStarted => "subagent_started",
            EventKind::SubagentCompleted => "subagent_completed",
            EventKind::SubagentFailed => "subagent_failed",
            EventKind::TeamStarted => "team_started",
            EventKind::TeamCompleted => "team_completed",
            EventKind::TeamFailed => "team_failed",
            EventKind::WorktreeCreated => "worktree_created",
            EventKind::WorktreeRemoved => "worktree_removed",
            EventKind::SkillUpdated => "skill_updated",
            EventKind::PluginUpdated => "plugin_updated",
            EventKind::SettingsUpdated => "settings_updated",
            EventKind::McpUpdated => "mcp_updated",
        }
    }
}

impl std::fmt::Display for EventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An immutable event envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub timestamp_ms: i64,
    pub kind: EventKind,
    pub source: String,
    #[serde(default)]
    pub data: Value,
}

impl Event {
    pub fn new(kind: EventKind, source: impl Into<String>, data: impl Into<Value>) -> Self {
        Self {
            id: Uuid::new_v4().simple().to_string(),
            timestamp_ms: now_ms(),
            kind,
            source: source.into(),
            data: data.into(),
        }
    }
}

/// Fan-out event bus with a bounded in-memory history.
pub struct EventBus {
    capacity: usize,
    subscribers: Mutex<Vec<Sender<Event>>>,
    history: Mutex<VecDeque<Event>>,
}

impl EventBus {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            subscribers: Mutex::new(Vec::new()),
            history: Mutex::new(VecDeque::with_capacity(capacity.min(4096))),
        }
    }

    /// Publish an event to all live subscribers and record it in history.
    ///
    /// Slow or dropped subscribers never block publishers: delivery uses
    /// unbounded channels and closed channels are pruned.
    pub fn publish(&self, event: Event) {
        {
            let mut subscribers = self
                .subscribers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            subscribers.retain(|tx| tx.send(event.clone()).is_ok());
        }
        let mut history = self
            .history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if history.len() >= self.capacity {
            history.pop_front();
        }
        history.push_back(event);
    }

    /// Subscribe to every event published from now on.
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = channel();
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(tx);
        rx
    }

    pub fn subscriber_count(&self) -> usize {
        self.subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    /// Most recent `limit` events in chronological order.
    pub fn history(&self, limit: usize) -> Vec<Event> {
        let history = self
            .history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let skip = history.len().saturating_sub(limit);
        history.iter().skip(skip).cloned().collect()
    }

    pub fn history_len(&self) -> usize {
        self.history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn clear_history(&self) {
        self.history
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new(1024)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn publishes_to_subscribers_and_history() {
        let bus = EventBus::new(2);
        let rx = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);

        bus.publish(Event::new(
            EventKind::SystemStarting,
            "test",
            json!({"n": 1}),
        ));
        bus.publish(Event::new(
            EventKind::SystemStarted,
            "test",
            json!({"n": 2}),
        ));
        bus.publish(Event::new(
            EventKind::SystemStopped,
            "test",
            json!({"n": 3}),
        ));

        let first = rx.recv().unwrap();
        assert_eq!(first.kind, EventKind::SystemStarting);
        let second = rx.recv().unwrap();
        assert_eq!(second.data, json!({"n": 2}));
        let third = rx.recv().unwrap();
        assert_eq!(third.kind, EventKind::SystemStopped);

        // Bounded history keeps only the newest two events.
        let history = bus.history(10);
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].kind, EventKind::SystemStarted);
        assert_eq!(history[1].kind, EventKind::SystemStopped);

        let tail = bus.history(1);
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].kind, EventKind::SystemStopped);
    }

    #[test]
    fn dropped_subscribers_are_pruned() {
        let bus = EventBus::new(8);
        let rx = bus.subscribe();
        drop(rx);
        bus.publish(Event::new(EventKind::SystemWarning, "test", json!({})));
        assert_eq!(bus.subscriber_count(), 0);
    }

    #[test]
    fn events_round_trip_json() {
        let event = Event::new(EventKind::TaskQueued, "core", json!({"task_id": "t1"}));
        let json = serde_json::to_string(&event).unwrap();
        assert!(json.contains("\"kind\":\"task_queued\""));
        let back: Event = serde_json::from_str(&json).unwrap();
        assert_eq!(back, event);
    }
}
