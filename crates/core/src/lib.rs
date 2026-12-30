//! Central WOR orchestration core.
//!
//! The core owns configuration, persistence, security, the backend registry,
//! the task scheduler, the command runner, and the [`SystemApi`]
//! implementation. Frontends (CLI, TUI, desktop, HTTP/web) call into this one
//! implementation and contain no business logic of their own.
//!
//! Dependency direction is strictly inward: the core depends on backends and
//! shared contracts, never on interfaces. The agent layer is attached from
//! outside through [`CommandExtension`] and [`Core::context`].

mod api;
pub mod approvals;
mod commands;
pub mod embeddings;
mod error;
mod external;
pub mod feedback;
pub mod git;
pub mod marketplace;
pub mod mcp;
pub mod permissions;
pub mod plugins;
pub mod prompts;
mod schedules;
pub mod skills;
mod tasks;
pub mod update;
pub mod usage;
pub mod worktrees;

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use wor_astro::AstroBackend;
use wor_calc::CalcBackend;
use wor_command::{
    BrowserBackend, CommandContext, CommandExtension, CommandRunner, CommandSpec, FilesBackend,
    ShellBackend,
};
use wor_config::Config;
use wor_context::ContextStore;
use wor_event::{Event, EventBus, EventKind};
use wor_interface::{Backend, BackendContext, SystemApi};
use wor_model::{
    BackendDescriptor, BackendHealth, BackendInfo, BackendStats, CapabilityInfo, HealthReport,
    HealthState, Principal, SystemHealth, Task, TaskError, TaskRequest, TaskStatus, now_ms,
};
use wor_security::{SecurityError, SecurityManager, TokenRecord};
use wor_storage::Storage;

pub use approvals::ToolApproval;
pub use error::CoreError;
pub use external::{ProcessBackend, RemoteBackend};
pub use feedback::FeedbackRecord;
pub use mcp::{McpServerConfig, McpTool};
pub use plugins::{PluginInfo, PluginManifest};
pub use schedules::Schedule;
pub use skills::SkillInfo;
pub use tasks::TaskOutcome;
pub use worktrees::WorktreeRecord;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const STATE_CREATED: u8 = 0;
const STATE_STARTING: u8 = 1;
const STATE_RUNNING: u8 = 2;
const STATE_STOPPING: u8 = 3;
const STATE_STOPPED: u8 = 4;

/// Mutable per-backend runtime state tracked by the registry.
#[derive(Debug, Clone)]
pub(crate) struct BackendRuntime {
    pub(crate) state: HealthState,
    pub(crate) message: String,
    pub(crate) last_checked_ms: Option<i64>,
    pub(crate) stats: BackendStats,
    pub(crate) last_error: Option<TaskError>,
}

impl BackendRuntime {
    fn new() -> Self {
        Self {
            state: HealthState::Unknown,
            message: "not initialized".to_string(),
            last_checked_ms: None,
            stats: BackendStats::default(),
            last_error: None,
        }
    }
}

/// A registered backend together with its live runtime state.
pub(crate) struct BackendEntry {
    pub(crate) backend: Arc<dyn Backend>,
    pub(crate) descriptor: BackendDescriptor,
    pub(crate) runtime: Mutex<BackendRuntime>,
}

impl BackendEntry {
    fn new(backend: Arc<dyn Backend>) -> Self {
        let descriptor = backend.descriptor();
        Self {
            backend,
            descriptor,
            runtime: Mutex::new(BackendRuntime::new()),
        }
    }

    pub(crate) fn runtime_snapshot(&self) -> BackendRuntime {
        lock_mutex(&self.runtime).clone()
    }

    pub(crate) fn info(&self) -> BackendInfo {
        let runtime = self.runtime_snapshot();
        BackendInfo {
            descriptor: self.descriptor.clone(),
            state: runtime.state,
            status_message: runtime.message,
            last_checked_ms: runtime.last_checked_ms,
            stats: runtime.stats,
            last_error: runtime.last_error,
        }
    }
}

pub(crate) fn lock_mutex<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn lock_rw<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn lock_rw_mut<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Shared interior of [`Core`]. Worker threads hold only a `Weak` reference,
/// so a dropped `Core` can never be kept alive by its own scheduler.
pub(crate) struct CoreInner {
    pub(crate) config: RwLock<Config>,
    pub(crate) config_path: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) started_at_ms: i64,
    pub(crate) state: AtomicU8,
    pub(crate) storage: Storage,
    pub(crate) context: ContextStore,
    pub(crate) security: Mutex<SecurityManager>,
    pub(crate) events: EventBus,
    pub(crate) backends: RwLock<BTreeMap<String, Arc<BackendEntry>>>,
    pub(crate) extensions: RwLock<Vec<Arc<dyn CommandExtension>>>,
    pub(crate) scheduler: tasks::Scheduler,
    pub(crate) handles: Mutex<HashMap<String, Arc<tasks::TaskSlot>>>,
    pub(crate) round_robin: Mutex<HashMap<String, usize>>,
    pub(crate) startup_warnings: RwLock<Vec<String>>,
    pub(crate) schedules: Mutex<Vec<schedules::Schedule>>,
    pub(crate) schedule_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    pub(crate) session_permissions: Mutex<HashMap<String, String>>,
    pub(crate) approval_modes: Mutex<HashMap<String, String>>,
    pub(crate) approvals: Mutex<Vec<approvals::ToolApproval>>,
    pub(crate) feedback: Mutex<HashMap<String, feedback::FeedbackRecord>>,
    pub(crate) worktrees: Mutex<Vec<worktrees::WorktreeRecord>>,
    pub(crate) skills_state: Mutex<HashMap<String, bool>>,
    pub(crate) plugins_state: Mutex<HashMap<String, bool>>,
    pub(crate) mcp_servers: Mutex<Vec<mcp::McpServerConfig>>,
    pub(crate) mcp_oauth_accounts: Mutex<Vec<mcp::McpOAuthAccount>>,
    pub(crate) mcp_oauth_pending: Mutex<HashMap<String, mcp::McpOAuthPending>>,
    pub(crate) user_settings_lock: Mutex<()>,
}

impl CoreInner {
    pub(crate) fn current_state(&self) -> u8 {
        self.state.load(Ordering::SeqCst)
    }

    pub(crate) fn is_running(&self) -> bool {
        self.current_state() == STATE_RUNNING
    }

    pub(crate) fn emit(&self, kind: EventKind, data: impl Into<Value>) -> Event {
        let event = Event::new(kind, "core", data);
        self.events.publish(event.clone());
        let _ = self.storage.append_event(&event);
        event
    }

    pub(crate) fn warn(&self, message: impl Into<String>, data: Value) {
        let message = message.into();
        lock_rw_mut(&self.startup_warnings).push(message.clone());
        self.emit(
            EventKind::SystemWarning,
            json!({"message": message, "details": data}),
        );
    }

    pub(crate) fn backend_context(&self) -> BackendContext {
        BackendContext {
            data_dir: self.data_dir.clone(),
            work_dir: std::env::current_dir().unwrap_or_else(|_| self.data_dir.clone()),
        }
    }

    pub(crate) fn entries_sorted(&self) -> Vec<Arc<BackendEntry>> {
        lock_rw(&self.backends).values().cloned().collect()
    }

    pub(crate) fn config_snapshot(&self) -> Config {
        lock_rw(&self.config).clone()
    }

    pub(crate) fn initialize_backend(&self, entry: &Arc<BackendEntry>) {
        let ctx = self.backend_context();
        let backend = Arc::clone(&entry.backend);
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| backend.initialize(&ctx)));
        let now = now_ms();
        let id = entry.descriptor.id.clone();
        match result {
            Ok(Ok(())) => {
                let mut runtime = lock_mutex(&entry.runtime);
                runtime.state = HealthState::Healthy;
                runtime.message = "initialized".to_string();
                runtime.last_checked_ms = Some(now);
                runtime.last_error = None;
                drop(runtime);
                self.emit(EventKind::BackendInitialized, json!({"backend_id": id}));
            }
            Ok(Err(err)) => {
                let task_error = TaskError::new(err.code(), err.message.clone());
                {
                    let mut runtime = lock_mutex(&entry.runtime);
                    runtime.state = HealthState::Unhealthy;
                    runtime.message = err.message.clone();
                    runtime.last_checked_ms = Some(now);
                    runtime.last_error = Some(task_error.clone());
                }
                self.emit(
                    EventKind::BackendInitFailed,
                    json!({"backend_id": id, "error": {"code": task_error.code, "message": task_error.message}}),
                );
            }
            Err(payload) => {
                let message = format!("initialization panicked: {}", panic_text(payload.as_ref()));
                {
                    let mut runtime = lock_mutex(&entry.runtime);
                    runtime.state = HealthState::Unhealthy;
                    runtime.message = message.clone();
                    runtime.last_checked_ms = Some(now);
                    runtime.last_error = Some(TaskError::new("backend_panic", message.clone()));
                }
                self.emit(
                    EventKind::BackendInitFailed,
                    json!({"backend_id": id, "error": {"code": "backend_panic", "message": message}}),
                );
            }
        }
    }

    pub(crate) fn health_snapshot(&self, refresh: bool) -> SystemHealth {
        let entries = self.entries_sorted();
        let mut backends = Vec::with_capacity(entries.len());
        for entry in entries {
            let id = entry.descriptor.id.clone();
            if refresh {
                let backend = Arc::clone(&entry.backend);
                let report =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| backend.health()))
                        .unwrap_or_else(|payload| {
                            HealthReport::unhealthy(format!(
                                "health check panicked: {}",
                                panic_text(payload.as_ref())
                            ))
                        });
                let mut runtime = lock_mutex(&entry.runtime);
                let changed = runtime.state != report.state;
                runtime.state = report.state;
                runtime.message = report.message.clone();
                runtime.last_checked_ms = Some(report.checked_at_ms);
                if report.state == HealthState::Healthy {
                    runtime.last_error = None;
                }
                drop(runtime);
                if changed && self.is_running() {
                    self.emit(
                        EventKind::BackendHealthChanged,
                        json!({
                            "backend_id": id,
                            "state": report.state,
                            "message": report.message,
                        }),
                    );
                }
            }
            let runtime = entry.runtime_snapshot();
            backends.push(BackendHealth {
                backend_id: id,
                name: entry.descriptor.name.clone(),
                kind: entry.descriptor.kind,
                state: runtime.state,
                message: runtime.message,
                checked_at_ms: runtime.last_checked_ms,
            });
        }
        let overall = aggregate_health(&backends);
        SystemHealth {
            overall,
            backends,
            checked_at_ms: now_ms(),
        }
    }

    pub(crate) fn set_config_value(&self, key: &str, value: &str) -> Result<Value, CoreError> {
        let mut guard = lock_rw_mut(&self.config);
        let mut candidate = guard.clone();
        let display = candidate.set_value(key, value)?;
        candidate.save()?;
        *guard = candidate;
        drop(guard);
        self.emit(
            EventKind::ConfigUpdated,
            json!({"key": key, "value": display}),
        );
        Ok(display)
    }

    pub(crate) fn status_value(&self, principal: &Principal) -> Value {
        let config = self.config_snapshot();
        let backends = self.backends_snapshot();
        let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        for backend in &backends {
            let key = match backend.state {
                HealthState::Healthy => "healthy",
                HealthState::Degraded => "degraded",
                HealthState::Unhealthy => "unhealthy",
                HealthState::Unknown => "unknown",
            };
            *counts.entry(key).or_insert(0) += 1;
        }
        let capabilities = self.capabilities_snapshot().len();
        let task_count = self
            .storage
            .list_tasks(1_000_000)
            .map(|t| t.len())
            .unwrap_or(0);
        let state = match self.current_state() {
            STATE_CREATED => "created",
            STATE_STARTING => "starting",
            STATE_RUNNING => "running",
            STATE_STOPPING => "stopping",
            _ => "stopped",
        };
        let mode = if config.ai.enabled {
            "ai-assisted"
        } else {
            "autonomous"
        };
        json!({
            "name": "WOR",
            "version": VERSION,
            "state": state,
            "mode": mode,
            "initialized": self.is_running(),
            "started_at_ms": self.started_at_ms,
            "uptime_ms": (now_ms() - self.started_at_ms).max(0),
            "data_dir": self.data_dir.display().to_string(),
            "config_path": self.config_path.display().to_string(),
            "scheduler": {
                "workers": config.scheduler.workers,
                "task_timeout_ms": config.scheduler.task_timeout_ms,
            },
            "ai": {
                "enabled": config.ai.enabled,
                "command_configured": config.ai.command.is_some(),
                "chat_configured": config.ai.base_url.is_some() && config.ai.model.is_some(),
                "model": config.ai.model,
                "fallback_to_rules": config.ai.fallback_to_rules,
            },
            "backends": {
                "total": backends.len(),
                "healthy": counts.get("healthy").copied().unwrap_or(0),
                "degraded": counts.get("degraded").copied().unwrap_or(0),
                "unhealthy": counts.get("unhealthy").copied().unwrap_or(0),
                "unknown": counts.get("unknown").copied().unwrap_or(0),
            },
            "capabilities": capabilities,
            "tasks": { "total": task_count },
            "memory": {
                "sessions": self.context.session_count(),
                "messages": self.context.message_count(),
            },
            "principal": {
                "name": principal.name,
                "role": principal.role,
                "source": principal.source,
            },
            "startup_warnings": lock_rw(&self.startup_warnings).clone(),
        })
    }

    pub(crate) fn backends_snapshot(&self) -> Vec<BackendInfo> {
        self.entries_sorted().iter().map(|e| e.info()).collect()
    }

    pub(crate) fn capabilities_snapshot(&self) -> Vec<CapabilityInfo> {
        let preferred_map = self.config_snapshot().routing.preferred;
        let mut map: BTreeMap<wor_model::Capability, Vec<String>> = BTreeMap::new();
        for entry in self.entries_sorted() {
            for capability in &entry.descriptor.capabilities {
                map.entry(capability.clone())
                    .or_default()
                    .push(entry.descriptor.id.clone());
            }
        }
        map.into_iter()
            .map(|(capability, backends)| {
                let preferred = preferred_map.get(capability.as_str()).cloned();
                CapabilityInfo {
                    capability,
                    backends,
                    preferred,
                }
            })
            .collect()
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".to_string()
    }
}

fn aggregate_health(backends: &[BackendHealth]) -> HealthState {
    if backends.is_empty() {
        HealthState::Degraded
    } else if backends.iter().all(|b| b.state == HealthState::Unhealthy) {
        HealthState::Unhealthy
    } else if backends.iter().any(|b| b.state != HealthState::Healthy) {
        HealthState::Degraded
    } else {
        HealthState::Healthy
    }
}

/// Cheap, cloneable handle to the WOR core.
#[derive(Clone)]
pub struct Core {
    inner: Arc<CoreInner>,
}

impl Core {
    /// Open the system: create the data directory, open persistent stores,
    /// register the embedded backends and discover configured external ones.
    /// The returned core is not yet initialized; call [`Core::initialize`].
    pub fn bootstrap(config: Config) -> Result<Self, CoreError> {
        fs::create_dir_all(&config.data_dir)?;
        let data_dir = config.data_dir.clone();
        let config_path = config
            .path
            .clone()
            .unwrap_or_else(|| data_dir.join("config.json"));
        let mut config = config;
        config.path = Some(config_path.clone());
        config.validate()?;

        let storage = Storage::open(&data_dir.join("wor.redb"))?;
        let context = ContextStore::open(&data_dir.join("context.json"))?;
        let security = SecurityManager::load(&data_dir.join("security.json"))?;
        let events = EventBus::new(config.storage.event_history);
        let workers = config.scheduler.workers;
        let schedules = schedules::load(&storage);
        let session_permissions: HashMap<String, String> = storage
            .get_kv("session_permissions")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let approval_modes: HashMap<String, String> = storage
            .get_kv("approval_modes")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let approval_list: Vec<approvals::ToolApproval> = storage
            .get_kv("approvals")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let feedback_map: HashMap<String, feedback::FeedbackRecord> = storage
            .get_kv("message_feedback")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let worktree_records: Vec<worktrees::WorktreeRecord> = storage
            .get_kv("worktrees")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let skills_state: HashMap<String, bool> = storage
            .get_kv("skills_state")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let plugins_state: HashMap<String, bool> = storage
            .get_kv("plugins_state")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let mcp_servers: Vec<mcp::McpServerConfig> = storage
            .get_kv("mcp_servers")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        let mcp_oauth_accounts: Vec<mcp::McpOAuthAccount> = storage
            .get_kv("mcp_oauth_accounts")
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();

        let inner = Arc::new(CoreInner {
            config: RwLock::new(config.clone()),
            config_path,
            data_dir,
            started_at_ms: now_ms(),
            state: AtomicU8::new(STATE_CREATED),
            storage,
            context,
            security: Mutex::new(security),
            events,
            backends: RwLock::new(BTreeMap::new()),
            extensions: RwLock::new(Vec::new()),
            scheduler: tasks::Scheduler::new(workers),
            handles: Mutex::new(HashMap::new()),
            round_robin: Mutex::new(HashMap::new()),
            startup_warnings: RwLock::new(Vec::new()),
            schedules: Mutex::new(schedules),
            schedule_worker: Mutex::new(None),
            session_permissions: Mutex::new(session_permissions),
            approval_modes: Mutex::new(approval_modes),
            approvals: Mutex::new(approval_list),
            feedback: Mutex::new(feedback_map),
            worktrees: Mutex::new(worktree_records),
            skills_state: Mutex::new(skills_state),
            plugins_state: Mutex::new(plugins_state),
            mcp_servers: Mutex::new(mcp_servers),
            mcp_oauth_accounts: Mutex::new(mcp_oauth_accounts),
            mcp_oauth_pending: Mutex::new(HashMap::new()),
            user_settings_lock: Mutex::new(()),
        });
        let core = Self { inner };

        core.register_backend(Arc::new(CalcBackend::new()))?;
        core.register_backend(Arc::new(AstroBackend::new()))?;
        core.register_backend(Arc::new(ShellBackend::embedded()))?;
        core.register_backend(Arc::new(FilesBackend::embedded()))?;
        core.register_backend(Arc::new(BrowserBackend::embedded()))?;

        for external in &config.external_backends {
            if !external.enabled {
                continue;
            }
            match external::build_external(external) {
                Ok(backend) => {
                    if let Err(err) = core.register_backend(backend) {
                        let message = format!(
                            "external backend '{}' could not be registered: {err}",
                            external.id
                        );
                        core.inner.warn(
                            message.clone(),
                            json!({"backend_id": external.id, "strategy": external.strategy}),
                        );
                    }
                }
                Err(message) => {
                    let warning = format!(
                        "external backend '{}' ({}) is unavailable: {message}",
                        external.id, external.strategy
                    );
                    core.inner.warn(
                        warning.clone(),
                        json!({"backend_id": external.id, "endpoint": external.endpoint}),
                    );
                }
            }
        }
        Ok(core)
    }

    /// Alias for [`Core::bootstrap`], matching the persistence-oriented
    /// naming used by other stores.
    pub fn open(config: Config) -> Result<Self, CoreError> {
        Self::bootstrap(config)
    }

    /// Register an additional backend (e.g. a test double or custom
    /// implementation). Duplicate ids are rejected. If the core is already
    /// initialized the backend is initialized immediately.
    pub fn register_backend(
        &self,
        backend: Arc<dyn Backend>,
    ) -> Result<BackendDescriptor, CoreError> {
        let descriptor = backend.descriptor();
        let id = descriptor.id.trim().to_string();
        if id.is_empty() {
            return Err(CoreError::InvalidInput(
                "backend id must not be empty".to_string(),
            ));
        }
        let entry = Arc::new(BackendEntry::new(backend));
        {
            let mut backends = lock_rw_mut(&self.inner.backends);
            if backends.contains_key(&descriptor.id) {
                return Err(CoreError::BackendAlreadyRegistered(descriptor.id));
            }
            backends.insert(descriptor.id.clone(), Arc::clone(&entry));
        }
        self.inner.emit(
            EventKind::BackendRegistered,
            json!({
                "backend_id": descriptor.id,
                "kind": descriptor.kind,
                "capabilities": descriptor.capabilities.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
            }),
        );
        if self.inner.is_running() {
            self.inner.initialize_backend(&entry);
        }
        Ok(descriptor)
    }

    /// Attach a command extension (used by the optional agent layer).
    pub fn register_extension(&self, extension: Arc<dyn CommandExtension>) {
        lock_rw_mut(&self.inner.extensions).push(extension);
    }

    /// Initialize every registered backend and start the scheduler workers.
    /// Idempotent when already initialized.
    pub fn initialize(&self) -> Result<(), CoreError> {
        if self
            .inner
            .state
            .compare_exchange(
                STATE_CREATED,
                STATE_STARTING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .is_err()
        {
            // Wait for a concurrent initialize() to finish so callers never
            // observe a half-started system.
            loop {
                match self.inner.current_state() {
                    STATE_STARTING => std::thread::sleep(Duration::from_millis(2)),
                    STATE_RUNNING => return Ok(()),
                    _ => return Err(CoreError::ShuttingDown),
                }
            }
        }
        self.inner.emit(
            EventKind::SystemStarting,
            json!({
                "version": VERSION,
                "data_dir": self.inner.data_dir.display().to_string(),
                "backends": lock_rw(&self.inner.backends).len(),
            }),
        );
        for entry in self.inner.entries_sorted() {
            self.inner.initialize_backend(&entry);
        }
        self.inner.scheduler.start(Arc::downgrade(&self.inner));
        schedules::start(&self.inner);
        self.inner.emit(
            EventKind::SystemStarted,
            json!({
                "version": VERSION,
                "backends": lock_rw(&self.inner.backends).len(),
                "workers": lock_rw(&self.inner.config).scheduler.workers,
            }),
        );
        self.inner.state.store(STATE_RUNNING, Ordering::SeqCst);
        Ok(())
    }

    /// Stop accepting new work, cancel queued tasks, stop workers and shut
    /// down every backend. Backend failures are isolated and reported as
    /// events; they do not fail the shutdown itself.
    pub fn shutdown(&self) -> Result<(), CoreError> {
        let previous = self
            .inner
            .state
            .compare_exchange(
                STATE_RUNNING,
                STATE_STOPPING,
                Ordering::SeqCst,
                Ordering::SeqCst,
            )
            .or_else(|_| {
                if self.inner.current_state() == STATE_CREATED {
                    self.inner.state.store(STATE_STOPPING, Ordering::SeqCst);
                    Ok(STATE_CREATED)
                } else {
                    Err(())
                }
            });
        if previous.is_err() {
            // Already stopping/stopped: idempotent.
            return Ok(());
        }
        self.inner.emit(EventKind::SystemStopping, json!({}));
        schedules::stop(&self.inner);
        self.inner.scheduler.shutdown(&self.inner);
        for entry in self.inner.entries_sorted() {
            let id = entry.descriptor.id.clone();
            let backend = Arc::clone(&entry.backend);
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| backend.shutdown()));
            match result {
                Ok(Ok(())) => {
                    {
                        let mut runtime = lock_mutex(&entry.runtime);
                        runtime.state = HealthState::Unknown;
                        runtime.message = "stopped".to_string();
                        runtime.last_checked_ms = Some(now_ms());
                    }
                    self.inner
                        .emit(EventKind::BackendShutdown, json!({"backend_id": id}));
                }
                Ok(Err(err)) => {
                    let message = err.message.clone();
                    {
                        let mut runtime = lock_mutex(&entry.runtime);
                        runtime.state = HealthState::Unhealthy;
                        runtime.message = message.clone();
                        runtime.last_error = Some(TaskError::new(err.code(), message.clone()));
                        runtime.last_checked_ms = Some(now_ms());
                    }
                    self.inner.emit(
                        EventKind::BackendShutdownFailed,
                        json!({"backend_id": id, "error": {"code": err.code(), "message": message}}),
                    );
                }
                Err(payload) => {
                    let message = format!("shutdown panicked: {}", panic_text(payload.as_ref()));
                    {
                        let mut runtime = lock_mutex(&entry.runtime);
                        runtime.state = HealthState::Unhealthy;
                        runtime.message = message.clone();
                        runtime.last_error = Some(TaskError::new("backend_panic", message.clone()));
                        runtime.last_checked_ms = Some(now_ms());
                    }
                    self.inner.emit(
                        EventKind::BackendShutdownFailed,
                        json!({"backend_id": id, "error": {"code": "backend_panic", "message": message}}),
                    );
                }
            }
        }
        let _ = self.inner.context.save();
        self.inner.state.store(STATE_STOPPED, Ordering::SeqCst);
        self.inner.emit(EventKind::SystemStopped, json!({}));
        Ok(())
    }

    pub fn is_initialized(&self) -> bool {
        self.inner.is_running()
    }

    pub fn config(&self) -> Config {
        self.inner.config_snapshot()
    }

    pub fn data_dir(&self) -> PathBuf {
        self.inner.data_dir.clone()
    }

    /// Persisted schedules (automations) in creation order.
    pub fn schedules(&self) -> Vec<Schedule> {
        lock_mutex(&self.inner.schedules).clone()
    }

    /// Effective permission preset for `session` (`workspace_write` by default).
    pub fn session_permission(&self, session: &str) -> String {
        lock_mutex(&self.inner.session_permissions)
            .get(session)
            .cloned()
            .unwrap_or_else(|| permissions::DEFAULT_PRESET.to_string())
    }

    /// All explicit session permission overrides.
    pub fn session_permissions(&self) -> HashMap<String, String> {
        lock_mutex(&self.inner.session_permissions).clone()
    }

    /// Set the permission preset for `session`. `full_access` must be
    /// acknowledged explicitly by the caller (the command requires `--confirm`).
    pub fn set_session_permission(&self, session: &str, preset: &str) -> Result<String, String> {
        let canonical = permissions::canonical(preset).ok_or_else(|| {
            format!("unknown permission preset '{preset}' (expected read_only, workspace_write or full_access)")
        })?;
        {
            let mut guard = lock_mutex(&self.inner.session_permissions);
            if canonical == permissions::DEFAULT_PRESET {
                guard.remove(session);
            } else {
                guard.insert(session.to_string(), canonical.to_string());
            }
            if let Ok(raw) = serde_json::to_string(&*guard) {
                let _ = self.inner.storage.put_kv("session_permissions", &raw);
            }
        }
        Ok(canonical.to_string())
    }

    /// Remove a session permission override; returns true if one existed.
    pub fn reset_session_permission(&self, session: &str) -> bool {
        let mut guard = lock_mutex(&self.inner.session_permissions);
        let removed = guard.remove(session).is_some();
        if removed && let Ok(raw) = serde_json::to_string(&*guard) {
            let _ = self.inner.storage.put_kv("session_permissions", &raw);
        }
        removed
    }

    /// Check whether `capability` may run in `session` under its preset.
    pub fn check_permission_preset(&self, session: &str, capability: &str) -> Result<(), String> {
        let preset = self.session_permission(session);
        permissions::check(&preset, capability)
    }

    /// Approval mode for `session` (`auto` by default; `ask` requires explicit
    /// allow/deny before mutating tools run).
    pub fn approval_mode(&self, session: &str) -> String {
        lock_mutex(&self.inner.approval_modes)
            .get(session)
            .cloned()
            .unwrap_or_else(|| approvals::DEFAULT_MODE.to_string())
    }

    /// Set the approval mode for `session`. `auto` removes any override.
    pub fn set_approval_mode(&self, session: &str, mode: &str) -> Result<String, String> {
        let canonical = approvals::canonical_mode(mode)
            .ok_or_else(|| format!("unknown approval mode '{mode}' (expected auto or ask)"))?;
        {
            let mut guard = lock_mutex(&self.inner.approval_modes);
            if canonical == approvals::DEFAULT_MODE {
                guard.remove(session);
            } else {
                guard.insert(session.to_string(), canonical.to_string());
            }
            if let Ok(raw) = serde_json::to_string(&*guard) {
                let _ = self.inner.storage.put_kv("approval_modes", &raw);
            }
        }
        Ok(canonical.to_string())
    }

    /// All approval requests (pending and recently resolved).
    pub fn approvals(&self) -> Vec<approvals::ToolApproval> {
        lock_mutex(&self.inner.approvals).clone()
    }

    /// Pending approval requests in creation order.
    pub fn pending_approvals(&self) -> Vec<approvals::ToolApproval> {
        lock_mutex(&self.inner.approvals)
            .iter()
            .filter(|item| item.status == "pending")
            .cloned()
            .collect()
    }

    fn persist_approvals(&self, list: &[approvals::ToolApproval]) {
        if let Ok(raw) = serde_json::to_string(list) {
            let _ = self.inner.storage.put_kv("approvals", &raw);
        }
    }

    /// Record a pending approval request for a mutating tool call.
    pub fn request_approval(
        &self,
        session: &str,
        capability: &str,
        input: Value,
        requested_by: Option<String>,
    ) -> approvals::ToolApproval {
        let request = approvals::pending_request(session, capability, input, requested_by);
        {
            let mut guard = lock_mutex(&self.inner.approvals);
            guard.push(request.clone());
            approvals::prune(&mut guard, 50);
            self.persist_approvals(&guard);
        }
        self.publish_event(
            EventKind::ApprovalRequested,
            json!({
                "id": request.id,
                "session": request.session,
                "capability": request.capability,
                "input": request.input,
            }),
        );
        request
    }

    fn transition_approval(
        &self,
        id: &str,
        status: &str,
    ) -> Result<approvals::ToolApproval, String> {
        let updated = {
            let mut guard = lock_mutex(&self.inner.approvals);
            let Some(item) = guard.iter_mut().find(|item| item.id == id) else {
                return Err(format!("approval request '{id}' not found"));
            };
            if item.status != "pending" {
                return Err(format!(
                    "approval request '{id}' is already {}",
                    item.status
                ));
            }
            item.status = status.to_string();
            item.resolved_at_ms = Some(now_ms());
            let updated = item.clone();
            approvals::prune(&mut guard, 50);
            self.persist_approvals(&guard);
            updated
        };
        Ok(updated)
    }

    /// Deny a pending approval request.
    pub fn deny_approval(&self, id: &str) -> Result<approvals::ToolApproval, String> {
        let updated = self.transition_approval(id, "denied")?;
        self.publish_event(
            EventKind::ApprovalResolved,
            json!({"id": updated.id, "session": updated.session, "status": "denied"}),
        );
        Ok(updated)
    }

    /// Claim a pending approval for execution (marks it `allowed`).
    pub fn allow_approval(&self, id: &str) -> Result<approvals::ToolApproval, String> {
        let updated = self.transition_approval(id, "allowed")?;
        self.publish_event(
            EventKind::ApprovalResolved,
            json!({"id": updated.id, "session": updated.session, "status": "allowed"}),
        );
        Ok(updated)
    }

    fn feedback_key(session: &str, index: usize) -> String {
        format!("{session}:{index}")
    }

    fn persist_feedback(&self, map: &HashMap<String, feedback::FeedbackRecord>) {
        if let Ok(raw) = serde_json::to_string(map) {
            let _ = self.inner.storage.put_kv("message_feedback", &raw);
        }
    }

    /// Read a JSON/string state value persisted in the core key/value store
    /// (used by command extensions such as the agent's subagent registry).
    pub fn get_state(&self, key: &str) -> Option<String> {
        self.inner.storage.get_kv(key).ok().flatten()
    }

    /// Persist a string state value in the core key/value store.
    pub fn set_state(&self, key: &str, value: &str) {
        let _ = self.inner.storage.put_kv(key, value);
    }

    /// User custom instructions injected into AI chat system prompts.
    fn user_settings_map(&self) -> serde_json::Map<String, Value> {
        self.get_state("user_settings")
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default()
    }

    fn write_user_settings(&self, map: &serde_json::Map<String, Value>) {
        self.set_state("user_settings", &Value::Object(map.clone()).to_string());
    }

    pub fn custom_instructions(&self) -> String {
        self.user_settings_map()
            .get("custom_instructions")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    /// Save user custom instructions (max 4000 chars; empty string clears).
    /// Other UI settings in the same store are preserved.
    pub fn set_custom_instructions(&self, text: &str) -> Result<String, String> {
        let length = text.chars().count();
        if length > 4000 {
            return Err(format!(
                "custom_instructions is too long ({length} chars, maximum 4000)"
            ));
        }
        let stored = text.to_string();
        let _guard = lock_mutex(&self.inner.user_settings_lock);
        let mut map = self.user_settings_map();
        map.insert("custom_instructions".to_string(), json!(stored));
        self.write_user_settings(&map);
        self.publish_event(
            EventKind::SettingsUpdated,
            json!({"key": "custom_instructions", "length": length}),
        );
        Ok(stored)
    }

    /// Custom accent color (`#rrggbb`) or empty for the selected theme preset.
    pub fn ui_accent(&self) -> String {
        self.user_settings_map()
            .get("ui_accent")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    /// UI density: `comfortable` (default) or `compact`.
    pub fn ui_density(&self) -> String {
        self.user_settings_map()
            .get("ui_density")
            .and_then(Value::as_str)
            .unwrap_or("comfortable")
            .to_string()
    }

    /// Set/clear the custom accent color, preserving other settings.
    pub fn set_ui_accent(&self, value: &str) -> Result<String, String> {
        let raw = value.trim();
        let normalized = if raw.is_empty()
            || raw.eq_ignore_ascii_case("default")
            || raw.eq_ignore_ascii_case("clear")
        {
            String::new()
        } else {
            let hex = raw.strip_prefix('#').unwrap_or(raw);
            if hex.len() != 6 || !hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
                return Err(format!(
                    "invalid accent color '{raw}': expected #rrggbb or 'default'"
                ));
            }
            format!("#{}", hex.to_ascii_lowercase())
        };
        let _guard = lock_mutex(&self.inner.user_settings_lock);
        let mut map = self.user_settings_map();
        map.insert("ui_accent".to_string(), json!(normalized));
        self.write_user_settings(&map);
        self.publish_event(
            EventKind::SettingsUpdated,
            json!({"key": "ui_accent", "value": normalized}),
        );
        Ok(normalized)
    }

    /// Set UI density (`comfortable` or `compact`).
    pub fn set_ui_density(&self, value: &str) -> Result<String, String> {
        let normalized = match value.trim().to_ascii_lowercase().as_str() {
            "comfortable" | "default" => "comfortable",
            "compact" => "compact",
            other => {
                return Err(format!(
                    "invalid density '{other}': supported comfortable, compact"
                ));
            }
        };
        let _guard = lock_mutex(&self.inner.user_settings_lock);
        let mut map = self.user_settings_map();
        map.insert("ui_density".to_string(), json!(normalized));
        self.write_user_settings(&map);
        self.publish_event(
            EventKind::SettingsUpdated,
            json!({"key": "ui_density", "value": normalized}),
        );
        Ok(normalized.to_string())
    }

    /// Keyboard shortcuts shown on the Settings page.
    pub fn shortcuts() -> Vec<Value> {
        vec![
            json!({"keys": "Ctrl/Cmd+K", "action": "Open command palette"}),
            json!({"keys": "Enter", "action": "Send workspace message"}),
            json!({"keys": "Shift+Enter", "action": "New line in composer"}),
            json!({"keys": "Esc", "action": "Close menu or dialog"}),
            json!({"keys": "↑ / ↓", "action": "Terminal command history"}),
            json!({"keys": "Ctrl/Cmd+C", "action": "Copy selected text"}),
        ]
    }

    fn persist_worktrees(&self, list: &[worktrees::WorktreeRecord]) {
        if let Ok(raw) = serde_json::to_string(list) {
            let _ = self.inner.storage.put_kv("worktrees", &raw);
        }
    }

    /// Managed worktree records in creation order.
    pub fn worktree_records(&self) -> Vec<worktrees::WorktreeRecord> {
        lock_mutex(&self.inner.worktrees).clone()
    }

    /// Paths reported by `git worktree list` for `repo` (default: cwd).
    pub fn git_worktrees(&self, repo: Option<&str>) -> Result<Vec<String>, String> {
        let root = worktrees::repo_root(repo)?;
        worktrees::git_worktree_paths(&root)
    }

    /// Create a git worktree for `session` under `<data_dir>/worktrees/<name>`.
    pub fn create_worktree(
        &self,
        name: &str,
        session: &str,
        branch: Option<&str>,
        base: Option<&str>,
        repo: Option<&str>,
    ) -> Result<worktrees::WorktreeRecord, String> {
        let name = name.trim();
        worktrees::validate_name(name)?;
        let branch = branch
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("wor/{name}"));
        let base = base
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or("HEAD");
        {
            let guard = lock_mutex(&self.inner.worktrees);
            if guard.iter().any(|item| item.name == name) {
                return Err(format!("worktree '{name}' already exists"));
            }
        }
        let data_dir = worktrees::clean_path(
            fs::canonicalize(&self.inner.data_dir)
                .map_err(|err| format!("cannot resolve data directory: {err}"))?,
        );
        let target = data_dir.join("worktrees").join(name);
        worktrees::add(repo, &target, &branch, base)?;
        let record = worktrees::WorktreeRecord {
            name: name.to_string(),
            branch,
            path: target.display().to_string(),
            session: session.to_string(),
            created_at_ms: now_ms(),
        };
        {
            let mut guard = lock_mutex(&self.inner.worktrees);
            guard.push(record.clone());
            self.persist_worktrees(&guard);
        }
        self.publish_event(
            EventKind::WorktreeCreated,
            json!({
                "name": record.name,
                "branch": record.branch,
                "path": record.path,
                "session": record.session,
            }),
        );
        Ok(record)
    }

    /// Remove a managed worktree (and delete its branch when possible).
    pub fn remove_worktree(
        &self,
        name: &str,
        repo: Option<&str>,
        force: bool,
    ) -> Result<worktrees::WorktreeRecord, String> {
        let name = name.trim();
        let Some(record) = lock_mutex(&self.inner.worktrees)
            .iter()
            .find(|item| item.name == name)
            .cloned()
        else {
            return Err(format!("worktree '{name}' not found"));
        };
        worktrees::remove(repo, &PathBuf::from(&record.path), &record.branch, force)?;
        {
            let mut guard = lock_mutex(&self.inner.worktrees);
            guard.retain(|item| item.name != name);
            self.persist_worktrees(&guard);
        }
        self.publish_event(
            EventKind::WorktreeRemoved,
            json!({
                "name": record.name,
                "branch": record.branch,
                "path": record.path,
                "session": record.session,
            }),
        );
        Ok(record)
    }

    fn persist_bool_map(&self, key: &str, map: &HashMap<String, bool>) {
        if let Ok(raw) = serde_json::to_string(map) {
            let _ = self.inner.storage.put_kv(key, &raw);
        }
    }

    /// Discovered skills (data dir, workspace `skills/`, `.agents/skills/`).
    pub fn skills(&self, root: Option<&str>) -> Vec<skills::SkillInfo> {
        let state = lock_mutex(&self.inner.skills_state).clone();
        skills::discover(&self.inner.data_dir, root, &state)
    }

    pub fn set_skill_enabled(
        &self,
        name: &str,
        enabled: bool,
        root: Option<&str>,
    ) -> Result<skills::SkillInfo, String> {
        let Some(mut skill) = self.skills(root).into_iter().find(|item| item.name == name) else {
            return Err(format!("skill '{name}' not found"));
        };
        {
            let mut guard = lock_mutex(&self.inner.skills_state);
            if enabled {
                guard.remove(name);
            } else {
                guard.insert(name.to_string(), false);
            }
            self.persist_bool_map("skills_state", &guard);
        }
        skill.enabled = enabled;
        self.publish_event(
            EventKind::SkillUpdated,
            json!({"name": name, "enabled": enabled, "action": "toggle"}),
        );
        Ok(skill)
    }

    pub fn skill_content(
        &self,
        name: &str,
        root: Option<&str>,
    ) -> Result<(skills::SkillInfo, String), String> {
        let Some(skill) = self.skills(root).into_iter().find(|item| item.name == name) else {
            return Err(format!("skill '{name}' not found"));
        };
        let content = fs::read_to_string(&skill.path)
            .map_err(|err| format!("cannot read '{}': {err}", skill.path))?;
        Ok((skill, content))
    }

    pub fn install_skill(
        &self,
        source: &str,
        name_override: Option<&str>,
        force: bool,
    ) -> Result<skills::SkillInfo, String> {
        let (source_path, content) = skills::read_source(source)?;
        let name = match name_override
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(value) => value.to_string(),
            None => {
                let fallback = source_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("skill");
                skills::parse_skill(&content, fallback).0
            }
        };
        skills::validate_name(&name)?;
        let target_dir = self.inner.data_dir.join("skills").join(&name);
        if target_dir.exists() && !force {
            return Err(format!(
                "skill '{name}' already installed (use --force to replace)"
            ));
        }
        fs::create_dir_all(&target_dir)
            .map_err(|err| format!("cannot create skill directory: {err}"))?;
        let file = target_dir.join(skills::SKILL_FILE);
        let stored = skills::ensure_name(&content, &name);
        fs::write(&file, &stored).map_err(|err| format!("cannot write skill file: {err}"))?;
        {
            let mut guard = lock_mutex(&self.inner.skills_state);
            guard.remove(&name);
            self.persist_bool_map("skills_state", &guard);
        }
        self.publish_event(
            EventKind::SkillUpdated,
            json!({"name": name, "enabled": true, "action": "installed"}),
        );
        let description = skills::parse_skill(&content, &name).1;
        Ok(skills::SkillInfo {
            name,
            description,
            path: file.display().to_string(),
            source: "data".to_string(),
            enabled: true,
            installed: true,
        })
    }

    pub fn remove_skill(&self, name: &str) -> Result<(), String> {
        skills::validate_name(name)?;
        let target_dir = self.inner.data_dir.join("skills").join(name);
        if !target_dir.exists() {
            return Err(format!("installed skill '{name}' not found"));
        }
        fs::remove_dir_all(&target_dir)
            .map_err(|err| format!("cannot remove skill directory: {err}"))?;
        {
            let mut guard = lock_mutex(&self.inner.skills_state);
            guard.remove(name);
            self.persist_bool_map("skills_state", &guard);
        }
        self.publish_event(
            EventKind::SkillUpdated,
            json!({"name": name, "action": "removed"}),
        );
        Ok(())
    }

    /// Discovered plugins (data dir + workspace `plugins/`).
    pub fn plugins(&self, root: Option<&str>) -> Vec<plugins::PluginInfo> {
        let state = lock_mutex(&self.inner.plugins_state).clone();
        plugins::discover(&self.inner.data_dir, root, &state)
    }

    /// Aggregate token usage and estimated cost across sessions (or one session).
    pub fn usage_summary(&self, session: Option<&str>) -> Result<usage::UsageSummary, String> {
        usage::summarize(self, session)
    }

    /// Persisted prompt templates sorted by name.
    pub fn prompt_templates(&self) -> Vec<prompts::PromptTemplate> {
        prompts::load(self)
    }

    pub fn prompt_template(&self, name: &str) -> Option<prompts::PromptTemplate> {
        prompts::load(self)
            .into_iter()
            .find(|item| item.name == name.trim())
    }

    /// Create or update a prompt template. Omitted metadata (`None`) keeps the
    /// existing value on update and defaults to empty on create.
    pub fn set_prompt_template(
        &self,
        name: &str,
        title: Option<&str>,
        description: Option<&str>,
        body: &str,
        tags: Option<Vec<String>>,
    ) -> Result<prompts::PromptTemplate, String> {
        let name = name.trim();
        prompts::validate_name(name)?;
        let mut list = prompts::load(self);
        let existing = list.iter().find(|item| item.name == name).cloned();
        let title = title
            .map(|value| value.trim().to_string())
            .or_else(|| existing.as_ref().map(|item| item.title.clone()))
            .unwrap_or_default();
        let description = description
            .map(|value| value.trim().to_string())
            .or_else(|| existing.as_ref().map(|item| item.description.clone()))
            .unwrap_or_default();
        let tags = tags
            .map(|values| {
                let mut seen = Vec::new();
                for value in values {
                    let tag = value.trim().to_lowercase();
                    if !tag.is_empty() && !seen.contains(&tag) {
                        seen.push(tag);
                    }
                }
                seen
            })
            .or_else(|| existing.as_ref().map(|item| item.tags.clone()))
            .unwrap_or_default();
        let body = body.trim();
        prompts::validate_fields(name, &title, &description, body, &tags)?;
        let now = wor_model::now_ms();
        let template = prompts::PromptTemplate {
            name: name.to_string(),
            title,
            description,
            body: body.to_string(),
            tags,
            created_at_ms: existing
                .as_ref()
                .map(|item| item.created_at_ms)
                .unwrap_or(now),
            updated_at_ms: now,
        };
        list.retain(|item| item.name != name);
        list.push(template.clone());
        prompts::save(self, list);
        Ok(template)
    }

    pub fn remove_prompt_template(&self, name: &str) -> Result<(), String> {
        let name = name.trim();
        let mut list = prompts::load(self);
        let before = list.len();
        list.retain(|item| item.name != name);
        if list.len() == before {
            return Err(format!("prompt template '{name}' not found"));
        }
        prompts::save(self, list);
        Ok(())
    }

    /// Render a prompt template with `args` (placeholder expansion or append).
    pub fn render_prompt_template(
        &self,
        name: &str,
        args: &str,
    ) -> Result<prompts::PromptRender, String> {
        let name = name.trim();
        let template = self
            .prompt_template(name)
            .ok_or_else(|| format!("prompt template '{name}' not found"))?;
        let args = args.trim().to_string();
        let text = prompts::expand(&template.body, &args);
        Ok(prompts::PromptRender {
            name: template.name,
            title: template.title,
            args,
            chars: text.chars().count(),
            text,
        })
    }

    /// Search a remote plugin registry, marking already-installed plugins.
    pub fn plugin_search(
        &self,
        query: Option<&str>,
        tag: Option<&str>,
        registry: Option<&str>,
    ) -> Result<marketplace::MarketplaceSearchResult, String> {
        let installed: Vec<String> = self
            .plugins(None)
            .into_iter()
            .map(|item| item.name)
            .collect();
        marketplace::search(query, tag, registry, &installed)
    }

    /// Install a plugin listed in a remote registry (manifest URL + optional
    /// SHA-256 verification), then install its manifest locally.
    pub fn install_plugin_from_registry(
        &self,
        name: &str,
        registry: Option<&str>,
        force: bool,
    ) -> Result<marketplace::MarketplaceInstall, String> {
        let prepared = marketplace::prepare_install(name, registry)?;
        let plugin =
            self.install_plugin(&prepared.manifest.name, Some(&prepared.raw_manifest), force)?;
        Ok(marketplace::MarketplaceInstall {
            plugin,
            registry_url: prepared.registry_url,
            manifest_url: prepared.manifest_url,
            sha256_verified: prepared.sha256_verified,
        })
    }

    pub fn install_plugin(
        &self,
        source: &str,
        manifest_json: Option<&str>,
        force: bool,
    ) -> Result<plugins::PluginInfo, String> {
        let manifest = match manifest_json {
            Some(raw) => {
                let mut value: Value = serde_json::from_str(raw)
                    .map_err(|err| format!("invalid plugin manifest JSON: {err}"))?;
                if !value.is_object() {
                    return Err("plugin manifest must be a JSON object".to_string());
                }
                value["name"] = json!(source.trim());
                plugins::parse_manifest(&value.to_string())?
            }
            None => {
                let raw_path = PathBuf::from(source.trim());
                let path = if raw_path.is_absolute() {
                    raw_path
                } else {
                    std::env::current_dir()
                        .map_err(|err| format!("cannot determine working directory: {err}"))?
                        .join(raw_path)
                };
                let file = if path.is_dir() {
                    path.join(plugins::PLUGIN_FILE)
                } else {
                    path
                };
                let raw = fs::read_to_string(&file)
                    .map_err(|err| format!("cannot read '{}': {err}", file.display()))?;
                plugins::parse_manifest(&raw)?
            }
        };
        let name = manifest.name.clone();
        let target_dir = self.inner.data_dir.join("plugins").join(&name);
        if target_dir.exists() && !force {
            return Err(format!(
                "plugin '{name}' already installed (use --force to replace)"
            ));
        }
        fs::create_dir_all(&target_dir)
            .map_err(|err| format!("cannot create plugin directory: {err}"))?;
        let file = target_dir.join(plugins::PLUGIN_FILE);
        let rendered = serde_json::to_string_pretty(&manifest)
            .map_err(|err| format!("cannot encode plugin manifest: {err}"))?;
        fs::write(&file, rendered).map_err(|err| format!("cannot write plugin manifest: {err}"))?;
        {
            let mut guard = lock_mutex(&self.inner.plugins_state);
            guard.remove(&name);
            self.persist_bool_map("plugins_state", &guard);
        }
        self.publish_event(
            EventKind::PluginUpdated,
            json!({"name": name, "enabled": true, "action": "installed"}),
        );
        Ok(plugins::PluginInfo {
            name,
            version: manifest.version,
            description: manifest.description,
            path: file.display().to_string(),
            source: "data".to_string(),
            enabled: true,
            installed: true,
            commands: manifest.commands,
        })
    }

    pub fn set_plugin_enabled(
        &self,
        name: &str,
        enabled: bool,
        root: Option<&str>,
    ) -> Result<plugins::PluginInfo, String> {
        let Some(mut plugin) = self
            .plugins(root)
            .into_iter()
            .find(|item| item.name == name)
        else {
            return Err(format!("plugin '{name}' not found"));
        };
        {
            let mut guard = lock_mutex(&self.inner.plugins_state);
            if enabled {
                guard.remove(name);
            } else {
                guard.insert(name.to_string(), false);
            }
            self.persist_bool_map("plugins_state", &guard);
        }
        plugin.enabled = enabled;
        self.publish_event(
            EventKind::PluginUpdated,
            json!({"name": name, "enabled": enabled, "action": "toggle"}),
        );
        Ok(plugin)
    }

    pub fn remove_plugin(&self, name: &str) -> Result<(), String> {
        plugins::validate_plugin_name(name)?;
        let target_dir = self.inner.data_dir.join("plugins").join(name);
        if !target_dir.exists() {
            return Err(format!("installed plugin '{name}' not found"));
        }
        fs::remove_dir_all(&target_dir)
            .map_err(|err| format!("cannot remove plugin directory: {err}"))?;
        {
            let mut guard = lock_mutex(&self.inner.plugins_state);
            guard.remove(name);
            self.persist_bool_map("plugins_state", &guard);
        }
        self.publish_event(
            EventKind::PluginUpdated,
            json!({"name": name, "action": "removed"}),
        );
        Ok(())
    }

    /// Resolve an enabled plugin command alias into a WOR command line.
    pub fn resolve_plugin_command(
        &self,
        alias: &str,
        raw_args: &str,
    ) -> Result<Option<String>, String> {
        for plugin in self.plugins(None).into_iter().filter(|item| item.enabled) {
            if let Some(template) = plugin.commands.get(alias) {
                return Ok(Some(plugins::expand_template(template, raw_args)));
            }
        }
        Ok(None)
    }

    fn persist_mcp(&self, list: &[mcp::McpServerConfig]) {
        if let Ok(raw) = serde_json::to_string(list) {
            let _ = self.inner.storage.put_kv("mcp_servers", &raw);
        }
    }

    /// Persisted MCP server configs in insertion order.
    pub fn mcp_servers(&self) -> Vec<mcp::McpServerConfig> {
        lock_mutex(&self.inner.mcp_servers).clone()
    }

    pub fn mcp_server(&self, name: &str) -> Option<mcp::McpServerConfig> {
        lock_mutex(&self.inner.mcp_servers)
            .iter()
            .find(|item| item.name == name)
            .cloned()
    }

    pub fn add_mcp_server(
        &self,
        name: &str,
        url: &str,
        api_key_env: Option<&str>,
    ) -> Result<mcp::McpServerConfig, String> {
        let config = mcp::config_for(name, url, api_key_env)?;
        {
            let mut guard = lock_mutex(&self.inner.mcp_servers);
            if guard.iter().any(|item| item.name == config.name) {
                return Err(format!("MCP server '{}' already exists", config.name));
            }
            guard.push(config.clone());
            self.persist_mcp(&guard);
        }
        self.publish_event(
            EventKind::McpUpdated,
            json!({"name": config.name, "action": "added", "url": config.url}),
        );
        Ok(config)
    }

    pub fn remove_mcp_server(&self, name: &str) -> Result<(), String> {
        let removed = {
            let mut guard = lock_mutex(&self.inner.mcp_servers);
            let before = guard.len();
            guard.retain(|item| item.name != name);
            if guard.len() == before {
                return Err(format!("MCP server '{name}' not found"));
            }
            self.persist_mcp(&guard);
            true
        };
        if removed {
            lock_mutex(&self.inner.mcp_oauth_pending).remove(name);
            self.remove_mcp_oauth_account(name);
            self.publish_event(
                EventKind::McpUpdated,
                json!({"name": name, "action": "removed"}),
            );
        }
        Ok(())
    }

    pub fn set_mcp_enabled(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<mcp::McpServerConfig, String> {
        let updated = {
            let mut guard = lock_mutex(&self.inner.mcp_servers);
            let Some(item) = guard.iter_mut().find(|item| item.name == name) else {
                return Err(format!("MCP server '{name}' not found"));
            };
            item.enabled = enabled;
            let updated = item.clone();
            self.persist_mcp(&guard);
            updated
        };
        self.publish_event(
            EventKind::McpUpdated,
            json!({"name": name, "action": if enabled { "enabled" } else { "disabled" }}),
        );
        Ok(updated)
    }

    fn persist_mcp_oauth(&self, list: &[mcp::McpOAuthAccount]) {
        if let Ok(raw) = serde_json::to_string(list) {
            let _ = self.inner.storage.put_kv("mcp_oauth_accounts", &raw);
        }
    }

    fn store_mcp_oauth_account(&self, account: mcp::McpOAuthAccount) {
        let mut guard = lock_mutex(&self.inner.mcp_oauth_accounts);
        guard.retain(|item| item.server != account.server);
        guard.push(account);
        self.persist_mcp_oauth(&guard);
    }

    fn remove_mcp_oauth_account(&self, name: &str) -> bool {
        let mut guard = lock_mutex(&self.inner.mcp_oauth_accounts);
        let before = guard.len();
        guard.retain(|item| item.server != name);
        let removed = guard.len() != before;
        if removed {
            self.persist_mcp_oauth(&guard);
        }
        removed
    }

    /// Persisted OAuth accounts for MCP servers (tokens stay server-side;
    /// use `mcp_oauth_summary` for UI/CLI output).
    pub fn mcp_oauth_accounts(&self) -> Vec<mcp::McpOAuthAccount> {
        lock_mutex(&self.inner.mcp_oauth_accounts).clone()
    }

    pub fn mcp_oauth_account(&self, name: &str) -> Option<mcp::McpOAuthAccount> {
        lock_mutex(&self.inner.mcp_oauth_accounts)
            .iter()
            .find(|item| item.server == name)
            .cloned()
    }

    /// Resolve the effective OAuth bearer token, refreshing it when it is
    /// about to expire.
    fn mcp_bearer(&self, name: &str) -> Result<Option<String>, String> {
        let Some(account) = self.mcp_oauth_account(name) else {
            return Ok(None);
        };
        let now = wor_model::now_ms();
        if account
            .expires_at_ms
            .is_some_and(|expires| expires <= now + 30_000)
        {
            let refreshed = mcp::oauth_refresh(&account)?;
            let token = refreshed.access_token.clone();
            self.store_mcp_oauth_account(refreshed);
            return Ok(Some(token));
        }
        Ok(Some(account.access_token))
    }

    /// Start an MCP OAuth (PKCE + dynamic client registration) flow and store
    /// the pending verifier server-side; returns only the public flow fields.
    pub fn mcp_login_start(
        &self,
        name: &str,
        client_id: Option<&str>,
        client_secret: Option<&str>,
        scope: Option<&str>,
        redirect_uri: Option<&str>,
    ) -> Result<Value, String> {
        let config = self
            .mcp_server(name)
            .ok_or_else(|| format!("MCP server '{name}' not found"))?;
        let pending = mcp::oauth_start(&config, client_id, client_secret, scope, redirect_uri)?;
        let public = json!({
            "server": pending.server,
            "state": pending.state,
            "authorization_url": pending.authorization_url,
            "redirect_uri": pending.redirect_uri,
            "token_url": pending.token_url,
            "client_id": pending.client_id,
            "scope": pending.scope,
            "created_at_ms": pending.created_at_ms,
        });
        lock_mutex(&self.inner.mcp_oauth_pending).insert(config.name.clone(), pending);
        self.publish_event(
            EventKind::McpUpdated,
            json!({"name": config.name, "action": "oauth_started"}),
        );
        Ok(public)
    }

    /// Complete a pending OAuth flow: accepts a bare authorization code or the
    /// full redirect URL (`?code=...&state=...`), validates state, exchanges
    /// the code (PKCE) and persists the resulting account.
    pub fn mcp_login_complete(
        &self,
        name: &str,
        code_or_redirect: &str,
        state_override: Option<&str>,
    ) -> Result<Value, String> {
        let pending = lock_mutex(&self.inner.mcp_oauth_pending)
            .remove(name)
            .ok_or_else(|| {
                format!(
                    "no pending OAuth login for MCP server '{name}'; run 'mcp login {name}' first"
                )
            })?;
        let (code, redirect_state) = mcp::parse_redirect(code_or_redirect);
        let code = code.ok_or_else(|| {
            "missing authorization code (pass the code or the full redirect URL)".to_string()
        })?;
        let provided_state = state_override
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or(redirect_state);
        if let Some(state) = provided_state
            && state != pending.state
        {
            return Err(
                "OAuth state mismatch: redirect state does not match this login".to_string(),
            );
        }
        let mut account = mcp::oauth_complete(&pending, &code)?;
        account.server = name.to_string();
        let summary = mcp::oauth_summary(&account);
        self.store_mcp_oauth_account(account);
        self.publish_event(
            EventKind::McpUpdated,
            json!({"name": name, "action": "oauth_login"}),
        );
        Ok(json!({"server": name, "account": summary}))
    }

    /// Remove a stored MCP OAuth account (and any pending login).
    pub fn mcp_logout(&self, name: &str) -> Result<(), String> {
        lock_mutex(&self.inner.mcp_oauth_pending).remove(name);
        if !self.remove_mcp_oauth_account(name) {
            return Err(format!("MCP server '{name}' has no OAuth account"));
        }
        self.publish_event(
            EventKind::McpUpdated,
            json!({"name": name, "action": "oauth_logout"}),
        );
        Ok(())
    }

    pub fn mcp_tools(&self, name: &str) -> Result<Vec<mcp::McpTool>, String> {
        let config = self
            .mcp_server(name)
            .ok_or_else(|| format!("MCP server '{name}' not found"))?;
        let bearer = self.mcp_bearer(name)?;
        mcp::list_tools_with_token(&config, bearer.as_deref())
    }

    pub fn test_mcp_server(&self, name: &str) -> Result<Value, String> {
        let config = self
            .mcp_server(name)
            .ok_or_else(|| format!("MCP server '{name}' not found"))?;
        let bearer = self.mcp_bearer(name)?;
        let tools = mcp::list_tools_with_token(&config, bearer.as_deref())?;
        let account = self.mcp_oauth_account(name);
        Ok(json!({
            "server": config.name,
            "url": config.url,
            "ok": true,
            "count": tools.len(),
            "tools": tools,
            "oauth": account.as_ref().map(mcp::oauth_summary),
        }))
    }

    pub fn mcp_call_tool(&self, name: &str, tool: &str, arguments: Value) -> Result<Value, String> {
        let config = self
            .mcp_server(name)
            .ok_or_else(|| format!("MCP server '{name}' not found"))?;
        let bearer = self.mcp_bearer(name)?;
        mcp::call_tool_with_token(&config, tool, arguments, bearer.as_deref())
    }

    /// All message feedback records sorted by session and message index.
    pub fn feedback(&self) -> Vec<feedback::FeedbackRecord> {
        let mut list: Vec<feedback::FeedbackRecord> =
            lock_mutex(&self.inner.feedback).values().cloned().collect();
        list.sort_by(|a, b| {
            a.session
                .cmp(&b.session)
                .then_with(|| a.index.cmp(&b.index))
        });
        list
    }

    /// Feedback for one session sorted by message index.
    pub fn feedback_for_session(&self, session: &str) -> Vec<feedback::FeedbackRecord> {
        let mut list: Vec<feedback::FeedbackRecord> = lock_mutex(&self.inner.feedback)
            .values()
            .filter(|item| item.session == session)
            .cloned()
            .collect();
        list.sort_by_key(|item| item.index);
        list
    }

    /// Record or replace thumbs feedback for one message of a session.
    pub fn set_feedback(
        &self,
        session: &str,
        index: usize,
        value: &str,
        note: Option<String>,
    ) -> Result<feedback::FeedbackRecord, String> {
        let Some(canonical) = feedback::canonical_value(value) else {
            return Err(format!(
                "invalid feedback value '{value}': expected up or down"
            ));
        };
        let Some(context_session) = self.context().session(session) else {
            return Err(format!("session '{session}' not found"));
        };
        if index >= context_session.messages.len() {
            return Err(format!(
                "message index {index} is out of range for session '{session}' ({} messages)",
                context_session.messages.len()
            ));
        }
        let record = feedback::record(session, index, canonical, note);
        {
            let mut guard = lock_mutex(&self.inner.feedback);
            guard.insert(Self::feedback_key(session, index), record.clone());
            self.persist_feedback(&guard);
        }
        self.publish_event(
            EventKind::FeedbackRecorded,
            json!({
                "session": session,
                "index": index,
                "value": canonical,
                "note": record.note,
            }),
        );
        Ok(record)
    }

    /// Remove feedback for one message; returns true if one existed.
    pub fn clear_feedback(&self, session: &str, index: usize) -> bool {
        let mut guard = lock_mutex(&self.inner.feedback);
        let removed = guard.remove(&Self::feedback_key(session, index)).is_some();
        if removed {
            self.persist_feedback(&guard);
        }
        removed
    }

    /// Record the tool result for a claimed approval request.
    pub fn finish_approval(
        &self,
        id: &str,
        ok: bool,
        output: String,
    ) -> Option<approvals::ToolApproval> {
        let updated = {
            let mut guard = lock_mutex(&self.inner.approvals);
            let item = guard.iter_mut().find(|item| item.id == id)?;
            item.result_ok = Some(ok);
            item.result_output = Some(output);
            let updated = item.clone();
            self.persist_approvals(&guard);
            updated
        };
        Some(updated)
    }

    pub fn config_path(&self) -> PathBuf {
        self.inner.config_path.clone()
    }

    /// Update and persist one configuration value (validated). Some settings
    /// (scheduler workers, server bind address, AI settings) take effect on
    /// the next start; `routing.preferred.*` is applied immediately.
    pub fn set_config_value(&self, key: &str, value: &str) -> Result<Value, CoreError> {
        self.inner.set_config_value(key, value)
    }

    pub fn startup_warnings(&self) -> Vec<String> {
        lock_rw(&self.inner.startup_warnings).clone()
    }

    pub fn event_bus(&self) -> &EventBus {
        &self.inner.events
    }

    pub fn context(&self) -> &ContextStore {
        &self.inner.context
    }

    pub fn storage(&self) -> &Storage {
        &self.inner.storage
    }

    pub fn publish_event(&self, kind: EventKind, data: impl Into<Value>) -> Event {
        self.inner.emit(kind, data)
    }

    pub fn backends(&self) -> Vec<BackendInfo> {
        self.inner.backends_snapshot()
    }

    pub fn capabilities(&self) -> Vec<CapabilityInfo> {
        self.inner.capabilities_snapshot()
    }

    pub fn health(&self, refresh: bool) -> SystemHealth {
        self.inner.health_snapshot(refresh)
    }

    /// Submit a task for asynchronous execution.
    pub fn submit_task(
        &self,
        request: TaskRequest,
        requested_by: Option<String>,
    ) -> Result<Task, CoreError> {
        if !self.inner.is_running() {
            return Err(match self.inner.current_state() {
                STATE_STOPPING | STATE_STOPPED => CoreError::ShuttingDown,
                _ => CoreError::NotInitialized,
            });
        }
        if request.timeout_ms == Some(0) {
            return Err(CoreError::InvalidInput(
                "timeout_ms must be greater than 0".to_string(),
            ));
        }
        let available = lock_rw(&self.inner.backends).values().any(|entry| {
            entry
                .descriptor
                .capabilities
                .iter()
                .any(|c| c == &request.capability)
        });
        if !available {
            return Err(CoreError::InvalidInput(format!(
                "no backend provides capability '{}'",
                request.capability
            )));
        }
        let timeout_ms = request
            .timeout_ms
            .unwrap_or_else(|| lock_rw(&self.inner.config).scheduler.task_timeout_ms);
        let now = now_ms();
        let id = format!("task-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let task = Task {
            id: id.clone(),
            capability: request.capability,
            input: request.input,
            timeout_ms: Some(timeout_ms),
            status: TaskStatus::Queued,
            backend_id: None,
            output: None,
            error: None,
            created_at_ms: now,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by,
        };
        self.inner.storage.save_task(&task)?;
        let slot = Arc::new(tasks::TaskSlot::new(task.clone()));
        lock_mutex(&self.inner.handles).insert(id.clone(), Arc::clone(&slot));
        self.inner.emit(
            EventKind::TaskQueued,
            json!({
                "task_id": id,
                "capability": task.capability,
                "timeout_ms": timeout_ms,
            }),
        );
        self.inner.scheduler.enqueue(slot);
        Ok(task)
    }

    /// Submit a task and wait for it to reach a terminal state. The wait is
    /// bounded by the task's own timeout plus a short grace period for
    /// scheduling and bookkeeping.
    pub fn execute_task(
        &self,
        request: TaskRequest,
        requested_by: Option<String>,
    ) -> Result<Task, CoreError> {
        let timeout_ms = request
            .timeout_ms
            .unwrap_or_else(|| lock_rw(&self.inner.config).scheduler.task_timeout_ms);
        let task = self.submit_task(request, requested_by)?;
        self.wait_task(&task.id, Some(timeout_ms.saturating_add(5_000)))
    }

    /// Wait for `id` to finish. Returns the latest snapshot when the wait
    /// times out. An unknown id yields [`CoreError::TaskNotFound`].
    ///
    /// Tasks that are not live in this process fall back to persistent
    /// storage: an already finished task is returned as-is (so e.g. a fresh
    /// CLI process can inspect the outcome of an earlier task), while a task
    /// that is still in flight elsewhere cannot be waited on from here.
    pub fn wait_task(&self, id: &str, timeout_ms: Option<u64>) -> Result<Task, CoreError> {
        let Some(slot) = lock_mutex(&self.inner.handles).get(id).cloned() else {
            return match self.inner.storage.get_task(id)? {
                Some(task) if task.is_terminal() => Ok(task),
                Some(task) => Err(CoreError::InvalidInput(format!(
                    "task '{id}' is {} but is not running in this process and cannot be waited on here",
                    task.status
                ))),
                None => Err(CoreError::TaskNotFound(id.to_string())),
            };
        };
        Ok(slot.wait_terminal(timeout_ms.map(Duration::from_millis)))
    }

    /// Look up a task by id: live tasks come from memory, older tasks from
    /// persistent storage.
    pub fn get_task(&self, id: &str) -> Result<Option<Task>, CoreError> {
        if let Some(slot) = lock_mutex(&self.inner.handles).get(id).cloned() {
            return Ok(Some(slot.snapshot()));
        }
        Ok(self.inner.storage.get_task(id)?)
    }

    /// Most recently created tasks first.
    pub fn list_tasks(&self, limit: usize) -> Result<Vec<Task>, CoreError> {
        Ok(self.inner.storage.list_tasks(limit)?)
    }

    pub fn cancel_task(&self, id: &str) -> Result<Task, CoreError> {
        let Some(slot) = lock_mutex(&self.inner.handles).get(id).cloned() else {
            // Fall back to persisted tasks so the error distinguishes
            // "not found" from "not cancellable".
            return match self.inner.storage.get_task(id)? {
                Some(task) if !task.is_terminal() => Err(CoreError::TaskNotCancellable {
                    id: id.to_string(),
                    state: task.status.to_string(),
                }),
                Some(task) => Ok(task),
                None => Err(CoreError::TaskNotFound(id.to_string())),
            };
        };
        let mut guard = lock_mutex(&slot.record);
        if guard.is_terminal() {
            return Ok(guard.clone());
        }
        if guard.status != TaskStatus::Queued {
            return Err(CoreError::TaskNotCancellable {
                id: id.to_string(),
                state: guard.status.to_string(),
            });
        }
        slot.cancelled.store(true, Ordering::SeqCst);
        guard.status = TaskStatus::Cancelled;
        guard.error = Some(TaskError::new("cancelled", "cancelled by user"));
        guard.finished_at_ms = Some(now_ms());
        let updated = guard.clone();
        drop(guard);
        let _ = self.inner.storage.save_task(&updated);
        self.inner.emit(
            EventKind::TaskCancelled,
            json!({"task_id": id, "reason": "cancelled by user"}),
        );
        slot.notify();
        Ok(updated)
    }

    /// Persisted events (oldest first), limited to the newest `limit`.
    pub fn events(&self, limit: usize) -> Result<Vec<Event>, CoreError> {
        let limit = limit.min(lock_rw(&self.inner.config).storage.event_history.max(1));
        if limit == 0 {
            return Ok(Vec::new());
        }
        Ok(self.inner.storage.list_events(limit)?)
    }

    pub fn create_token(
        &self,
        name: &str,
        role: wor_model::Role,
    ) -> Result<(TokenRecord, String), CoreError> {
        let (record, secret) = {
            let mut security = lock_mutex(&self.inner.security);
            security.create_token(name, role)?
        };
        self.inner.emit(
            EventKind::TokenCreated,
            json!({"id": record.id, "name": record.name, "role": record.role}),
        );
        Ok((record, secret))
    }

    pub fn list_tokens(&self) -> Vec<TokenRecord> {
        lock_mutex(&self.inner.security).list()
    }

    pub fn revoke_token(&self, id: &str) -> Result<Option<TokenRecord>, CoreError> {
        let removed = lock_mutex(&self.inner.security).revoke(id)?;
        if let Some(record) = &removed {
            self.inner.emit(
                EventKind::TokenRevoked,
                json!({"id": record.id, "name": record.name}),
            );
        }
        Ok(removed)
    }

    /// Resolve a bearer token (or the configured anonymous role) into a
    /// principal.
    pub fn authenticate(&self, token: Option<&str>) -> Result<Principal, CoreError> {
        let anonymous_role = {
            let config = lock_rw(&self.inner.config);
            wor_config::parse_optional_role(&config.security.anonymous_role)
                .map_err(CoreError::InvalidInput)?
        };
        let security = lock_mutex(&self.inner.security);
        security
            .resolve(token, anonymous_role)
            .map_err(|err| match err {
                SecurityError::InvalidToken | SecurityError::Unauthenticated => {
                    CoreError::PermissionDenied(err.to_string())
                }
                other => CoreError::Security(other),
            })
    }

    /// Clear one session or (with `None`) all sessions. Returns the number
    /// of removed sessions.
    pub fn clear_memory(&self, session: Option<&str>) -> Result<usize, CoreError> {
        let removed = match session {
            Some(id) => usize::from(self.inner.context.clear_session(id)?),
            None => {
                let count = self.inner.context.session_count();
                self.inner.context.clear_all()?;
                count
            }
        };
        self.inner.emit(
            EventKind::MemoryUpdated,
            json!({"action": "clear", "session": session, "removed_sessions": removed}),
        );
        Ok(removed)
    }

    pub fn status_value(&self, principal: &Principal) -> Value {
        self.inner.status_value(principal)
    }

    /// Execute one command line on this core with an explicit principal.
    pub fn execute_line(&self, ctx: &CommandContext, input: &str) -> wor_model::CommandResponse {
        wor_command::execute_line(self, ctx, input)
    }

    /// Execute process-style arguments on this core.
    pub fn execute_argv(
        &self,
        ctx: &CommandContext,
        argv: &[String],
    ) -> wor_model::CommandResponse {
        wor_command::execute_argv(self, ctx, argv)
    }

    pub fn command_specs(&self) -> Vec<CommandSpec> {
        <Self as CommandRunner>::command_specs(self)
    }

    /// Number of tasks currently waiting in the scheduler queue.
    pub fn queued_task_count(&self) -> usize {
        lock_mutex(&self.inner.scheduler.queue).len()
    }

    /// Number of registered backends.
    pub fn backend_count(&self) -> usize {
        lock_rw(&self.inner.backends).len()
    }
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("data_dir", &self.inner.data_dir)
            .field("initialized", &self.is_initialized())
            .finish()
    }
}

/// Construct a `SystemApi` trait object for the core.
pub fn system_api(core: &Core) -> Arc<dyn SystemApi> {
    Arc::new(core.clone())
}
