//! Task scheduler, routing and execution with failure/timeout isolation.
//!
//! A bounded pool of worker threads pulls queued task slots. Each task is
//! executed on a short-lived helper thread so the worker can enforce the
//! task timeout and survive panics from backend code.

use crate::{BackendEntry, CoreInner, lock_mutex, lock_rw, panic_text};
use serde_json::json;
use std::collections::VecDeque;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wor_event::EventKind;
use wor_interface::{BackendError, BackendErrorKind};
use wor_model::{Capability, Task, TaskError, TaskStatus, now_ms};

/// Final outcome of a single backend execution.
#[derive(Debug)]
pub enum TaskOutcome {
    Done(Result<serde_json::Value, BackendError>),
    Panicked(String),
}

/// Shared record + completion signal for one task.
pub(crate) struct TaskSlot {
    pub(crate) record: Mutex<Task>,
    done: Condvar,
    pub(crate) cancelled: AtomicBool,
}

impl TaskSlot {
    pub(crate) fn new(task: Task) -> Self {
        Self {
            record: Mutex::new(task),
            done: Condvar::new(),
            cancelled: AtomicBool::new(false),
        }
    }

    pub(crate) fn snapshot(&self) -> Task {
        lock_mutex(&self.record).clone()
    }

    pub(crate) fn notify(&self) {
        self.done.notify_all();
    }

    /// Block until the task reaches a terminal state or `timeout` elapses.
    /// Returns the latest snapshot either way.
    pub(crate) fn wait_terminal(&self, timeout: Option<Duration>) -> Task {
        let mut guard = lock_mutex(&self.record);
        match timeout {
            None => {
                while !guard.is_terminal() {
                    guard = self
                        .done
                        .wait(guard)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
            Some(limit) => {
                let deadline = Instant::now() + limit;
                while !guard.is_terminal() {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let (next, _) = self
                        .done
                        .wait_timeout(guard, deadline - now)
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard = next;
                }
            }
        }
        guard.clone()
    }
}

pub(crate) struct Scheduler {
    pub(crate) queue: Mutex<VecDeque<Arc<TaskSlot>>>,
    available: Condvar,
    stop: AtomicBool,
    workers: Mutex<Vec<JoinHandle<()>>>,
    worker_count: usize,
}

impl Scheduler {
    pub(crate) fn new(worker_count: usize) -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            available: Condvar::new(),
            stop: AtomicBool::new(false),
            workers: Mutex::new(Vec::new()),
            worker_count: worker_count.clamp(1, 64),
        }
    }

    pub(crate) fn enqueue(&self, slot: Arc<TaskSlot>) {
        lock_mutex(&self.queue).push_back(slot);
        self.available.notify_one();
    }

    pub(crate) fn start(&self, weak: Weak<CoreInner>) {
        let mut workers = lock_mutex(&self.workers);
        if !workers.is_empty() {
            return;
        }
        for index in 0..self.worker_count {
            let weak = Weak::clone(&weak);
            let handle = thread::Builder::new()
                .name(format!("wor-worker-{index}"))
                .spawn(move || worker_loop(weak))
                .expect("failed to spawn scheduler worker thread");
            workers.push(handle);
        }
    }

    pub(crate) fn shutdown(&self, inner: &CoreInner) {
        self.stop.store(true, Ordering::SeqCst);
        self.available.notify_all();
        let pending: Vec<Arc<TaskSlot>> = {
            let mut queue = lock_mutex(&self.queue);
            queue.drain(..).collect()
        };
        for slot in pending {
            cancel_slot_with_reason(
                inner,
                &slot,
                "shutting_down",
                "system is shutting down before the task started",
            );
        }
        let handles: Vec<JoinHandle<()>> = {
            let mut workers = lock_mutex(&self.workers);
            std::mem::take(&mut *workers)
        };
        for handle in handles {
            let _ = handle.join();
        }
    }
}

fn worker_loop(weak: Weak<CoreInner>) {
    loop {
        let Some(inner) = weak.upgrade() else {
            break;
        };
        let slot = {
            let mut queue = lock_mutex(&inner.scheduler.queue);
            loop {
                if let Some(slot) = queue.pop_front() {
                    break Some(slot);
                }
                if inner.scheduler.stop.load(Ordering::SeqCst) {
                    break None;
                }
                queue = inner
                    .scheduler
                    .available
                    .wait(queue)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
            }
        };
        let Some(slot) = slot else {
            break;
        };
        if slot.cancelled.load(Ordering::SeqCst) {
            continue;
        }
        // A slot may already be terminal if it was cancelled while queued.
        if slot.snapshot().is_terminal() {
            continue;
        }
        inner.execute_slot(&slot);
    }
}

/// Cancel a queued slot unless it has already reached a terminal state.
pub(crate) fn cancel_slot_with_reason(
    inner: &CoreInner,
    slot: &Arc<TaskSlot>,
    code: &str,
    message: &str,
) {
    let updated = {
        let mut guard = lock_mutex(&slot.record);
        if guard.is_terminal() {
            return;
        }
        slot.cancelled.store(true, Ordering::SeqCst);
        guard.status = TaskStatus::Cancelled;
        guard.error = Some(TaskError::new(code, message));
        guard.finished_at_ms = Some(now_ms());
        guard.clone()
    };
    let _ = inner.storage.save_task(&updated);
    inner.emit(
        EventKind::TaskCancelled,
        json!({
            "task_id": updated.id,
            "capability": updated.capability,
            "reason": message,
        }),
    );
    slot.notify();
}

impl CoreInner {
    /// Pick an operational backend for `capability`:
    /// 1. honour `routing.preferred.<capability>` when that backend offers the
    ///    capability and is not unhealthy,
    /// 2. otherwise round-robin across operational providers (id-sorted).
    pub(crate) fn route_backend(
        &self,
        capability: &Capability,
    ) -> Result<Arc<BackendEntry>, TaskError> {
        let candidates: Vec<Arc<BackendEntry>> = lock_rw(&self.backends)
            .values()
            .filter(|entry| {
                entry
                    .descriptor
                    .capabilities
                    .iter()
                    .any(|c| c == capability)
            })
            .cloned()
            .collect();
        if candidates.is_empty() {
            return Err(TaskError::new(
                "unsupported",
                format!("no backend provides capability '{capability}'"),
            ));
        }
        let operational: Vec<Arc<BackendEntry>> = candidates
            .into_iter()
            .filter(|entry| entry.runtime_snapshot().state.is_operational())
            .collect();
        if operational.is_empty() {
            return Err(TaskError::new(
                "unavailable",
                format!("no operational backend for capability '{capability}'"),
            ));
        }
        let preferred = self
            .config_snapshot()
            .routing
            .preferred
            .get(capability.as_str())
            .cloned();
        if let Some(preferred_id) = preferred {
            if let Some(entry) = operational
                .iter()
                .find(|entry| entry.descriptor.id == preferred_id)
            {
                return Ok(Arc::clone(entry));
            }
        }
        let index = {
            let mut counters = lock_mutex(&self.round_robin);
            let counter = counters.entry(capability.to_string()).or_insert(0);
            let index = *counter % operational.len();
            *counter = counter.wrapping_add(1);
            index
        };
        Ok(Arc::clone(&operational[index]))
    }

    /// Execute one dequeued task slot and publish its outcome.
    pub(crate) fn execute_slot(self: &Arc<Self>, slot: &Arc<TaskSlot>) {
        let queued = slot.snapshot();
        if queued.is_terminal() {
            return;
        }
        let timeout_ms = queued
            .timeout_ms
            .unwrap_or_else(|| lock_rw(&self.config).scheduler.task_timeout_ms);

        let entry = match self.route_backend(&queued.capability) {
            Ok(entry) => entry,
            Err(err) => {
                self.finalize_failure(slot, None, TaskStatus::Failed, err, None);
                return;
            }
        };
        let backend_id = entry.descriptor.id.clone();

        // Transition to Running atomically with respect to cancellation.
        let running = {
            let mut guard = lock_mutex(&slot.record);
            if guard.is_terminal() {
                return;
            }
            guard.status = TaskStatus::Running;
            guard.started_at_ms = Some(now_ms());
            guard.backend_id = Some(backend_id.clone());
            guard.clone()
        };
        let _ = self.storage.save_task(&running);
        self.emit(
            EventKind::TaskStarted,
            json!({
                "task_id": running.id,
                "capability": running.capability,
                "backend_id": backend_id,
            }),
        );

        let backend = Arc::clone(&entry.backend);
        let task_for_thread = running.clone();
        let (tx, rx) = channel::<TaskOutcome>();
        let spawn_result = thread::Builder::new()
            .name("wor-task-exec".to_string())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    backend.execute(&task_for_thread)
                }));
                let message = match outcome {
                    Ok(result) => TaskOutcome::Done(result),
                    Err(payload) => TaskOutcome::Panicked(panic_text(payload.as_ref())),
                };
                let _ = tx.send(message);
            });
        if let Err(err) = spawn_result {
            self.finalize_failure(
                slot,
                Some(&entry),
                TaskStatus::Failed,
                TaskError::new(
                    "internal",
                    format!("failed to spawn execution thread: {err}"),
                ),
                Some("internal"),
            );
            return;
        }

        match rx.recv_timeout(Duration::from_millis(timeout_ms.max(1))) {
            Ok(TaskOutcome::Done(Ok(value))) => {
                self.finalize_success(slot, &entry, value);
            }
            Ok(TaskOutcome::Done(Err(err))) => {
                let error = TaskError::new(err.code(), err.message.clone());
                let unhealthy = err.kind.marks_unhealthy();
                self.finalize_failure(
                    slot,
                    Some(&entry),
                    TaskStatus::Failed,
                    error,
                    if unhealthy {
                        Some(error_kind_label(err.kind))
                    } else {
                        None
                    },
                );
            }
            Ok(TaskOutcome::Panicked(message)) => {
                let error = TaskError::new(
                    "backend_panic",
                    format!("backend panicked while executing the task: {message}"),
                );
                self.finalize_failure(
                    slot,
                    Some(&entry),
                    TaskStatus::Failed,
                    error,
                    Some("backend_panic"),
                );
            }
            Err(RecvTimeoutError::Timeout) => {
                let error = TaskError::new(
                    "timeout",
                    format!("task exceeded timeout of {timeout_ms} ms"),
                );
                self.finalize_failure(slot, Some(&entry), TaskStatus::TimedOut, error, None);
            }
            Err(RecvTimeoutError::Disconnected) => {
                let error = TaskError::new(
                    "internal",
                    "execution thread ended without reporting a result",
                );
                self.finalize_failure(
                    slot,
                    Some(&entry),
                    TaskStatus::Failed,
                    error,
                    Some("internal"),
                );
            }
        }
    }

    fn finalize_success(
        &self,
        slot: &Arc<TaskSlot>,
        entry: &Arc<BackendEntry>,
        value: serde_json::Value,
    ) {
        let now = now_ms();
        let updated = {
            let mut guard = lock_mutex(&slot.record);
            if guard.is_terminal() {
                return;
            }
            guard.status = TaskStatus::Succeeded;
            guard.output = Some(value);
            guard.error = None;
            guard.finished_at_ms = Some(now);
            guard.clone()
        };
        {
            let mut runtime = lock_mutex(&entry.runtime);
            runtime.stats.tasks_total += 1;
            runtime.stats.tasks_succeeded += 1;
            runtime.stats.last_used_ms = Some(now);
        }
        let _ = self.storage.save_task(&updated);
        let duration_ms = updated
            .started_at_ms
            .map(|started| (now - started).max(0))
            .unwrap_or(0);
        self.emit(
            EventKind::TaskSucceeded,
            json!({
                "task_id": updated.id,
                "capability": updated.capability,
                "backend_id": entry.descriptor.id,
                "duration_ms": duration_ms,
            }),
        );
        slot.notify();
    }

    fn finalize_failure(
        &self,
        slot: &Arc<TaskSlot>,
        entry: Option<&Arc<BackendEntry>>,
        status: TaskStatus,
        error: TaskError,
        mark_unhealthy: Option<&'static str>,
    ) {
        let now = now_ms();
        let updated = {
            let mut guard = lock_mutex(&slot.record);
            if guard.is_terminal() {
                return;
            }
            guard.status = status;
            guard.error = Some(error.clone());
            guard.finished_at_ms = Some(now);
            guard.clone()
        };
        if let Some(entry) = entry {
            let mut runtime = lock_mutex(&entry.runtime);
            runtime.stats.tasks_total += 1;
            runtime.stats.tasks_failed += 1;
            runtime.stats.last_used_ms = Some(now);
            if let Some(reason) = mark_unhealthy {
                runtime.state = wor_model::HealthState::Unhealthy;
                runtime.message = error.message.clone();
                runtime.last_error = Some(error.clone());
                runtime.last_checked_ms = Some(now);
                drop(runtime);
                self.emit(
                    EventKind::BackendHealthChanged,
                    json!({
                        "backend_id": entry.descriptor.id,
                        "state": "unhealthy",
                        "message": error.message,
                        "reason": reason,
                    }),
                );
            }
        }
        let _ = self.storage.save_task(&updated);
        self.emit(
            EventKind::TaskFailed,
            json!({
                "task_id": updated.id,
                "capability": updated.capability,
                "backend_id": updated.backend_id,
                "status": updated.status,
                "error": {"code": error.code, "message": error.message},
            }),
        );
        slot.notify();
    }
}

fn error_kind_label(kind: BackendErrorKind) -> &'static str {
    match kind {
        BackendErrorKind::Unavailable => "unavailable",
        BackendErrorKind::Internal => "internal",
        _ => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_wait_returns_after_timeout_with_current_state() {
        let task = Task {
            id: "t".into(),
            capability: Capability::new("math.evaluate").unwrap(),
            input: json!({}),
            timeout_ms: None,
            status: TaskStatus::Queued,
            backend_id: None,
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        };
        let slot = Arc::new(TaskSlot::new(task));
        let started = Instant::now();
        let snapshot = slot.wait_terminal(Some(Duration::from_millis(30)));
        assert_eq!(snapshot.status, TaskStatus::Queued);
        assert!(started.elapsed() >= Duration::from_millis(20));

        // A notification from another thread wakes waiters immediately.
        let slot2 = Arc::clone(&slot);
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            {
                let mut guard = lock_mutex(&slot2.record);
                guard.status = TaskStatus::Succeeded;
            }
            slot2.notify();
        });
        let snapshot = slot.wait_terminal(Some(Duration::from_secs(5)));
        assert_eq!(snapshot.status, TaskStatus::Succeeded);
        handle.join().unwrap();
    }
}
