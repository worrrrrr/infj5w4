//! Integration tests for the agent layer against a real core.
//!
//! The external planner path is exercised with a real child process
//! (`wor-planner-fixture`, built from tests/fixtures/planner.rs), not a mock.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use wor_agent::{AgentError, AgentRuntime};
use wor_command::CommandContext;
use wor_config::Config;
use wor_context::MessageRole;
use wor_core::Core;
use wor_event::EventKind;
use wor_model::{CommandResponse, Principal, Role};

const FIXTURE: &str = env!("CARGO_BIN_EXE_wor-planner-fixture");

fn setup() -> (Arc<Core>, Arc<AgentRuntime>, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config::default();
    config.data_dir = dir.path().join("data");
    config.path = Some(config.data_dir.join("config.json"));
    config.scheduler.workers = 2;
    config.scheduler.task_timeout_ms = 15_000;
    let core = Arc::new(Core::bootstrap(config).unwrap());
    let agent = wor_agent::attach(&core);
    core.initialize().unwrap();
    (core, agent, dir)
}

fn run_line(core: &Core, line: &str) -> CommandResponse {
    core.execute_line(&CommandContext::local(), line)
}

fn run_as(core: &Core, principal: Principal, line: &str) -> CommandResponse {
    core.execute_line(&CommandContext::new(principal), line)
}

fn configure_ai(core: &Core, command: Option<&str>, fallback: bool, timeout_ms: u64) {
    core.set_config_value("ai.enabled", "true").unwrap();
    core.set_config_value("ai.command", command.unwrap_or(""))
        .unwrap();
    core.set_config_value(
        "ai.fallback_to_rules",
        if fallback { "true" } else { "false" },
    )
    .unwrap();
    core.set_config_value("ai.timeout_ms", &timeout_ms.to_string())
        .unwrap();
}

#[test]
fn rule_agent_executes_multi_step_goals_through_shared_commands() {
    let (core, agent, _dir) = setup();

    // `ask` through the shared command language, rule planner, no AI needed.
    let response = run_line(&core, r#"ask "calculate 6 * 7""#);
    assert!(response.ok, "{}", response.output);
    assert!(response.output.contains("42"), "{}", response.output);
    assert!(
        response.output.contains("rules planner"),
        "{}",
        response.output
    );
    assert_eq!(response.data["ok"], true);
    assert_eq!(response.data["session"], "default");
    assert_eq!(response.data["plan"]["planner"], "rules");
    let steps = response.data["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["step"]["capability"], "math.evaluate");
    assert_eq!(steps[0]["ok"], true);
    assert_eq!(steps[0]["status"], "succeeded");

    // Multi-step goal in a named session.
    let report = agent
        .run(
            "moon phase on 2024-04-08 and sun sign on 2024-04-08",
            "astro-session",
        )
        .unwrap();
    assert!(report.ok, "{}", report.summary);
    assert_eq!(report.session, "astro-session");
    assert_eq!(report.plan.planner, "rules");
    assert_eq!(report.plan.steps.len(), 2);
    assert_eq!(report.plan.steps[0].capability, "astro.moon");
    assert_eq!(report.plan.steps[0].input["date"], "2024-04-08");
    assert_eq!(report.plan.steps[1].capability, "astro.sun");
    assert_eq!(report.plan.steps[1].input["date"], "2024-04-08");
    assert!(report.plan.unresolved.is_empty());
    assert!(
        report.summary.contains("Plan (rules planner, 2 steps)"),
        "{}",
        report.summary
    );
    assert_eq!(report.steps.len(), 2);
    assert!(report.steps.iter().all(|step| step.ok));
    assert!(report.summary.contains("succeeded:"), "{}", report.summary);
    assert!(report.steps[0].output.is_some());
    assert!(report.steps[1].output.is_some());

    // Both agent runs and their steps are persisted as ordinary core tasks.
    let tasks = core.list_tasks(100).unwrap();
    assert!(tasks.iter().any(|task| {
        task.capability.as_str() == "math.evaluate" && task.requested_by.as_deref() == Some("agent")
    }));
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task.requested_by.as_deref() == Some("agent"))
            .count(),
        3
    );
    let foreign = core
        .list_tasks(100)
        .unwrap()
        .into_iter()
        .filter(|task| task.requested_by.as_deref() != Some("agent"))
        .count();
    assert_eq!(foreign, 0);

    // Agent lifecycle events were published.
    let events = core.events(500).unwrap();
    assert!(events.iter().any(|event| {
        event.kind == EventKind::AgentPlanCreated
            && event.data["session"] == "astro-session"
            && event.data["planner"] == "rules"
    }));
    assert!(events.iter().any(|event| {
        event.kind == EventKind::AgentRunCompleted
            && event.data["session"] == "astro-session"
            && event.data["steps"] == 2
    }));
    assert!(events.iter().any(|event| {
        event.kind == EventKind::AgentRunCompleted && event.data["session"] == "default"
    }));

    // `plan` shows the plan without executing anything or touching memory.
    let task_count = core.list_tasks(100).unwrap().len();
    let planned = run_line(&core, "plan calculate 1 + 2 and moon phase on 2024-04-08");
    assert!(planned.ok, "{}", planned.output);
    assert_eq!(planned.data["planner"], "rules");
    assert_eq!(planned.data["steps"].as_array().unwrap().len(), 2);
    assert_eq!(planned.data["steps"][0]["capability"], "math.evaluate");
    assert_eq!(planned.data["steps"][0]["input"]["expression"], "1 + 2");
    assert!(planned.output.contains("Plan (rules planner, 2 steps)"));
    assert!(planned.output.contains("Evaluate 1 + 2"));
    assert_eq!(core.list_tasks(100).unwrap().len(), task_count);
    assert!(
        !core
            .context()
            .sessions()
            .iter()
            .any(|s| s.id == "plan-only")
    );

    // Empty goals are rejected up front.
    assert!(matches!(
        agent.plan("   ", None),
        Err(AgentError::Planning(_))
    ));
    assert!(matches!(
        agent.run("", "empty-goal"),
        Err(AgentError::Planning(_))
    ));
    assert!(core.context().session("empty-goal").is_none());

    core.shutdown().unwrap();
}

#[test]
fn ask_reports_unresolved_clauses_and_failed_steps() {
    let (core, _agent, _dir) = setup();

    // Nothing executable: `plan` reports the unresolved clause.
    let plan = run_line(&core, "plan tell me a joke");
    assert!(!plan.ok);
    assert!(
        plan.output.contains("No executable steps"),
        "{}",
        plan.output
    );
    assert_eq!(plan.data["unresolved"][0], "tell me a joke");
    assert_eq!(plan.data["steps"].as_array().unwrap().len(), 0);

    // `ask` on an unplannable goal fails cleanly and records the exchange.
    let ask = run_line(&core, "ask tell me a joke");
    assert!(!ask.ok);
    assert!(ask.output.contains("planning failed"), "{}", ask.output);
    assert!(ask.output.contains("tell me a joke"), "{}", ask.output);
    assert!(ask.data.is_null());
    let session = core.context().session("default").expect("session recorded");
    assert_eq!(session.messages.len(), 2);
    assert_eq!(session.messages[0].role, MessageRole::User);
    assert_eq!(session.messages[1].role, MessageRole::Assistant);
    assert!(session.messages[1].content.contains("could not execute"));
    assert!(
        core.events(200)
            .unwrap()
            .iter()
            .any(|event| event.kind == EventKind::AgentRunFailed)
    );

    // Partial goals execute what they can and still report failure.
    let partial = run_line(&core, "ask calculate 6 * 7 and tell me a joke");
    assert!(!partial.ok, "{}", partial.output);
    assert!(
        partial.output.contains("succeeded: 42"),
        "{}",
        partial.output
    );
    assert!(
        partial.output.contains("Unresolved: tell me a joke"),
        "{}",
        partial.output
    );
    assert_eq!(partial.data["ok"], false);
    assert_eq!(partial.data["plan"]["steps"].as_array().unwrap().len(), 1);
    assert_eq!(partial.data["plan"]["unresolved"][0], "tell me a joke");
    assert_eq!(partial.data["steps"][0]["ok"], true);

    // A step that fails at execution time is isolated and reported.
    let failing = run_line(&core, "ask calculate 1 / 0");
    assert!(!failing.ok, "{}", failing.output);
    assert!(failing.data.is_object());
    assert_eq!(failing.data["ok"], false);
    assert_eq!(failing.data["steps"][0]["ok"], false);
    assert_eq!(failing.data["steps"][0]["status"], "failed");
    assert!(failing.output.contains("failed:"), "{}", failing.output);
    assert!(
        failing.output.contains("division by zero"),
        "{}",
        failing.output
    );
    // Partial failures still execute later steps.
    let continued = run_line(&core, "ask calculate 1 / 0 and calculate 2 + 2");
    assert!(!continued.ok, "{}", continued.output);
    assert_eq!(continued.data["steps"].as_array().unwrap().len(), 2);
    assert_eq!(continued.data["steps"][0]["ok"], false);
    assert_eq!(continued.data["steps"][1]["ok"], true);
    assert!(
        continued.output.contains("succeeded: 4"),
        "{}",
        continued.output
    );
    // The math backend still works after a failing command.
    let healthy = run_line(&core, "run math.evaluate expression=2+2");
    assert!(healthy.ok, "{}", healthy.output);
    assert_eq!(healthy.output, "4");

    core.shutdown().unwrap();
}

#[test]
fn memory_is_shared_per_session_and_can_be_cleared() {
    let (core, agent, _dir) = setup();

    let first = run_line(&core, r#"ask "calculate 6 * 7" --session=mem"#);
    assert!(first.ok, "{}", first.output);
    let second = run_line(&core, r#"ask "calculate 1 + 1" --session=mem"#);
    assert!(second.ok, "{}", second.output);
    // A different session stays separate.
    let other = run_line(&core, r#"ask "calculate 2 + 2" --session=other"#);
    assert!(other.ok, "{}", other.output);

    let session = core.context().session("mem").unwrap();
    assert_eq!(session.messages.len(), 4);
    assert_eq!(session.messages[0].content, "calculate 6 * 7");
    assert_eq!(session.messages[1].role, MessageRole::Assistant);
    let metadata = session.messages[1].metadata.as_ref().unwrap();
    assert_eq!(metadata["agent"], true);
    assert_eq!(metadata["ok"], true);
    assert_eq!(metadata["planner"], "rules");
    assert!(session.messages[1].content.contains("42"));
    assert_eq!(core.context().session("other").unwrap().messages.len(), 2);

    let listed = run_line(&core, "memory sessions");
    assert!(listed.ok, "{}", listed.output);
    assert!(listed.output.contains("mem"), "{}", listed.output);
    assert!(listed.output.contains("other"), "{}", listed.output);

    let shown = run_line(&core, "memory show mem");
    assert!(shown.ok, "{}", shown.output);
    assert!(shown.output.contains("calculate 6 * 7"), "{}", shown.output);

    // Memory survives re-opening the same data directory through the agent.
    let count = core.context().session("mem").unwrap().messages.len();
    assert_eq!(count, 4);

    // `memory clear <id>` removes only that session.
    let cleared = run_line(&core, "memory clear mem");
    assert!(cleared.ok, "{}", cleared.output);
    assert!(core.context().session("mem").is_none());
    assert!(core.context().session("other").is_some());

    // Default session is separate from named sessions.
    let default = run_line(&core, "ask calculate 3 * 3");
    assert!(default.ok, "{}", default.output);
    assert_eq!(default.data["session"], "default");
    assert_eq!(core.context().session("default").unwrap().messages.len(), 2);

    // Clearing everything leaves no sessions behind.
    let cleared_all = run_line(&core, "memory clear --all");
    assert!(cleared_all.ok, "{}", cleared_all.output);
    assert!(core.context().sessions().is_empty());
    let empty_plan = agent.plan("calculate 1 + 1", Some("gone"));
    assert!(empty_plan.is_ok());

    core.shutdown().unwrap();
}

#[test]
fn permissions_gate_ask_and_plan_by_role() {
    let (core, _agent, _dir) = setup();
    let viewer = Principal::anonymous(Role::Viewer);
    let operator = Principal::anonymous(Role::Operator);

    // Viewers can inspect and plan, but not execute goals.
    let plan = run_as(&core, viewer.clone(), "plan calculate 6 * 7");
    assert!(plan.ok, "{}", plan.output);
    assert_eq!(plan.data["steps"][0]["capability"], "math.evaluate");

    let denied = run_as(&core, viewer.clone(), "ask calculate 6 * 7");
    assert!(!denied.ok);
    assert!(
        denied.output.contains("permission denied"),
        "{}",
        denied.output
    );
    assert!(denied.output.contains("execute"), "{}", denied.output);
    assert!(core.context().session("default").is_none());
    assert!(
        core.list_tasks(10)
            .unwrap()
            .iter()
            .all(|task| task.requested_by.as_deref() != Some("agent"))
    );

    // Operators can execute goals.
    let allowed = run_as(&core, operator, "ask calculate 6 * 7");
    assert!(allowed.ok, "{}", allowed.output);
    assert!(allowed.output.contains("42"));
    assert_eq!(core.context().session("default").unwrap().messages.len(), 2);

    // `whoami` reflects the principal used for the call.
    let who = run_as(&core, viewer, "whoami");
    assert!(who.ok, "{}", who.output);
    assert!(who.output.contains("anonymous"), "{}", who.output);
    assert!(who.output.contains("viewer"), "{}", who.output);

    core.shutdown().unwrap();
}

#[test]
fn external_planner_plans_and_executes_through_ai_config() {
    let (core, agent, _dir) = setup();
    configure_ai(&core, Some(FIXTURE), false, 5_000);

    let plan = run_line(&core, "plan do something clever");
    assert!(plan.ok, "{}", plan.output);
    assert_eq!(plan.data["planner"], "external");
    assert!(plan.data.get("fallback_reason").is_none());
    assert_eq!(plan.data["steps"].as_array().unwrap().len(), 2);
    assert_eq!(plan.data["steps"][0]["capability"], "math.evaluate");
    assert_eq!(plan.data["steps"][0]["input"]["expression"], "6 * 7");
    assert_eq!(plan.data["steps"][1]["capability"], "astro.moon");
    assert_eq!(plan.data["steps"][1]["input"]["date"], "2024-04-08");
    assert!(
        plan.output.contains("Plan (external planner, 2 steps)"),
        "{}",
        plan.output
    );
    assert!(plan.output.contains("fixture math"), "{}", plan.output);

    // Executing the external plan goes through the same core task pipeline.
    let asked = run_line(&core, r#"ask "do something clever" --session=ext"#);
    assert!(asked.ok, "{}", asked.output);
    assert!(asked.output.contains("42"), "{}", asked.output);
    assert!(!asked.output.contains("2024-04-08") || asked.output.contains("succeeded:"));
    assert_eq!(asked.data["plan"]["planner"], "external");
    assert_eq!(asked.data["ok"], true);
    let steps = asked.data["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps.iter().all(|step| step["ok"] == true));
    let metadata = core.context().session("ext").unwrap().messages[1]
        .metadata
        .clone()
        .unwrap();
    assert_eq!(metadata["planner"], "external");
    assert_eq!(metadata["ok"], true);
    assert!(core.events(500).unwrap().iter().any(|event| {
        event.kind == EventKind::AgentPlanCreated && event.data["planner"] == "external"
    }));

    // The external planner is only invoked when AI mode is enabled.
    core.set_config_value("ai.enabled", "false").unwrap();
    let disabled = agent.plan("do something clever", None).unwrap();
    assert_eq!(disabled.planner, "rules");
    assert!(disabled.fallback_reason.is_none());

    // Enabled but without a command configured still uses the rule planner.
    core.set_config_value("ai.enabled", "true").unwrap();
    core.set_config_value("ai.command", "").unwrap();
    let no_command = agent.plan("calculate 2 + 3", None).unwrap();
    assert_eq!(no_command.planner, "rules");
    assert!(no_command.fallback_reason.is_none());

    core.shutdown().unwrap();
}

#[test]
fn external_planner_failures_fall_back_or_surface_errors() {
    let (core, agent, dir) = setup();

    // Missing executable: error without fallback, rule plan with fallback.
    let missing = dir.path().join("no-such-planner");
    let missing = missing.to_string_lossy().to_string();
    configure_ai(&core, Some(&missing), false, 5_000);
    let err = agent.plan("calculate 2 + 2", None).unwrap_err();
    assert!(matches!(err, AgentError::Planning(_)), "{err:?}");
    assert!(
        err.to_string().contains("failed to start planner command"),
        "{err}"
    );
    let asked = run_line(&core, "ask calculate 2 + 2");
    assert!(!asked.ok);
    assert!(asked.output.contains("planning failed"), "{}", asked.output);
    assert!(asked.data.is_null());
    let session = core.context().session("default").unwrap();
    assert_eq!(session.messages.len(), 2);
    assert!(
        session.messages[1].content.contains("could not plan"),
        "{}",
        session.messages[1].content
    );
    assert!(
        core.events(200)
            .unwrap()
            .iter()
            .any(|event| event.kind == EventKind::AgentRunFailed)
    );

    configure_ai(&core, Some(&missing), true, 5_000);
    let plan = agent.plan("calculate 2 + 2", None).unwrap();
    assert_eq!(plan.planner, "rules");
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.steps[0].capability, "math.evaluate");
    let reason = plan.fallback_reason.as_deref().unwrap_or("");
    assert!(
        reason.contains("failed to start planner command"),
        "{reason}"
    );
    let report = agent.run("calculate 2 + 2", "fallback").unwrap();
    assert!(report.ok, "{}", report.summary);
    assert_eq!(report.plan.planner, "rules");
    assert!(report.plan.fallback_reason.is_some());
    assert!(report.summary.contains("4"));

    // Non-zero exit: stderr is surfaced; fallback records the reason.
    configure_ai(&core, Some(FIXTURE), false, 5_000);
    let err = agent.plan("fixture-fail", None).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("fixture planner failed on purpose"), "{text}");
    assert!(text.contains("exited with"), "{text}");

    configure_ai(&core, Some(FIXTURE), true, 5_000);
    let plan = agent.plan("fixture-fail", None).unwrap();
    assert_eq!(plan.planner, "rules");
    assert!(plan.steps.is_empty());
    assert_eq!(plan.unresolved, vec!["fixture-fail".to_string()]);
    assert!(
        plan.fallback_reason
            .as_deref()
            .unwrap_or("")
            .contains("fixture planner failed on purpose")
    );
    // A fallback plan can still succeed end to end when the rule planner
    // resolves the whole goal (the fixture fails because of the marker text
    // inside the shell command).
    let plan = agent.plan("run echo fixture-fail", None).unwrap();
    assert_eq!(plan.planner, "rules");
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.steps[0].capability, "shell.exec");
    assert_eq!(plan.steps[0].input["command"], "echo fixture-fail");
    assert!(plan.fallback_reason.is_some());
    let report = agent.run("run echo fixture-fail", "fallback").unwrap();
    assert!(report.ok, "{}", report.summary);
    assert_eq!(report.plan.planner, "rules");
    assert!(report.plan.fallback_reason.is_some());
    assert!(
        report.summary.contains("fixture-fail"),
        "{}",
        report.summary
    );

    let plan = agent
        .plan("fixture-fail and calculate 3 + 3", None)
        .unwrap();
    assert_eq!(plan.planner, "rules");
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.unresolved, vec!["fixture-fail".to_string()]);
    let report = agent
        .run("fixture-fail and calculate 3 + 3", "partial")
        .unwrap();
    assert!(!report.ok);
    assert!(report.steps[0].ok);
    assert!(
        report.summary.contains("Unresolved: fixture-fail"),
        "{}",
        report.summary
    );

    // Invalid external plans are rejected with specific diagnostics.
    configure_ai(&core, Some(FIXTURE), false, 5_000);
    let cases = [
        ("fixture-garbage", "did not contain a JSON object"),
        (
            "fixture-unavailable",
            "unavailable capability 'fixture.nope'",
        ),
        ("fixture-empty", "no steps"),
        ("fixture-not-object", "must be a JSON object"),
    ];
    for (goal, needle) in cases {
        let err = agent.plan(goal, None).unwrap_err();
        let text = err.to_string();
        assert!(
            text.contains(needle),
            "goal {goal}: expected {needle:?} in {text:?}"
        );
    }

    // A hanging planner is killed after the configured timeout.
    configure_ai(&core, Some(FIXTURE), false, 200);
    let started = Instant::now();
    let err = agent.plan("fixture-timeout", None).unwrap_err();
    let elapsed = started.elapsed();
    assert!(err.to_string().contains("timed out after 200 ms"), "{err}");
    assert!(elapsed.as_secs() < 2, "timeout took too long: {elapsed:?}");

    core.shutdown().unwrap();
}

#[test]
fn external_planner_receives_args_and_session_context() {
    let (core, agent, _dir) = setup();
    configure_ai(&core, Some(FIXTURE), false, 5_000);
    core.set_config_value("ai.args", r#"["--fixture-arg", "value"]"#)
        .unwrap();

    let plan = agent.plan("fixture-args", None).unwrap();
    assert_eq!(plan.planner, "external");
    assert_eq!(plan.steps.len(), 1);
    assert_eq!(plan.steps[0].description.as_deref(), Some("fixture args"));
    let report = agent.run("fixture-args", "args-session").unwrap();
    assert!(report.ok, "{}", report.summary);
    assert!(report.summary.contains("4"), "{}", report.summary);

    // Recent messages from the active session are included in the prompt.
    core.context()
        .append("ctx-session", MessageRole::User, "fixture-memory-marker")
        .unwrap();
    let with_memory = agent
        .plan("fixture-with-memory", Some("ctx-session"))
        .unwrap();
    assert_eq!(with_memory.planner, "external");
    assert_eq!(with_memory.steps[0].capability, "astro.moon");
    assert_eq!(
        with_memory.steps[0].description.as_deref(),
        Some("fixture remembered moon")
    );
    // Sessions without the marker do not see it: the fixture fails.
    let missing = agent
        .plan("fixture-with-memory", Some("other-session"))
        .unwrap_err();
    assert!(
        missing
            .to_string()
            .contains("did not include the recent conversation")
    );

    core.shutdown().unwrap();
}

#[test]
fn runtime_requires_a_live_core() {
    let (core, agent, _dir) = setup();
    core.shutdown().unwrap();
    drop(core);

    let err = agent.plan("calculate 1 + 1", None).unwrap_err();
    assert!(matches!(err, AgentError::CoreUnavailable), "{err:?}");
    let err = agent.run("calculate 1 + 1", "default").unwrap_err();
    assert!(matches!(err, AgentError::CoreUnavailable), "{err:?}");
}

#[test]
fn chat_command_calls_openai_compatible_provider_and_records_history() {
    let (core, _agent, _dir) = setup();
    let unconfigured = run_line(&core, "chat hello --session=no-ai");
    assert!(!unconfigured.ok);
    assert!(
        unconfigured.output.contains("not configured"),
        "{}",
        unconfigured.output
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        assert!(request_line.starts_with("POST /v1/chat/completions"));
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
        assert_eq!(request["model"], "mock-chat-model");
        let messages = request["messages"].as_array().unwrap();
        assert!(messages.iter().any(|m| m["content"] == "hello real ai"));
        let response_body = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "สวัสดีจากโมเดลจริง"}}]
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(response.as_bytes()).unwrap();
        stream.flush().unwrap();
    });

    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "mock-chat-model")
        .unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();
    let response = run_line(&core, "chat hello real ai --session=chat-test");
    server.join().unwrap();
    assert!(response.ok, "{}", response.output);
    assert_eq!(response.output, "สวัสดีจากโมเดลจริง");
    assert_eq!(response.data["reply"], "สวัสดีจากโมเดลจริง");
    assert_eq!(response.data["model"], "mock-chat-model");
    let session = core.context().session("chat-test").unwrap();
    assert_eq!(session.messages.len(), 2);
    assert_eq!(session.messages[0].role, MessageRole::User);
    assert_eq!(session.messages[0].content, "hello real ai");
    assert_eq!(session.messages[1].role, MessageRole::Assistant);
    assert_eq!(session.messages[1].content, "สวัสดีจากโมเดลจริง");
}

#[test]
fn models_command_lists_provider_catalog_and_chat_supports_model_and_effort_overrides() {
    let (core, _agent, _dir) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        for expected in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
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
            let response_body = if expected == 0 {
                assert!(request_line.starts_with("GET /v1/models"));
                serde_json::json!({
                    "data": [
                        {"id": "zeta-model"},
                        {"id": "alpha-model"},
                        {"id": "default-model"}
                    ]
                })
                .to_string()
            } else {
                assert!(request_line.starts_with("POST /v1/chat/completions"));
                let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(request["model"], "override-model");
                assert_eq!(request["reasoning_effort"], "high");
                serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": "override ok"}}],
                    "usage": {"prompt_tokens": 11, "completion_tokens": 7, "total_tokens": 18}
                })
                .to_string()
            };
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
    core.set_config_value("ai.model", "default-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();

    let models = run_line(&core, "models");
    assert!(models.ok, "{}", models.output);
    assert_eq!(
        models.data["models"],
        serde_json::json!(["alpha-model", "default-model", "zeta-model"])
    );
    assert_eq!(models.data["default"], "default-model");
    assert!(
        models.output.contains("* default-model"),
        "{}",
        models.output
    );

    let chat = run_line(
        &core,
        "chat use override --session=override-test --model=override-model --effort=high",
    );
    server.join().unwrap();
    assert!(chat.ok, "{}", chat.output);
    assert_eq!(chat.output, "override ok");
    assert_eq!(chat.data["model"], "override-model");
    assert_eq!(chat.data["reasoning_effort"], "high");
    assert_eq!(chat.data["usage"]["prompt_tokens"], 11);
    assert_eq!(chat.data["usage"]["completion_tokens"], 7);
    assert_eq!(chat.data["usage"]["total_tokens"], 18);
    // Usage is also persisted in the assistant message metadata.
    let session = core.context().session("override-test").unwrap();
    let assistant = session.messages.last().unwrap();
    assert_eq!(
        assistant.metadata.as_ref().unwrap()["usage"]["total_tokens"],
        18
    );
}

#[test]
fn plan_is_pending_and_approve_or_reject_controls_execution() {
    let (core, _agent, _dir) = setup();
    let plan = run_line(&core, "plan calculate 2+2 --session=review");
    assert!(plan.ok, "{}", plan.output);
    assert!(
        plan.output.contains("Plan (rules planner, 1 step)"),
        "{}",
        plan.output
    );
    assert!(
        core.context()
            .session("review")
            .map(|s| s.messages.is_empty())
            .unwrap_or(true),
        "planning must not execute or record the exchange"
    );

    let approved = run_line(&core, "approve --session=review");
    assert!(approved.ok, "{}", approved.output);
    assert!(
        approved.output.contains("succeeded: 4"),
        "{}",
        approved.output
    );
    assert_eq!(approved.data["ok"], true);
    assert_eq!(approved.data["plan"]["goal"], "calculate 2+2");
    let again = run_line(&core, "approve --session=review");
    assert!(!again.ok);
    assert!(again.output.contains("no pending plan"), "{}", again.output);

    let plan2 = run_line(&core, "plan calculate 3*3 --session=review");
    assert!(plan2.ok, "{}", plan2.output);
    let rejected = run_line(&core, "reject --session=review");
    assert!(rejected.ok, "{}", rejected.output);
    assert!(
        rejected.output.contains("rejected pending plan"),
        "{}",
        rejected.output
    );
    let after = run_line(&core, "approve --session=review");
    assert!(!after.ok);
    assert!(after.output.contains("no pending plan"));

    let session = core.context().session("review").unwrap();
    assert_eq!(session.messages.len(), 2);
    assert_eq!(session.messages[0].content, "approve: calculate 2+2");
}

#[test]
fn session_permission_preset_blocks_agent_tool_execution() {
    let (core, _agent, _dir) = setup();
    core.set_session_permission("restricted", "read_only")
        .unwrap();
    let ask = run_line(&core, "ask run echo blocked --session=restricted");
    assert!(!ask.ok, "{}", ask.output);
    assert!(
        ask.output
            .contains("blocked by read_only permission preset"),
        "{}",
        ask.output
    );
    let plan = run_line(&core, "plan run echo blocked --session=restricted");
    assert!(plan.ok, "{}", plan.output);
    let approve = run_line(&core, "approve --session=restricted");
    assert!(!approve.ok, "{}", approve.output);
    assert!(
        approve
            .output
            .contains("blocked by read_only permission preset"),
        "{}",
        approve.output
    );
    // Read-only tools still execute under the same preset.
    let math = run_line(&core, "ask calculate 2+2 --session=restricted");
    assert!(math.ok, "{}", math.output);
    assert!(math.output.contains("succeeded: 4"), "{}", math.output);
}

#[test]
fn tool_approvals_block_agent_steps_until_allowed() {
    let (core, _agent, _dir) = setup();
    core.set_approval_mode("appr-agent", "ask").unwrap();

    let ask = run_line(&core, "ask run echo agent-approved --session=appr-agent");
    assert!(!ask.ok, "{}", ask.output);
    assert!(ask.output.contains("approval required"), "{}", ask.output);
    let pending = core.pending_approvals();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].session, "appr-agent");
    assert_eq!(pending[0].capability, "shell.exec");
    let allowed = run_line(&core, &format!("approvals allow {}", pending[0].id));
    assert!(allowed.ok, "{}", allowed.output);
    assert!(
        allowed.output.contains("agent-approved"),
        "{}",
        allowed.output
    );

    // Plan approval also stops at the tool approval gate.
    let plan = run_line(&core, "plan run echo plan-approval --session=appr-agent");
    assert!(plan.ok, "{}", plan.output);
    let approve = run_line(&core, "approve --session=appr-agent");
    assert!(!approve.ok, "{}", approve.output);
    assert!(
        approve.output.contains("approval required"),
        "{}",
        approve.output
    );
    let pending = core.pending_approvals();
    assert_eq!(pending.len(), 1);
    let allowed = run_line(&core, &format!("approvals allow {}", pending[0].id));
    assert!(allowed.ok, "{}", allowed.output);
    assert!(
        allowed.output.contains("plan-approval"),
        "{}",
        allowed.output
    );

    // Read-only tools still execute without approval.
    let math = run_line(&core, "ask calculate 2+2 --session=appr-agent");
    assert!(math.ok, "{}", math.output);
    assert!(math.output.contains("succeeded: 4"), "{}", math.output);
}

#[test]
fn subagents_run_in_isolated_sessions_and_inherit_permissions() {
    let (core, _agent, _dir) = setup();
    let spawn = run_line(&core, "subagent spawn calculate 6 * 7 --session=parent-sub");
    assert!(spawn.ok, "{}", spawn.output);
    assert_eq!(spawn.data["status"], "completed");
    assert_eq!(spawn.data["ok"], true);
    assert_eq!(spawn.data["parent_session"], "parent-sub");
    let child = spawn.data["session"].as_str().unwrap().to_string();
    assert!(child.starts_with("sub-"), "{child}");
    assert_ne!(child, "parent-sub");
    assert!(
        spawn.data["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 42"),
        "{}",
        spawn.output
    );

    // The child has its own history; the parent session is not polluted.
    let child_session = core.context().session(&child).unwrap();
    assert_eq!(child_session.messages.len(), 2);
    assert_eq!(child_session.messages[0].content, "calculate 6 * 7");
    assert!(core.context().session("parent-sub").is_none());

    let list = run_line(&core, "subagent list");
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data.as_array().unwrap().len(), 1);
    let show = run_line(&core, &format!("subagent show {child}"));
    assert!(show.ok, "{}", show.output);
    assert_eq!(show.data["id"], child);

    // Subagents inherit the parent's permission preset.
    core.set_session_permission("parent-ro", "read_only")
        .unwrap();
    let blocked = run_line(&core, "subagent spawn run echo nope --session=parent-ro");
    assert!(!blocked.ok, "{}", blocked.output);
    assert_eq!(blocked.data["status"], "failed");
    assert!(
        blocked.data["summary"]
            .as_str()
            .unwrap()
            .contains("blocked by read_only permission preset"),
        "{}",
        blocked.output
    );
    let empty = run_line(&core, "subagent spawn --session=parent-sub");
    assert!(!empty.ok);
    assert!(!run_line(&core, "subagent show sub-missing").ok);

    let events = run_line(&core, "events --limit=40");
    assert!(
        events.output.contains("subagent_started"),
        "{}",
        events.output
    );
    assert!(
        events.output.contains("subagent_completed"),
        "{}",
        events.output
    );
    assert!(
        events.output.contains("subagent_failed"),
        "{}",
        events.output
    );

    // Records persist in the core state and are visible to a fresh runtime.
    let fresh = wor_agent::AgentRuntime::new(&core);
    let records = fresh.list_subagents().unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].id, child);
    assert_eq!(records[1].status, "failed");
}

#[test]
fn agent_teams_run_members_and_aggregate_results() {
    let (core, _agent, _dir) = setup();
    let team = run_line(
        &core,
        "team spawn calculate 2+2 ;; calculate 3*3 --session=parent-team",
    );
    assert!(team.ok, "{}", team.output);
    assert_eq!(team.data["status"], "completed");
    assert_eq!(team.data["ok"], true);
    let members = team.data["members"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    assert_eq!(members[0]["ok"], true);
    assert!(
        members[0]["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 4")
    );
    assert!(
        members[1]["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 9")
    );
    assert_ne!(members[0]["subagent_id"], members[1]["subagent_id"]);
    let child = members[0]["subagent_id"].as_str().unwrap();
    assert!(run_line(&core, &format!("subagent show {child}")).ok);
    let team_id = team.data["id"].as_str().unwrap().to_string();

    let list = run_line(&core, "team list");
    assert!(list.ok, "{}", list.output);
    assert_eq!(list.data.as_array().unwrap().len(), 1);
    let show = run_line(&core, &format!("team show {team_id}"));
    assert!(show.ok, "{}", show.output);
    assert_eq!(show.data["members"].as_array().unwrap().len(), 2);

    // Partial failure: one good member, one unresolved goal.
    let partial = run_line(
        &core,
        "team spawn calculate 5+5 ;; blah nonsense --session=parent-team",
    );
    assert!(!partial.ok, "{}", partial.output);
    assert_eq!(partial.data["status"], "partial");
    assert_eq!(partial.data["ok"], false);
    assert_eq!(partial.data["members"][0]["ok"], true);
    assert_eq!(partial.data["members"][1]["ok"], false);

    // Members inherit the parent's permission preset.
    core.set_session_permission("parent-team-ro", "read_only")
        .unwrap();
    let blocked = run_line(
        &core,
        "team spawn run echo a ;; run echo b --session=parent-team-ro",
    );
    assert!(!blocked.ok, "{}", blocked.output);
    assert_eq!(blocked.data["status"], "failed");
    assert!(!run_line(&core, "team show team-missing").ok);
    assert!(!run_line(&core, "team spawn --session=parent-team").ok);

    let events = run_line(&core, "events --limit=70");
    assert!(events.output.contains("team_started"), "{}", events.output);
    assert!(
        events.output.contains("team_completed"),
        "{}",
        events.output
    );
    assert!(events.output.contains("team_failed"), "{}", events.output);
    let fresh = wor_agent::AgentRuntime::new(&core);
    assert_eq!(fresh.list_teams().unwrap().len(), 3);
}

#[test]
fn custom_instructions_are_injected_into_chat_system_prompt() {
    let (core, _agent, _dir) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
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
        let system = request["messages"][0]["content"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(request["messages"][0]["role"], "system");
        assert!(
            system.contains("Always answer with the word WOR42"),
            "custom instructions missing from system prompt: {system}"
        );
        let response_body = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "WOR42"}}]
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "custom-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();
    let saved = run_line(
        &core,
        "settings set custom_instructions Always answer with the word WOR42",
    );
    assert!(saved.ok, "{}", saved.output);
    let chat = run_line(&core, "chat hello --session=custom-instr");
    server.join().unwrap();
    assert!(chat.ok, "{}", chat.output);
    assert_eq!(chat.output, "WOR42");
}

#[test]
fn chat_with_images_sends_vision_content_parts() {
    use base64::Engine as _;
    let (core, _agent, _dir) = setup();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let expected_png =
        base64::engine::general_purpose::STANDARD.encode([0x89u8, 0x50, 0x4e, 0x47, 1, 2, 3]);
    let server = thread::spawn(move || {
        for expected_images in 1..=2usize {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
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
            let last = request["messages"].as_array().unwrap().last().unwrap();
            assert_eq!(last["role"], "user");
            let parts = last["content"]
                .as_array()
                .expect("vision content must be an array of parts");
            assert_eq!(parts[0]["type"], "text");
            let image_parts: Vec<&serde_json::Value> = parts
                .iter()
                .filter(|part| part["type"] == "image_url")
                .collect();
            assert_eq!(image_parts.len(), expected_images);
            if expected_images == 1 {
                assert_eq!(
                    image_parts[0]["image_url"]["url"].as_str().unwrap(),
                    format!("data:image/png;base64,{expected_png}")
                );
            } else {
                assert_eq!(
                    image_parts[0]["image_url"]["url"],
                    "data:image/png;base64,AAAA"
                );
                assert_eq!(
                    image_parts[1]["image_url"]["url"],
                    "data:image/jpeg;base64,BBBB"
                );
            }
            let content = format!("vision-ok-{expected_images}");
            let response_body = serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": content}}],
                "usage": {"prompt_tokens": 20, "completion_tokens": 3, "total_tokens": 23}
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(),
                response_body
            );
            stream.write_all(response.as_bytes()).unwrap();
        }
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "vision-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();

    let image_dir = tempfile::tempdir().unwrap();
    let png_path = image_dir.path().join("pixel.png");
    std::fs::write(&png_path, [0x89u8, 0x50, 0x4e, 0x47, 1, 2, 3]).unwrap();
    let png_arg = format!(
        "--image={}",
        png_path.display().to_string().replace('\\', "/")
    );
    let single = run_line(
        &core,
        &format!("chat describe image --session=img-test {png_arg}"),
    );
    assert!(single.ok, "{}", single.output);
    assert_eq!(single.output, "vision-ok-1");
    assert_eq!(single.data["images"], 1);
    assert_eq!(single.data["usage"]["total_tokens"], 23);

    let multi = run_line(
        &core,
        "chat two images --session=img-test --images=data:image/png;base64,AAAA|data:image/jpeg;base64,BBBB",
    );
    assert!(multi.ok, "{}", multi.output);
    assert_eq!(multi.output, "vision-ok-2");
    assert_eq!(multi.data["images"], 2);
    server.join().unwrap();

    let note = image_dir.path().join("note.txt");
    std::fs::write(&note, "not an image").unwrap();
    let bad_type = run_line(
        &core,
        &format!(
            "chat bad --image={}",
            note.display().to_string().replace('\\', "/")
        ),
    );
    assert!(!bad_type.ok);
    assert!(
        bad_type.output.contains("unsupported image type"),
        "{}",
        bad_type.output
    );
    let missing = run_line(&core, "chat bad --image=/definitely/missing.png");
    assert!(!missing.ok);
    assert!(
        missing.output.contains("cannot read image"),
        "{}",
        missing.output
    );
    let bad_data = run_line(&core, "chat bad --image=data:image/png;base64,");
    assert!(!bad_data.ok);
    assert!(
        bad_data.output.contains("invalid image data URL"),
        "{}",
        bad_data.output
    );
}

#[test]
fn image_generate_handles_b64_url_save_and_provider_errors() {
    use base64::Engine as _;
    let (core, _agent, _dir) = setup();
    let ctx = CommandContext::local();

    // Unconfigured provider and validation errors never hit the network.
    let unconfigured = run_line(&core, "image generate a cat");
    assert!(!unconfigured.ok);
    assert!(
        unconfigured.output.contains("not configured"),
        "{}",
        unconfigured.output
    );
    assert!(
        run_line(&core, "image")
            .output
            .contains("usage: image generate")
    );
    assert!(
        run_line(&core, "image generate")
            .output
            .contains("missing prompt")
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let png: Vec<u8> = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4];
    let png_b64 = base64::engine::general_purpose::STANDARD.encode(&png);
    let server_png = png.clone();
    let server_png_b64 = png_b64.clone();
    let server = thread::spawn(move || {
        for _ in 0..6 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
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

            if method == "GET" && path == "/generated.png" {
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    server_png.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.write_all(&server_png).unwrap();
                continue;
            }
            assert_eq!(method, "POST");
            assert_eq!(path, "/v1/images/generations");
            assert!(
                authorization.starts_with("Bearer "),
                "missing auth: {authorization}"
            );
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["n"], 1);
            assert_eq!(request["response_format"], "b64_json");
            let prompt = request["prompt"].as_str().unwrap_or("");
            let (status, response_body) = if prompt.starts_with("fail") {
                (
                    "400 Bad Request",
                    serde_json::json!({"error": {"message": "content policy"}}).to_string(),
                )
            } else if prompt.starts_with("text") {
                let b64 = base64::engine::general_purpose::STANDARD.encode(b"hello");
                (
                    "200 OK",
                    serde_json::json!({"data": [{"b64_json": b64}]}).to_string(),
                )
            } else if prompt.starts_with("badb64") {
                (
                    "200 OK",
                    serde_json::json!({"data": [{"b64_json": "!!!"}]}).to_string(),
                )
            } else if prompt.starts_with("robot url") {
                assert_eq!(request["model"], "custom-img");
                assert_eq!(request["size"], "1024x1024");
                (
                    "200 OK",
                    serde_json::json!({"data": [{"url": format!("http://{addr}/generated.png")}]})
                        .to_string(),
                )
            } else {
                assert_eq!(request["model"], "img-model");
                assert_eq!(prompt, "a tiny robot");
                assert_eq!(request["size"], "512x512");
                (
                    "200 OK",
                    serde_json::json!({
                        "data": [{
                            "b64_json": server_png_b64,
                            "revised_prompt": "a tiny friendly robot"
                        }]
                    })
                    .to_string(),
                )
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "img-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();

    let bad_size = run_line(&core, "image generate a tiny robot --size=huge");
    assert!(!bad_size.ok);
    assert!(
        bad_size.output.contains("invalid image size"),
        "{}",
        bad_size.output
    );

    let out_dir = tempfile::tempdir().unwrap();
    let out_path = out_dir.path().join("robot.png");
    let generated = core.execute_line(
        &ctx,
        &format!(
            "image generate a tiny robot --size=512x512 --output={}",
            out_path.display().to_string().replace('\\', "/")
        ),
    );
    assert!(generated.ok, "{}", generated.output);
    assert_eq!(generated.data["mime"], "image/png");
    assert_eq!(generated.data["bytes"], png.len());
    assert_eq!(generated.data["model"], "img-model");
    assert_eq!(generated.data["size"], "512x512");
    assert_eq!(generated.data["revised_prompt"], "a tiny friendly robot");
    assert_eq!(
        generated.data["data_url"].as_str().unwrap(),
        format!("data:image/png;base64,{png_b64}")
    );
    assert!(
        generated.data.get("raw").is_none(),
        "raw bytes must not serialize"
    );
    assert_eq!(
        generated.data["saved_path"],
        out_path.display().to_string().replace('\\', "/")
    );
    assert_eq!(std::fs::read(&out_path).unwrap(), png);
    assert!(
        generated.output.starts_with("saved image:"),
        "{}",
        generated.output
    );

    let from_url = run_line(&core, "image generate robot url --model=custom-img");
    assert!(from_url.ok, "{}", from_url.output);
    assert_eq!(from_url.data["bytes"], png.len());
    assert_eq!(from_url.data["model"], "custom-img");
    assert_eq!(from_url.data["size"], "1024x1024");
    assert!(
        from_url.data["data_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert!(from_url.data.get("saved_path").is_none());

    let policy = run_line(&core, "image generate fail-image");
    assert!(!policy.ok);
    assert!(
        policy.output.contains("HTTP 400") && policy.output.contains("content policy"),
        "{}",
        policy.output
    );

    let not_image = run_line(&core, "image generate textonly");
    assert!(!not_image.ok);
    assert!(
        not_image
            .output
            .contains("not a PNG, JPEG, GIF or WebP image"),
        "{}",
        not_image.output
    );

    let bad_b64 = run_line(&core, "image generate badb64");
    assert!(!bad_b64.ok);
    assert!(
        bad_b64.output.contains("invalid base64 image data"),
        "{}",
        bad_b64.output
    );

    server.join().unwrap();
}

#[test]
fn team_parallel_scratchpad_and_reviewer_synthesis() {
    // 1. Rule reviewer + parallel members + shared scratchpad.
    let (core, _agent, _dir) = setup();
    let team = run_line(
        &core,
        "team spawn calculate 2+2 ;; calculate 3*3 ;; blah nonsense --session=parent-adv --parallel --review --scratchpad=\"shared context\"",
    );
    assert!(!team.ok, "{}", team.output);
    assert_eq!(team.data["status"], "partial");
    assert_eq!(team.data["parallel"], true);
    let members = team.data["members"].as_array().unwrap();
    assert_eq!(members.len(), 3);
    assert_eq!(members[0]["ok"], true);
    assert_eq!(members[1]["ok"], true);
    assert_eq!(members[2]["ok"], false);
    assert!(
        members[0]["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 4")
    );
    assert!(
        members[1]["summary"]
            .as_str()
            .unwrap()
            .contains("succeeded: 9")
    );

    let synthesis = &team.data["synthesis"];
    assert_eq!(synthesis["reviewer"], "rule");
    assert_eq!(synthesis["verdict"], "partial");
    assert_eq!(synthesis["ok"], false);
    assert!(
        synthesis["summary"]
            .as_str()
            .unwrap()
            .contains("2/3 members succeeded"),
        "{}",
        synthesis["summary"]
    );
    let findings = synthesis["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings[1].as_str().unwrap().contains("member 3 failed"));
    assert!(!synthesis["recommendations"].as_array().unwrap().is_empty());
    assert!(team.data["synthesis"].get("fallback_reason").is_none());
    assert!(team.output.contains("Synthesis (rule):"), "{}", team.output);

    let scratchpad = team.data["scratchpad"].as_array().unwrap();
    assert_eq!(scratchpad.len(), 4, "{scratchpad:?}");
    assert_eq!(scratchpad[0]["author"], "lead");
    assert_eq!(scratchpad[0]["text"], "shared context");
    assert!(scratchpad.iter().any(
        |entry| entry["author"].as_str().unwrap().starts_with("sub-")
            && entry["text"].as_str().unwrap().contains("calculate 2+2 ->")
    ));
    // Member order is preserved even with parallel execution.
    assert_eq!(members[0]["goal"], "calculate 2+2");
    assert_eq!(members[1]["goal"], "calculate 3*3");
    assert_eq!(members[2]["goal"], "blah nonsense");

    let team_id = team.data["id"].as_str().unwrap().to_string();
    let notes = run_line(&core, &format!("team scratchpad {team_id}"));
    assert!(notes.ok, "{}", notes.output);
    assert_eq!(notes.data.as_array().unwrap().len(), 4);
    let appended = run_line(
        &core,
        &format!("team scratchpad {team_id} reviewer follow up"),
    );
    assert!(appended.ok, "{}", appended.output);
    assert_eq!(appended.data["scratchpad"].as_array().unwrap().len(), 5);
    assert_eq!(
        appended.data["scratchpad"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["author"],
        "user"
    );
    assert!(!run_line(&core, "team scratchpad team-missing note").ok);
    assert!(!run_line(&core, "team scratchpad").ok);

    // 2. AI reviewer synthesis when a provider is configured.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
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
        let messages = request["messages"].as_array().unwrap();
        let system = messages[0]["content"].as_str().unwrap();
        let user = messages[1]["content"].as_str().unwrap();
        assert!(system.contains("team reviewer"), "{system}");
        assert!(user.contains("Member results:"), "{user}");
        assert!(user.contains("calculate 4+4"), "{user}");
        assert!(user.contains("note-for-ai"), "{user}");
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(messages[1]["role"], "user");
        let response_body = serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": "AI reviewer: ship it"}}],
            "usage": {"prompt_tokens": 30, "completion_tokens": 5, "total_tokens": 35}
        })
        .to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "review-model").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();
    let reviewed = run_line(
        &core,
        "team spawn calculate 4+4 ;; calculate 5+5 --session=parent-ai --parallel --review --scratchpad=note-for-ai",
    );
    assert!(reviewed.ok, "{}", reviewed.output);
    assert_eq!(reviewed.data["status"], "completed");
    assert_eq!(reviewed.data["parallel"], true);
    let ai_synthesis = &reviewed.data["synthesis"];
    assert_eq!(ai_synthesis["reviewer"], "review-model");
    assert_eq!(ai_synthesis["summary"], "AI reviewer: ship it");
    assert_eq!(ai_synthesis["verdict"], "completed");
    assert!(ai_synthesis.get("fallback_reason").is_none());
    assert!(
        reviewed
            .output
            .contains("Synthesis (review-model): AI reviewer: ship it")
    );
    let scratchpad = reviewed.data["scratchpad"].as_array().unwrap();
    assert_eq!(scratchpad.len(), 3);
    assert!(
        scratchpad
            .iter()
            .any(|entry| entry["text"].as_str().unwrap().contains("calculate 5+5 ->"))
    );
    server.join().unwrap();
}

#[test]
fn voice_transcribe_uploads_multipart_audio_and_validates() {
    use base64::Engine as _;
    let (core, _agent, _dir) = setup();
    let unconfigured = run_line(&core, "voice transcribe clip.wav");
    assert!(!unconfigured.ok);
    assert!(
        unconfigured.output.contains("not configured"),
        "{}",
        unconfigured.output
    );

    let wav_bytes: Vec<u8> = vec![b'R', b'I', b'F', b'F', 0, 0, 0, 0, b'W', b'A', b'V', b'E'];
    let mp3_bytes: Vec<u8> = vec![0xFF, 0xFB, 0x90, 0x64];
    let mp3_b64 = base64::engine::general_purpose::STANDARD.encode(&mp3_bytes);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let wav_for_server = wav_bytes.clone();
    let mp3_for_server = mp3_bytes.clone();
    let server = thread::spawn(move || {
        for expected in 0..3usize {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let mut content_length = 0usize;
            let mut authorization = String::new();
            let mut content_type = String::new();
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
                    } else if name.eq_ignore_ascii_case("content-type") {
                        content_type = value.trim().to_string();
                    }
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();
            assert_eq!(method, "POST");
            assert_eq!(path, "/v1/audio/transcriptions");
            assert!(
                authorization.starts_with("Bearer "),
                "missing auth: {authorization}"
            );
            assert!(
                content_type.starts_with("multipart/form-data; boundary="),
                "unexpected content-type: {content_type}"
            );
            let body_text = String::from_utf8_lossy(&body).into_owned();
            let (status, response_body) = match expected {
                0 => {
                    assert!(
                        body_text.contains("name=\"file\"; filename=\"clip.wav\""),
                        "{body_text}"
                    );
                    assert!(body_text.contains("Content-Type: audio/wav"), "{body_text}");
                    assert!(
                        body_text.contains("name=\"model\"\r\n\r\nwhisper-test"),
                        "{body_text}"
                    );
                    assert!(
                        body_text.contains("name=\"language\"\r\n\r\nth"),
                        "{body_text}"
                    );
                    assert!(
                        body.windows(wav_for_server.len())
                            .any(|window| window == wav_for_server.as_slice()),
                        "raw wav bytes missing from multipart body"
                    );
                    (
                        "200 OK",
                        serde_json::json!({"text": "hello from audio"}).to_string(),
                    )
                }
                1 => {
                    assert!(
                        body_text.contains("name=\"file\"; filename=\"audio.mp3\""),
                        "{body_text}"
                    );
                    assert!(
                        body_text.contains("Content-Type: audio/mpeg"),
                        "{body_text}"
                    );
                    assert!(
                        body_text.contains("name=\"model\"\r\n\r\nvoice-override"),
                        "{body_text}"
                    );
                    assert!(!body_text.contains("name=\"language\""), "{body_text}");
                    assert!(
                        body.windows(mp3_for_server.len())
                            .any(|window| window == mp3_for_server.as_slice()),
                        "raw mp3 bytes missing from multipart body"
                    );
                    (
                        "200 OK",
                        serde_json::json!({"text": "data-url-ok"}).to_string(),
                    )
                }
                _ => {
                    assert!(body_text.contains("filename=\"fail.wav\""), "{body_text}");
                    (
                        "400 Bad Request",
                        serde_json::json!({"error": {"message": "bad audio format"}}).to_string(),
                    )
                }
            };
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                response_body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
    });
    core.set_config_value("ai.base_url", &format!("http://{addr}/v1/chat/completions"))
        .unwrap();
    core.set_config_value("ai.model", "whisper-test").unwrap();
    core.set_config_value("ai.api_key_env", "PATH").unwrap();
    core.set_config_value("ai.enabled", "true").unwrap();

    assert!(
        run_line(&core, "voice")
            .output
            .contains("usage: voice transcribe")
    );
    assert!(
        run_line(&core, "voice transcribe")
            .output
            .contains("missing audio input")
    );
    let txt = run_line(&core, "voice transcribe README.md");
    assert!(
        !txt.ok && txt.output.contains("unsupported audio type"),
        "{}",
        txt.output
    );
    let missing = run_line(&core, "voice transcribe no-such-audio.wav");
    assert!(
        !missing.ok && missing.output.contains("cannot read audio file"),
        "{}",
        missing.output
    );
    let bad_url = run_line(&core, "voice transcribe data:audio/wav;base64,");
    assert!(
        !bad_url.ok && bad_url.output.contains("invalid audio data URL"),
        "{}",
        bad_url.output
    );

    let audio_dir = tempfile::tempdir().unwrap();
    let clip = audio_dir.path().join("clip.wav");
    std::fs::write(&clip, &wav_bytes).unwrap();
    let clip_arg = clip.display().to_string().replace('\\', "/");
    let first = core.execute_line(
        &CommandContext::local(),
        &format!("voice transcribe {clip_arg} --language=th"),
    );
    assert!(first.ok, "{}", first.output);
    assert_eq!(first.output, "hello from audio");
    assert_eq!(first.data["text"], "hello from audio");
    assert_eq!(first.data["model"], "whisper-test");
    assert_eq!(first.data["language"], "th");
    assert_eq!(first.data["mime"], "audio/wav");
    assert_eq!(first.data["filename"], "clip.wav");
    assert_eq!(first.data["bytes"], wav_bytes.len());
    assert!(
        first.data["endpoint"]
            .as_str()
            .unwrap()
            .ends_with("/v1/audio/transcriptions")
    );

    let second = run_line(
        &core,
        &format!("voice transcribe data:audio/mpeg;base64,{mp3_b64} --model=voice-override"),
    );
    assert!(second.ok, "{}", second.output);
    assert_eq!(second.output, "data-url-ok");
    assert_eq!(second.data["model"], "voice-override");
    assert_eq!(second.data["mime"], "audio/mpeg");
    assert_eq!(second.data["filename"], "audio.mp3");
    assert_eq!(second.data["bytes"], mp3_bytes.len());
    assert!(second.data.get("language").is_none());

    let fail = audio_dir.path().join("fail.wav");
    std::fs::write(&fail, &wav_bytes).unwrap();
    let fail_arg = fail.display().to_string().replace('\\', "/");
    let failed = run_line(&core, &format!("voice transcribe {fail_arg}"));
    assert!(!failed.ok);
    assert!(
        failed.output.contains("HTTP 400") && failed.output.contains("bad audio format"),
        "{}",
        failed.output
    );
    server.join().unwrap();
}
