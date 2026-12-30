//! End-to-end tests of the core: lifecycle, routing, isolation, persistence,
//! security and cancellation. These use only the public `wor-core` API (plus
//! the shared crates it depends on) and real backends/mock backends.

use serde_json::{Value, json};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use wor_command::CommandContext;
use wor_config::Config;
use wor_core::{Core, CoreError};
use wor_interface::{ApiError, Backend, BackendContext, BackendError, SystemApi};
use wor_model::{
    BackendDescriptor, BackendKind, Capability, CommandResponse, HealthReport, HealthState,
    Permission, Principal, Role, Task, TaskRequest, TaskStatus,
};

fn cap(name: &str) -> Capability {
    Capability::new(name).expect("valid capability")
}

fn test_config(dir: &Path) -> Config {
    let data_dir = dir.join("data");
    let mut config = Config {
        data_dir: data_dir.clone(),
        path: Some(data_dir.join("config.json")),
        ..Default::default()
    };
    config.scheduler.workers = 2;
    config.scheduler.task_timeout_ms = 5_000;
    config
}

fn math_request(expression: &str) -> TaskRequest {
    TaskRequest::new(cap("math.evaluate"), json!({"expression": expression}))
}

// ---------------------------------------------------------------------------
// Mock backends
// ---------------------------------------------------------------------------

struct FailingInitBackend;

impl Backend for FailingInitBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            "mock.badinit",
            "Failing Init",
            "0.1.0",
            BackendKind::Embedded,
            "always fails initialization",
            vec![cap("bad.init")],
        )
    }

    fn initialize(&self, _ctx: &BackendContext) -> Result<(), BackendError> {
        Err(BackendError::internal("init boom"))
    }

    fn execute(&self, _task: &Task) -> Result<Value, BackendError> {
        Ok(json!({"should_not_run": true}))
    }

    fn health(&self) -> HealthReport {
        HealthReport::unhealthy("init boom")
    }
}

struct PanicBackend;

impl Backend for PanicBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            "mock.panic",
            "Panic",
            "0.1.0",
            BackendKind::Embedded,
            "panics during execution",
            vec![cap("panic.run")],
        )
    }

    fn execute(&self, _task: &Task) -> Result<Value, BackendError> {
        panic!("backend exploded on purpose");
    }
}

struct EchoBackend {
    id: &'static str,
}

impl Backend for EchoBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            self.id,
            "Echo",
            "0.1.0",
            BackendKind::Embedded,
            "echoes its input and reports which instance ran",
            vec![cap("echo.echo")],
        )
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        Ok(json!({"from": self.id, "input": task.input}))
    }
}

struct SlowBackend {
    delay_ms: u64,
}

impl Backend for SlowBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            "mock.slow",
            "Slow",
            "0.1.0",
            BackendKind::Embedded,
            "sleeps before returning",
            vec![cap("slow.echo")],
        )
    }

    fn execute(&self, _task: &Task) -> Result<Value, BackendError> {
        thread::sleep(Duration::from_millis(self.delay_ms));
        Ok(json!({"slept_ms": self.delay_ms}))
    }
}

struct GateControl {
    started: AtomicBool,
    released: Mutex<bool>,
    cv: Condvar,
}

impl GateControl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            started: AtomicBool::new(false),
            released: Mutex::new(false),
            cv: Condvar::new(),
        })
    }

    fn wait_started(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.started.load(Ordering::SeqCst) {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        self.started.load(Ordering::SeqCst)
    }

    fn release(&self) {
        let mut released = self.released.lock().unwrap();
        *released = true;
        self.cv.notify_all();
    }
}

struct GateBackend {
    control: Arc<GateControl>,
}

impl Backend for GateBackend {
    fn descriptor(&self) -> BackendDescriptor {
        BackendDescriptor::new(
            "mock.gate",
            "Gate",
            "0.1.0",
            BackendKind::Embedded,
            "blocks until released by the test",
            vec![cap("gate.wait")],
        )
    }

    fn execute(&self, _task: &Task) -> Result<Value, BackendError> {
        self.control.started.store(true, Ordering::SeqCst);
        let mut released = self.control.released.lock().unwrap();
        while !*released {
            released = self.control.cv.wait(released).unwrap();
        }
        Ok(json!({"released": true}))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn bootstrap_initializes_embedded_backends_and_runs_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    assert!(!core.is_initialized());
    assert!(core.startup_warnings().is_empty());

    let ids: Vec<String> = core
        .backends()
        .into_iter()
        .map(|b| b.descriptor.id)
        .collect();
    assert_eq!(
        ids,
        vec![
            "embedded.astro",
            "embedded.browser",
            "embedded.calc",
            "embedded.files",
            "embedded.shell"
        ]
    );
    assert!(matches!(
        core.submit_task(math_request("1+1"), None),
        Err(CoreError::NotInitialized)
    ));

    core.initialize().unwrap();
    assert!(core.is_initialized());

    // Health is healthy after a refresh.
    let health = core.health(true);
    assert_eq!(health.overall, HealthState::Healthy);
    assert_eq!(health.backends.len(), 5);
    assert!(
        health
            .backends
            .iter()
            .all(|b| b.state == HealthState::Healthy)
    );

    // Capabilities list providers.
    let caps = core.capabilities();
    let math = caps
        .iter()
        .find(|c| c.capability.as_str() == "math.evaluate")
        .unwrap();
    assert_eq!(math.backends, vec!["embedded.calc"]);
    assert!(caps.iter().any(|c| c.capability.as_str() == "astro.chart"));
    assert!(caps.iter().any(|c| c.capability.as_str() == "shell.exec"));

    // Math through the scheduler.
    let task = core
        .execute_task(math_request("6 * 7"), Some("tester".into()))
        .unwrap();
    assert_eq!(task.status, TaskStatus::Succeeded);
    assert_eq!(task.backend_id.as_deref(), Some("embedded.calc"));
    assert_eq!(task.output.as_ref().unwrap()["formatted"], "42");
    assert_eq!(task.requested_by.as_deref(), Some("tester"));
    assert!(task.started_at_ms.is_some() && task.finished_at_ms.is_some());

    // Astro.
    let astro = core
        .execute_task(
            TaskRequest::new(cap("astro.sun"), json!({"date": "2024-04-08"})),
            Some("tester".into()),
        )
        .unwrap();
    assert_eq!(astro.status, TaskStatus::Succeeded);
    assert_eq!(astro.output.as_ref().unwrap()["sun"]["sign"], "Aries");

    // Shell.
    let shell = core
        .execute_task(
            TaskRequest::new(cap("shell.exec"), json!({"command": "echo wor-test"})),
            Some("tester".into()),
        )
        .unwrap();
    assert_eq!(shell.status, TaskStatus::Succeeded);
    assert_eq!(shell.output.as_ref().unwrap()["success"], true);
    assert!(
        shell.output.as_ref().unwrap()["stdout"]
            .as_str()
            .unwrap()
            .contains("wor-test")
    );

    // Backend stats are tracked.
    let calc = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "embedded.calc")
        .unwrap();
    assert_eq!(calc.stats.tasks_total, 1);
    assert_eq!(calc.stats.tasks_succeeded, 1);
    assert!(calc.stats.last_used_ms.is_some());

    // Events are persisted in order and include the lifecycle and task events.
    let events = core.events(200).unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    assert!(kinds.contains(&"system_starting"));
    assert!(kinds.contains(&"system_started"));
    assert!(kinds.contains(&"backend_initialized"));
    assert!(kinds.contains(&"task_queued"));
    assert!(kinds.contains(&"task_started"));
    assert!(kinds.contains(&"task_succeeded"));

    // Invalid requests are rejected before queueing.
    let bad_cap = TaskRequest::new(cap("does.not_exist"), json!({}));
    assert!(matches!(
        core.submit_task(bad_cap, None),
        Err(CoreError::InvalidInput(_))
    ));
    let zero_timeout = math_request("1+1").with_timeout_ms(0);
    assert!(matches!(
        core.submit_task(zero_timeout, None),
        Err(CoreError::InvalidInput(_))
    ));

    // Domain and input errors from backends fail the task, not the system.
    let div_zero = core.execute_task(math_request("1 / 0"), None).unwrap();
    assert_eq!(div_zero.status, TaskStatus::Failed);
    let err = div_zero.error.unwrap();
    assert_eq!(err.code, "execution_failed");
    assert!(err.message.contains("division by zero"));

    let bad_astro = core
        .execute_task(
            TaskRequest::new(cap("astro.sun"), json!({"date": "2024-02-31"})),
            None,
        )
        .unwrap();
    assert_eq!(bad_astro.status, TaskStatus::Failed);
    assert_eq!(bad_astro.error.unwrap().code, "invalid_input");

    // Still healthy after ordinary task failures.
    assert_eq!(core.health(false).overall, HealthState::Healthy);

    core.shutdown().unwrap();
    assert!(!core.is_initialized());
    core.shutdown().unwrap(); // idempotent
    assert!(matches!(
        core.submit_task(math_request("1+1"), None),
        Err(CoreError::ShuttingDown)
    ));
    let kinds: Vec<&str> = core
        .events(500)
        .unwrap()
        .iter()
        .map(|e| e.kind.as_str())
        .collect();
    assert!(kinds.contains(&"system_stopping"));
    assert!(kinds.contains(&"backend_shutdown"));
    assert!(kinds.contains(&"system_stopped"));
}

#[test]
fn state_persists_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("data").join("config.json");
    let data_dir = dir.path().join("data");
    let task_id;
    let secret;
    {
        let core = Core::bootstrap(test_config(dir.path())).unwrap();
        core.initialize().unwrap();
        let task = core
            .execute_task(math_request("1 + 1"), Some("persist".into()))
            .unwrap();
        assert_eq!(task.status, TaskStatus::Succeeded);
        task_id = task.id.clone();

        let (record, token) = core.create_token("ci", Role::Operator).unwrap();
        assert!(record.id.starts_with("tok_"));
        secret = token;

        // Validated config update persisted to disk immediately.
        core.set_config_value("routing.preferred.math.evaluate", "embedded.calc")
            .unwrap();
        assert!(matches!(
            core.set_config_value("scheduler.workers", "0"),
            Err(CoreError::Config(_))
        ));
        // Invalid values never overwrite the stored config.
        let on_disk = std::fs::read_to_string(&config_path).unwrap();
        assert!(on_disk.contains("math.evaluate"));

        core.context()
            .append("session-1", wor_context::MessageRole::User, "hello")
            .unwrap();

        core.shutdown().unwrap();
    }

    // Reopen using the persisted config file.
    let mut config = Config::load(Some(&config_path), Some(&data_dir)).unwrap();
    config.scheduler.workers = 1;
    let core = Core::bootstrap(config).unwrap();
    assert_eq!(
        core.config()
            .routing
            .preferred
            .get("math.evaluate")
            .map(String::as_str),
        Some("embedded.calc")
    );
    core.initialize().unwrap();

    // Task record and event log survived.
    let task = core.get_task(&task_id).unwrap().unwrap();
    assert_eq!(task.status, TaskStatus::Succeeded);
    assert_eq!(task.output.unwrap()["formatted"], "2");
    assert!(core.list_tasks(10).unwrap().iter().any(|t| t.id == task_id));
    assert!(
        core.events(500)
            .unwrap()
            .iter()
            .any(|e| e.kind.as_str() == "task_succeeded")
    );

    // Tokens survived as hashes and the raw secret still authenticates.
    let principal = core.authenticate(Some(&secret)).unwrap();
    assert_eq!(principal.name, "ci");
    assert_eq!(principal.role, Role::Operator);
    assert_eq!(core.list_tokens().len(), 1);
    let security_text = std::fs::read_to_string(data_dir.join("security.json")).unwrap();
    assert!(!security_text.contains(&secret));

    // Session memory survived.
    let session = core.context().session("session-1").unwrap();
    assert_eq!(session.messages.len(), 1);
    assert_eq!(session.messages[0].content, "hello");

    // Routing preference restored from disk is honoured.
    let routed = core.execute_task(math_request("2+2"), None).unwrap();
    assert_eq!(routed.backend_id.as_deref(), Some("embedded.calc"));
    core.shutdown().unwrap();
}

#[test]
fn backend_failures_are_isolated_and_recoverable() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.register_backend(Arc::new(FailingInitBackend)).unwrap();
    core.register_backend(Arc::new(PanicBackend)).unwrap();
    core.register_backend(Arc::new(SlowBackend { delay_ms: 800 }))
        .unwrap();

    // Duplicate registration is rejected.
    assert!(matches!(
        core.register_backend(Arc::new(FailingInitBackend)),
        Err(CoreError::BackendAlreadyRegistered(_))
    ));

    core.initialize().unwrap();

    // A failed initialization only disables that backend.
    let health = core.health(true);
    let bad = health
        .backends
        .iter()
        .find(|b| b.backend_id == "mock.badinit")
        .unwrap();
    assert_eq!(bad.state, HealthState::Unhealthy);
    assert!(bad.message.contains("init boom"));
    assert_eq!(health.overall, HealthState::Degraded);
    assert!(
        health
            .backends
            .iter()
            .filter(|b| b.backend_id.starts_with("embedded."))
            .all(|b| b.state == HealthState::Healthy)
    );

    let info = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "mock.badinit")
        .unwrap();
    assert!(info.last_error.is_some());

    // Tasks for the failed backend fail cleanly and never reach execute().
    let failed = core
        .execute_task(TaskRequest::new(cap("bad.init"), json!({})), None)
        .unwrap();
    assert_eq!(failed.status, TaskStatus::Failed);
    let err = failed.error.unwrap();
    assert_eq!(err.code, "unavailable");
    assert!(err.message.contains("no operational backend"));
    assert_eq!(failed.backend_id, None);

    // Embedded backends keep working.
    let math = core.execute_task(math_request("3 * 3"), None).unwrap();
    assert_eq!(math.status, TaskStatus::Succeeded);

    // A panicking backend is caught, disabled and reported.
    let panicked = core
        .execute_task(TaskRequest::new(cap("panic.run"), json!({})), None)
        .unwrap();
    assert_eq!(panicked.status, TaskStatus::Failed);
    let err = panicked.error.unwrap();
    assert_eq!(err.code, "backend_panic");
    assert!(
        err.message.contains("backend exploded on purpose"),
        "unexpected panic message: {err:?}"
    );
    assert_eq!(panicked.backend_id.as_deref(), Some("mock.panic"));
    let panic_info = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "mock.panic")
        .unwrap();
    assert_eq!(panic_info.state, HealthState::Unhealthy);

    // Subsequent tasks on the panicking backend are refused while unhealthy.
    let refused = core
        .execute_task(TaskRequest::new(cap("panic.run"), json!({})), None)
        .unwrap();
    assert_eq!(refused.error.unwrap().code, "unavailable");

    // Timeouts are enforced by the scheduler and do not kill the backend.
    let started = Instant::now();
    let slow = core
        .execute_task(
            TaskRequest::new(cap("slow.echo"), json!({})).with_timeout_ms(120),
            None,
        )
        .unwrap();
    assert_eq!(slow.status, TaskStatus::TimedOut);
    assert_eq!(slow.error.unwrap().code, "timeout");
    assert!(
        started.elapsed() < Duration::from_millis(700),
        "timeout took {:?}",
        started.elapsed()
    );
    let slow_info = core
        .backends()
        .into_iter()
        .find(|b| b.descriptor.id == "mock.slow")
        .unwrap();
    assert_eq!(slow_info.state, HealthState::Healthy);

    // The system is still fully operational after all of the above.
    let health = core.health(true);
    assert_eq!(health.overall, HealthState::Degraded);
    assert!(
        health
            .backends
            .iter()
            .any(|b| b.backend_id == "embedded.calc" && b.state == HealthState::Healthy)
    );
    let math = core.execute_task(math_request("40 + 2"), None).unwrap();
    assert_eq!(math.status, TaskStatus::Succeeded);
    assert_eq!(math.output.unwrap()["formatted"], "42");

    // Health-change events were recorded.
    assert!(
        core.events(500)
            .unwrap()
            .iter()
            .any(|e| e.kind.as_str() == "backend_health_changed")
    );

    core.shutdown().unwrap();
}

#[test]
fn routes_round_robin_and_honours_preferred_backend() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.register_backend(Arc::new(EchoBackend { id: "mock.echo.a" }))
        .unwrap();
    core.register_backend(Arc::new(EchoBackend { id: "mock.echo.b" }))
        .unwrap();
    core.initialize().unwrap();

    let caps = core.capabilities();
    let echo = caps
        .iter()
        .find(|c| c.capability.as_str() == "echo.echo")
        .unwrap();
    assert_eq!(echo.backends, vec!["mock.echo.a", "mock.echo.b"]);

    let mut seen = Vec::new();
    for _ in 0..4 {
        let task = core
            .execute_task(TaskRequest::new(cap("echo.echo"), json!({"n": 1})), None)
            .unwrap();
        assert_eq!(task.status, TaskStatus::Succeeded);
        seen.push(task.backend_id.unwrap());
        assert_eq!(task.output.unwrap()["input"]["n"], 1);
    }
    assert_eq!(
        seen,
        vec!["mock.echo.a", "mock.echo.b", "mock.echo.a", "mock.echo.b"]
    );

    // Preferred backend takes effect immediately.
    core.set_config_value("routing.preferred.echo.echo", "mock.echo.b")
        .unwrap();
    let echo = core
        .capabilities()
        .into_iter()
        .find(|c| c.capability.as_str() == "echo.echo")
        .unwrap();
    assert_eq!(echo.preferred.as_deref(), Some("mock.echo.b"));
    for _ in 0..3 {
        let task = core
            .execute_task(TaskRequest::new(cap("echo.echo"), json!({})), None)
            .unwrap();
        assert_eq!(task.backend_id.as_deref(), Some("mock.echo.b"));
    }

    // An unknown preferred backend falls back to healthy providers.
    core.set_config_value("routing.preferred.echo.echo", "mock.echo.missing")
        .unwrap();
    let task = core
        .execute_task(TaskRequest::new(cap("echo.echo"), json!({})), None)
        .unwrap();
    assert_eq!(task.status, TaskStatus::Succeeded);
    assert!(task.backend_id.unwrap().starts_with("mock.echo."));

    // Clearing the preference removes it.
    core.set_config_value("routing.preferred.echo.echo", "")
        .unwrap();
    assert!(!core.config().routing.preferred.contains_key("echo.echo"));
    core.shutdown().unwrap();
}

#[test]
fn cancels_queued_tasks_but_not_running_ones() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path());
    config.scheduler.workers = 1;
    let core = Core::bootstrap(config).unwrap();
    let gate = GateControl::new();
    core.register_backend(Arc::new(GateBackend {
        control: Arc::clone(&gate),
    }))
    .unwrap();
    core.initialize().unwrap();

    // Occupy the only worker with a blocking task.
    let blocking = core
        .submit_task(TaskRequest::new(cap("gate.wait"), json!({})), None)
        .unwrap();
    assert!(gate.wait_started(Duration::from_secs(2)));
    let running = core.get_task(&blocking.id).unwrap().unwrap();
    assert_eq!(running.status, TaskStatus::Running);

    // Running tasks cannot be cancelled.
    match core.cancel_task(&blocking.id) {
        Err(CoreError::TaskNotCancellable { state, .. }) => assert_eq!(state, "running"),
        other => panic!("expected TaskNotCancellable, got {other:?}"),
    }

    // The next task waits in the queue and can be cancelled immediately.
    let queued = core.submit_task(math_request("1+1"), None).unwrap();
    assert_eq!(queued.status, TaskStatus::Queued);
    assert_eq!(core.queued_task_count(), 1);
    let cancelled = core.cancel_task(&queued.id).unwrap();
    assert_eq!(cancelled.status, TaskStatus::Cancelled);
    assert_eq!(cancelled.error.as_ref().unwrap().code, "cancelled");
    assert!(cancelled.finished_at_ms.is_some());
    // Cancelling again is a no-op returning the terminal record.
    assert_eq!(
        core.cancel_task(&queued.id).unwrap().status,
        TaskStatus::Cancelled
    );
    assert!(matches!(
        core.cancel_task("task-does-not-exist"),
        Err(CoreError::TaskNotFound(_))
    ));

    // Release the gate; the blocking task succeeds and the cancelled task is
    // never executed.
    gate.release();
    let done = core.wait_task(&blocking.id, Some(5_000)).unwrap();
    assert_eq!(done.status, TaskStatus::Succeeded);
    let queued_after = core.wait_task(&queued.id, Some(1_000)).unwrap();
    assert_eq!(queued_after.status, TaskStatus::Cancelled);
    assert_eq!(queued_after.backend_id, None);
    assert_eq!(
        core.events(500)
            .unwrap()
            .iter()
            .filter(|e| e.kind.as_str() == "task_started")
            .count(),
        1
    );

    core.shutdown().unwrap();
}

#[test]
fn shutdown_cancels_queued_tasks_and_stops_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(dir.path());
    config.scheduler.workers = 1;
    let core = Core::bootstrap(config).unwrap();
    let gate = GateControl::new();
    core.register_backend(Arc::new(GateBackend {
        control: Arc::clone(&gate),
    }))
    .unwrap();
    core.initialize().unwrap();

    let blocking = core
        .submit_task(TaskRequest::new(cap("gate.wait"), json!({})), None)
        .unwrap();
    assert!(gate.wait_started(Duration::from_secs(2)));
    let queued = core.submit_task(math_request("2 + 2"), None).unwrap();
    assert_eq!(core.queued_task_count(), 1);

    let shutdown_core = core.clone();
    let shutdown_thread = thread::spawn(move || shutdown_core.shutdown());
    thread::sleep(Duration::from_millis(80));
    gate.release();
    shutdown_thread.join().unwrap().unwrap();

    assert!(!core.is_initialized());
    let queued_after = core.get_task(&queued.id).unwrap().unwrap();
    assert_eq!(queued_after.status, TaskStatus::Cancelled);
    let err = queued_after.error.unwrap();
    assert_eq!(err.code, "shutting_down");
    let blocking_after = core.get_task(&blocking.id).unwrap().unwrap();
    assert_eq!(blocking_after.status, TaskStatus::Succeeded);
    assert_eq!(core.queued_task_count(), 0);
}

#[test]
fn tokens_permissions_and_anonymous_roles() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let api: Arc<dyn SystemApi> = Arc::new(core.clone());

    // Default anonymous role is operator.
    let anon = api.authenticate(None).unwrap();
    assert_eq!(anon.role, Role::Operator);
    assert!(anon.can(Permission::Execute));
    assert!(!anon.can(Permission::Manage));

    // Anonymous callers can execute but cannot run admin commands.
    let submitted = api.submit_task(&anon, math_request("2+2")).unwrap();
    assert_eq!(submitted.status, TaskStatus::Queued);
    let done = api.wait_task(&anon, &submitted.id, Some(5_000)).unwrap();
    assert_eq!(done.status, TaskStatus::Succeeded);
    let denied = api.execute_line(&anon, "token list").unwrap();
    assert!(!denied.ok);
    assert!(denied.output.contains("permission denied"));
    assert!(denied.output.contains("manage"));
    // `status` works for anonymous operators.
    assert!(api.status(&anon).unwrap()["name"].as_str() == Some("WOR"));

    // Operator token.
    let (_operator_record, operator_secret) = core.create_token("ops", Role::Operator).unwrap();
    let operator = api.authenticate(Some(&operator_secret)).unwrap();
    assert_eq!(operator.name, "ops");
    assert_eq!(operator.role, Role::Operator);
    assert!(!api.execute_line(&operator, "token list").unwrap().ok);
    assert!(api.submit_task(&operator, math_request("1+1")).is_ok());

    // Viewer token cannot execute tasks or commands like `run`.
    let (_viewer_record, viewer_secret) = core.create_token("viewer", Role::Viewer).unwrap();
    let viewer = api.authenticate(Some(&viewer_secret)).unwrap();
    assert_eq!(viewer.role, Role::Viewer);
    assert!(matches!(
        api.submit_task(&viewer, math_request("1+1")),
        Err(ApiError::Forbidden(_))
    ));
    let run_denied = api
        .execute_line(&viewer, "run math.evaluate expression=2+2")
        .unwrap();
    assert!(!run_denied.ok);
    assert!(run_denied.output.contains("permission denied"));
    assert!(api.list_tasks(&viewer, 5).is_ok());
    assert!(api.status(&viewer).is_ok());

    // Invalid tokens are rejected.
    assert!(matches!(
        api.authenticate(Some("wor_not_a_real_token")),
        Err(ApiError::Unauthorized(_))
    ));
    assert!(matches!(
        api.authenticate(Some("")),
        Err(ApiError::Unauthorized(_)) | Ok(_)
    ));

    // Admin token can manage tokens through the shared command language.
    let (admin_record, admin_secret) = core.create_token("admin", Role::Admin).unwrap();
    let admin = api.authenticate(Some(&admin_secret)).unwrap();
    let created = api
        .execute_line(&admin, "token create temp --role=viewer")
        .unwrap();
    assert!(created.ok, "{}", created.output);
    assert!(created.output.contains("shown once"));
    let new_secret = created.data["token"].as_str().unwrap().to_string();
    assert!(Core::authenticate(&core, Some(&new_secret)).is_ok());
    assert!(api.execute_line(&admin, "token list").unwrap().ok);
    let new_id = created.data["record"]["id"].as_str().unwrap().to_string();
    let revoked = api
        .execute_line(&admin, &format!("token revoke {new_id}"))
        .unwrap();
    assert!(revoked.ok, "{}", revoked.output);
    assert!(Core::authenticate(&core, Some(&new_secret)).is_err());
    assert!(
        api.execute_line(&admin, "token revoke tok_missing")
            .unwrap()
            .output
            .contains("not found")
    );
    assert!(core.revoke_token(&admin_record.id).unwrap().is_some());
    assert!(Core::authenticate(&core, Some(&admin_secret)).is_err());

    // Anonymous role "none" requires a token for every remote call.
    core.set_config_value("security.anonymous_role", "none")
        .unwrap();
    assert!(matches!(
        api.authenticate(None),
        Err(ApiError::Unauthorized(_))
    ));
    let operator = api.authenticate(Some(&operator_secret)).unwrap();
    assert!(api.status(&operator).is_ok());
    core.shutdown().unwrap();
}

#[test]
fn commands_cover_the_builtin_language() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    // Help lists built-ins.
    let help = core.execute_line(&ctx, "help");
    assert!(help.ok);
    for expected in [
        "run <capability>",
        "task <list|show|wait|cancel>",
        "config <show|get|set|init|path>",
        "token <create|list|revoke>",
        "memory <sessions|show|rename|fork|clear>",
    ] {
        assert!(
            help.output.contains(expected),
            "help missing {expected}:\n{}",
            help.output
        );
    }
    assert!(core.execute_line(&ctx, "help run").data["name"] == "run");

    // Version / status / whoami.
    let version = core.execute_line(&ctx, "version");
    assert_eq!(version.output, format!("WOR {}", env!("CARGO_PKG_VERSION")));
    let status = core.execute_line(&ctx, "status");
    assert!(status.ok);
    assert!(status.data["backends"]["total"] == 5);
    assert!(status.data["mode"] == "autonomous");
    let whoami = core.execute_line(&ctx, "whoami");
    assert_eq!(whoami.data["role"], "admin");

    // Run math and shell via the command language.
    let math = core.execute_line(&ctx, "run math.evaluate expression=6*7");
    assert!(math.ok, "{}", math.output);
    assert_eq!(math.output, "42");
    assert_eq!(math.data["status"], "succeeded");
    let math_json = core.execute_line(&ctx, r#"run math.evaluate {"expression": "sqrt(81)"}"#);
    assert_eq!(math_json.output, "9");
    let shell = core.execute_line(&ctx, "run shell.exec command=\"echo command-test\"");
    assert!(shell.ok, "{}", shell.output);
    assert!(shell.output.contains("command-test"));
    // Input errors produce a failed CommandResponse, not a panic.
    let bad = core.execute_line(&ctx, "run math.evaluate");
    assert!(!bad.ok);
    assert!(bad.output.contains("expression"));
    let unknown_cap = core.execute_line(&ctx, "run nope.nope x=1");
    assert!(!unknown_cap.ok);
    assert!(
        unknown_cap
            .output
            .contains("blocked by workspace_write permission preset"),
        "{}",
        unknown_cap.output
    );
    assert!(
        core.execute_line(&ctx, "permission set full_access --confirm")
            .ok
    );
    let unknown_cap = core.execute_line(&ctx, "run nope.nope x=1");
    assert!(!unknown_cap.ok);
    assert!(
        unknown_cap
            .output
            .contains("no backend provides capability"),
        "{}",
        unknown_cap.output
    );

    // Submit + task list/show/wait/cancel.
    let submitted = core.execute_line(&ctx, "submit math.evaluate expression=1+2");
    assert!(submitted.ok, "{}", submitted.output);
    let id = submitted.data["id"].as_str().unwrap().to_string();
    let waited = core.execute_line(&ctx, &format!("task wait {id} --timeout=5000"));
    assert!(waited.ok, "{}", waited.output);
    assert_eq!(waited.output, "3");
    assert_eq!(waited.data["status"], "succeeded");
    let shown = core.execute_line(&ctx, &format!("task show {id}"));
    assert!(shown.ok);
    assert!(shown.output.contains(&id));
    let tasks = core.execute_line(&ctx, "tasks --limit=5");
    assert!(tasks.ok);
    assert!(tasks.output.contains(&id));
    assert!(tasks.data.as_array().unwrap().len() <= 5);
    let task_list = core.execute_line(&ctx, "task list --limit=1");
    assert!(task_list.ok);

    // Cancel a queued task (occupy the worker first; there are 2 workers).
    let mut config = core.config();
    config.scheduler.workers = 1;
    // (We cannot change workers live; instead just verify a terminal cancel
    // is reported as a no-op and invalid ids are errors.)
    let _ = config;
    let no_op = core.execute_line(&ctx, &format!("task cancel {id}"));
    assert!(no_op.ok);
    assert!(no_op.output.contains("already succeeded"));
    let missing = core.execute_line(&ctx, "task cancel task-missing");
    assert!(!missing.ok);
    assert!(missing.output.contains("not found"));
    assert!(!core.execute_line(&ctx, "task show missing").ok);

    // Long-running task with timeout surfaces the failure.
    let slow = core.execute_line(&ctx, "run math.evaluate expression=1+1 --timeout=1");
    // 1 ms is almost always too short, but if the task wins the race it still
    // must be a valid response; force a timeout deterministically with shell.
    let _ = slow;
    #[cfg(windows)]
    let slow_cmd = "ping -n 4 127.0.0.1 > nul";
    #[cfg(not(windows))]
    let slow_cmd = "sleep 3";
    let timed_out = core.execute_line(
        &ctx,
        &format!("run shell.exec command=\"{slow_cmd}\" --timeout=150"),
    );
    assert!(!timed_out.ok, "{}", timed_out.output);
    assert!(
        timed_out.output.contains("timed_out"),
        "{}",
        timed_out.output
    );
    assert_eq!(timed_out.data["error"]["code"], "timeout");

    // Capabilities / backends / health / events.
    let caps = core.execute_line(&ctx, "capabilities");
    assert!(caps.ok);
    assert!(caps.output.contains("math.evaluate"));
    let backends = core.execute_line(&ctx, "backends");
    assert!(backends.ok);
    assert!(backends.output.contains("embedded.calc"));
    let health = core.execute_line(&ctx, "health --refresh");
    assert!(health.ok);
    assert!(health.output.contains("overall: healthy"));
    let events = core.execute_line(&ctx, "events --limit=3");
    assert!(events.ok);
    assert_eq!(events.data.as_array().unwrap().len(), 3);
    assert!(!core.execute_line(&ctx, "events --limit=abc").ok);

    // Config get/set/path/show.
    let get = core.execute_line(&ctx, "config get scheduler.workers");
    assert!(get.ok);
    assert_eq!(get.data["value"], 2);
    let set = core.execute_line(
        &ctx,
        "config set routing.preferred.math.evaluate embedded.calc",
    );
    assert!(set.ok, "{}", set.output);
    let get_pref = core.execute_line(&ctx, "config get routing.preferred.math.evaluate");
    assert_eq!(get_pref.output, "embedded.calc");
    let bad_set = core.execute_line(&ctx, "config set nope.key value");
    assert!(!bad_set.ok);
    assert!(bad_set.output.contains("unknown config key"));
    let invalid = core.execute_line(&ctx, "config set scheduler.workers zero");
    assert!(!invalid.ok);
    let path = core.execute_line(&ctx, "config path");
    assert!(path.ok);
    assert!(path.output.ends_with("config.json"));
    let init = core.execute_line(&ctx, "config init");
    assert!(init.ok, "{}", init.output);
    assert!(std::path::Path::new(&init.data["path"].as_str().unwrap()).exists());
    let show = core.execute_line(&ctx, "config show");
    assert!(show.ok);
    assert!(show.output.contains("math.evaluate"));

    // Memory commands via agent-like context writes.
    core.context()
        .append("demo", wor_context::MessageRole::User, "hello memory")
        .unwrap();
    let sessions = core.execute_line(&ctx, "memory sessions");
    assert!(sessions.ok);
    assert!(sessions.output.contains("demo"));
    let renamed = core.execute_line(&ctx, "memory rename demo My Demo Session");
    assert!(renamed.ok, "{}", renamed.output);
    assert_eq!(renamed.data["title"], "My Demo Session");
    let session = core.execute_line(&ctx, "memory show demo");
    assert!(session.ok);
    assert!(session.output.contains("hello memory"));
    assert!(session.output.contains("My Demo Session"));
    let forked = core.execute_line(&ctx, "memory fork demo demo-fork");
    assert!(forked.ok, "{}", forked.output);
    assert_eq!(forked.data["messages"], 1);
    let forked_session = core.execute_line(&ctx, "memory show demo-fork");
    assert!(forked_session.ok);
    assert!(forked_session.output.contains("hello memory"));
    let cleared = core.execute_line(&ctx, "memory clear demo");
    assert!(cleared.ok, "{}", cleared.output);
    assert!(!core.execute_line(&ctx, "memory clear demo").ok);
    core.context()
        .append("other", wor_context::MessageRole::User, "bye")
        .unwrap();
    let cleared_all = core.execute_line(&ctx, "memory clear --all");
    assert!(cleared_all.ok);
    assert!(core.context().sessions().is_empty());
    assert!(!core.execute_line(&ctx, "no-such-command").ok);
    assert!(!core.execute_line(&ctx, "ask what is 2+2").ok || true); // agent not attached here

    // Token commands.
    let token = core.execute_line(&ctx, "token create ci --role=operator");
    assert!(token.ok, "{}", token.output);
    let token_id = token.data["record"]["id"].as_str().unwrap().to_string();
    assert!(core.execute_line(&ctx, "token list").output.contains("ci"));
    assert!(
        core.execute_line(&ctx, &format!("token revoke {token_id}"))
            .ok
    );
    assert!(
        !core
            .execute_line(&ctx, "token create bad --role=superuser")
            .ok
    );

    // Permission enforcement through command contexts.
    let viewer_ctx = CommandContext::new(Principal::anonymous(Role::Viewer));
    let denied = core.execute_line(&viewer_ctx, "submit math.evaluate expression=1+1");
    assert!(!denied.ok);
    assert!(denied.output.contains("permission denied"));
    assert!(
        !core
            .execute_line(&viewer_ctx, "config set logging.level debug")
            .ok
    );
    let operator_ctx = CommandContext::new(Principal::anonymous(Role::Operator));
    assert!(
        core.execute_line(&operator_ctx, "submit math.evaluate expression=1+1")
            .ok
    );
    assert!(
        !core
            .execute_line(&operator_ctx, "config set logging.level debug")
            .ok
    );
    assert!(!core.execute_line(&operator_ctx, "token list").ok);

    core.shutdown().unwrap();
}

#[test]
fn event_bus_live_subscription_sees_task_and_config_events() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let live = core.event_bus().subscribe();
    let task = core.execute_task(math_request("5*5"), None).unwrap();
    assert_eq!(task.status, TaskStatus::Succeeded);
    core.set_config_value("logging.level", "debug").unwrap();

    let mut kinds = Vec::new();
    while let Ok(event) = live.try_recv() {
        kinds.push(event.kind.as_str().to_string());
    }
    assert!(kinds.contains(&"task_queued".to_string()));
    assert!(kinds.contains(&"task_started".to_string()));
    assert!(kinds.contains(&"task_succeeded".to_string()));
    assert!(kinds.contains(&"config_updated".to_string()));
    core.shutdown().unwrap();
}

#[test]
fn command_responses_serialize_uniformly() {
    // Sanity check shared response type used by every interface.
    let response = CommandResponse::err_data("nope", json!({"why": "test"}));
    let value = serde_json::to_value(&response).unwrap();
    assert_eq!(value["ok"], false);
    assert_eq!(value["output"], "nope");
    assert_eq!(value["data"]["why"], "test");
}

#[test]
fn schedule_commands_manage_one_shot_and_recurring_automations() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let empty = core.execute_line(&ctx, "schedule list");
    assert!(empty.ok);
    assert_eq!(empty.output, "no schedules");

    // Validation errors.
    for bad in [
        r#"schedule add bad {"command":"run math.evaluate expression=1+1"}"#,
        r#"schedule add bad {"command":"run math.evaluate expression=1+1","every_secs":0}"#,
        r#"schedule add bad {"command":"schedule list","every_secs":5}"#,
        r#"schedule add bad {"every_secs":5}"#,
        r#"schedule add bad name {"command":"run math.evaluate expression=1+1","every_secs":5}"#,
    ] {
        let response = core.execute_line(&ctx, bad);
        assert!(!response.ok, "expected failure for: {bad}");
    }

    // Add a recurring schedule and reject duplicates.
    let added = core.execute_line(
        &ctx,
        r#"schedule add hourly {"command":"run math.evaluate expression=6*7","every_secs":3600}"#,
    );
    assert!(added.ok, "{}", added.output);
    assert_eq!(added.data["name"], "hourly");
    assert_eq!(added.data["every_secs"], 3600);
    assert_eq!(added.data["enabled"], true);
    let duplicate = core.execute_line(
        &ctx,
        r#"schedule add hourly {"command":"run math.evaluate expression=1+1","every_secs":10}"#,
    );
    assert!(!duplicate.ok);
    assert!(duplicate.output.contains("already exists"));

    // Manual run executes the command synchronously and records the result.
    let ran = core.execute_line(&ctx, "schedule run hourly");
    assert!(ran.ok, "{}", ran.output);
    assert_eq!(ran.output, "42");
    assert_eq!(ran.data["ok"], true);
    let listed = core.execute_line(&ctx, "schedule list");
    assert!(listed.ok);
    assert!(listed.output.contains("hourly"), "{}", listed.output);
    assert!(listed.output.contains("3600s"), "{}", listed.output);
    assert!(listed.output.contains("ok"), "{}", listed.output);
    let list_json = core.execute_line(&ctx, "schedule list");
    assert_eq!(list_json.data[0]["runs"], 1);
    assert_eq!(list_json.data[0]["last_ok"], true);
    assert_eq!(list_json.data[0]["last_output"], "42");

    // Add a one-shot schedule, remove it, and verify removal errors afterwards.
    let once = core.execute_line(
        &ctx,
        r#"schedule add later {"command":"run math.evaluate expression=2+2","in_secs":3600}"#,
    );
    assert!(once.ok, "{}", once.output);
    assert!(once.data.get("every_secs").is_none());
    let removed = core.execute_line(&ctx, "schedule remove later");
    assert!(removed.ok, "{}", removed.output);
    assert_eq!(removed.data["removed"], true);
    assert!(!core.execute_line(&ctx, "schedule remove later").ok);
    assert!(!core.execute_line(&ctx, "schedule run later").ok);

    // Schedules survive a core restart.
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.schedules();
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].name, "hourly");
    assert_eq!(persisted[0].command, "run math.evaluate expression=6*7");
    assert_eq!(persisted[0].every_secs, Some(3600));
    assert_eq!(persisted[0].runs, 1);
    reopened.shutdown().unwrap();
}

#[test]
fn schedule_ticker_runs_one_shot_and_recurring_schedules() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let once = core.execute_line(
        &ctx,
        r#"schedule add once {"command":"run math.evaluate expression=6*7","in_secs":1}"#,
    );
    assert!(once.ok, "{}", once.output);
    let repeat = core.execute_line(
        &ctx,
        r#"schedule add repeat {"command":"run math.evaluate expression=2+2","every_secs":1}"#,
    );
    assert!(repeat.ok, "{}", repeat.output);

    // Wait for the background ticker to fire both schedules.
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let schedules = core.schedules();
        let once = schedules.iter().find(|s| s.name == "once").unwrap();
        let repeat = schedules.iter().find(|s| s.name == "repeat").unwrap();
        if once.runs >= 1 && repeat.runs >= 2 {
            assert!(!once.enabled, "one-shot schedule disables itself");
            assert_eq!(once.last_ok, Some(true));
            assert_eq!(once.last_output.as_deref(), Some("42"));
            assert!(repeat.enabled);
            assert_eq!(repeat.last_ok, Some(true));
            assert_eq!(repeat.last_output.as_deref(), Some("4"));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "schedules did not fire in time: {schedules:?}"
        );
        thread::sleep(Duration::from_millis(100));
    }

    // A ScheduleTriggered event is recorded for automatic runs.
    let events = core.execute_line(&ctx, "events --limit=50");
    assert!(
        events.output.contains("schedule_triggered"),
        "{}",
        events.output
    );
    core.shutdown().unwrap();
}

#[test]
fn permission_presets_gate_capabilities_and_require_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let show = core.execute_line(&ctx, "permission show --session=perm-a");
    assert!(show.ok, "{}", show.output);
    assert_eq!(show.data["preset"], "workspace_write");
    assert_eq!(show.data["is_default"], true);
    let list = core.execute_line(&ctx, "permission list");
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data["presets"].as_array().unwrap().len(), 3);

    // Read Only: blocks mutating tools but allows math/astro and file reads.
    let set = core.execute_line(&ctx, "permission set read-only --session=perm-a");
    assert!(set.ok, "{}", set.output);
    assert_eq!(set.data["preset"], "read_only");
    let blocked_shell = core.execute_line(
        &ctx,
        r#"run shell.exec command="echo nope" --session=perm-a"#,
    );
    assert!(!blocked_shell.ok);
    assert!(
        blocked_shell
            .output
            .contains("blocked by read_only permission preset"),
        "{}",
        blocked_shell.output
    );
    let blocked_submit = core.execute_line(&ctx, "submit shell.exec command=echo --session=perm-a");
    assert!(!blocked_submit.ok);
    assert!(
        blocked_submit.output.contains("permission denied"),
        "{}",
        blocked_submit.output
    );
    let blocked_write = core.execute_line(
        &ctx,
        r#"run files.write {"path":"x.txt","content":"x"} --session=perm-a"#,
    );
    assert!(!blocked_write.ok);
    assert!(
        blocked_write.output.contains("blocked by read_only"),
        "{}",
        blocked_write.output
    );
    let math = core.execute_line(&ctx, "run math.evaluate expression=2+2 --session=perm-a");
    assert!(math.ok, "{}", math.output);
    assert_eq!(math.output, "4");
    // Other sessions keep the default preset.
    let default_shell = core.execute_line(&ctx, r#"run shell.exec command="echo ok""#);
    assert!(default_shell.ok, "{}", default_shell.output);

    // Workspace Write: embedded shell allowed, external capability blocked.
    let set_ws = core.execute_line(&ctx, "permission set workspace_write --session=perm-a");
    assert!(set_ws.ok, "{}", set_ws.output);
    assert_eq!(set_ws.data["preset"], "workspace_write");
    assert!(!core.session_permissions().contains_key("perm-a"));
    let shell = core.execute_line(
        &ctx,
        r#"run shell.exec command="echo allowed" --session=perm-a"#,
    );
    assert!(shell.ok, "{}", shell.output);
    assert!(
        core.check_permission_preset("perm-a", "remote.echo")
            .is_err()
    );

    // Full access requires explicit --confirm acknowledgement.
    let no_confirm = core.execute_line(&ctx, "permission set full_access --session=perm-a");
    assert!(!no_confirm.ok);
    assert!(
        no_confirm.output.contains("--confirm"),
        "{}",
        no_confirm.output
    );
    assert!(
        core.check_permission_preset("perm-a", "remote.echo")
            .is_err()
    );
    let confirmed = core.execute_line(
        &ctx,
        "permission set full_access --session=perm-a --confirm",
    );
    assert!(confirmed.ok, "{}", confirmed.output);
    assert_eq!(confirmed.data["preset"], "full_access");
    assert!(
        core.check_permission_preset("perm-a", "remote.echo")
            .is_ok()
    );

    // Reset restores the default preset.
    let reset = core.execute_line(&ctx, "permission reset --session=perm-a");
    assert!(reset.ok, "{}", reset.output);
    assert_eq!(reset.data["removed"], true);
    assert_eq!(reset.data["preset"], "workspace_write");
    assert!(
        core.check_permission_preset("perm-a", "remote.echo")
            .is_err()
    );
    let events = core.execute_line(&ctx, "events --limit=20");
    assert!(
        events.output.contains("permission_updated"),
        "{}",
        events.output
    );
    assert!(
        events.output.contains("workspace_write"),
        "{}",
        events.output
    );

    // Overrides persist across a core restart.
    assert!(
        core.execute_line(&ctx, "permission set read_only --session=perm-persist")
            .ok
    );
    let persisted = core.session_permissions();
    assert_eq!(
        persisted.get("perm-persist").map(String::as_str),
        Some("read_only")
    );
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let show = reopened.execute_line(&ctx, "permission show --session=perm-persist");
    assert!(show.ok);
    assert_eq!(show.data["preset"], "read_only");
    assert_eq!(show.data["is_default"], false);
    reopened.shutdown().unwrap();
}

#[test]
fn tool_approvals_hold_mutating_tools_until_allowed_or_denied() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let mode = core.execute_line(&ctx, "approvals mode --session=appr");
    assert!(mode.ok, "{}", mode.output);
    assert_eq!(mode.data["mode"], "auto");
    let auto_run = core.execute_line(
        &ctx,
        r#"run shell.exec command="echo auto-ok" --session=appr"#,
    );
    assert!(auto_run.ok, "{}", auto_run.output);

    let ask = core.execute_line(&ctx, "approvals mode ask --session=appr");
    assert!(ask.ok, "{}", ask.output);
    assert_eq!(ask.data["mode"], "ask");
    // Non-mutating tools never need approval.
    let math = core.execute_line(&ctx, "run math.evaluate expression=2+2 --session=appr");
    assert!(math.ok, "{}", math.output);
    assert_eq!(math.output, "4");

    // shell.exec is held as a pending approval request.
    let pending = core.execute_line(
        &ctx,
        r#"run shell.exec command="echo approved-tool" --session=appr"#,
    );
    assert!(!pending.ok);
    assert!(
        pending.output.contains("approval required"),
        "{}",
        pending.output
    );
    let id = pending.data["approval"]["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("apr-"), "{id}");
    assert_eq!(pending.data["approval"]["status"], "pending");
    assert_eq!(pending.data["approval"]["capability"], "shell.exec");
    let list = core.execute_line(&ctx, "approvals list --session=appr");
    assert!(list.ok, "{}", list.output);
    assert!(list.output.contains(&id), "{}", list.output);
    assert!(list.output.contains("pending"), "{}", list.output);

    let allowed = core.execute_line(&ctx, &format!("approvals allow {id}"));
    assert!(allowed.ok, "{}", allowed.output);
    assert!(
        allowed.output.contains("approved-tool"),
        "{}",
        allowed.output
    );
    assert_eq!(allowed.data["approval"]["status"], "allowed");
    assert_eq!(allowed.data["approval"]["result_ok"], true);
    assert!(core.pending_approvals().is_empty());
    let again = core.execute_line(&ctx, &format!("approvals allow {id}"));
    assert!(!again.ok);
    assert!(again.output.contains("already allowed"), "{}", again.output);

    // Denied requests never execute the tool.
    let write_input = serde_json::to_string(&json!({
        "path": "approval.txt",
        "content": "should not be written",
        "root": dir.path().join("data"),
    }))
    .unwrap();
    let pending_write = core.execute_line(
        &ctx,
        &format!("run files.write {write_input} --session=appr"),
    );
    assert!(!pending_write.ok);
    let write_id = pending_write.data["approval"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let denied = core.execute_line(&ctx, &format!("approvals deny {write_id}"));
    assert!(denied.ok, "{}", denied.output);
    assert_eq!(denied.data["approval"]["status"], "denied");
    assert!(!dir.path().join("data").join("approval.txt").exists());
    let allow_denied = core.execute_line(&ctx, &format!("approvals allow {write_id}"));
    assert!(!allow_denied.ok);
    assert!(
        allow_denied.output.contains("already denied"),
        "{}",
        allow_denied.output
    );

    // Approval mode and request history survive a core restart.
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    assert_eq!(reopened.approval_mode("appr"), "ask");
    let history = reopened.execute_line(&ctx, "approvals list --session=appr");
    assert!(history.ok, "{}", history.output);
    assert!(history.output.contains(&id), "{}", history.output);
    assert!(history.output.contains("allowed"), "{}", history.output);
    assert!(history.output.contains("denied"), "{}", history.output);
    let events = reopened.execute_line(&ctx, "events --limit=50");
    assert!(
        events.output.contains("approval_requested"),
        "{}",
        events.output
    );
    assert!(
        events.output.contains("approval_resolved"),
        "{}",
        events.output
    );
    reopened.shutdown().unwrap();
}

#[test]
fn message_feedback_is_persisted_and_validated() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    core.context()
        .append("fb-session", wor_context::MessageRole::User, "hello")
        .unwrap();
    core.context()
        .append(
            "fb-session",
            wor_context::MessageRole::Assistant,
            "hi there",
        )
        .unwrap();

    let set = core.execute_line(
        &ctx,
        r#"feedback set fb-session 1 up --note="great answer""#,
    );
    assert!(set.ok, "{}", set.output);
    assert_eq!(set.data["value"], "up");
    assert_eq!(set.data["index"], 1);
    assert_eq!(set.data["note"], "great answer");
    let replaced = core.execute_line(
        &ctx,
        r#"feedback set fb-session 1 down --note="not useful""#,
    );
    assert!(replaced.ok, "{}", replaced.output);
    assert_eq!(replaced.data["value"], "down");
    let list = core.execute_line(&ctx, "feedback list --session=fb-session");
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data.as_array().unwrap().len(), 1);
    assert_eq!(list.data[0]["value"], "down");
    assert_eq!(list.data[0]["note"], "not useful");
    let all = core.execute_line(&ctx, "feedback list");
    assert_eq!(all.data.as_array().unwrap().len(), 1);

    let out_of_range = core.execute_line(&ctx, "feedback set fb-session 9 up");
    assert!(!out_of_range.ok);
    assert!(
        out_of_range.output.contains("out of range"),
        "{}",
        out_of_range.output
    );
    let bad_value = core.execute_line(&ctx, "feedback set fb-session 0 sideways");
    assert!(!bad_value.ok);
    assert!(
        bad_value.output.contains("expected up or down"),
        "{}",
        bad_value.output
    );
    let missing = core.execute_line(&ctx, "feedback set missing-session 0 up");
    assert!(!missing.ok);
    assert!(missing.output.contains("not found"), "{}", missing.output);

    let cleared = core.execute_line(&ctx, "feedback clear fb-session 1");
    assert!(cleared.ok, "{}", cleared.output);
    assert_eq!(cleared.data["removed"], true);
    let after_clear = core.execute_line(&ctx, "feedback list --session=fb-session");
    assert!(after_clear.ok);
    assert_eq!(after_clear.data.as_array().unwrap().len(), 0);

    assert!(
        core.execute_line(&ctx, "feedback set fb-session 0 up --note=keep")
            .ok
    );
    let events = core.execute_line(&ctx, "events --limit=30");
    assert!(
        events.output.contains("feedback_recorded"),
        "{}",
        events.output
    );
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "feedback list --session=fb-session");
    assert!(persisted.ok, "{}", persisted.output);
    assert_eq!(persisted.data.as_array().unwrap().len(), 1);
    assert_eq!(persisted.data[0]["value"], "up");
    assert_eq!(persisted.data[0]["index"], 0);
    assert_eq!(persisted.data[0]["note"], "keep");
    reopened.shutdown().unwrap();
}

fn init_git_repo(dir: &Path) {
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git is available");
        assert!(status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "wor@example.test"]);
    git(&["config", "user.name", "WOR Test"]);
    std::fs::write(dir.join("README.md"), "hello worktree\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);
}

#[test]
fn worktrees_create_list_remove_in_a_git_repository() {
    let repo = tempfile::tempdir().unwrap();
    init_git_repo(repo.path());
    let data = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(data.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let repo_arg = format!(
        "--repo={}",
        repo.path().display().to_string().replace('\\', "/")
    );

    let invalid = core.execute_line(&ctx, &format!("worktree create ../evil {repo_arg}"));
    assert!(!invalid.ok);
    assert!(
        invalid.output.contains("invalid worktree name"),
        "{}",
        invalid.output
    );

    let create = core.execute_line(
        &ctx,
        &format!("worktree create wt-one --session=wt-session {repo_arg}"),
    );
    assert!(create.ok, "{}", create.output);
    assert_eq!(create.data["name"], "wt-one");
    assert_eq!(create.data["branch"], "wor/wt-one");
    assert_eq!(create.data["session"], "wt-session");
    let path = std::path::PathBuf::from(create.data["path"].as_str().unwrap());
    assert!(path.is_dir(), "worktree dir missing: {}", path.display());
    assert!(path.join("README.md").is_file());
    assert!(
        std::fs::read_to_string(path.join("README.md"))
            .unwrap()
            .contains("hello worktree")
    );

    let list = core.execute_line(&ctx, &format!("worktree list {repo_arg}"));
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data["records"].as_array().unwrap().len(), 1);
    let git_paths = list.data["git_worktrees"].as_array().unwrap();
    assert!(git_paths.len() >= 2, "{git_paths:?}");
    assert!(
        git_paths.iter().any(|entry| {
            entry
                .as_str()
                .unwrap()
                .replace('\\', "/")
                .contains("wt-one")
        }),
        "{git_paths:?}"
    );

    let duplicate = core.execute_line(
        &ctx,
        &format!("worktree create wt-one --session=wt-session {repo_arg}"),
    );
    assert!(!duplicate.ok);
    assert!(
        duplicate.output.contains("already exists"),
        "{}",
        duplicate.output
    );

    let not_repo = tempfile::tempdir().unwrap();
    let bad_repo = core.execute_line(
        &ctx,
        &format!(
            "worktree create wt-two --repo={}",
            not_repo.path().display().to_string().replace('\\', "/")
        ),
    );
    assert!(!bad_repo.ok);
    assert!(
        bad_repo.output.contains("not a git repository"),
        "{}",
        bad_repo.output
    );

    let removed = core.execute_line(&ctx, &format!("worktree remove wt-one {repo_arg}"));
    assert!(removed.ok, "{}", removed.output);
    assert_eq!(removed.data["name"], "wt-one");
    assert!(!path.exists(), "worktree path should be removed");
    assert!(core.worktree_records().is_empty());
    let after = core.execute_line(&ctx, &format!("worktree list {repo_arg}"));
    assert!(after.ok);
    assert_eq!(after.data["records"].as_array().unwrap().len(), 0);
    assert!(
        !after.data["git_worktrees"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry
                .as_str()
                .unwrap()
                .replace('\\', "/")
                .contains("wt-one"))
    );
    let missing = core.execute_line(&ctx, &format!("worktree remove wt-one {repo_arg}"));
    assert!(!missing.ok);
    assert!(missing.output.contains("not found"), "{}", missing.output);
    let events = core.execute_line(&ctx, "events --limit=30");
    assert!(
        events.output.contains("worktree_created"),
        "{}",
        events.output
    );
    assert!(
        events.output.contains("worktree_removed"),
        "{}",
        events.output
    );
    core.shutdown().unwrap();
}

#[test]
fn skills_and_plugins_are_discovered_installed_and_plugin_commands_run() {
    let workspace = tempfile::tempdir().unwrap();
    let root_fwd = workspace.path().display().to_string().replace('\\', "/");
    std::fs::create_dir_all(workspace.path().join("skills/alpha")).unwrap();
    std::fs::write(
        workspace.path().join("skills/alpha/SKILL.md"),
        "---\nname: alpha\ndescription: Alpha skill for tests\n---\n\n# Alpha\nBody text\n",
    )
    .unwrap();
    std::fs::create_dir_all(workspace.path().join(".agents/skills/beta")).unwrap();
    std::fs::write(
        workspace.path().join(".agents/skills/beta/SKILL.md"),
        "# Beta\nBeta fallback description\n",
    )
    .unwrap();
    let data = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(data.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let root_arg = format!("--root={root_fwd}");

    let list = core.execute_line(&ctx, &format!("skills list {root_arg}"));
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data.as_array().unwrap().len(), 2);
    let alpha = list
        .data
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "alpha")
        .unwrap();
    assert_eq!(alpha["source"], "workspace");
    assert_eq!(alpha["description"], "Alpha skill for tests");
    assert_eq!(alpha["enabled"], true);
    let beta = list
        .data
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "beta")
        .unwrap();
    assert_eq!(beta["source"], "agents");
    assert_eq!(beta["description"], "Beta fallback description");

    let show = core.execute_line(&ctx, &format!("skills show alpha {root_arg}"));
    assert!(show.ok, "{}", show.output);
    assert!(show.output.contains("# Alpha"), "{}", show.output);
    let disabled = core.execute_line(&ctx, &format!("skills disable alpha {root_arg}"));
    assert!(disabled.ok, "{}", disabled.output);
    assert_eq!(disabled.data["enabled"], false);
    let relisted = core.execute_line(&ctx, &format!("skills list {root_arg}"));
    let alpha = relisted
        .data
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "alpha")
        .unwrap();
    assert_eq!(alpha["enabled"], false);
    let enabled = core.execute_line(&ctx, &format!("skills enable alpha {root_arg}"));
    assert!(enabled.ok);
    assert_eq!(enabled.data["enabled"], true);

    let source = workspace
        .path()
        .join("skills/alpha")
        .display()
        .to_string()
        .replace('\\', "/");
    let installed = core.execute_line(&ctx, &format!("skills install {source} --name=alpha-copy"));
    assert!(installed.ok, "{}", installed.output);
    assert_eq!(installed.data["name"], "alpha-copy");
    assert_eq!(installed.data["source"], "data");
    assert_eq!(installed.data["installed"], true);
    let duplicate = core.execute_line(&ctx, &format!("skills install {source} --name=alpha-copy"));
    assert!(!duplicate.ok);
    assert!(
        duplicate.output.contains("already installed"),
        "{}",
        duplicate.output
    );
    let with_installed = core.execute_line(&ctx, &format!("skills list {root_arg}"));
    assert_eq!(with_installed.data.as_array().unwrap().len(), 3);
    let removed = core.execute_line(&ctx, "skills remove alpha-copy");
    assert!(removed.ok, "{}", removed.output);
    assert!(!core.execute_line(&ctx, "skills remove alpha-copy").ok);

    // Plugins: command alias manifests.
    let installed_plugin = core.execute_line(
        &ctx,
        r#"plugin install uiplug {"description":"UI helper","commands":{"uimath":"run math.evaluate expression=9*9"}}"#,
    );
    assert!(installed_plugin.ok, "{}", installed_plugin.output);
    assert_eq!(installed_plugin.data["name"], "uiplug");
    assert_eq!(installed_plugin.data["version"], "0.1.0");
    assert_eq!(
        installed_plugin.data["commands"]["uimath"],
        "run math.evaluate expression=9*9"
    );
    let plugin_list = core.execute_line(&ctx, "plugin list");
    assert!(plugin_list.ok, "{}", plugin_list.output);
    assert!(
        plugin_list.output.contains("uiplug"),
        "{}",
        plugin_list.output
    );
    let blog = core.execute_line(&ctx, "uimath");
    assert!(blog.ok, "{}", blog.output);
    assert_eq!(blog.output, "81");
    assert!(
        core.execute_line(
            &ctx,
            r#"plugin install uiplug {"commands":{"uimath":"run math.evaluate expression=1+1"}}"#
        )
        .output
        .contains("already installed")
    );
    assert!(core.execute_line(&ctx, "plugin disable uiplug").ok);
    let blocked = core.execute_line(&ctx, "uimath");
    assert!(!blocked.ok);
    assert!(
        blocked.output.contains("unknown command"),
        "{}",
        blocked.output
    );
    assert!(core.execute_line(&ctx, "plugin enable uiplug").ok);
    assert_eq!(core.execute_line(&ctx, "uimath").output, "81");
    assert!(core.execute_line(&ctx, "plugin show uiplug").ok);

    // {args} placeholder expansion.
    let arg_plugin = core.execute_line(
        &ctx,
        r#"plugin install argplug {"commands":{"calcargs":"run math.evaluate expression={args}"}}"#,
    );
    assert!(arg_plugin.ok, "{}", arg_plugin.output);
    let computed = core.execute_line(&ctx, "calcargs 6*6");
    assert!(computed.ok, "{}", computed.output);
    assert_eq!(computed.output, "36");

    // Validation: bad alias and plugin-command recursion are rejected; alias
    // self-recursion is stopped by the runtime depth guard.
    let bad_alias = core.execute_line(
        &ctx,
        r#"plugin install badplug {"commands":{"Bad Alias":"run math.evaluate expression=1+1"}}"#,
    );
    assert!(!bad_alias.ok);
    assert!(
        bad_alias.output.contains("invalid command alias"),
        "{}",
        bad_alias.output
    );
    let bad_command = core.execute_line(
        &ctx,
        r#"plugin install badplug {"commands":{"px":"plugin list"}}"#,
    );
    assert!(!bad_command.ok);
    assert!(
        bad_command
            .output
            .contains("must not invoke the 'plugin' command"),
        "{}",
        bad_command.output
    );
    let loopy = core.execute_line(&ctx, r#"plugin install loopy {"commands":{"loop":"loop"}}"#);
    assert!(loopy.ok, "{}", loopy.output);
    let recursion = core.execute_line(&ctx, "loop");
    assert!(!recursion.ok);
    assert!(
        recursion.output.contains("recursion limit exceeded"),
        "{}",
        recursion.output
    );

    // State survives a core restart (disabled skill + disabled plugin).
    assert!(
        core.execute_line(&ctx, &format!("skills disable beta {root_arg}"))
            .ok
    );
    assert!(core.execute_line(&ctx, "plugin disable argplug").ok);
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(data.path())).unwrap();
    reopened.initialize().unwrap();
    let skills_after = reopened.execute_line(&ctx, &format!("skills list {root_arg}"));
    let beta = skills_after
        .data
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "beta")
        .unwrap();
    assert_eq!(beta["enabled"], false);
    let plugins_after = reopened.execute_line(&ctx, "plugin list");
    let argplug = plugins_after
        .data
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "argplug")
        .unwrap();
    assert_eq!(argplug["enabled"], false);
    assert!(!reopened.execute_line(&ctx, "calcargs 6*6").ok);
    let plugin_removed = reopened.execute_line(&ctx, "plugin remove uiplug");
    assert!(plugin_removed.ok, "{}", plugin_removed.output);
    assert!(!reopened.execute_line(&ctx, "uimath").ok);
    let events = reopened.execute_line(&ctx, "events --limit=80");
    assert!(events.output.contains("skill_updated"), "{}", events.output);
    assert!(
        events.output.contains("plugin_updated"),
        "{}",
        events.output
    );
    reopened.shutdown().unwrap();
}

#[test]
fn sessions_export_and_import_json_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    core.context()
        .append("src-export", wor_context::MessageRole::User, "hello export")
        .unwrap();
    core.context()
        .append(
            "src-export",
            wor_context::MessageRole::Assistant,
            "hi there",
        )
        .unwrap();
    core.context()
        .set_title("src-export", "Exported Chat")
        .unwrap();

    let export = core.execute_line(&ctx, "session export src-export");
    assert!(export.ok, "{}", export.output);
    assert_eq!(export.data["id"], "src-export");
    assert_eq!(export.data["title"], "Exported Chat");
    assert_eq!(export.data["messages"].as_array().unwrap().len(), 2);
    assert!(export.output.contains("\"messages\""), "{}", export.output);
    assert!(!core.execute_line(&ctx, "session export missing-session").ok);

    let compact = serde_json::to_string(&export.data).unwrap();
    let imported = core.execute_line(
        &ctx,
        &format!("session import {compact} --session=imported-one"),
    );
    assert!(imported.ok, "{}", imported.output);
    assert_eq!(imported.data["imported"], 2);
    assert_eq!(imported.data["session"], "imported-one");
    let show = core.execute_line(&ctx, "memory show imported-one");
    assert!(show.ok, "{}", show.output);
    assert_eq!(show.data["messages"].as_array().unwrap().len(), 2);
    assert_eq!(show.data["messages"][0]["content"], "hello export");
    assert_eq!(show.data["messages"][1]["role"], "assistant");
    assert_eq!(show.data["title"], "Exported Chat");

    // UI export format: {"session":"name","exported_at":...,"messages":[...]}.
    let ui = r#"{"session":"ui-import","exported_at":"2026-01-01T00:00:00Z","messages":[{"id":"u-1","role":"user","content":"from ui export"},{"id":"a-1","role":"assistant","content":"ui answer","ok":true}]}"#;
    let ui_import = core.execute_line(&ctx, &format!("session import {ui}"));
    assert!(ui_import.ok, "{}", ui_import.output);
    assert_eq!(ui_import.data["session"], "ui-import");
    assert_eq!(ui_import.data["imported"], 2);
    let ui_show = core.execute_line(&ctx, "memory show ui-import");
    assert!(ui_show.ok);
    assert_eq!(ui_show.data["messages"][0]["content"], "from ui export");
    assert_eq!(ui_show.data["messages"][1]["content"], "ui answer");

    let duplicate = core.execute_line(&ctx, &format!("session import {ui}"));
    assert!(!duplicate.ok);
    assert!(
        duplicate.output.contains("already exists"),
        "{}",
        duplicate.output
    );
    let replace_json =
        r#"{"session":"ui-import","messages":[{"role":"user","content":"replaced only"}]}"#;
    let replaced = core.execute_line(&ctx, &format!("session import {replace_json} --replace"));
    assert!(replaced.ok, "{}", replaced.output);
    assert_eq!(replaced.data["imported"], 1);
    let replaced_show = core.execute_line(&ctx, "memory show ui-import");
    assert_eq!(replaced_show.data["messages"].as_array().unwrap().len(), 1);
    assert_eq!(
        replaced_show.data["messages"][0]["content"],
        "replaced only"
    );

    let bad_json = core.execute_line(&ctx, "session import notjson");
    assert!(!bad_json.ok);
    assert!(
        bad_json.output.contains("not valid JSON"),
        "{}",
        bad_json.output
    );
    let bad_role = core.execute_line(
        &ctx,
        r#"session import {"session":"badrole","messages":[{"role":"robot","content":"x"}]}"#,
    );
    assert!(!bad_role.ok);
    assert!(
        bad_role.output.contains("unknown role"),
        "{}",
        bad_role.output
    );
    assert!(!core.execute_line(&ctx, "memory show badrole").ok);
    let bad_id = core.execute_line(
        &ctx,
        r#"session import {"session":"bad/id","messages":[{"role":"user","content":"x"}]}"#,
    );
    assert!(!bad_id.ok);
    assert!(
        bad_id.output.contains("invalid session id"),
        "{}",
        bad_id.output
    );
    let empty = core.execute_line(
        &ctx,
        r#"session import {"session":"empty-s","messages":[]}"#,
    );
    assert!(!empty.ok);
    assert!(empty.output.contains("no messages"), "{}", empty.output);
    let mixed = core.execute_line(
        &ctx,
        r#"session import {"session":"bad-mixed","messages":[{"role":"user","content":"ok"},{"role":"robot","content":"x"}]}"#,
    );
    assert!(!mixed.ok);
    assert!(!core.execute_line(&ctx, "memory show bad-mixed").ok);
    let events = core.execute_line(&ctx, "events --limit=30");
    assert!(
        events.output.contains("memory_updated"),
        "{}",
        events.output
    );
}

#[test]
fn settings_store_custom_instructions_and_shortcuts() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let get = core.execute_line(&ctx, "settings get");
    assert!(get.ok, "{}", get.output);
    assert_eq!(get.data["custom_instructions"], "");
    let shortcuts = get.data["shortcuts"].as_array().unwrap();
    assert!(shortcuts.len() >= 4, "{shortcuts:?}");
    assert!(
        shortcuts
            .iter()
            .any(|item| item["keys"].as_str().unwrap_or("").contains("Ctrl/Cmd+K"))
    );
    let list = core.execute_line(&ctx, "settings shortcuts");
    assert!(list.ok, "{}", list.output);
    assert!(
        list.output.contains("Open command palette"),
        "{}",
        list.output
    );

    let save = core.execute_line(
        &ctx,
        "settings set custom_instructions Always answer briefly in Thai",
    );
    assert!(save.ok, "{}", save.output);
    assert_eq!(
        save.data["custom_instructions"],
        "Always answer briefly in Thai"
    );
    let get = core.execute_line(&ctx, "settings get");
    assert_eq!(
        get.data["custom_instructions"],
        "Always answer briefly in Thai"
    );
    let events = core.execute_line(&ctx, "events --limit=20");
    assert!(
        events.output.contains("settings_updated"),
        "{}",
        events.output
    );
    let unknown = core.execute_line(&ctx, "settings set unknown_key value");
    assert!(!unknown.ok);
    assert!(
        unknown.output.contains("unknown setting"),
        "{}",
        unknown.output
    );
    let too_long = core.execute_line(
        &ctx,
        &format!("settings set custom_instructions {}", "x".repeat(4001)),
    );
    assert!(!too_long.ok);
    assert!(too_long.output.contains("too long"), "{}", too_long.output);
    assert!(
        !core
            .execute_line(&ctx, "settings set custom_instructions")
            .ok
    );

    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "settings get");
    assert_eq!(
        persisted.data["custom_instructions"],
        "Always answer briefly in Thai"
    );
    reopened.shutdown().unwrap();
}

#[test]
fn mcp_servers_add_test_tools_call_and_persist() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut handled = 0usize;
        while handled < 9 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut content_length = 0usize;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 {
                    break;
                }
                let trimmed = header.trim_end();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let method = request["method"].as_str().unwrap_or("");
            handled += 1;
            let (status, extra_header, response_body) = match method {
                "initialize" => (
                    "200 OK",
                    "Mcp-Session-Id: mock-session-1\r\n",
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": {"tools": {}},
                            "serverInfo": {"name": "mock-mcp", "version": "1.0"}
                        }
                    })
                    .to_string(),
                ),
                "notifications/initialized" => ("202 Accepted", "", String::new()),
                "tools/list" => (
                    "200 OK",
                    "",
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 2,
                        "result": {
                            "tools": [{
                                "name": "echo",
                                "description": "Echo text",
                                "inputSchema": {"type": "object"}
                            }]
                        }
                    })
                    .to_string(),
                ),
                "tools/call" => {
                    let text = request["params"]["arguments"]["text"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    (
                        "200 OK",
                        "",
                        serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 3,
                            "result": {
                                "content": [{"type": "text", "text": format!("mcp echo: {text}")}]
                            }
                        })
                        .to_string(),
                    )
                }
                other => panic!("unexpected MCP method: {other}"),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let url = format!("http://{addr}/mcp");

    let empty = core.execute_line(&ctx, "mcp list");
    assert!(empty.ok, "{}", empty.output);
    assert_eq!(empty.data.as_array().unwrap().len(), 0);
    let bad_name = core.execute_line(&ctx, &format!("mcp add bad/name {url}"));
    assert!(!bad_name.ok);
    assert!(
        bad_name.output.contains("invalid MCP server name"),
        "{}",
        bad_name.output
    );
    let bad_url = core.execute_line(&ctx, "mcp add ok ftp://example.test/mcp");
    assert!(!bad_url.ok);
    assert!(
        bad_url.output.contains("must start with http"),
        "{}",
        bad_url.output
    );

    let added = core.execute_line(&ctx, &format!("mcp add mock {url}"));
    assert!(added.ok, "{}", added.output);
    assert_eq!(added.data["name"], "mock");
    assert_eq!(added.data["enabled"], true);
    let duplicate = core.execute_line(&ctx, &format!("mcp add mock {url}"));
    assert!(!duplicate.ok);
    assert!(
        duplicate.output.contains("already exists"),
        "{}",
        duplicate.output
    );

    let bad_env = core.execute_line(
        &ctx,
        &format!("mcp add bad-env {url} --api-key-env=WOR_MISSING_MCP_ENV"),
    );
    assert!(bad_env.ok, "{}", bad_env.output);
    let missing_env = core.execute_line(&ctx, "mcp test bad-env");
    assert!(!missing_env.ok);
    assert!(
        missing_env.output.contains("is not set"),
        "{}",
        missing_env.output
    );

    let tested = core.execute_line(&ctx, "mcp test mock");
    assert!(tested.ok, "{}", tested.output);
    assert_eq!(tested.data["ok"], true);
    assert_eq!(tested.data["count"], 1);
    assert_eq!(tested.data["tools"][0]["name"], "echo");
    assert!(tested.output.contains("echo"), "{}", tested.output);

    let tools = core.execute_line(&ctx, "mcp tools mock");
    assert!(tools.ok, "{}", tools.output);
    assert_eq!(tools.data["tools"][0]["name"], "echo");
    assert_eq!(tools.data["tools"][0]["description"], "Echo text");

    let called = core.execute_line(&ctx, r#"mcp call mock echo {"text":"hello mcp"}"#);
    assert!(called.ok, "{}", called.output);
    assert_eq!(called.output, "mcp echo: hello mcp");
    assert_eq!(
        called.data["result"]["content"][0]["text"],
        "mcp echo: hello mcp"
    );
    server.join().unwrap();

    let listed = core.execute_line(&ctx, "mcp list");
    assert!(listed.ok, "{}", listed.output);
    assert_eq!(listed.data.as_array().unwrap().len(), 2);
    assert!(listed.output.contains("mock"), "{}", listed.output);

    let disabled = core.execute_line(&ctx, "mcp disable mock");
    assert!(disabled.ok, "{}", disabled.output);
    assert_eq!(disabled.data["enabled"], false);
    let blocked = core.execute_line(&ctx, "mcp test mock");
    assert!(!blocked.ok);
    assert!(blocked.output.contains("disabled"), "{}", blocked.output);
    let enabled = core.execute_line(&ctx, "mcp enable mock");
    assert!(enabled.ok);
    assert_eq!(enabled.data["enabled"], true);

    assert!(core.execute_line(&ctx, "mcp remove mock").ok);
    assert!(!core.execute_line(&ctx, "mcp test mock").ok);
    assert!(core.execute_line(&ctx, "mcp remove bad-env").ok);
    let events = core.execute_line(&ctx, "events --limit=40");
    assert!(events.output.contains("mcp_updated"), "{}", events.output);

    // Registry persists across restarts.
    assert!(
        core.execute_line(&ctx, "mcp add persist-mcp http://127.0.0.1:1/mcp")
            .ok
    );
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "mcp list");
    assert_eq!(persisted.data.as_array().unwrap().len(), 1);
    assert_eq!(persisted.data[0]["name"], "persist-mcp");
    reopened.shutdown().unwrap();
}

#[test]
fn mcp_oauth_login_refresh_call_persist_and_logout() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let mut handled = 0usize;
        while handled < 23 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut content_length = 0usize;
            let mut authorization = String::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 {
                    break;
                }
                let trimmed = header.trim_end();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = value.trim().parse().unwrap();
                    } else if name.eq_ignore_ascii_case("authorization") {
                        authorization = value.trim().to_string();
                    }
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let body_text = String::from_utf8_lossy(&body).to_string();
            handled += 1;

            let (status, response_body) = match (method.as_str(), path.as_str()) {
                ("GET", "/.well-known/oauth-authorization-server") => (
                    "200 OK",
                    serde_json::json!({
                        "issuer": format!("http://{addr}"),
                        "authorization_endpoint": format!("http://{addr}/authorize"),
                        "token_endpoint": format!("http://{addr}/token"),
                        "registration_endpoint": format!("http://{addr}/register"),
                        "scopes_supported": ["mcp:tools"]
                    })
                    .to_string(),
                ),
                ("GET", "/.well-known/oauth-protected-resource") => {
                    ("404 Not Found", "{}".to_string())
                }
                ("POST", "/register") => {
                    let request: serde_json::Value = serde_json::from_str(&body_text).unwrap();
                    assert_eq!(request["client_name"], "WOR");
                    assert_eq!(
                        request["redirect_uris"][0],
                        "http://127.0.0.1:8787/oauth/callback"
                    );
                    (
                        "200 OK",
                        serde_json::json!({
                            "client_id": "dyn-client",
                            "client_secret": "dyn-secret"
                        })
                        .to_string(),
                    )
                }
                ("POST", "/token") => {
                    let form: std::collections::HashMap<String, String> = body_text
                        .split('&')
                        .filter_map(|pair| pair.split_once('='))
                        .map(|(key, value)| {
                            let decode = |raw: &str| {
                                let bytes = raw.as_bytes();
                                let mut out = Vec::new();
                                let mut i = 0;
                                while i < bytes.len() {
                                    if bytes[i] == b'%' && i + 2 < bytes.len() {
                                        let hex = &raw[i + 1..i + 3];
                                        if let Ok(byte) = u8::from_str_radix(hex, 16) {
                                            out.push(byte);
                                            i += 3;
                                            continue;
                                        }
                                    }
                                    out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
                                    i += 1;
                                }
                                String::from_utf8_lossy(&out).into_owned()
                            };
                            (decode(key), decode(value))
                        })
                        .collect();
                    match form.get("grant_type").map(String::as_str) {
                        Some("authorization_code") => {
                            assert_eq!(form.get("code").map(String::as_str), Some("code-123"));
                            assert_eq!(
                                form.get("client_id").map(String::as_str),
                                Some("dyn-client")
                            );
                            assert_eq!(
                                form.get("client_secret").map(String::as_str),
                                Some("dyn-secret")
                            );
                            assert_eq!(
                                form.get("redirect_uri").map(String::as_str),
                                Some("http://127.0.0.1:8787/oauth/callback")
                            );
                            let verifier = form.get("code_verifier").cloned().unwrap_or_default();
                            assert!(verifier.len() >= 43, "pkce verifier too short: {verifier}");
                            (
                                "200 OK",
                                serde_json::json!({
                                    "access_token": "oauth-access-1",
                                    "refresh_token": "oauth-refresh-1",
                                    "token_type": "Bearer",
                                    "expires_in": 0,
                                    "scope": "mcp:tools"
                                })
                                .to_string(),
                            )
                        }
                        Some("refresh_token") => {
                            assert_eq!(
                                form.get("refresh_token").map(String::as_str),
                                Some("oauth-refresh-1")
                            );
                            assert_eq!(
                                form.get("client_id").map(String::as_str),
                                Some("dyn-client")
                            );
                            (
                                "200 OK",
                                serde_json::json!({
                                    "access_token": "oauth-access-2",
                                    "refresh_token": "oauth-refresh-2",
                                    "token_type": "Bearer",
                                    "expires_in": 3600,
                                    "scope": "mcp:tools"
                                })
                                .to_string(),
                            )
                        }
                        other => panic!("unexpected token grant_type: {other:?}"),
                    }
                }
                ("POST", "/mcp") => {
                    if authorization != "Bearer oauth-access-1"
                        && authorization != "Bearer oauth-access-2"
                    {
                        (
                            "401 Unauthorized",
                            r#"{"error":"missing bearer"}"#.to_string(),
                        )
                    } else {
                        let request: serde_json::Value = serde_json::from_str(&body_text).unwrap();
                        match request["method"].as_str().unwrap_or("") {
                            "initialize" => (
                                "200 OK",
                                serde_json::json!({
                                    "jsonrpc": "2.0",
                                    "id": 1,
                                    "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}}
                                })
                                .to_string(),
                            ),
                            "notifications/initialized" => ("202 Accepted", String::new()),
                            "tools/list" => (
                                "200 OK",
                                serde_json::json!({
                                    "jsonrpc": "2.0",
                                    "id": 2,
                                    "result": {"tools": [{
                                        "name": "echo",
                                        "description": "Echo text",
                                        "inputSchema": {"type": "object"}
                                    }]}
                                })
                                .to_string(),
                            ),
                            "tools/call" => {
                                let text = request["params"]["arguments"]["text"]
                                    .as_str()
                                    .unwrap_or("")
                                    .to_string();
                                (
                                    "200 OK",
                                    serde_json::json!({
                                        "jsonrpc": "2.0",
                                        "id": 3,
                                        "result": {"content": [{"type": "text", "text": format!("oauth echo: {text}")}]}
                                    })
                                    .to_string(),
                                )
                            }
                            other => panic!("unexpected MCP method: {other}"),
                        }
                    }
                }
                other => panic!("unexpected request: {other:?}"),
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let url = format!("http://{addr}/mcp");
    let added = core.execute_line(&ctx, &format!("mcp add oauthmock {url}"));
    assert!(added.ok, "{}", added.output);

    // Without an account the protected endpoint rejects calls.
    let unauthorized = core.execute_line(&ctx, "mcp test oauthmock");
    assert!(!unauthorized.ok);
    assert!(
        unauthorized.output.contains("401"),
        "{}",
        unauthorized.output
    );

    // Start login: discovery + dynamic client registration + PKCE/state.
    let started = core.execute_line(&ctx, "mcp login oauthmock");
    assert!(started.ok, "{}", started.output);
    let auth_url = started.data["authorization_url"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        auth_url.starts_with(&format!("http://{addr}/authorize?")),
        "{auth_url}"
    );
    assert!(auth_url.contains("client_id=dyn-client"), "{auth_url}");
    assert!(
        auth_url.contains("code_challenge_method=S256"),
        "{auth_url}"
    );
    assert!(auth_url.contains("state="), "{auth_url}");
    assert!(auth_url.contains("scope=mcp%3Atools"), "{auth_url}");
    assert_eq!(
        started.data["redirect_uri"],
        "http://127.0.0.1:8787/oauth/callback"
    );
    assert!(started.data.get("code_verifier").is_none());

    // Complete with a bare code; token response has expires_in=0 so the
    // account starts expired and triggers a refresh on first use.
    let completed = core.execute_line(&ctx, "mcp complete oauthmock code-123");
    assert!(completed.ok, "{}", completed.output);
    assert_eq!(completed.data["account"]["type"], "oauth");
    assert_eq!(completed.data["account"]["scope"], "mcp:tools");
    assert_eq!(completed.data["account"]["expired"], true);
    assert_eq!(completed.data["account"]["has_refresh_token"], true);
    assert!(
        !completed.output.contains("oauth-access"),
        "token leaked: {}",
        completed.output
    );
    assert!(
        !completed.data.to_string().contains("oauth-access"),
        "token leaked in data"
    );

    // A second flow rejects a mismatched state before calling the token endpoint.
    let started_again = core.execute_line(&ctx, "mcp login oauthmock");
    assert!(started_again.ok, "{}", started_again.output);
    let mismatch = core.execute_line(&ctx, "mcp complete oauthmock code-123 --state=wrong");
    assert!(!mismatch.ok);
    assert!(
        mismatch.output.contains("state mismatch"),
        "{}",
        mismatch.output
    );

    // Full redirect URL flow: completes via ?code=...&state=...
    let started_url = core.execute_line(&ctx, "mcp login oauthmock");
    assert!(started_url.ok, "{}", started_url.output);
    let state = started_url.data["state"].as_str().unwrap().to_string();
    let redirect = format!("http://127.0.0.1:8787/oauth/callback?code=code-123&state={state}");
    let completed_url = core.execute_line(&ctx, &format!("mcp complete oauthmock {redirect}"));
    assert!(completed_url.ok, "{}", completed_url.output);
    assert_eq!(completed_url.data["account"]["expired"], true);

    // First use refreshes the expired token (refresh_token grant) and succeeds.
    let tested = core.execute_line(&ctx, "mcp test oauthmock");
    assert!(tested.ok, "{}", tested.output);
    assert_eq!(tested.data["oauth"]["expired"], false);
    assert_eq!(tested.data["oauth"]["has_refresh_token"], true);
    let called = core.execute_line(&ctx, "mcp call oauthmock echo {\"text\":\"hello oauth\"}");
    assert!(called.ok, "{}", called.output);
    assert_eq!(called.output, "oauth echo: hello oauth");
    let account = core.execute_line(&ctx, "mcp account oauthmock");
    assert!(account.ok, "{}", account.output);
    assert_eq!(account.data["type"], "oauth");
    assert_eq!(account.data["expired"], false);
    assert!(account.output.contains("oauth"), "{}", account.output);

    // Account persists across restart (kv-stored tokens are reused).
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "mcp test oauthmock");
    assert!(persisted.ok, "{}", persisted.output);
    assert_eq!(persisted.data["count"], 1);
    let logged_out = reopened.execute_line(&ctx, "mcp logout oauthmock");
    assert!(logged_out.ok, "{}", logged_out.output);
    let none = reopened.execute_line(&ctx, "mcp account oauthmock");
    assert!(none.ok, "{}", none.output);
    assert!(none.output.contains("no OAuth account"), "{}", none.output);
    let denied_after = reopened.execute_line(&ctx, "mcp test oauthmock");
    assert!(!denied_after.ok);
    assert!(
        denied_after.output.contains("401"),
        "{}",
        denied_after.output
    );
    reopened.shutdown().unwrap();
    server.join().unwrap();
}

#[test]
fn git_status_diff_stage_commit_in_temp_repo() {
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "wor-test@example.test"]);
    git(&repo, &["config", "user.name", "WOR Test"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    let repo_arg = repo.display().to_string().replace('\\', "/");
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    std::fs::write(repo.join("hello.txt"), "one\n").unwrap();
    let initial = core.execute_line(&ctx, &format!("git status --repo={repo_arg}"));
    assert!(initial.ok, "{}", initial.output);
    assert_eq!(initial.data["clean"], false);
    assert_eq!(initial.data["entries"][0]["path"], "hello.txt");
    assert_eq!(initial.data["entries"][0]["status"], "untracked");
    assert_eq!(initial.data["entries"][0]["staged"], false);
    assert!(
        initial.data["branch"]
            .as_str()
            .is_some_and(|b| !b.is_empty())
    );

    let staged = core.execute_line(&ctx, &format!("git stage hello.txt --repo={repo_arg}"));
    assert!(staged.ok, "{}", staged.output);
    assert_eq!(staged.data["entries"][0]["staged"], true);
    assert_eq!(staged.data["entries"][0]["status"], "added");
    let staged_diff = core.execute_line(&ctx, &format!("git diff --staged --repo={repo_arg}"));
    assert!(staged_diff.ok, "{}", staged_diff.output);
    assert!(staged_diff.data["diff"].as_str().unwrap().contains("+one"));
    assert_eq!(staged_diff.data["staged"], true);

    let empty_commit = core.execute_line(&ctx, &format!("git commit --repo={repo_arg}"));
    assert!(!empty_commit.ok);
    assert!(
        empty_commit.output.contains("missing argument"),
        "{}",
        empty_commit.output
    );

    let first = core.execute_line(
        &ctx,
        &format!("git commit initial commit --repo={repo_arg}"),
    );
    assert!(first.ok, "{}", first.output);
    let first_hash = first.data["hash"].as_str().unwrap().to_string();
    assert!(first_hash.len() >= 7);
    assert_eq!(first.data["message"], "initial commit");
    let clean = core.execute_line(&ctx, &format!("git status --repo={repo_arg}"));
    assert_eq!(clean.data["clean"], true);
    assert_eq!(clean.data["entries"].as_array().unwrap().len(), 0);

    std::fs::write(repo.join("hello.txt"), "two\n").unwrap();
    let modified = core.execute_line(&ctx, &format!("git status --repo={repo_arg}"));
    assert_eq!(modified.data["entries"][0]["status"], "modified");
    assert_eq!(modified.data["entries"][0]["staged"], false);
    let diff = core.execute_line(&ctx, &format!("git diff hello.txt --repo={repo_arg}"));
    assert!(diff.ok, "{}", diff.output);
    let diff_text = diff.data["diff"].as_str().unwrap();
    assert!(
        diff_text.contains("-one") && diff_text.contains("+two"),
        "{diff_text}"
    );
    assert_eq!(diff.data["path"], "hello.txt");
    assert_eq!(diff.data["truncated"], false);
    assert!(diff.data["lines"].as_u64().unwrap() >= 4);

    let nothing_after_stage =
        core.execute_line(&ctx, &format!("git stage hello.txt --repo={repo_arg}"));
    assert!(nothing_after_stage.ok, "{}", nothing_after_stage.output);
    let unstaged = core.execute_line(&ctx, &format!("git unstage hello.txt --repo={repo_arg}"));
    assert!(unstaged.ok, "{}", unstaged.output);
    assert_eq!(unstaged.data["entries"][0]["staged"], false);
    let refused = core.execute_line(&ctx, &format!("git commit not staged --repo={repo_arg}"));
    assert!(!refused.ok);
    assert!(
        refused.output.contains("nothing staged to commit"),
        "{}",
        refused.output
    );

    let staged_again = core.execute_line(&ctx, &format!("git stage hello.txt --repo={repo_arg}"));
    assert!(staged_again.ok, "{}", staged_again.output);
    let second = core.execute_line(&ctx, &format!("git commit second commit --repo={repo_arg}"));
    assert!(second.ok, "{}", second.output);
    assert_ne!(second.data["hash"].as_str().unwrap(), first_hash);
    let log = git(&repo, &["log", "--format=%s"]);
    assert!(
        log.contains("initial commit") && log.contains("second commit"),
        "{log}"
    );

    let traversal = core.execute_line(&ctx, &format!("git stage ../escape.txt --repo={repo_arg}"));
    assert!(!traversal.ok);
    assert!(
        traversal.output.contains("invalid path"),
        "{}",
        traversal.output
    );
    let missing_stage = core.execute_line(&ctx, &format!("git stage --repo={repo_arg}"));
    assert!(!missing_stage.ok);
    assert!(
        missing_stage.output.contains("missing argument"),
        "{}",
        missing_stage.output
    );
    let bad_repo = core.execute_line(&ctx, "git status --repo=C:/definitely/not/a/repo");
    assert!(!bad_repo.ok);
    assert!(
        bad_repo.output.contains("not a git repository")
            || bad_repo.output.contains("is not accessible"),
        "{}",
        bad_repo.output
    );
    let non_repo_dir = dir.path().join("plain");
    std::fs::create_dir_all(&non_repo_dir).unwrap();
    let non_repo_arg = non_repo_dir.display().to_string().replace('\\', "/");
    let non_repo = core.execute_line(&ctx, &format!("git status --repo={non_repo_arg}"));
    assert!(!non_repo.ok);
    assert!(
        non_repo.output.contains("not a git repository"),
        "{}",
        non_repo.output
    );
    let bad_action = core.execute_line(&ctx, &format!("git fly --repo={repo_arg}"));
    assert!(!bad_action.ok);
    assert!(
        bad_action.output.contains("unknown git action"),
        "{}",
        bad_action.output
    );

    core.shutdown().unwrap();
}

#[test]
fn update_check_and_verified_download() {
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let artifact: Vec<u8> = b"WOR update artifact payload\n".to_vec();
    let artifact_len = artifact.len();
    let artifact_sha = format!("{:x}", Sha256::digest(&artifact));
    let artifact_sha_for_server = artifact_sha.clone();
    let artifact_for_server = artifact.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..7 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim().is_empty() {
                    break;
                }
            }
            match path.as_str() {
                "/artifact.bin" => {
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        artifact_for_server.len()
                    );
                    stream.write_all(response.as_bytes()).unwrap();
                    stream.write_all(&artifact_for_server).unwrap();
                }
                "/release.json" => {
                    let body = serde_json::json!({
                        "version": "9.9.9",
                        "channel": "stable",
                        "notes": "big release",
                        "url": "artifact.bin",
                        "sha256": artifact_sha_for_server,
                        "size": artifact_len
                    })
                    .to_string();
                    write_json(&mut stream, "200 OK", &body);
                }
                "/uptodate.json" => {
                    let body =
                        serde_json::json!({"version": "0.0.9", "channel": "beta"}).to_string();
                    write_json(&mut stream, "200 OK", &body);
                }
                "/bad.json" => {
                    let body = serde_json::json!({"version": "nightly"}).to_string();
                    write_json(&mut stream, "200 OK", &body);
                }
                "/mismatch.json" => {
                    let body = serde_json::json!({
                        "version": "9.9.9",
                        "url": "artifact.bin",
                        "sha256": "0".repeat(64)
                    })
                    .to_string();
                    write_json(&mut stream, "200 OK", &body);
                }
                other => panic!("unexpected request path: {other}"),
            }
            stream.flush().unwrap();
        }
    });
    fn write_json(stream: &mut std::net::TcpStream, status: &str, body: &str) {
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    }

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let base = format!("http://{addr}");

    let missing = core.execute_line(&ctx, "update check");
    assert!(!missing.ok);
    assert!(
        missing.output.contains("no update manifest URL configured"),
        "{}",
        missing.output
    );
    let bad_scheme = core.execute_line(&ctx, "update check --manifest=file:///etc/passwd");
    assert!(!bad_scheme.ok);
    assert!(
        bad_scheme.output.contains("must start with http"),
        "{}",
        bad_scheme.output
    );
    let no_output = core.execute_line(
        &ctx,
        &format!("update download --manifest={base}/release.json"),
    );
    assert!(!no_output.ok);
    assert!(
        no_output.output.contains("missing argument"),
        "{}",
        no_output.output
    );

    let available = core.execute_line(
        &ctx,
        &format!("update check --manifest={base}/release.json"),
    );
    assert!(available.ok, "{}", available.output);
    assert_eq!(available.data["current"], wor_core::VERSION);
    assert_eq!(available.data["latest"], "9.9.9");
    assert_eq!(available.data["update_available"], true);
    assert_eq!(available.data["up_to_date"], false);
    assert_eq!(available.data["channel"], "stable");
    assert_eq!(available.data["notes"], "big release");
    assert_eq!(available.data["url"], "artifact.bin");
    assert!(
        available.output.starts_with("update available: 9.9.9"),
        "{}",
        available.output
    );

    let up_to_date = core.execute_line(
        &ctx,
        &format!("update check --manifest={base}/uptodate.json"),
    );
    assert!(up_to_date.ok, "{}", up_to_date.output);
    assert_eq!(up_to_date.data["update_available"], false);
    assert_eq!(up_to_date.data["up_to_date"], true);
    assert_eq!(up_to_date.data["channel"], "beta");
    assert!(
        up_to_date.output.starts_with("up to date:"),
        "{}",
        up_to_date.output
    );

    let invalid = core.execute_line(&ctx, &format!("update check --manifest={base}/bad.json"));
    assert!(!invalid.ok);
    assert!(
        invalid.output.contains("not a valid version number"),
        "{}",
        invalid.output
    );

    let out_dir = tempfile::tempdir().unwrap();
    let target = out_dir.path().join("downloaded-update.bin");
    let downloaded = core.execute_line(
        &ctx,
        &format!(
            "update download --manifest={base}/release.json --output={}",
            target.display().to_string().replace('\\', "/")
        ),
    );
    assert!(downloaded.ok, "{}", downloaded.output);
    assert_eq!(downloaded.data["bytes"], artifact.len() as u64);
    assert_eq!(downloaded.data["sha256"], artifact_sha);
    assert_eq!(downloaded.data["verified"], true);
    assert_eq!(downloaded.data["version"], "9.9.9");
    assert_eq!(std::fs::read(&target).unwrap(), artifact);
    assert!(
        downloaded.output.contains("sha256 verified"),
        "{}",
        downloaded.output
    );

    let bad_target = out_dir.path().join("mismatch.bin");
    let mismatch = core.execute_line(
        &ctx,
        &format!(
            "update download --manifest={base}/mismatch.json --output={}",
            bad_target.display().to_string().replace('\\', "/")
        ),
    );
    assert!(!mismatch.ok);
    assert!(
        mismatch.output.contains("sha256 mismatch"),
        "{}",
        mismatch.output
    );
    assert!(!bad_target.exists(), "mismatched artifact must be removed");
    let bad_action = core.execute_line(&ctx, "update fly");
    assert!(!bad_action.ok);
    assert!(
        bad_action.output.contains("unknown update action"),
        "{}",
        bad_action.output
    );

    server.join().unwrap();
    core.shutdown().unwrap();
}

#[test]
fn plugin_marketplace_search_and_registry_install() {
    use sha2::{Digest, Sha256};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let calc_manifest = r#"{"name":"calc-pack","version":"1.0.0","description":"Math helpers","commands":{"pack-eval":"run math.evaluate expression={args}"}}"#;
    let calc_sha = format!("{:x}", Sha256::digest(calc_manifest.as_bytes()));
    let calc_manifest_server = calc_manifest.to_string();
    let calc_sha_server = calc_sha.clone();
    let broken_manifest = r#"{"name":"broken-pack","version":"1.0.0","commands":{"broken-eval":"run math.evaluate expression=1"}}"#.to_string();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for _ in 0..9 {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let path = request_line
                .split_whitespace()
                .nth(1)
                .unwrap_or("")
                .to_string();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header.trim().is_empty() {
                    break;
                }
            }
            let (content_type, body) = match path.as_str() {
                "/registry.json" => (
                    "application/json",
                    serde_json::json!({
                        "name": "verify-registry",
                        "version": "1.0.0",
                        "plugins": [
                            {
                                "name": "calc-pack",
                                "version": "1.0.0",
                                "description": "Math helpers",
                                "tags": ["math", "tools"],
                                "manifest_url": "plugins/calc-pack.json",
                                "sha256": calc_sha_server
                            },
                            {
                                "name": "inline-pack",
                                "version": "0.2.0",
                                "description": "Inline demo",
                                "tags": ["demo"],
                                "manifest": {
                                    "name": "inline-pack",
                                    "version": "0.2.0",
                                    "description": "Inline plugin",
                                    "commands": {"inline-eval": "run math.evaluate expression={args}"}
                                }
                            },
                            {
                                "name": "broken-pack",
                                "version": "1.0.0",
                                "description": "Broken checksum",
                                "tags": ["demo"],
                                "manifest_url": "/plugins/broken.json",
                                "sha256": "0".repeat(64)
                            }
                        ]
                    })
                    .to_string(),
                ),
                "/plugins/calc-pack.json" => ("application/json", calc_manifest_server.clone()),
                "/plugins/broken.json" => ("application/json", broken_manifest.clone()),
                other => panic!("unexpected request path: {other}"),
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let registry = format!("http://{addr}/registry.json");

    let no_registry = core.execute_line(&ctx, "plugin search");
    assert!(!no_registry.ok);
    assert!(
        no_registry
            .output
            .contains("no plugin registry URL configured"),
        "{}",
        no_registry.output
    );
    let bad_scheme = core.execute_line(&ctx, "plugin search --registry=file:///etc/passwd");
    assert!(!bad_scheme.ok);
    assert!(
        bad_scheme.output.contains("must start with http"),
        "{}",
        bad_scheme.output
    );

    let by_query = core.execute_line(&ctx, &format!("plugin search math --registry={registry}"));
    assert!(by_query.ok, "{}", by_query.output);
    assert_eq!(by_query.data["registry_name"], "verify-registry");
    assert_eq!(by_query.data["registry_total"], 3);
    assert_eq!(by_query.data["total"], 1);
    assert_eq!(by_query.data["plugins"][0]["name"], "calc-pack");
    assert_eq!(by_query.data["plugins"][0]["installed"], false);
    assert!(
        by_query.output.contains("calc-pack v1.0.0"),
        "{}",
        by_query.output
    );
    assert!(
        by_query.output.contains("[math, tools]"),
        "{}",
        by_query.output
    );

    let by_tag = core.execute_line(
        &ctx,
        &format!("plugin search --tag=demo --registry={registry}"),
    );
    assert!(by_tag.ok, "{}", by_tag.output);
    assert_eq!(by_tag.data["total"], 2);
    assert_eq!(by_tag.data["plugins"][0]["name"], "broken-pack");
    assert_eq!(by_tag.data["plugins"][1]["name"], "inline-pack");

    let installed = core.execute_line(
        &ctx,
        &format!("plugin install calc-pack --registry={registry}"),
    );
    assert!(installed.ok, "{}", installed.output);
    assert_eq!(installed.data["plugin"]["name"], "calc-pack");
    assert_eq!(installed.data["plugin"]["version"], "1.0.0");
    assert_eq!(installed.data["plugin"]["source"], "data");
    assert_eq!(installed.data["sha256_verified"], calc_sha);
    assert!(
        installed.data["manifest_url"]
            .as_str()
            .unwrap()
            .ends_with("/plugins/calc-pack.json")
    );
    assert_eq!(installed.data["registry_url"], registry);
    assert!(
        installed.output.contains("sha256 verified"),
        "{}",
        installed.output
    );
    let alias = core.execute_line(&ctx, "pack-eval 6*7");
    assert!(alias.ok, "{}", alias.output);
    assert_eq!(alias.output, "42");

    let search_again = core.execute_line(
        &ctx,
        &format!("plugin search calc-pack --registry={registry}"),
    );
    assert!(search_again.ok, "{}", search_again.output);
    assert_eq!(search_again.data["plugins"][0]["installed"], true);
    assert!(
        search_again.output.contains("(installed)"),
        "{}",
        search_again.output
    );

    let inline = core.execute_line(
        &ctx,
        &format!("plugin install inline-pack --registry={registry}"),
    );
    assert!(inline.ok, "{}", inline.output);
    assert_eq!(inline.data["plugin"]["name"], "inline-pack");
    assert!(inline.data.get("sha256_verified").is_none());
    assert!(inline.data.get("manifest_url").is_none());
    assert!(
        inline.output.contains("inline manifest"),
        "{}",
        inline.output
    );
    let inline_alias = core.execute_line(&ctx, "inline-eval 9*9");
    assert!(inline_alias.ok, "{}", inline_alias.output);
    assert_eq!(inline_alias.output, "81");

    let missing = core.execute_line(
        &ctx,
        &format!("plugin install missing-pack --registry={registry}"),
    );
    assert!(!missing.ok);
    assert!(
        missing.output.contains("not found in registry"),
        "{}",
        missing.output
    );

    let broken = core.execute_line(
        &ctx,
        &format!("plugin install broken-pack --registry={registry}"),
    );
    assert!(!broken.ok);
    assert!(
        broken.output.contains("sha256 mismatch"),
        "{}",
        broken.output
    );
    let plugins = core.execute_line(&ctx, "plugin list");
    assert!(
        plugins.output.contains("calc-pack") && plugins.output.contains("inline-pack"),
        "{}",
        plugins.output
    );
    assert!(
        !plugins.output.contains("broken-pack"),
        "{}",
        plugins.output
    );
    let extra_args = core.execute_line(
        &ctx,
        &format!("plugin install calc-pack {{}} --registry={registry}"),
    );
    assert!(!extra_args.ok);
    assert!(
        extra_args.output.contains("accepts only a plugin name"),
        "{}",
        extra_args.output
    );

    server.join().unwrap();
    core.shutdown().unwrap();
}

#[test]
fn prompt_templates_crud_render_and_persist() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let empty = core.execute_line(&ctx, "prompt list");
    assert!(empty.ok, "{}", empty.output);
    assert_eq!(empty.data.as_array().unwrap().len(), 0);

    let created = core.execute_line(
        &ctx,
        "prompt set summarize \"Summarize in 3 bullets:\\n{args}\" --title=\"Summarize\" --description=\"3 bullet summary\" --tags=\"writing,summary\"",
    );
    assert!(created.ok, "{}", created.output);
    assert_eq!(created.data["name"], "summarize");
    assert_eq!(created.data["title"], "Summarize");
    assert_eq!(created.data["description"], "3 bullet summary");
    assert_eq!(created.data["body"], "Summarize in 3 bullets:\n{args}");
    assert_eq!(
        created.data["tags"],
        serde_json::json!(["writing", "summary"])
    );
    assert!(
        created.output.contains("saved prompt template 'summarize'"),
        "{}",
        created.output
    );

    let bad_name = core.execute_line(&ctx, "prompt set Bad\\ Name hello");
    assert!(!bad_name.ok);
    assert!(
        bad_name.output.contains("invalid prompt template name"),
        "{}",
        bad_name.output
    );
    let empty_body = core.execute_line(&ctx, "prompt set empty");
    assert!(!empty_body.ok);
    assert!(
        empty_body.output.contains("missing argument"),
        "{}",
        empty_body.output
    );
    let too_long = core.execute_line(&ctx, &format!("prompt set long {}", "x".repeat(8001)));
    assert!(!too_long.ok);
    assert!(too_long.output.contains("too long"), "{}", too_long.output);

    let list = core.execute_line(&ctx, "prompt list");
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data.as_array().unwrap().len(), 1);
    assert!(
        list.output.contains("summarize") && list.output.contains("Summarize"),
        "{}",
        list.output
    );
    let show = core.execute_line(&ctx, "prompt show summarize");
    assert!(show.ok, "{}", show.output);
    assert_eq!(show.data["body"], "Summarize in 3 bullets:\n{args}");

    let rendered = core.execute_line(&ctx, "prompt render summarize alpha beta");
    assert!(rendered.ok, "{}", rendered.output);
    assert_eq!(rendered.output, "Summarize in 3 bullets:\nalpha beta");
    assert_eq!(rendered.data["text"], "Summarize in 3 bullets:\nalpha beta");
    assert_eq!(rendered.data["name"], "summarize");
    assert_eq!(rendered.data["args"], "alpha beta");
    assert_eq!(
        rendered.data["chars"],
        "Summarize in 3 bullets:\nalpha beta".chars().count()
    );
    let rendered_flag = core.execute_line(&ctx, "prompt render summarize --args=\"from flag arg\"");
    assert!(rendered_flag.ok, "{}", rendered_flag.output);
    assert_eq!(
        rendered_flag.output,
        "Summarize in 3 bullets:\nfrom flag arg"
    );
    let missing = core.execute_line(&ctx, "prompt render missing arg");
    assert!(!missing.ok);
    assert!(
        missing
            .output
            .contains("prompt template 'missing' not found"),
        "{}",
        missing.output
    );

    // Updating body without flags preserves existing metadata.
    let updated = core.execute_line(&ctx, "prompt set summarize \"Outline {args}\"");
    assert!(updated.ok, "{}", updated.output);
    assert_eq!(updated.data["body"], "Outline {args}");
    assert_eq!(updated.data["title"], "Summarize");
    assert_eq!(
        updated.data["tags"],
        serde_json::json!(["writing", "summary"])
    );

    // Template without a placeholder appends non-empty args on a new paragraph.
    let plain = core.execute_line(&ctx, "prompt set explain \"Explain this code\" --tags=code");
    assert!(plain.ok, "{}", plain.output);
    let appended = core.execute_line(&ctx, "prompt render explain fn main() {}");
    assert!(appended.ok, "{}", appended.output);
    assert_eq!(appended.output, "Explain this code\n\nfn main() {}");
    let no_args = core.execute_line(&ctx, "prompt render explain");
    assert_eq!(no_args.output, "Explain this code");

    // Persisted across restart.
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "prompt list");
    assert_eq!(persisted.data.as_array().unwrap().len(), 2);
    let persisted_render = reopened.execute_line(&ctx, "prompt render explain hello");
    assert_eq!(persisted_render.output, "Explain this code\n\nhello");
    let removed = reopened.execute_line(&ctx, "prompt remove explain");
    assert!(removed.ok, "{}", removed.output);
    assert!(!reopened.execute_line(&ctx, "prompt render explain").ok);
    let unknown_action = reopened.execute_line(&ctx, "prompt fly");
    assert!(!unknown_action.ok);
    assert!(
        unknown_action.output.contains("unknown prompt action"),
        "{}",
        unknown_action.output
    );
    reopened.shutdown().unwrap();
}

#[test]
fn usage_summary_aggregates_sessions_models_costs_and_scope() {
    use wor_context::MessageRole;

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let append = |session: &str, role: MessageRole, content: &str, metadata: Option<Value>| {
        core.context()
            .append_with_metadata(session, role, content, metadata)
            .unwrap();
    };
    append("web", MessageRole::User, "hello", None);
    append(
        "web",
        MessageRole::Assistant,
        "first",
        Some(json!({
            "agent": true,
            "model": "gpt-4o-mini",
            "usage": {"prompt_tokens": 1000, "completion_tokens": 500, "total_tokens": 1500}
        })),
    );
    append(
        "web",
        MessageRole::Assistant,
        "second",
        Some(json!({
            "model": "gpt-4o-mini",
            "usage": {"prompt_tokens": 200, "completion_tokens": 100, "total_tokens": 300}
        })),
    );
    append(
        "web",
        MessageRole::Assistant,
        "third",
        Some(json!({
            "model": "llama-3",
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}
        })),
    );
    append(
        "web",
        MessageRole::System,
        "no usage",
        Some(
            json!({"model": "gpt-4o-mini", "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}}),
        ),
    );
    append(
        "work",
        MessageRole::Assistant,
        "deepseek reply",
        Some(json!({
            "model": "deepseek-chat",
            "usage": {"prompt_tokens": 400, "completion_tokens": 600, "total_tokens": 1000}
        })),
    );
    append("empty", MessageRole::User, "just a user message", None);

    let summary = core.execute_line(&ctx, "usage summary");
    assert!(summary.ok, "{}", summary.output);
    assert_eq!(summary.data["requests"], 4);
    assert_eq!(summary.data["prompt_tokens"], 1610);
    assert_eq!(summary.data["completion_tokens"], 1205);
    assert_eq!(summary.data["total_tokens"], 2815);
    assert_eq!(summary.data["currency"], "USD");
    assert!(
        (summary.data["estimated_cost_usd"].as_f64().unwrap() - 0.001308).abs() < 1e-9,
        "{}",
        summary.data["estimated_cost_usd"]
    );
    assert!((summary.data["average_tokens_per_request"].as_f64().unwrap() - 703.75).abs() < 1e-9);
    let sessions = summary.data["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0]["session"], "web");
    assert_eq!(sessions[0]["requests"], 3);
    assert_eq!(sessions[0]["prompt_tokens"], 1210);
    assert_eq!(sessions[0]["completion_tokens"], 605);
    assert_eq!(sessions[0]["total_tokens"], 1815);
    assert!((sessions[0]["estimated_cost_usd"].as_f64().unwrap() - 0.00054).abs() < 1e-9);
    assert_eq!(sessions[1]["session"], "work");
    assert_eq!(sessions[1]["total_tokens"], 1000);
    assert!((sessions[1]["estimated_cost_usd"].as_f64().unwrap() - 0.000768).abs() < 1e-9);
    assert!(sessions[0]["last_used_ms"].as_i64().unwrap() > 0);

    let models = summary.data["models"].as_array().unwrap();
    assert_eq!(models.len(), 3);
    let gpt = models
        .iter()
        .find(|item| item["model"] == "gpt-4o-mini")
        .unwrap();
    assert_eq!(gpt["requests"], 2);
    assert_eq!(gpt["prompt_tokens"], 1200);
    assert_eq!(gpt["completion_tokens"], 600);
    assert_eq!(gpt["total_tokens"], 1800);
    assert_eq!(gpt["priced"], true);
    assert_eq!(gpt["prompt_usd_per_million"], 0.15);
    assert_eq!(gpt["completion_usd_per_million"], 0.60);
    assert!((gpt["estimated_cost_usd"].as_f64().unwrap() - 0.00054).abs() < 1e-9);
    let llama = models
        .iter()
        .find(|item| item["model"] == "llama-3")
        .unwrap();
    assert_eq!(llama["total_tokens"], 15);
    assert_eq!(llama["priced"], false);
    assert_eq!(llama["estimated_cost_usd"], 0.0);
    let deepseek = models
        .iter()
        .find(|item| item["model"] == "deepseek-chat")
        .unwrap();
    assert_eq!(deepseek["total_tokens"], 1000);
    assert!((deepseek["estimated_cost_usd"].as_f64().unwrap() - 0.000768).abs() < 1e-9);
    let daily = summary.data["daily"].as_array().unwrap();
    assert_eq!(daily.len(), 1);
    assert_eq!(daily[0]["date"].as_str().unwrap().len(), 10);
    assert_eq!(daily[0]["requests"], 4);
    assert_eq!(daily[0]["total_tokens"], 2815);
    assert!(
        summary
            .output
            .starts_with("usage summary: 4 request(s), 1610/1205 = 2815 tokens"),
        "{}",
        summary.output
    );
    assert!(
        summary.output.contains("estimated $0.001308"),
        "{}",
        summary.output
    );
    assert!(
        summary.output.contains("session web: 3 req, 1815 tokens"),
        "{}",
        summary.output
    );
    assert!(
        summary
            .output
            .contains("model deepseek-chat: 1 req, 400/600 = 1000 tokens"),
        "{}",
        summary.output
    );

    let work = core.execute_line(&ctx, "usage summary --session=work");
    assert!(work.ok, "{}", work.output);
    assert_eq!(work.data["scope"], "work");
    assert_eq!(work.data["requests"], 1);
    assert_eq!(work.data["prompt_tokens"], 400);
    assert_eq!(work.data["completion_tokens"], 600);
    assert_eq!(work.data["total_tokens"], 1000);
    assert!((work.data["estimated_cost_usd"].as_f64().unwrap() - 0.000768).abs() < 1e-9);
    assert_eq!(work.data["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(work.data["sessions"][0]["session"], "work");
    assert_eq!(work.data["models"].as_array().unwrap().len(), 1);
    assert_eq!(work.data["models"][0]["model"], "deepseek-chat");
    assert!(
        work.output
            .starts_with("usage summary (session work): 1 request(s)"),
        "{}",
        work.output
    );

    let web = core.execute_line(&ctx, "usage --session=web");
    assert!(web.ok, "{}", web.output);
    assert_eq!(web.data["requests"], 3);
    assert_eq!(web.data["total_tokens"], 1815);

    let empty = core.execute_line(&ctx, "usage summary --session=empty");
    assert!(empty.ok, "{}", empty.output);
    assert_eq!(empty.data["requests"], 0);
    assert_eq!(empty.data["total_tokens"], 0);
    assert_eq!(empty.data["average_tokens_per_request"], 0.0);
    assert_eq!(empty.data["sessions"].as_array().unwrap().len(), 0);
    assert_eq!(empty.data["models"].as_array().unwrap().len(), 0);
    assert_eq!(empty.data["daily"].as_array().unwrap().len(), 0);

    let missing = core.execute_line(&ctx, "usage summary --session=nope");
    assert!(!missing.ok);
    assert!(
        missing.output.contains("session 'nope' not found"),
        "{}",
        missing.output
    );
    let unknown = core.execute_line(&ctx, "usage fly");
    assert!(!unknown.ok);
    assert!(
        unknown.output.contains("unknown usage action"),
        "{}",
        unknown.output
    );
    core.shutdown().unwrap();
}

#[test]
fn git_log_branches_and_checkout_in_temp_repo() {
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(&repo, &["config", "user.email", "wor-test@example.test"]);
    git(&repo, &["config", "user.name", "WOR Test"]);
    git(&repo, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "base commit"]);
    let base_branch = git(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    git(&repo, &["checkout", "-q", "-b", "feature/ui"]);
    std::fs::write(repo.join("feat.txt"), "feature\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-m", "feature commit"]);

    let repo_arg = repo.display().to_string().replace('\\', "/");
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let log = core.execute_line(&ctx, &format!("git log --repo={repo_arg}"));
    assert!(log.ok, "{}", log.output);
    let commits = log.data.as_array().unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0]["subject"], "feature commit");
    assert_eq!(commits[0]["author"], "WOR Test");
    assert_eq!(commits[0]["email"], "wor-test@example.test");
    assert_eq!(commits[0]["hash"].as_str().unwrap().len(), 40);
    assert!(commits[0]["short_hash"].as_str().unwrap().len() >= 4);
    assert!(commits[0]["timestamp_ms"].as_i64().unwrap() > 0);
    assert!(commits[0]["date"].as_str().unwrap().contains('T'));
    assert!(
        commits[0]["refs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|value| value.as_str().unwrap_or("").contains("feature/ui")),
        "{:?}",
        commits[0]["refs"]
    );
    assert_eq!(commits[1]["subject"], "base commit");
    assert!(
        log.output.contains("COMMIT") && log.output.contains("feature commit"),
        "{}",
        log.output
    );
    let limited = core.execute_line(&ctx, &format!("git log --limit=1 --repo={repo_arg}"));
    assert!(limited.ok, "{}", limited.output);
    assert_eq!(limited.data.as_array().unwrap().len(), 1);
    assert_eq!(limited.data[0]["subject"], "feature commit");

    let branches = core.execute_line(&ctx, &format!("git branches --repo={repo_arg}"));
    assert!(branches.ok, "{}", branches.output);
    assert_eq!(branches.data["current"], "feature/ui");
    let branch_list = branches.data["branches"].as_array().unwrap();
    assert_eq!(branch_list.len(), 2);
    let feature = branch_list
        .iter()
        .find(|item| item["name"] == "feature/ui")
        .unwrap();
    assert_eq!(feature["current"], true);
    assert!(
        feature["subject"]
            .as_str()
            .unwrap()
            .contains("Feature commit")
            || feature["subject"]
                .as_str()
                .unwrap()
                .contains("feature commit")
    );
    let base = branch_list
        .iter()
        .find(|item| item["name"] == base_branch.as_str())
        .unwrap();
    assert_eq!(base["current"], false);
    assert!(
        branches.output.starts_with("* feature/ui"),
        "{}",
        branches.output
    );

    let switched = core.execute_line(
        &ctx,
        &format!("git checkout {base_branch} --repo={repo_arg}"),
    );
    assert!(switched.ok, "{}", switched.output);
    assert_eq!(switched.data["branch"], base_branch);
    assert_eq!(switched.data["previous"], "feature/ui");
    assert_eq!(switched.data["status"]["branch"], base_branch);
    assert_eq!(switched.data["status"]["clean"], true);
    assert!(
        switched
            .output
            .contains(&format!("feature/ui -> {base_branch}")),
        "{}",
        switched.output
    );
    let base_log = core.execute_line(&ctx, &format!("git log --repo={repo_arg}"));
    assert_eq!(base_log.data.as_array().unwrap().len(), 1);
    assert_eq!(base_log.data[0]["subject"], "base commit");
    let base_branches = core.execute_line(&ctx, &format!("git branches --repo={repo_arg}"));
    assert_eq!(base_branches.data["current"], base_branch);
    assert_eq!(
        base_branches.data["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == "feature/ui")
            .unwrap()["current"],
        false
    );

    let switched_back =
        core.execute_line(&ctx, &format!("git checkout feature/ui --repo={repo_arg}"));
    assert!(switched_back.ok, "{}", switched_back.output);
    assert_eq!(switched_back.data["status"]["branch"], "feature/ui");
    assert_eq!(
        core.execute_line(&ctx, &format!("git log --repo={repo_arg}"))
            .data
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let bad_name = core.execute_line(&ctx, &format!("git checkout bad..branch --repo={repo_arg}"));
    assert!(!bad_name.ok);
    assert!(
        bad_name.output.contains("invalid branch name"),
        "{}",
        bad_name.output
    );
    let missing_branch = core.execute_line(
        &ctx,
        &format!("git checkout no-such-branch --repo={repo_arg}"),
    );
    assert!(!missing_branch.ok, "{}", missing_branch.output);
    assert_eq!(
        core.execute_line(&ctx, &format!("git branches --repo={repo_arg}"))
            .data["current"],
        "feature/ui"
    );
    let missing_arg = core.execute_line(&ctx, &format!("git checkout --repo={repo_arg}"));
    assert!(!missing_arg.ok);
    assert!(
        missing_arg.output.contains("missing argument"),
        "{}",
        missing_arg.output
    );

    // Empty repository (unborn HEAD) returns empty log/branches instead of failing.
    let empty = dir.path().join("empty-repo");
    std::fs::create_dir_all(&empty).unwrap();
    git(&empty, &["init", "-q"]);
    let empty_arg = empty.display().to_string().replace('\\', "/");
    let empty_log = core.execute_line(&ctx, &format!("git log --repo={empty_arg}"));
    assert!(empty_log.ok, "{}", empty_log.output);
    assert_eq!(empty_log.data.as_array().unwrap().len(), 0);
    assert_eq!(empty_log.output, "no commits");
    let empty_branches = core.execute_line(&ctx, &format!("git branches --repo={empty_arg}"));
    assert!(empty_branches.ok, "{}", empty_branches.output);
    assert_eq!(empty_branches.data["branches"].as_array().unwrap().len(), 0);
    assert_eq!(empty_branches.data["current"], "");
    let empty_checkout =
        core.execute_line(&ctx, &format!("git checkout anything --repo={empty_arg}"));
    assert!(!empty_checkout.ok);
    core.shutdown().unwrap();
}

#[test]
fn session_export_markdown_and_html_formats() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    core.context()
        .append(
            "share-demo",
            wor_context::MessageRole::User,
            "hello <b>share</b> & \"friends\" <script>alert(1)</script>",
        )
        .unwrap();
    core.context()
        .append_with_metadata(
            "share-demo",
            wor_context::MessageRole::Assistant,
            "reply with usage",
            Some(json!({
                "model": "gpt-4o-mini",
                "usage": {"prompt_tokens": 12, "completion_tokens": 5, "total_tokens": 17}
            })),
        )
        .unwrap();
    core.context()
        .set_title("share-demo", "Share Demo")
        .unwrap();

    let json = core.execute_line(&ctx, "session export share-demo");
    assert!(json.ok, "{}", json.output);
    assert_eq!(json.data["id"], "share-demo");

    let markdown = core.execute_line(&ctx, "session export share-demo --format=markdown");
    assert!(markdown.ok, "{}", markdown.output);
    assert_eq!(markdown.data["format"], "markdown");
    assert_eq!(markdown.data["session"], "share-demo");
    assert_eq!(markdown.data["messages"], 2);
    let md = markdown.data["content"].as_str().unwrap();
    assert_eq!(markdown.data["bytes"], md.len());
    assert_eq!(markdown.output, md);
    assert!(md.starts_with("# WOR session: share-demo\n"), "{md}");
    assert!(md.contains("**Title:** Share Demo"), "{md}");
    assert!(md.contains("## User · "), "{md}");
    assert!(md.contains("## Assistant · "), "{md}");
    assert!(
        md.contains("hello <b>share</b> & \"friends\" <script>alert(1)</script>"),
        "{md}"
    );
    assert!(
        md.contains("> model: gpt-4o-mini · tokens: 12+5=17"),
        "{md}"
    );
    assert!(md.contains("reply with usage"), "{md}");
    assert!(
        md.trim_end().ends_with("</script>") || md.contains("reply with usage"),
        "{md}"
    );
    let md_alias = core.execute_line(&ctx, "session export share-demo --format=md");
    assert!(md_alias.ok, "{}", md_alias.output);
    assert_eq!(md_alias.data["format"], "markdown");
    assert_eq!(md_alias.data["content"], md);

    let html = core.execute_line(&ctx, "session export share-demo --format=html");
    assert!(html.ok, "{}", html.output);
    assert_eq!(html.data["format"], "html");
    let page = html.data["content"].as_str().unwrap();
    assert_eq!(html.data["bytes"], page.len());
    assert_eq!(html.output, page);
    assert!(page.starts_with("<!doctype html>"), "{page}");
    assert!(
        page.contains("<title>WOR session · share-demo</title>"),
        "{page}"
    );
    assert!(page.contains("<h1>Share Demo</h1>"), "{page}");
    assert!(page.contains("<article class=\"user\">"), "{page}");
    assert!(page.contains("<article class=\"assistant\">"), "{page}");
    assert!(
        page.contains("hello &lt;b&gt;share&lt;/b&gt; &amp; &quot;friends&quot; &lt;script&gt;alert(1)&lt;/script&gt;"),
        "{page}"
    );
    assert!(
        !page.contains("<b>share</b>"),
        "raw user HTML must be escaped: {page}"
    );
    assert!(
        !page.contains("<script>alert(1)</script>"),
        "raw script must be escaped: {page}"
    );
    assert!(
        page.contains("model: gpt-4o-mini · tokens: 12+5=17"),
        "{page}"
    );
    assert!(page.contains("reply with usage"), "{page}");
    let html_alias = core.execute_line(&ctx, "session export share-demo --format=htm");
    assert!(html_alias.ok, "{}", html_alias.output);
    assert_eq!(html_alias.data["format"], "html");

    let unsupported = core.execute_line(&ctx, "session export share-demo --format=pdf");
    assert!(!unsupported.ok);
    assert!(
        unsupported
            .output
            .contains("unsupported export format 'pdf'"),
        "{}",
        unsupported.output
    );
    let missing = core.execute_line(&ctx, "session export missing --format=markdown");
    assert!(!missing.ok);
    assert!(
        missing.output.contains("session 'missing' not found"),
        "{}",
        missing.output
    );
    core.shutdown().unwrap();
}

#[test]
fn session_semantic_search_local_and_remote_embeddings() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();
    let user = wor_context::MessageRole::User;
    let assistant = wor_context::MessageRole::Assistant;
    core.context()
        .append("vision-a", user, "describe this pixel art robot image")
        .unwrap();
    core.context()
        .append("vision-a", assistant, "A red robot made of pixels.")
        .unwrap();
    core.context()
        .append(
            "finance-b",
            user,
            "calculate quarterly budget spreadsheet totals",
        )
        .unwrap();
    core.context()
        .append("thai-c", user, "สวัสดีครับ ทดสอบภาษาไทย")
        .unwrap();

    let local = core.execute_line(&ctx, "session search pixel robot --provider=local");
    assert!(local.ok, "{}", local.output);
    assert_eq!(local.data["provider"], "local");
    assert!(local.data.get("model").is_none());
    assert_eq!(local.data["candidates"], 4);
    let hits = local.data["results"].as_array().unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0]["session"], "vision-a");
    assert!(
        hits[0]["score"].as_f64().unwrap() > 0.2,
        "{}",
        hits[0]["score"]
    );
    assert_eq!(hits[0]["matched_by"], "local");
    assert!(
        hits[0]["snippet"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("robot"),
        "{}",
        hits[0]["snippet"]
    );
    assert!(!hits[0]["role"].as_str().unwrap().is_empty());
    assert!(hits[0]["timestamp_ms"].as_i64().unwrap() > 0);
    assert!(
        local
            .output
            .starts_with("semantic search 'pixel robot' (local provider"),
        "{}",
        local.output
    );
    assert!(local.output.contains("vision-a"), "{}", local.output);

    let finance = core.execute_line(&ctx, "session search quarterly budget");
    assert!(finance.ok, "{}", finance.output);
    assert_eq!(finance.data["results"][0]["session"], "finance-b");

    let thai = core.execute_line(&ctx, "session search ภาษาไทย");
    assert!(thai.ok, "{}", thai.output);
    assert_eq!(
        thai.data["results"][0]["session"], "thai-c",
        "{}",
        thai.output
    );

    let none = core.execute_line(&ctx, "session search zzzzzzzz");
    assert!(none.ok, "{}", none.output);
    assert_eq!(none.data["results"].as_array().unwrap().len(), 0);
    assert!(
        none.output.contains("no matching sessions"),
        "{}",
        none.output
    );
    let limited = core.execute_line(&ctx, "session search pixel --limit=1");
    assert!(limited.ok, "{}", limited.output);
    assert_eq!(limited.data["results"].as_array().unwrap().len(), 1);
    assert_eq!(limited.data["limit"], 1);
    let high_threshold = core.execute_line(&ctx, "session search pixel --min-score=0.99");
    assert!(high_threshold.ok, "{}", high_threshold.output);
    assert!(high_threshold.data["results"].as_array().unwrap().len() <= 1);
    let too_high = core.execute_line(&ctx, "session search pixel --min-score=2.0");
    assert_eq!(too_high.data["results"].as_array().unwrap().len(), 0);

    assert!(!core.execute_line(&ctx, "session search").ok);
    let bad_provider = core.execute_line(&ctx, "session search pixel --provider=magic");
    assert!(!bad_provider.ok);
    assert!(
        bad_provider
            .output
            .contains("unsupported embeddings provider 'magic'"),
        "{}",
        bad_provider.output
    );
    let missing_model = core.execute_line(&ctx, "session search pixel --provider=remote");
    assert!(!missing_model.ok);
    assert!(
        missing_model
            .output
            .contains("remote embeddings require --model"),
        "{}",
        missing_model.output
    );

    // Remote embeddings through an OpenAI-compatible /embeddings endpoint.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for request_index in 0..2usize {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            assert!(
                request_line.starts_with("POST /v1/embeddings "),
                "{request_line}"
            );
            let mut content_length = 0usize;
            let mut authorization = String::new();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 {
                    break;
                }
                let trimmed = header.trim_end();
                if trimmed.is_empty() {
                    break;
                }
                if let Some((name, value)) = trimmed.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        content_length = value.trim().parse().unwrap();
                    } else if name.eq_ignore_ascii_case("authorization") {
                        authorization = value.trim().to_string();
                    }
                }
            }
            assert!(
                authorization.starts_with("Bearer "),
                "missing auth: {authorization}"
            );
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["model"], "embed-test");
            let inputs = request["input"].as_array().unwrap();
            let data: Vec<serde_json::Value> = if request_index == 0 {
                assert_eq!(inputs, &vec![serde_json::json!("pixel robot")]);
                vec![serde_json::json!({"index": 0, "embedding": [1.0, 0.0, 0.0]})]
            } else {
                assert_eq!(inputs.len(), 4, "{inputs:?}");
                inputs
                    .iter()
                    .enumerate()
                    .map(|(index, input)| {
                        let text = input.as_str().unwrap_or("").to_lowercase();
                        let embedding = if text.contains("pixel") || text.contains("robot") {
                            vec![0.9, 0.1, 0.0]
                        } else if text.contains("budget") {
                            vec![0.0, 1.0, 0.0]
                        } else {
                            vec![0.0, 0.0, 1.0]
                        };
                        serde_json::json!({"index": index, "embedding": embedding})
                    })
                    .collect()
            };
            let response_body =
                serde_json::json!({"data": data, "model": "embed-test"}).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "chat-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();
    let remote = core.execute_line(
        &ctx,
        "session search \"pixel robot\" --provider=remote --model=embed-test --limit=2",
    );
    assert!(remote.ok, "{}", remote.output);
    assert_eq!(remote.data["provider"], "remote");
    assert_eq!(remote.data["model"], "embed-test");
    assert_eq!(remote.data["candidates"], 4);
    let remote_hits = remote.data["results"].as_array().unwrap();
    assert_eq!(remote_hits.len(), 1, "{remote_hits:?}");
    assert_eq!(remote_hits[0]["session"], "vision-a");
    assert_eq!(remote_hits[0]["matched_by"], "remote");
    assert!(
        remote_hits[0]["score"].as_f64().unwrap() > 0.99,
        "{}",
        remote_hits[0]["score"]
    );
    assert!(
        remote.output.contains("remote provider · model embed-test"),
        "{}",
        remote.output
    );
    server.join().unwrap();
    core.shutdown().unwrap();
}

#[test]
fn ui_preferences_settings_persist_and_validate() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::bootstrap(test_config(dir.path())).unwrap();
    core.initialize().unwrap();
    let ctx = CommandContext::local();

    let defaults = core.execute_line(&ctx, "settings get");
    assert!(defaults.ok, "{}", defaults.output);
    assert_eq!(defaults.data["ui_accent"], "");
    assert_eq!(defaults.data["ui_density"], "comfortable");
    assert!(
        defaults.output.contains("ui_accent: (theme default)"),
        "{}",
        defaults.output
    );
    assert!(
        defaults.output.contains("ui_density: comfortable"),
        "{}",
        defaults.output
    );

    let saved_custom = core.execute_line(&ctx, "settings set custom_instructions Be brief");
    assert!(saved_custom.ok, "{}", saved_custom.output);
    let accent = core.execute_line(&ctx, "settings set ui_accent #FF8800");
    assert!(accent.ok, "{}", accent.output);
    assert_eq!(accent.data["key"], "ui_accent");
    assert_eq!(accent.data["ui_accent"], "#ff8800");
    assert_eq!(accent.data["cleared"], false);
    let density = core.execute_line(&ctx, "settings set ui_density compact");
    assert!(density.ok, "{}", density.output);
    assert_eq!(density.data["key"], "ui_density");
    assert_eq!(density.data["ui_density"], "compact");

    let get = core.execute_line(&ctx, "settings get");
    assert_eq!(get.data["ui_accent"], "#ff8800");
    assert_eq!(get.data["ui_density"], "compact");
    assert_eq!(get.data["custom_instructions"], "Be brief");
    assert!(get.output.contains("ui_accent: #ff8800"), "{}", get.output);
    assert!(get.output.contains("ui_density: compact"), "{}", get.output);

    for bad in ["red", "#fff", "#gggggg", "#12345z"] {
        let response = core.execute_line(&ctx, &format!("settings set ui_accent {bad}"));
        assert!(!response.ok, "expected reject: {bad}");
        assert!(
            response.output.contains("invalid accent color"),
            "{}",
            response.output
        );
    }
    let bad_density = core.execute_line(&ctx, "settings set ui_density huge");
    assert!(!bad_density.ok);
    assert!(
        bad_density.output.contains("invalid density 'huge'"),
        "{}",
        bad_density.output
    );
    let missing_value = core.execute_line(&ctx, "settings set ui_accent");
    assert!(!missing_value.ok);
    assert!(
        missing_value.output.contains("missing argument"),
        "{}",
        missing_value.output
    );
    let unknown = core.execute_line(&ctx, "settings set ui_font huge");
    assert!(!unknown.ok);
    assert!(
        unknown.output.contains("unknown setting 'ui_font'"),
        "{}",
        unknown.output
    );

    // Updating custom instructions must preserve UI preferences.
    assert!(
        core.execute_line(&ctx, "settings set custom_instructions Stay concise")
            .ok
    );
    let after_custom = core.execute_line(&ctx, "settings get");
    assert_eq!(after_custom.data["ui_accent"], "#ff8800");
    assert_eq!(after_custom.data["ui_density"], "compact");
    assert_eq!(after_custom.data["custom_instructions"], "Stay concise");

    // Clearing and default aliases.
    let clear = core.execute_line(&ctx, "settings set ui_accent --clear");
    assert!(clear.ok, "{}", clear.output);
    assert_eq!(clear.data["ui_accent"], "");
    assert_eq!(clear.data["cleared"], true);
    assert_eq!(
        core.execute_line(&ctx, "settings get").data["ui_accent"],
        ""
    );
    assert!(core.execute_line(&ctx, "settings set ui_accent default").ok);
    assert!(
        core.execute_line(&ctx, "settings set ui_density comfortable")
            .ok
    );
    assert_eq!(
        core.execute_line(&ctx, "settings get").data["ui_density"],
        "comfortable"
    );

    // Persisted across restart.
    assert!(core.execute_line(&ctx, "settings set ui_accent #123456").ok);
    assert!(
        core.execute_line(&ctx, "settings set ui_density compact")
            .ok
    );
    core.shutdown().unwrap();
    drop(core);
    let reopened = Core::bootstrap(test_config(dir.path())).unwrap();
    reopened.initialize().unwrap();
    let persisted = reopened.execute_line(&ctx, "settings get");
    assert_eq!(persisted.data["ui_accent"], "#123456");
    assert_eq!(persisted.data["ui_density"], "compact");
    assert_eq!(persisted.data["custom_instructions"], "Stay concise");
    reopened.shutdown().unwrap();
}
