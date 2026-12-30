//! Schedules (automations): run a WOR command line later or on a fixed
//! interval. Schedules are persisted in the core key/value store and executed
//! by a lightweight background ticker started with the core.

use crate::{Core, CoreInner, STATE_RUNNING, STATE_STARTING, lock_mutex};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use wor_command::CommandContext;
use wor_event::EventKind;
use wor_model::now_ms;

const KV_KEY: &str = "schedules";
const MAX_OUTPUT_CHARS: usize = 500;

/// A persisted automation: a WOR command line plus its schedule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub name: String,
    pub command: String,
    /// Repeat interval in seconds. `None` means a one-shot schedule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every_secs: Option<u64>,
    pub next_run_ms: i64,
    pub created_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_output: Option<String>,
    #[serde(default)]
    pub runs: u64,
    #[serde(default)]
    pub enabled: bool,
}

pub(crate) fn truncate_output(text: &str) -> String {
    if text.chars().count() <= MAX_OUTPUT_CHARS {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(MAX_OUTPUT_CHARS).collect();
        out.push('…');
        out
    }
}

/// Load schedules from persistent storage. Invalid JSON is ignored.
pub(crate) fn load(storage: &wor_storage::Storage) -> Vec<Schedule> {
    let mut list: Vec<Schedule> = storage
        .get_kv(KV_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    let now = now_ms();
    // Persisted one-shot schedules whose time already passed still become due
    // on the next tick; recurring ones keep their stored next_run_ms.
    for schedule in &mut list {
        if schedule.next_run_ms <= 0 {
            schedule.next_run_ms = now;
        }
    }
    list
}

fn persist(inner: &CoreInner, list: &[Schedule]) {
    if let Ok(raw) = serde_json::to_string(list) {
        let _ = inner.storage.put_kv(KV_KEY, &raw);
    }
}

pub(crate) fn persist_current(inner: &CoreInner) {
    let list = lock_mutex(&inner.schedules).clone();
    persist(inner, &list);
}

/// Start the schedule ticker once. The thread holds only a `Weak` reference
/// so it can never keep the core alive.
pub(crate) fn start(inner: &Arc<CoreInner>) {
    let mut slot = lock_mutex(&inner.schedule_worker);
    if slot.is_some() {
        return;
    }
    let weak = Arc::downgrade(inner);
    let handle = std::thread::Builder::new()
        .name("wor-schedules".to_string())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_millis(150));
                let Some(inner) = weak.upgrade() else {
                    break;
                };
                let state = inner.current_state();
                if state != STATE_RUNNING && state != STATE_STARTING {
                    break;
                }
                if state == STATE_RUNNING {
                    tick(&inner);
                }
            }
        })
        .ok();
    *slot = handle;
}

/// Stop the schedule ticker. The thread notices the state change on its next
/// wake-up and exits; the handle is detached rather than blocking shutdown on
/// a long-running scheduled command.
pub(crate) fn stop(inner: &CoreInner) {
    let _ = lock_mutex(&inner.schedule_worker).take();
}

fn tick(inner: &Arc<CoreInner>) {
    let now = now_ms();
    let due: Vec<(String, String)> = {
        let mut guard = lock_mutex(&inner.schedules);
        let mut due = Vec::new();
        let mut changed = false;
        for schedule in guard.iter_mut() {
            if schedule.enabled && schedule.next_run_ms <= now {
                due.push((schedule.name.clone(), schedule.command.clone()));
                schedule.last_run_ms = Some(now);
                schedule.runs += 1;
                match schedule.every_secs {
                    Some(secs) if secs > 0 => {
                        schedule.next_run_ms = now + (secs as i64) * 1000;
                    }
                    _ => schedule.enabled = false,
                }
                changed = true;
            }
        }
        if changed {
            persist(inner, &guard);
        }
        due
    };

    for (name, command) in due {
        let core = Core {
            inner: Arc::clone(inner),
        };
        let response = core.execute_line(&CommandContext::local(), &command);
        let ok = response.ok;
        let output = truncate_output(&response.output);
        {
            let mut guard = lock_mutex(&inner.schedules);
            if let Some(schedule) = guard.iter_mut().find(|item| item.name == name) {
                schedule.last_ok = Some(ok);
                schedule.last_output = Some(output.clone());
            }
            persist(inner, &guard);
        }
        inner.emit(
            EventKind::ScheduleTriggered,
            json!({
                "name": name,
                "command": command,
                "ok": ok,
                "output": output,
            }),
        );
    }
}
