//! Built-in WOR commands. Every interface executes these through the same
//! `CommandRunner` implementation on the core.

use crate::{Core, Schedule, ToolApproval, approvals, lock_mutex, lock_rw, permissions, schedules};

std::thread_local! {
    static PLUGIN_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}
use serde::Serialize;
use serde_json::{Value, json};
use wor_command::{
    Command, CommandContext, CommandResponse, CommandRunner, CommandSpec, format_help, parse_input,
};
use wor_context::{MessageRole, Session};
use wor_model::{Capability, Permission, Principal, Role, Task, TaskRequest, TaskStatus};

fn builtin_specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new(
            "help",
            "help [command]",
            "Show available commands or details for one",
        ),
        CommandSpec::new("version", "version", "Show the WOR version"),
        CommandSpec::new(
            "status",
            "status",
            "Show system overview and current principal",
        ),
        CommandSpec::new(
            "health",
            "health [--refresh]",
            "Show backend and overall health",
        ),
        CommandSpec::new(
            "backends",
            "backends",
            "List backends with state, stats and capabilities",
        ),
        CommandSpec::new(
            "capabilities",
            "capabilities",
            "List capabilities and the backends that provide them",
        ),
        CommandSpec::new(
            "run",
            "run <capability> [key=value... | json]",
            "Execute a capability now and print its result",
        ),
        CommandSpec::new(
            "submit",
            "submit <capability> [key=value... | json]",
            "Queue a capability in the background",
        ),
        CommandSpec::new("tasks", "tasks [--limit=N]", "List recent tasks"),
        CommandSpec::new(
            "task",
            "task <list|show|wait|cancel> ...",
            "List, inspect, wait for or cancel tasks",
        ),
        CommandSpec::new(
            "events",
            "events [--limit=N]",
            "Show recent persisted events",
        ),
        CommandSpec::new(
            "config",
            "config <show|get|set|init|path> ...",
            "Inspect or update configuration",
        ),
        CommandSpec::new(
            "token",
            "token <create|list|revoke> ...",
            "Manage API tokens",
        )
        .admin(),
        CommandSpec::new(
            "memory",
            "memory <sessions|show|rename|fork|clear> ...",
            "Inspect, rename, fork or clear agent session memory",
        ),
        CommandSpec::new(
            "schedule",
            "schedule <add|list|remove|run> ...",
            "Manage automations: run a command later (in_secs) or on an interval (every_secs)",
        ),
        CommandSpec::new(
            "permission",
            "permission <list|show|set|reset> ...",
            "Inspect or change the per-session permission preset (read_only, workspace_write, full_access)",
        ),
        CommandSpec::new(
            "approvals",
            "approvals <list|mode|allow|deny> ...",
            "Tool-level approvals: set session mode auto/ask and allow or deny pending mutating tool calls",
        ),
        CommandSpec::new(
            "feedback",
            "feedback <set|list|clear> ...",
            "Record, list or clear thumbs up/down feedback for assistant messages",
        ),
        CommandSpec::new(
            "worktree",
            "worktree <list|create|remove> ...",
            "Manage git worktrees per session (create under data_dir/worktrees, list, remove)",
        ),
        CommandSpec::new(
            "git",
            "git <status|diff|stage|unstage|commit|log|branches|checkout> ... [--repo=path]",
            "Inspect git status/diffs/history/branches, switch branches and stage or commit changes",
        ),
        CommandSpec::new(
            "update",
            "update <check|download> [--manifest=url] [--output=path]",
            "Check a release manifest for updates or download and SHA-256 verify a release artifact",
        ),
        CommandSpec::new(
            "skills",
            "skills <list|show|enable|disable|install|remove> ...",
            "Discover, install, enable/disable or remove SKILL.md skill bundles",
        ),
        CommandSpec::new(
            "plugin",
            "plugin <list|show|search|enable|disable|install|remove> ...",
            "Manage command-alias plugins, search a remote registry and install manifests with sha256 verification",
        ),
        CommandSpec::new(
            "prompt",
            "prompt <list|show|set|remove|render> ...",
            "Manage persisted prompt templates / custom slash commands and render {args} placeholders",
        ),
        CommandSpec::new(
            "usage",
            "usage [summary] [--session=id]",
            "Aggregate token usage and estimated cost across sessions (requests, models, daily)",
        ),
        CommandSpec::new(
            "session",
            "session <export|import|search> ...",
            "Export a session as JSON/Markdown/HTML, import a session JSON or run semantic session search",
        ),
        CommandSpec::new(
            "settings",
            "settings <get|set|shortcuts> ...",
            "Read or update user settings (custom_instructions, ui_accent, ui_density) and list keyboard shortcuts",
        ),
        CommandSpec::new(
            "mcp",
            "mcp <list|add|test|tools|call|login|complete|account|logout|remove|enable|disable> ...",
            "Manage MCP HTTP servers/connectors and call their tools",
        ),
        CommandSpec::new("whoami", "whoami", "Show the current principal"),
    ]
}

fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn require(principal: &Principal, permission: Permission) -> Result<(), CommandResponse> {
    if principal.can(permission) {
        Ok(())
    } else {
        Err(CommandResponse::err(format!(
            "permission denied: this command requires the '{}' permission (principal '{}' has role '{}')",
            permission, principal.name, principal.role
        )))
    }
}

fn missing_arg(usage: &str) -> CommandResponse {
    CommandResponse::err(format!("missing argument. usage: {usage}"))
}

fn parse_limit(command: &Command, default: usize, max: usize) -> Result<usize, CommandResponse> {
    match command.flag("limit") {
        None => Ok(default.min(max).max(1)),
        Some(raw) => raw.parse::<usize>().map(|n| n.clamp(1, max)).map_err(|_| {
            CommandResponse::err(format!(
                "invalid --limit value '{raw}': expected a positive integer"
            ))
        }),
    }
}

fn render_output(output: Option<&Value>) -> String {
    match output {
        None | Some(Value::Null) => "(no output)".to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(value) => {
            if let Some(formatted) = value.get("formatted").and_then(Value::as_str) {
                return formatted.to_string();
            }
            if let Some(overview) = value.get("overview").and_then(Value::as_str) {
                let mut text = overview.to_string();
                if let Some(sections) = value.get("sections").and_then(Value::as_array) {
                    for section in sections {
                        text.push_str("\n\n=== ");
                        text.push_str(section.get("title").and_then(Value::as_str).unwrap_or(""));
                        text.push_str(" ===");
                        if let Some(summary) = section.get("summary").and_then(Value::as_str) {
                            text.push('\n');
                            text.push_str(summary);
                        }
                        if let Some(details) = section.get("details").and_then(Value::as_array) {
                            for detail in details {
                                if let Some(line) = detail.as_str() {
                                    text.push_str("\n- ");
                                    text.push_str(line);
                                }
                            }
                        }
                    }
                }
                return text;
            }
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        }
    }
}

fn error_text(task: &Task) -> String {
    match &task.error {
        Some(error) => format!("{}: {}", error.code, error.message),
        None => "unknown error".to_string(),
    }
}

/// Format Unix milliseconds as `YYYY-MM-DDTHH:MM:SSZ` (UTC).
fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn message_role_label(role: MessageRole) -> &'static str {
    match role {
        MessageRole::User => "User",
        MessageRole::Assistant => "Assistant",
        MessageRole::System => "System",
        MessageRole::Tool => "Tool",
    }
}

fn message_meta_line(metadata: Option<&Value>) -> Option<String> {
    let metadata = metadata?;
    let model = metadata.get("model").and_then(Value::as_str);
    let usage = metadata.get("usage").filter(|value| value.is_object());
    if model.is_none() && usage.is_none() {
        return None;
    }
    let mut parts = Vec::new();
    if let Some(model) = model.filter(|value| !value.trim().is_empty()) {
        parts.push(format!("model: {model}"));
    }
    if let Some(usage) = usage {
        let prompt = usage
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = usage
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total = usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(prompt + completion);
        parts.push(format!("tokens: {prompt}+{completion}={total}"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn render_session_markdown(session: &Session) -> String {
    let mut out = String::new();
    out.push_str(&format!("# WOR session: {}\n\n", session.id));
    if let Some(title) = session
        .title
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        out.push_str(&format!("**Title:** {title}\n\n"));
    }
    out.push_str(&format!(
        "**Exported:** {} · {} message(s)\n\n---\n\n",
        format_ts(wor_model::now_ms()),
        session.messages.len()
    ));
    for message in &session.messages {
        out.push_str(&format!(
            "## {} · {}\n\n",
            message_role_label(message.role),
            format_ts(message.timestamp_ms)
        ));
        if let Some(meta) = message_meta_line(message.metadata.as_ref()) {
            out.push_str(&format!("> {meta}\n\n"));
        }
        out.push_str(message.content.trim_end());
        out.push_str("\n\n");
    }
    out.trim_end().to_string() + "\n"
}

fn render_session_html(session: &Session) -> String {
    let title = session
        .title
        .as_deref()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(&session.id);
    let mut out = String::new();
    out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str(&format!(
        "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>WOR session · {}</title>\n",
        escape_html(&session.id)
    ));
    out.push_str(
        "<style>body{margin:0;background:#0b1120;color:#e2e8f0;font:15px/1.6 system-ui,sans-serif}main{max-width:860px;margin:0 auto;padding:32px 20px}h1{margin:0 0 4px;font-size:1.5rem}header p{margin:0;color:#94a3b8;font-size:.85rem}article{margin:18px 0;padding:14px 16px;border-radius:12px;background:#111c33;border:1px solid #1e293b}article.user{background:#12233f}article.assistant{background:#102a24}.role{font-size:.72rem;letter-spacing:.08em;text-transform:uppercase;color:#8ba3c7}.meta{font-size:.75rem;color:#94a3b8;margin-bottom:6px}pre{white-space:pre-wrap;word-break:break-word;margin:0;font:inherit}</style>\n",
    );
    out.push_str("</head>\n<body>\n<main>\n");
    out.push_str(&format!(
        "<header><h1>{}</h1><p>session {} · {} message(s) · exported {}</p></header>\n",
        escape_html(title),
        escape_html(&session.id),
        session.messages.len(),
        escape_html(&format_ts(wor_model::now_ms()))
    ));
    for message in &session.messages {
        let role_class = match message.role {
            MessageRole::User => "user",
            MessageRole::Assistant => "assistant",
            MessageRole::System => "system",
            MessageRole::Tool => "tool",
        };
        out.push_str(&format!(
            "<article class=\"{role_class}\"><div class=\"role\">{} · {}</div>",
            message_role_label(message.role),
            escape_html(&format_ts(message.timestamp_ms))
        ));
        if let Some(meta) = message_meta_line(message.metadata.as_ref()) {
            out.push_str(&format!("<div class=\"meta\">{}</div>", escape_html(&meta)));
        }
        out.push_str(&format!(
            "<pre>{}</pre></article>\n",
            escape_html(message.content.trim_end())
        ));
    }
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

fn format_ts(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { year + 1 } else { year };
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

impl CommandRunner for Core {
    fn run_command(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        // Session permission presets gate tool execution (`run` / `submit`).
        if matches!(command.name.as_str(), "run" | "submit")
            && let Some(raw) = command.arg(0)
            && let Ok(capability) = Capability::new(raw)
        {
            let session = command
                .flag("session")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default");
            if let Err(reason) = self.check_permission_preset(session, capability.as_str()) {
                return CommandResponse::err(format!("permission denied: {reason}"));
            }
            // Tool-level approval gate: in `ask` mode mutating tools are held
            // as pending requests until `approvals allow <id>` runs them.
            if self.approval_mode(session) == "ask"
                && approvals::requires_approval(capability.as_str())
                && let Ok(input) = parse_input(&command.args[1..])
            {
                let request = self.request_approval(
                    session,
                    capability.as_str(),
                    input,
                    Some(ctx.principal.name.clone()),
                );
                return CommandResponse::err_data(
                    format!(
                        "approval required: request {} for {} — use 'approvals allow {}' or 'approvals deny {}'",
                        request.id,
                        capability.as_str(),
                        request.id,
                        request.id
                    ),
                    json!({"approval": request, "status": "pending"}),
                );
            }
        }
        match command.name.as_str() {
            "help" => self.cmd_help(command),
            "version" => CommandResponse::ok_data(
                format!("WOR {version}", version = crate::VERSION),
                json!({"name": "WOR", "version": crate::VERSION}),
            ),
            "status" => self.cmd_status(ctx),
            "health" => self.cmd_health(ctx, command),
            "backends" => self.cmd_backends(ctx),
            "capabilities" | "caps" => self.cmd_capabilities(ctx),
            "run" => self.cmd_run(ctx, command),
            "submit" => self.cmd_submit(ctx, command),
            "tasks" => self.cmd_tasks(ctx, command),
            "task" => self.cmd_task(ctx, command),
            "events" => self.cmd_events(ctx, command),
            "config" => self.cmd_config(ctx, command),
            "token" => self.cmd_token(ctx, command),
            "memory" => self.cmd_memory(ctx, command),
            "schedule" => self.cmd_schedules(ctx, command),
            "permission" => self.cmd_permission(ctx, command),
            "approvals" => self.cmd_approvals(ctx, command),
            "feedback" => self.cmd_feedback(ctx, command),
            "worktree" => self.cmd_worktree(ctx, command),
            "git" => self.cmd_git(ctx, command),
            "update" => self.cmd_update(ctx, command),
            "skills" => self.cmd_skills(ctx, command),
            "plugin" => self.cmd_plugin(ctx, command),
            "prompt" => self.cmd_prompt(ctx, command),
            "usage" => self.cmd_usage(ctx, command),
            "session" => self.cmd_session(ctx, command),
            "settings" => self.cmd_settings(ctx, command),
            "mcp" => self.cmd_mcp(ctx, command),
            "whoami" => self.cmd_whoami(ctx),
            other => {
                let extensions = lock_rw(&self.inner.extensions).clone();
                for extension in extensions {
                    if let Some(response) = extension.run(ctx, command) {
                        return response;
                    }
                }
                // Plugin command aliases: an enabled plugin can map an unknown
                // command name to a WOR command line (with `{args}` expansion).
                let raw_args = command.args.join(" ");
                match self.resolve_plugin_command(other, &raw_args) {
                    Ok(Some(line)) => {
                        let depth = PLUGIN_DEPTH.with(|cell| cell.get());
                        if depth >= 4 {
                            return CommandResponse::err(format!(
                                "error: plugin command '{other}' recursion limit exceeded"
                            ));
                        }
                        PLUGIN_DEPTH.with(|cell| cell.set(depth + 1));
                        let response = self.execute_line(ctx, &line);
                        PLUGIN_DEPTH.with(|cell| cell.set(depth));
                        return response;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        return CommandResponse::err(format!(
                            "error: plugin command '{other}': {err}"
                        ));
                    }
                }
                CommandResponse::err(format!(
                    "error: unknown command '{other}'. Run 'help' to list commands."
                ))
            }
        }
    }

    fn command_specs(&self) -> Vec<CommandSpec> {
        let mut specs = builtin_specs();
        for extension in lock_rw(&self.inner.extensions).iter() {
            specs.extend(extension.specs());
        }
        specs
    }
}

impl Core {
    fn cmd_help(&self, command: &Command) -> CommandResponse {
        let specs = self.command_specs();
        match command.arg(0) {
            None => {
                let text = format_help(&specs);
                CommandResponse::ok_data(text, to_value(&specs))
            }
            Some(requested) => {
                let name = match requested {
                    "caps" => "capabilities",
                    other => other,
                };
                match specs
                    .iter()
                    .find(|spec| spec.name.eq_ignore_ascii_case(name))
                {
                    Some(spec) => {
                        let admin = if spec.admin_only {
                            "\n  requires: manage permission (admin role)"
                        } else {
                            ""
                        };
                        CommandResponse::ok_data(
                            format!(
                                "{name} — {summary}\n  usage: {usage}{admin}",
                                summary = spec.summary,
                                usage = spec.usage
                            ),
                            to_value(spec),
                        )
                    }
                    None => CommandResponse::err(format!("unknown command '{requested}'")),
                }
            }
        }
    }

    fn cmd_status(&self, ctx: &CommandContext) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let value = self.status_value(&ctx.principal);
        let principal = &ctx.principal;
        let text = format!(
            "WOR {} ({}, {})\nprincipal: {} ({}, via {})\ndata dir: {}\nbackends: {} total (healthy {}, degraded {}, unhealthy {}, unknown {})\ncapabilities: {}\ntasks: {} total\nmemory: {} sessions, {} messages",
            value["version"].as_str().unwrap_or(crate::VERSION),
            value["state"].as_str().unwrap_or("unknown"),
            value["mode"].as_str().unwrap_or("autonomous"),
            principal.name,
            principal.role,
            principal.source,
            value["data_dir"].as_str().unwrap_or(""),
            value["backends"]["total"],
            value["backends"]["healthy"],
            value["backends"]["degraded"],
            value["backends"]["unhealthy"],
            value["backends"]["unknown"],
            value["capabilities"],
            value["tasks"]["total"],
            value["memory"]["sessions"],
            value["memory"]["messages"],
        );
        CommandResponse::ok_data(text, value)
    }

    fn cmd_health(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let health = self.health(command.flag_bool("refresh"));
        let mut text = format!("overall: {}", health.overall);
        if health.backends.is_empty() {
            text.push_str("\n(no backends registered)");
        }
        for backend in &health.backends {
            let checked = backend
                .checked_at_ms
                .map(format_ts)
                .unwrap_or_else(|| "-".to_string());
            text.push_str(&format!(
                "\n{:<18} {:<10} {:<28} {}",
                backend.backend_id, backend.state, backend.message, checked
            ));
        }
        CommandResponse::ok_data(text, to_value(&health))
    }

    fn cmd_backends(&self, ctx: &CommandContext) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let backends = self.backends();
        let mut text = format!(
            "{:<20} {:<10} {:<10} {:<12} {:<10} {}",
            "ID", "KIND", "STATE", "TASKS(OK)", "VERSION", "NAME"
        );
        for backend in &backends {
            text.push_str(&format!(
                "\n{:<20} {:<10} {:<10} {:<12} {:<10} {}",
                backend.descriptor.id,
                backend.descriptor.kind.to_string(),
                backend.state.to_string(),
                format!(
                    "{}/{}",
                    backend.stats.tasks_succeeded, backend.stats.tasks_total
                ),
                backend.descriptor.version,
                backend.descriptor.name,
            ));
            let caps: Vec<&str> = backend
                .descriptor
                .capabilities
                .iter()
                .map(|c| c.as_str())
                .collect();
            text.push_str(&format!("\n    capabilities: {}", caps.join(", ")));
            if let Some(error) = &backend.last_error {
                text.push_str(&format!(
                    "\n    last error: {}: {}",
                    error.code, error.message
                ));
            }
        }
        CommandResponse::ok_data(text, to_value(&backends))
    }

    fn cmd_capabilities(&self, ctx: &CommandContext) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let capabilities = self.capabilities();
        let mut text = format!("{:<22} {:<36} {}", "CAPABILITY", "BACKENDS", "PREFERRED");
        for info in &capabilities {
            text.push_str(&format!(
                "\n{:<22} {:<36} {}",
                info.capability.as_str(),
                info.backends.join(", "),
                info.preferred.as_deref().unwrap_or("-"),
            ));
        }
        CommandResponse::ok_data(text, to_value(&capabilities))
    }

    fn cmd_run(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Execute) {
            return resp;
        }
        let Some(raw_capability) = command.arg(0) else {
            return missing_arg("run <capability> [key=value... | json]");
        };
        let capability = match Capability::new(raw_capability) {
            Ok(cap) => cap,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let input = match parse_input(&command.args[1..]) {
            Ok(input) => input,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let mut request = TaskRequest::new(capability, input);
        if let Some(timeout) = command.flag("timeout") {
            match timeout.parse::<u64>() {
                Ok(ms) if ms > 0 => request = request.with_timeout_ms(ms),
                _ => {
                    return CommandResponse::err(format!(
                        "invalid --timeout value '{timeout}': expected a positive integer"
                    ));
                }
            }
        }
        let task = match self.execute_task(request, Some(ctx.principal.name.clone())) {
            Ok(task) => task,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let data = to_value(&task);
        match task.status {
            TaskStatus::Succeeded => {
                CommandResponse::ok_data(render_output(task.output.as_ref()), data)
            }
            _ => CommandResponse::err_data(
                format!("task {} {}: {}", task.id, task.status, error_text(&task)),
                data,
            ),
        }
    }

    fn cmd_submit(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Execute) {
            return resp;
        }
        let Some(raw_capability) = command.arg(0) else {
            return missing_arg("submit <capability> [key=value... | json]");
        };
        let capability = match Capability::new(raw_capability) {
            Ok(cap) => cap,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let input = match parse_input(&command.args[1..]) {
            Ok(input) => input,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let mut request = TaskRequest::new(capability, input);
        if let Some(timeout) = command.flag("timeout") {
            match timeout.parse::<u64>() {
                Ok(ms) if ms > 0 => request = request.with_timeout_ms(ms),
                _ => {
                    return CommandResponse::err(format!(
                        "invalid --timeout value '{timeout}': expected a positive integer"
                    ));
                }
            }
        }
        match self.submit_task(request, Some(ctx.principal.name.clone())) {
            Ok(task) => CommandResponse::ok_data(
                format!(
                    "submitted task {} ({}) — use 'task wait {}' to wait for it",
                    task.id, task.capability, task.id
                ),
                to_value(&task),
            ),
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn cmd_tasks(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let limit = match parse_limit(command, 20, 200) {
            Ok(limit) => limit,
            Err(resp) => return resp,
        };
        let tasks = match self.list_tasks(limit) {
            Ok(tasks) => tasks,
            Err(err) => return CommandResponse::err(format!("error: {err}")),
        };
        let text = if tasks.is_empty() {
            "no tasks".to_string()
        } else {
            let mut text = format!(
                "{:<18} {:<11} {:<18} {:<18} {:<22} {}",
                "ID", "STATUS", "CAPABILITY", "BACKEND", "CREATED", "REQUESTED BY"
            );
            for task in &tasks {
                text.push_str(&format!(
                    "\n{:<18} {:<11} {:<18} {:<18} {:<22} {}",
                    task.id,
                    task.status.to_string(),
                    task.capability.as_str(),
                    task.backend_id.as_deref().unwrap_or("-"),
                    format_ts(task.created_at_ms),
                    task.requested_by.as_deref().unwrap_or("-"),
                ));
            }
            text
        };
        CommandResponse::ok_data(text, to_value(&tasks))
    }

    fn cmd_task(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "list" => self.cmd_tasks(ctx, command),
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("task show <id>");
                };
                match self.get_task(id) {
                    Ok(Some(task)) => {
                        let text = serde_json::to_string_pretty(&task)
                            .unwrap_or_else(|_| format!("{task:?}"));
                        CommandResponse::ok_data(text, to_value(&task))
                    }
                    Ok(None) => CommandResponse::err(format!("task '{id}' not found")),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "wait" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("task wait <id> [--timeout=ms]");
                };
                let timeout_ms = match command.flag("timeout") {
                    None => 60_000u64,
                    Some(raw) => match raw.parse::<u64>() {
                        Ok(ms) if ms > 0 => ms.min(3_600_000),
                        _ => {
                            return CommandResponse::err(format!(
                                "invalid --timeout value '{raw}': expected a positive integer"
                            ));
                        }
                    },
                };
                match self.wait_task(id, Some(timeout_ms)) {
                    Ok(task) => {
                        let data = to_value(&task);
                        match task.status {
                            TaskStatus::Succeeded => {
                                CommandResponse::ok_data(render_output(task.output.as_ref()), data)
                            }
                            status if status.is_terminal() => CommandResponse::err_data(
                                format!("task {} {}: {}", task.id, status, error_text(&task)),
                                data,
                            ),
                            status => CommandResponse::err_data(
                                format!(
                                    "task {} is still {} after {timeout_ms} ms",
                                    task.id, status
                                ),
                                data,
                            ),
                        }
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "cancel" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("task cancel <id>");
                };
                match self.cancel_task(id) {
                    Ok(task) => {
                        let data = to_value(&task);
                        if task.status == TaskStatus::Cancelled {
                            CommandResponse::ok_data(
                                format!("cancelled task {} ({})", task.id, task.capability),
                                data,
                            )
                        } else {
                            CommandResponse::ok_data(
                                format!(
                                    "task {} is already {}; nothing to cancel",
                                    task.id, task.status
                                ),
                                data,
                            )
                        }
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown task subcommand '{other}'. usage: task <list|show|wait|cancel> ..."
            )),
        }
    }

    fn cmd_events(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let limit = match parse_limit(command, 20, 1000) {
            Ok(limit) => limit,
            Err(resp) => return resp,
        };
        match self.events(limit) {
            Ok(events) => {
                let text = if events.is_empty() {
                    "no events".to_string()
                } else {
                    events
                        .iter()
                        .map(|event| {
                            format!(
                                "{}  {:<22} {:<10} {}",
                                format_ts(event.timestamp_ms),
                                event.kind.as_str(),
                                event.source,
                                event.data
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                CommandResponse::ok_data(text, to_value(&events))
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn cmd_config(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("show");
        match sub {
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let value = self.config().to_json();
                let text = serde_json::to_string_pretty(&value).unwrap_or_default();
                CommandResponse::ok_data(text, value)
            }
            "get" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(key) = command.arg(1) else {
                    return missing_arg("config get <key>");
                };
                match self.config().get_value(key) {
                    Ok(value) => {
                        let text = match &value {
                            Value::String(text) => text.clone(),
                            Value::Null => "null".to_string(),
                            other => other.to_string(),
                        };
                        CommandResponse::ok_data(text, json!({"key": key, "value": value}))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "set" => {
                if let Err(resp) = require(&ctx.principal, Permission::Manage) {
                    return resp;
                }
                let Some(key) = command.arg(1) else {
                    return missing_arg("config set <key> <value>");
                };
                if command.args.len() < 3 {
                    return missing_arg(
                        "config set <key> <value> (quote an empty string to clear)",
                    );
                }
                let raw_value = command.args[2..].join(" ");
                match self.set_config_value(key, &raw_value) {
                    Ok(value) => {
                        let shown = match &value {
                            Value::String(text) => text.clone(),
                            Value::Null => "null (cleared)".to_string(),
                            other => other.to_string(),
                        };
                        CommandResponse::ok_data(
                            format!("{key} = {shown}"),
                            json!({"key": key, "value": value}),
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "init" => {
                if let Err(resp) = require(&ctx.principal, Permission::Manage) {
                    return resp;
                }
                let config = self.config();
                match config.save() {
                    Ok(()) => {
                        let path = self.config_path();
                        CommandResponse::ok_data(
                            format!("wrote configuration to {}", path.display()),
                            json!({"path": path.display().to_string()}),
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "path" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let path = self.config_path();
                CommandResponse::ok_data(
                    path.display().to_string(),
                    json!({"path": path.display().to_string()}),
                )
            }
            other => CommandResponse::err(format!(
                "unknown config subcommand '{other}'. usage: config <show|get|set|init|path> ..."
            )),
        }
    }

    fn cmd_token(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if let Err(resp) = require(&ctx.principal, Permission::Manage) {
            return resp;
        }
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "create" => {
                let Some(name) = command.arg(1) else {
                    return missing_arg("token create <name> [--role=operator]");
                };
                let role_raw = command.flag("role").unwrap_or("operator");
                let Some(role) = Role::parse(role_raw) else {
                    return CommandResponse::err(format!(
                        "error: invalid role '{role_raw}' (expected viewer, operator or admin)"
                    ));
                };
                match self.create_token(name, role) {
                    Ok((record, secret)) => {
                        let text = format!(
                            "created token {} for '{}' with role {}\ntoken: {}\nstore this token now: it is shown once and cannot be recovered",
                            record.id, record.name, record.role, secret
                        );
                        CommandResponse::ok_data(text, json!({"record": record, "token": secret}))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "list" => {
                let tokens = self.list_tokens();
                let mut text = format!("{:<18} {:<24} {:<10} {}", "ID", "NAME", "ROLE", "CREATED");
                if tokens.is_empty() {
                    text = "no tokens".to_string();
                }
                for token in &tokens {
                    text.push_str(&format!(
                        "\n{:<18} {:<24} {:<10} {}",
                        token.id,
                        token.name,
                        token.role,
                        format_ts(token.created_at_ms)
                    ));
                }
                CommandResponse::ok_data(text, to_value(&tokens))
            }
            "revoke" => {
                let Some(id) = command.arg(1) else {
                    return missing_arg("token revoke <id>");
                };
                match self.revoke_token(id) {
                    Ok(Some(record)) => CommandResponse::ok_data(
                        format!("revoked token {} ({})", record.id, record.name),
                        to_value(&record),
                    ),
                    Ok(None) => CommandResponse::err(format!("token '{id}' not found")),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown token subcommand '{other}'. usage: token <create|list|revoke> ..."
            )),
        }
    }

    fn cmd_memory(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("sessions");
        match sub {
            "sessions" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let sessions = self.context().sessions();
                let text = if sessions.is_empty() {
                    "no sessions".to_string()
                } else {
                    let mut text = format!(
                        "{:<24} {:<9} {:<22} {}",
                        "SESSION", "MESSAGES", "UPDATED", "TITLE"
                    );
                    for session in &sessions {
                        text.push_str(&format!(
                            "\n{:<24} {:<9} {:<22} {}",
                            session.id,
                            session.message_count,
                            format_ts(session.updated_at_ms),
                            session.title.as_deref().unwrap_or("-"),
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&sessions))
            }
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("memory show <session>");
                };
                match self.context().session(id) {
                    Some(session) => {
                        let mut text = format!(
                            "session {} ({} messages)",
                            session.id,
                            session.messages.len()
                        );
                        if let Some(title) = &session.title {
                            text.push_str(&format!(" — {title}"));
                        }
                        for message in &session.messages {
                            text.push_str(&format!("\n{}: {}", message.role, message.content));
                        }
                        CommandResponse::ok_data(text, to_value(&session))
                    }
                    None => CommandResponse::err(format!("session '{id}' not found")),
                }
            }
            "rename" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("memory rename <session> <title>");
                };
                let title = command.args[2..].join(" ");
                let title = title.trim();
                if title.is_empty() {
                    return missing_arg("memory rename <session> <title>");
                }
                match self.context().set_title(id, title) {
                    Ok(()) => {
                        self.publish_event(
                            wor_event::EventKind::MemoryUpdated,
                            json!({"action": "rename", "session": id, "title": title}),
                        );
                        CommandResponse::ok_data(
                            format!("renamed session '{id}' to '{title}'"),
                            json!({"session": id, "title": title}),
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "fork" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(source) = command.arg(1) else {
                    return missing_arg("memory fork <source> <target>");
                };
                let Some(target) = command.arg(2) else {
                    return missing_arg("memory fork <source> <target>");
                };
                if source == target {
                    return CommandResponse::err("source and target session must differ");
                }
                let Some(session) = self.context().session(source) else {
                    return CommandResponse::err(format!("session '{source}' not found"));
                };
                if self.context().session(target).is_some() {
                    return CommandResponse::err(format!("session '{target}' already exists"));
                }
                let mut copied = 0usize;
                for message in session.messages {
                    if let Err(err) = self.context().append_with_metadata(
                        target,
                        message.role,
                        message.content,
                        message.metadata,
                    ) {
                        return CommandResponse::err(format!("error: {err}"));
                    }
                    copied += 1;
                }
                self.publish_event(
                    wor_event::EventKind::MemoryUpdated,
                    json!({"action": "fork", "source": source, "target": target, "messages": copied}),
                );
                CommandResponse::ok_data(
                    format!("forked session '{source}' -> '{target}' ({copied} messages)"),
                    json!({"source": source, "target": target, "messages": copied}),
                )
            }
            "clear" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                if command.flag_bool("all") || command.arg(1) == Some("--all") {
                    return match self.clear_memory(None) {
                        Ok(count) => CommandResponse::ok_data(
                            format!("cleared {count} session(s)"),
                            json!({"cleared_sessions": count}),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    };
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("memory clear <session> | memory clear --all");
                };
                match self.clear_memory(Some(id)) {
                    Ok(removed) if removed > 0 => CommandResponse::ok_data(
                        format!("cleared session '{id}'"),
                        json!({"session": id, "cleared": true}),
                    ),
                    Ok(_) => CommandResponse::err_data(
                        format!("session '{id}' not found"),
                        json!({"session": id, "cleared": false}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown memory subcommand '{other}'. usage: memory <sessions|show|rename|fork|clear> ..."
            )),
        }
    }

    fn cmd_schedules(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let list = lock_mutex(&self.inner.schedules).clone();
                let text = if list.is_empty() {
                    "no schedules".to_string()
                } else {
                    let mut text = format!(
                        "{:<18} {:<10} {:<22} {:<6} {:<5} {}",
                        "NAME", "EVERY", "NEXT RUN", "LAST", "RUNS", "COMMAND"
                    );
                    for item in &list {
                        let every = item
                            .every_secs
                            .map(|secs| format!("{secs}s"))
                            .unwrap_or_else(|| "once".to_string());
                        let last = match item.last_ok {
                            Some(true) => "ok",
                            Some(false) => "failed",
                            None => "-",
                        };
                        text.push_str(&format!(
                            "\n{:<18} {:<10} {:<22} {:<6} {:<5} {}",
                            item.name,
                            every,
                            format_ts(item.next_run_ms),
                            last,
                            item.runs,
                            item.command
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "add" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg(
                        "schedule add <name> {\"command\":\"...\",\"every_secs\":60|\"in_secs\":30}",
                    );
                };
                let name = name.trim();
                if name.is_empty()
                    || name.len() > 48
                    || !name
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                {
                    return CommandResponse::err(
                        "invalid schedule name: use 1-48 ascii letters, digits, '_' or '-'",
                    );
                }
                if command.args.len() < 3 {
                    return missing_arg(
                        "schedule add <name> {\"command\":\"...\",\"every_secs\":60|\"in_secs\":30}",
                    );
                }
                let input = match parse_input(&command.args[2..]) {
                    Ok(input) => input,
                    Err(err) => return CommandResponse::err(format!("error: {err}")),
                };
                let command_text = input
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if command_text.is_empty() {
                    return CommandResponse::err(
                        "schedule definition needs a non-empty string field 'command'",
                    );
                }
                let lowered = command_text.to_ascii_lowercase();
                if lowered == "schedule" || lowered.starts_with("schedule ") {
                    return CommandResponse::err(
                        "a schedule cannot invoke the 'schedule' command (recursion is not allowed)",
                    );
                }
                let every_secs = input.get("every_secs").and_then(Value::as_u64);
                let in_secs = input.get("in_secs").and_then(Value::as_u64);
                if every_secs.is_none() && in_secs.is_none() {
                    return CommandResponse::err(
                        "schedule definition needs 'every_secs' (recurring) or 'in_secs' (one-shot)",
                    );
                }
                if every_secs == Some(0) || in_secs == Some(0) {
                    return CommandResponse::err("every_secs and in_secs must be greater than 0");
                }
                let now = wor_model::now_ms();
                let delay_secs = in_secs.or(every_secs).unwrap_or(1);
                let schedule = Schedule {
                    name: name.to_string(),
                    command: command_text.to_string(),
                    every_secs,
                    next_run_ms: now + (delay_secs as i64) * 1000,
                    created_at_ms: now,
                    last_run_ms: None,
                    last_ok: None,
                    last_output: None,
                    runs: 0,
                    enabled: true,
                };
                {
                    let mut guard = lock_mutex(&self.inner.schedules);
                    if guard.iter().any(|item| item.name == schedule.name) {
                        return CommandResponse::err(format!(
                            "schedule '{}' already exists",
                            schedule.name
                        ));
                    }
                    guard.push(schedule.clone());
                }
                schedules::persist_current(&self.inner);
                let when = match (every_secs, in_secs) {
                    (Some(every), Some(delay)) => format!("every {every}s (first run in {delay}s)"),
                    (Some(every), None) => format!("every {every}s"),
                    (None, Some(delay)) => format!("once in {delay}s"),
                    (None, None) => unreachable!(),
                };
                CommandResponse::ok_data(
                    format!(
                        "scheduled '{}' ({when}): {}",
                        schedule.name, schedule.command
                    ),
                    to_value(&schedule),
                )
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("schedule remove <name>");
                };
                let removed = {
                    let mut guard = lock_mutex(&self.inner.schedules);
                    let before = guard.len();
                    guard.retain(|item| item.name != name);
                    guard.len() != before
                };
                if !removed {
                    return CommandResponse::err(format!("schedule '{name}' not found"));
                }
                schedules::persist_current(&self.inner);
                CommandResponse::ok_data(
                    format!("removed schedule '{name}'"),
                    json!({"name": name, "removed": true}),
                )
            }
            "run" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("schedule run <name>");
                };
                let Some(schedule) = lock_mutex(&self.inner.schedules)
                    .iter()
                    .find(|item| item.name == name)
                    .cloned()
                else {
                    return CommandResponse::err(format!("schedule '{name}' not found"));
                };
                let response = self.execute_line(&CommandContext::local(), &schedule.command);
                let ok = response.ok;
                let output = schedules::truncate_output(&response.output);
                let now = wor_model::now_ms();
                let updated = {
                    let mut guard = lock_mutex(&self.inner.schedules);
                    if let Some(item) = guard.iter_mut().find(|item| item.name == name) {
                        item.last_run_ms = Some(now);
                        item.last_ok = Some(ok);
                        item.last_output = Some(output.clone());
                        item.runs += 1;
                        if let Some(every) = item.every_secs {
                            if item.next_run_ms <= now {
                                item.next_run_ms = now + (every as i64) * 1000;
                            }
                        } else {
                            item.enabled = false;
                        }
                        Some(item.clone())
                    } else {
                        None
                    }
                };
                schedules::persist_current(&self.inner);
                self.publish_event(
                    wor_event::EventKind::ScheduleTriggered,
                    json!({
                        "name": name,
                        "command": schedule.command,
                        "ok": ok,
                        "output": output,
                        "manual": true,
                    }),
                );
                match updated {
                    Some(item) => CommandResponse::ok_data(
                        response.output.clone(),
                        json!({"schedule": item, "ok": ok, "output": response.output}),
                    ),
                    None => {
                        CommandResponse::err(format!("schedule '{name}' was removed while running"))
                    }
                }
            }
            other => CommandResponse::err(format!(
                "unknown schedule action '{other}'. usage: schedule <add|list|remove|run> ..."
            )),
        }
    }

    fn cmd_permission(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("show");
        let session_of = |command: &Command| -> String {
            command
                .flag("session")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_string()
        };
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let overrides = self.session_permissions();
                let mut text =
                    format!("default permission preset: {}", permissions::DEFAULT_PRESET);
                for (name, label, description) in permissions::PRESETS {
                    text.push_str(&format!("\n{:<16} {:<16} {}", name, label, description));
                }
                if !overrides.is_empty() {
                    text.push_str("\nsession overrides:");
                    let mut sessions: Vec<(&String, &String)> = overrides.iter().collect();
                    sessions.sort_by(|a, b| a.0.cmp(b.0));
                    for (session, preset) in sessions {
                        text.push_str(&format!("\n  {session} -> {preset}"));
                    }
                }
                CommandResponse::ok_data(
                    text,
                    json!({
                        "default_preset": permissions::DEFAULT_PRESET,
                        "presets": permissions::describe_presets(),
                        "sessions": overrides,
                    }),
                )
            }
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let session = session_of(command);
                let preset = self.session_permission(&session);
                let is_default = !self.session_permissions().contains_key(&session);
                CommandResponse::ok_data(
                    format!("session '{session}' permission preset: {preset}"),
                    json!({
                        "session": session,
                        "preset": preset,
                        "is_default": is_default,
                        "default_preset": permissions::DEFAULT_PRESET,
                    }),
                )
            }
            "set" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(raw) = command.arg(1) else {
                    return missing_arg(
                        "permission set <read_only|workspace_write|full_access> [--session=name] [--confirm]",
                    );
                };
                let Some(preset) = permissions::canonical(raw) else {
                    return CommandResponse::err(format!(
                        "unknown permission preset '{raw}': expected read_only, workspace_write or full_access"
                    ));
                };
                if preset == permissions::FULL_ACCESS_PRESET && !command.flag_bool("confirm") {
                    return CommandResponse::err(
                        "full_access requires explicit risk acknowledgement: re-run with --confirm (Full access can run external/process/remote capabilities)",
                    );
                }
                let session = session_of(command);
                match self.set_session_permission(&session, preset) {
                    Ok(canonical) => {
                        self.publish_event(
                            wor_event::EventKind::PermissionUpdated,
                            json!({
                                "session": session,
                                "preset": canonical,
                                "default_preset": permissions::DEFAULT_PRESET,
                            }),
                        );
                        CommandResponse::ok_data(
                            format!("session '{session}' permission preset set to {canonical}"),
                            json!({
                                "session": session,
                                "preset": canonical,
                                "default_preset": permissions::DEFAULT_PRESET,
                            }),
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "reset" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let session = session_of(command);
                let removed = self.reset_session_permission(&session);
                let preset = self.session_permission(&session);
                self.publish_event(
                    wor_event::EventKind::PermissionUpdated,
                    json!({
                        "session": session,
                        "preset": preset,
                        "reset": true,
                    }),
                );
                CommandResponse::ok_data(
                    format!(
                        "session '{session}' permission preset {} (now {preset})",
                        if removed {
                            "reset to default"
                        } else {
                            "already default"
                        }
                    ),
                    json!({"session": session, "removed": removed, "preset": preset}),
                )
            }
            other => CommandResponse::err(format!(
                "unknown permission action '{other}'. usage: permission <list|show|set|reset> ..."
            )),
        }
    }

    fn cmd_approvals(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        let session_of = |command: &Command| -> String {
            command
                .flag("session")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("default")
                .to_string()
        };
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let filter = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let mut list: Vec<ToolApproval> = self
                    .approvals()
                    .into_iter()
                    .filter(|item| filter.is_none_or(|session| item.session == session))
                    .collect();
                list.sort_by(|a, b| {
                    let rank = |status: &str| if status == "pending" { 0 } else { 1 };
                    rank(&a.status)
                        .cmp(&rank(&b.status))
                        .then_with(|| b.created_at_ms.cmp(&a.created_at_ms))
                });
                let text = if list.is_empty() {
                    "no approval requests".to_string()
                } else {
                    let mut text = format!(
                        "{:<10} {:<16} {:<14} {:<20} {}",
                        "STATUS", "ID", "SESSION", "CAPABILITY", "INPUT"
                    );
                    for item in &list {
                        text.push_str(&format!(
                            "\n{:<10} {:<16} {:<14} {:<20} {}",
                            item.status, item.id, item.session, item.capability, item.input
                        ));
                        if let Some(output) = &item.result_output {
                            let first = output.lines().next().unwrap_or("");
                            text.push_str(&format!("\n           result: {first}"));
                        }
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "mode" => {
                let session = session_of(command);
                if let Some(raw) = command.arg(1) {
                    if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                        return resp;
                    }
                    match self.set_approval_mode(&session, raw) {
                        Ok(mode) => CommandResponse::ok_data(
                            format!("session '{session}' approval mode: {mode}"),
                            json!({
                                "session": session,
                                "mode": mode,
                                "default_mode": approvals::DEFAULT_MODE,
                            }),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    }
                } else {
                    if let Err(resp) = require(&ctx.principal, Permission::Read) {
                        return resp;
                    }
                    let mode = self.approval_mode(&session);
                    CommandResponse::ok_data(
                        format!("session '{session}' approval mode: {mode}"),
                        json!({
                            "session": session,
                            "mode": mode,
                            "default_mode": approvals::DEFAULT_MODE,
                        }),
                    )
                }
            }
            "allow" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("approvals allow <id>");
                };
                let Some(request) = self.approvals().into_iter().find(|item| item.id == id) else {
                    return CommandResponse::err(format!("approval request '{id}' not found"));
                };
                if request.status != "pending" {
                    return CommandResponse::err(format!(
                        "approval request '{id}' is already {}",
                        request.status
                    ));
                }
                if let Err(reason) =
                    self.check_permission_preset(&request.session, &request.capability)
                {
                    return CommandResponse::err(format!(
                        "cannot allow approval '{id}': permission denied: {reason}"
                    ));
                }
                let claimed = match self.allow_approval(id) {
                    Ok(item) => item,
                    Err(err) => return CommandResponse::err(format!("error: {err}")),
                };
                let capability = match Capability::new(&claimed.capability) {
                    Ok(capability) => capability,
                    Err(err) => {
                        let message = format!("error: invalid capability: {err}");
                        self.finish_approval(id, false, message.clone());
                        return CommandResponse::err(message);
                    }
                };
                let task_request = TaskRequest::new(capability, claimed.input.clone());
                match self.execute_task(task_request, Some("approval".to_string())) {
                    Ok(task) => {
                        let ok = task.status == TaskStatus::Succeeded;
                        let summary = if ok {
                            render_output(task.output.as_ref())
                        } else {
                            format!("task {} {}: {}", task.id, task.status, error_text(&task))
                        };
                        let updated = self.finish_approval(id, ok, summary.clone());
                        if ok {
                            CommandResponse::ok_data(
                                summary,
                                json!({"approval": updated, "task": task, "ok": true}),
                            )
                        } else {
                            CommandResponse::err_data(
                                summary,
                                json!({"approval": updated, "task": task, "ok": false}),
                            )
                        }
                    }
                    Err(err) => {
                        let message = format!("error: {err}");
                        let updated = self.finish_approval(id, false, message.clone());
                        CommandResponse::err_data(
                            message,
                            json!({"approval": updated, "ok": false}),
                        )
                    }
                }
            }
            "deny" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("approvals deny <id>");
                };
                match self.deny_approval(id) {
                    Ok(updated) => CommandResponse::ok_data(
                        format!("denied approval request '{id}'"),
                        json!({"approval": updated, "ok": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown approvals action '{other}'. usage: approvals <list|mode|allow|deny> ..."
            )),
        }
    }

    fn cmd_feedback(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let filter = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let list = match filter {
                    Some(session) => self.feedback_for_session(session),
                    None => self.feedback(),
                };
                let text = if list.is_empty() {
                    "no feedback".to_string()
                } else {
                    let mut text = format!(
                        "{:<16} {:<7} {:<6} {:<22} {}",
                        "SESSION", "INDEX", "VALUE", "CREATED", "NOTE"
                    );
                    for item in &list {
                        text.push_str(&format!(
                            "\n{:<16} {:<7} {:<6} {:<22} {}",
                            item.session,
                            item.index,
                            item.value,
                            format_ts(item.created_at_ms),
                            item.note.as_deref().unwrap_or("-")
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "set" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(session) = command.arg(1) else {
                    return missing_arg("feedback set <session> <index> <up|down> [--note=text]");
                };
                let Some(raw_index) = command.arg(2) else {
                    return missing_arg("feedback set <session> <index> <up|down> [--note=text]");
                };
                let Ok(index) = raw_index.parse::<usize>() else {
                    return CommandResponse::err(format!(
                        "invalid message index '{raw_index}': expected a non-negative integer"
                    ));
                };
                let Some(value) = command.arg(3) else {
                    return missing_arg("feedback set <session> <index> <up|down> [--note=text]");
                };
                let note = command
                    .flag("note")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                match self.set_feedback(session, index, value, note) {
                    Ok(record) => CommandResponse::ok_data(
                        format!(
                            "feedback {} recorded for session '{}' message {}",
                            record.value, record.session, record.index
                        ),
                        to_value(&record),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "clear" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(session) = command.arg(1) else {
                    return missing_arg("feedback clear <session> <index>");
                };
                let Some(raw_index) = command.arg(2) else {
                    return missing_arg("feedback clear <session> <index>");
                };
                let Ok(index) = raw_index.parse::<usize>() else {
                    return CommandResponse::err(format!(
                        "invalid message index '{raw_index}': expected a non-negative integer"
                    ));
                };
                let removed = self.clear_feedback(session, index);
                CommandResponse::ok_data(
                    format!(
                        "feedback for session '{session}' message {index} {}",
                        if removed { "cleared" } else { "was not set" }
                    ),
                    json!({"session": session, "index": index, "removed": removed}),
                )
            }
            other => CommandResponse::err(format!(
                "unknown feedback action '{other}'. usage: feedback <set|list|clear> ..."
            )),
        }
    }

    fn cmd_worktree(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        let repo = command.flag("repo");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let records = self.worktree_records();
                let git_paths = match self.git_worktrees(repo) {
                    Ok(paths) => Some(paths),
                    Err(err) => {
                        if repo.is_some() {
                            return CommandResponse::err(format!("error: {err}"));
                        }
                        None
                    }
                };
                let mut text = if records.is_empty() {
                    "no managed worktrees".to_string()
                } else {
                    let mut text = format!(
                        "{:<18} {:<20} {:<16} {}",
                        "NAME", "BRANCH", "SESSION", "PATH"
                    );
                    for item in &records {
                        text.push_str(&format!(
                            "\n{:<18} {:<20} {:<16} {}",
                            item.name, item.branch, item.session, item.path
                        ));
                    }
                    text
                };
                if let Some(paths) = &git_paths {
                    text.push_str("\ngit worktrees:");
                    for path in paths {
                        text.push_str(&format!("\n  {path}"));
                    }
                }
                CommandResponse::ok_data(
                    text,
                    json!({
                        "records": records,
                        "git_worktrees": git_paths,
                    }),
                )
            }
            "create" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg(
                        "worktree create <name> [--session=name] [--branch=branch] [--base=ref] [--repo=path]",
                    );
                };
                let session = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("default");
                match self.create_worktree(
                    name,
                    session,
                    command.flag("branch"),
                    command.flag("base"),
                    repo,
                ) {
                    Ok(record) => CommandResponse::ok_data(
                        format!(
                            "created worktree '{}' on branch '{}' at {} (session {})",
                            record.name, record.branch, record.path, record.session
                        ),
                        to_value(&record),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("worktree remove <name> [--repo=path]");
                };
                let force = command.flag_bool("force");
                match self.remove_worktree(name, repo, force) {
                    Ok(record) => CommandResponse::ok_data(
                        format!("removed worktree '{}' ({})", record.name, record.path),
                        to_value(&record),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown worktree action '{other}'. usage: worktree <list|create|remove> ..."
            )),
        }
    }

    fn cmd_skills(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        let root = command.flag("root");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let list = self.skills(root);
                let text = if list.is_empty() {
                    "no skills found".to_string()
                } else {
                    let mut text = format!(
                        "{:<20} {:<8} {:<8} {}",
                        "NAME", "SOURCE", "ENABLED", "DESCRIPTION"
                    );
                    for item in &list {
                        let desc: String = item.description.chars().take(80).collect();
                        text.push_str(&format!(
                            "\n{:<20} {:<8} {:<8} {}",
                            item.name,
                            item.source,
                            if item.enabled { "yes" } else { "no" },
                            desc
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("skills show <name> [--root=path]");
                };
                match self.skill_content(name, root) {
                    Ok((skill, content)) => CommandResponse::ok_data(
                        content.clone(),
                        json!({"skill": skill, "content": content}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "enable" | "disable" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("skills enable|disable <name> [--root=path]");
                };
                let enabled = sub == "enable";
                match self.set_skill_enabled(name, enabled, root) {
                    Ok(skill) => CommandResponse::ok_data(
                        format!(
                            "skill '{}' {}",
                            skill.name,
                            if enabled { "enabled" } else { "disabled" }
                        ),
                        to_value(&skill),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "install" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(source) = command.arg(1) else {
                    return missing_arg(
                        "skills install <source-dir-or-SKILL.md> [--name=name] [--force]",
                    );
                };
                match self.install_skill(source, command.flag("name"), command.flag_bool("force")) {
                    Ok(skill) => CommandResponse::ok_data(
                        format!("installed skill '{}' at {}", skill.name, skill.path),
                        to_value(&skill),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("skills remove <name>");
                };
                match self.remove_skill(name) {
                    Ok(()) => CommandResponse::ok_data(
                        format!("removed installed skill '{name}'"),
                        json!({"name": name, "removed": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown skills action '{other}'. usage: skills <list|show|enable|disable|install|remove> ..."
            )),
        }
    }

    fn cmd_plugin(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        let root = command.flag("root");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let list = self.plugins(root);
                let text = if list.is_empty() {
                    "no plugins installed".to_string()
                } else {
                    let mut text = format!(
                        "{:<18} {:<8} {:<8} {:<8} {}",
                        "NAME", "VERSION", "SOURCE", "ENABLED", "COMMANDS"
                    );
                    for item in &list {
                        text.push_str(&format!(
                            "\n{:<18} {:<8} {:<8} {:<8} {}",
                            item.name,
                            item.version,
                            item.source,
                            if item.enabled { "yes" } else { "no" },
                            item.commands.keys().cloned().collect::<Vec<_>>().join(",")
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("plugin show <name>");
                };
                match self
                    .plugins(root)
                    .into_iter()
                    .find(|item| item.name == name)
                {
                    Some(plugin) => CommandResponse::ok_data(
                        serde_json::to_string_pretty(&plugin).unwrap_or_default(),
                        to_value(&plugin),
                    ),
                    None => CommandResponse::err(format!("plugin '{name}' not found")),
                }
            }
            "enable" | "disable" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("plugin enable|disable <name>");
                };
                let enabled = sub == "enable";
                match self.set_plugin_enabled(name, enabled, root) {
                    Ok(plugin) => CommandResponse::ok_data(
                        format!(
                            "plugin '{}' {}",
                            plugin.name,
                            if enabled { "enabled" } else { "disabled" }
                        ),
                        to_value(&plugin),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "search" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let query = command.arg(1);
                match self.plugin_search(query, command.flag("tag"), command.flag("registry")) {
                    Ok(result) => {
                        let mut text = format!(
                            "registry: {} ({} matched / {} total)",
                            result.registry_url, result.total, result.registry_total
                        );
                        for entry in &result.plugins {
                            let tags = if entry.tags.is_empty() {
                                String::new()
                            } else {
                                format!(" [{}]", entry.tags.join(", "))
                            };
                            text.push_str(&format!(
                                "\n{} v{} — {}{}{}",
                                entry.name,
                                entry.version,
                                entry.description,
                                tags,
                                if entry.installed { " (installed)" } else { "" }
                            ));
                        }
                        CommandResponse::ok_data(text, to_value(&result))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "install" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(first) = command.arg(1) else {
                    return missing_arg(
                        "plugin install <name> {\"commands\":{\"alias\":\"...\"}} | <plugin.json-or-dir> | <name> --registry=url",
                    );
                };
                if let Some(registry) = command.flag("registry") {
                    if command.args.len() > 2 {
                        return CommandResponse::err(
                            "plugin install --registry accepts only a plugin name (the manifest comes from the registry)",
                        );
                    }
                    return match self.install_plugin_from_registry(
                        first,
                        Some(registry),
                        command.flag_bool("force"),
                    ) {
                        Ok(result) => CommandResponse::ok_data(
                            format!(
                                "installed plugin '{}' v{} from registry ({} command alias{}, {})",
                                result.plugin.name,
                                result.plugin.version,
                                result.plugin.commands.len(),
                                if result.plugin.commands.len() == 1 {
                                    ""
                                } else {
                                    "es"
                                },
                                if result.sha256_verified.is_some() {
                                    "sha256 verified"
                                } else {
                                    "inline manifest"
                                }
                            ),
                            to_value(&result),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    };
                }
                let manifest_json = if command.args.len() >= 3 {
                    Some(command.args[2..].join(" "))
                } else {
                    None
                };
                match self.install_plugin(
                    first,
                    manifest_json.as_deref(),
                    command.flag_bool("force"),
                ) {
                    Ok(plugin) => CommandResponse::ok_data(
                        format!(
                            "installed plugin '{}' v{} ({} command alias{})",
                            plugin.name,
                            plugin.version,
                            plugin.commands.len(),
                            if plugin.commands.len() == 1 { "" } else { "es" }
                        ),
                        to_value(&plugin),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("plugin remove <name>");
                };
                match self.remove_plugin(name) {
                    Ok(()) => CommandResponse::ok_data(
                        format!("removed installed plugin '{name}'"),
                        json!({"name": name, "removed": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown plugin action '{other}'. usage: plugin <list|show|search|enable|disable|install|remove> ..."
            )),
        }
    }

    fn cmd_usage(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("summary");
        if sub != "summary" {
            return CommandResponse::err(format!(
                "unknown usage action '{sub}'. usage: usage [summary] [--session=id]"
            ));
        }
        if let Err(resp) = require(&ctx.principal, Permission::Read) {
            return resp;
        }
        let session = command.flag("session");
        match self.usage_summary(session) {
            Ok(summary) => {
                let scope = summary
                    .scope
                    .as_deref()
                    .map(|value| format!(" (session {value})"))
                    .unwrap_or_default();
                let mut text = format!(
                    "usage summary{scope}: {} request(s), {}/{} = {} tokens, avg {:.1}, estimated ${:.6}",
                    summary.requests,
                    summary.prompt_tokens,
                    summary.completion_tokens,
                    summary.total_tokens,
                    summary.average_tokens_per_request,
                    summary.estimated_cost_usd
                );
                for item in &summary.sessions {
                    text.push_str(&format!(
                        "\nsession {}: {} req, {} tokens, ${:.6}",
                        item.session,
                        item.totals.requests,
                        item.totals.total_tokens,
                        item.estimated_cost_usd
                    ));
                }
                for item in &summary.models {
                    text.push_str(&format!(
                        "\nmodel {}: {} req, {}/{} = {} tokens, ${:.6}",
                        item.model,
                        item.totals.requests,
                        item.totals.prompt_tokens,
                        item.totals.completion_tokens,
                        item.totals.total_tokens,
                        item.estimated_cost_usd
                    ));
                }
                CommandResponse::ok_data(text, to_value(&summary))
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn cmd_prompt(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let list = self.prompt_templates();
                let text = if list.is_empty() {
                    "no prompt templates".to_string()
                } else {
                    let mut text = format!(
                        "{:<18} {:<24} {:<20} {}",
                        "NAME", "TITLE", "TAGS", "UPDATED"
                    );
                    for item in &list {
                        text.push_str(&format!(
                            "\n{:<18} {:<24} {:<20} {}",
                            item.name,
                            if item.title.is_empty() {
                                "-"
                            } else {
                                &item.title
                            },
                            if item.tags.is_empty() {
                                "-".to_string()
                            } else {
                                item.tags.join(",")
                            },
                            format_ts(item.updated_at_ms)
                        ));
                    }
                    text
                };
                CommandResponse::ok_data(text, to_value(&list))
            }
            "show" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("prompt show <name>");
                };
                match self.prompt_template(name) {
                    Some(template) => {
                        CommandResponse::ok_data(template.body.clone(), to_value(&template))
                    }
                    None => CommandResponse::err(format!("prompt template '{name}' not found")),
                }
            }
            "set" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg(
                        "prompt set <name> <body> [--title=] [--description=] [--tags=a,b]",
                    );
                };
                let body = command.args.get(2..).unwrap_or(&[]).join(" ");
                if body.trim().is_empty() {
                    return missing_arg("prompt set <name> <body>");
                }
                let tags = command.flag("tags").map(|raw| {
                    raw.split(',')
                        .map(str::trim)
                        .filter(|tag| !tag.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                });
                match self.set_prompt_template(
                    name,
                    command.flag("title"),
                    command.flag("description"),
                    &body,
                    tags,
                ) {
                    Ok(template) => CommandResponse::ok_data(
                        format!(
                            "saved prompt template '{}' ({} chars)",
                            template.name,
                            template.body.chars().count()
                        ),
                        to_value(&template),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("prompt remove <name>");
                };
                match self.remove_prompt_template(name) {
                    Ok(()) => CommandResponse::ok_data(
                        format!("removed prompt template '{name}'"),
                        json!({"name": name, "removed": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "render" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("prompt render <name> [args] [--args=text]");
                };
                let args = match command.flag("args") {
                    Some(value) => value.to_string(),
                    None => command.args.get(2..).unwrap_or(&[]).join(" "),
                };
                match self.render_prompt_template(name, &args) {
                    Ok(rendered) => {
                        CommandResponse::ok_data(rendered.text.clone(), to_value(&rendered))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown prompt action '{other}'. usage: prompt <list|show|set|remove|render> ..."
            )),
        }
    }

    fn cmd_session(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("export");
        match sub {
            "search" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let query = command.args.get(1..).unwrap_or(&[]).join(" ");
                if query.trim().is_empty() {
                    return missing_arg(
                        "session search <query> [--limit=N] [--provider=local|remote] [--model=id] [--min-score=0.0]",
                    );
                }
                let limit = command
                    .flag("limit")
                    .and_then(|raw| raw.trim().parse::<usize>().ok())
                    .unwrap_or(5);
                let provider = command.flag("provider").unwrap_or("local");
                let min_score = command
                    .flag("min-score")
                    .and_then(|raw| raw.trim().parse::<f64>().ok())
                    .unwrap_or(0.0);
                match crate::embeddings::search_sessions(
                    self,
                    &query,
                    limit,
                    provider,
                    command.flag("model"),
                    min_score,
                ) {
                    Ok(result) => {
                        let text = if result.results.is_empty() {
                            format!(
                                "no matching sessions for '{}' (provider {})",
                                result.query, result.provider
                            )
                        } else {
                            let model = result
                                .model
                                .as_deref()
                                .map(|value| format!(" · model {value}"))
                                .unwrap_or_default();
                            let mut lines = vec![format!(
                                "semantic search '{}' ({} provider{}{}, {} candidate(s)):",
                                result.query, result.provider, model, "", result.candidates
                            )];
                            for hit in &result.results {
                                lines.push(format!(
                                    "{:.4}  {}  [{}]  {}",
                                    hit.score, hit.session, hit.role, hit.snippet
                                ));
                            }
                            lines.join("\n")
                        };
                        CommandResponse::ok_data(text, to_value(&result))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "export" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(id) = command.arg(1) else {
                    return missing_arg("session export <session> [--format=json|markdown|html]");
                };
                let format = command
                    .flag("format")
                    .unwrap_or("json")
                    .trim()
                    .to_ascii_lowercase();
                match self.context().session(id) {
                    Some(session) => {
                        let canonical = match format.as_str() {
                            "json" => "json",
                            "markdown" | "md" => "markdown",
                            "html" | "htm" => "html",
                            other => {
                                return CommandResponse::err(format!(
                                    "unsupported export format '{other}': supported json, markdown, html"
                                ));
                            }
                        };
                        match canonical {
                            "json" => {
                                let data = to_value(&session);
                                let text = serde_json::to_string_pretty(&session)
                                    .unwrap_or_else(|_| data.to_string());
                                CommandResponse::ok_data(text, data)
                            }
                            "markdown" => {
                                let content = render_session_markdown(&session);
                                let data = json!({
                                    "session": session.id,
                                    "format": "markdown",
                                    "content": content,
                                    "bytes": content.len(),
                                    "messages": session.messages.len(),
                                });
                                CommandResponse::ok_data(content, data)
                            }
                            _ => {
                                let content = render_session_html(&session);
                                let data = json!({
                                    "session": session.id,
                                    "format": "html",
                                    "content": content,
                                    "bytes": content.len(),
                                    "messages": session.messages.len(),
                                });
                                CommandResponse::ok_data(content, data)
                            }
                        }
                    }
                    None => CommandResponse::err(format!("session '{id}' not found")),
                }
            }
            "import" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                if command.args.len() < 2 {
                    return missing_arg("session import <json> [--session=target] [--replace]");
                }
                let raw = command.args[1..].join(" ");
                let value: Value = match serde_json::from_str(&raw) {
                    Ok(value) => value,
                    Err(err) => {
                        return CommandResponse::err(format!(
                            "import JSON is not valid JSON: {err}"
                        ));
                    }
                };
                let Some(root) = value.as_object() else {
                    return CommandResponse::err("import JSON must be an object");
                };
                // Accept: {"session": {id,title,messages}}, our UI export
                // {"session":"name","messages":[...]}, or {id,title,messages}.
                let (source_id, title, messages_value) =
                    if let Some(inner) = root.get("session").and_then(Value::as_object) {
                        (
                            inner.get("id").and_then(Value::as_str).map(str::to_string),
                            inner
                                .get("title")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            inner.get("messages"),
                        )
                    } else if let Some(name) = root.get("session").and_then(Value::as_str) {
                        (
                            Some(name.to_string()),
                            root.get("title")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            root.get("messages"),
                        )
                    } else {
                        (
                            root.get("id").and_then(Value::as_str).map(str::to_string),
                            root.get("title")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            root.get("messages"),
                        )
                    };
                let target = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .or(source_id)
                    .unwrap_or_default();
                let target = target.trim().to_string();
                let valid_id = !target.is_empty()
                    && target.len() <= 64
                    && target.chars().all(|ch| {
                        ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'
                    });
                if !valid_id {
                    return CommandResponse::err(format!(
                        "invalid session id '{target}': use 1-64 letters, digits, '-', '_' or '.' (or pass --session=name)"
                    ));
                }
                let Some(items) = messages_value.and_then(Value::as_array) else {
                    return CommandResponse::err("import JSON must contain a 'messages' array");
                };
                if items.is_empty() {
                    return CommandResponse::err("import JSON contains no messages");
                }
                let mut parsed = Vec::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    let Some(object) = item.as_object() else {
                        return CommandResponse::err(format!(
                            "message {index} must be a JSON object"
                        ));
                    };
                    let role_raw = object.get("role").and_then(Value::as_str).unwrap_or("");
                    let role = match role_raw.trim().to_ascii_lowercase().as_str() {
                        "user" => MessageRole::User,
                        "assistant" => MessageRole::Assistant,
                        "system" => MessageRole::System,
                        "tool" => MessageRole::Tool,
                        other => {
                            return CommandResponse::err(format!(
                                "message {index} has unknown role '{other}' (expected user, assistant, system or tool)"
                            ));
                        }
                    };
                    let Some(content) = object.get("content").and_then(Value::as_str) else {
                        return CommandResponse::err(format!(
                            "message {index} needs a string field 'content'"
                        ));
                    };
                    let metadata = object.get("metadata").cloned().filter(|v| !v.is_null());
                    parsed.push((role, content.to_string(), metadata));
                }
                let replace = command.flag_bool("replace");
                if self.context().session(&target).is_some() && !replace {
                    return CommandResponse::err(format!(
                        "session '{target}' already exists (use --replace to overwrite)"
                    ));
                }
                if replace {
                    let _ = self.context().clear_session(&target);
                }
                let count = parsed.len();
                for (role, content, metadata) in parsed {
                    if let Err(err) = self
                        .context()
                        .append_with_metadata(&target, role, content, metadata)
                    {
                        return CommandResponse::err(format!(
                            "failed to import message into '{target}': {err}"
                        ));
                    }
                }
                if let Some(title) = title.as_deref().map(str::trim).filter(|t| !t.is_empty())
                    && let Err(err) = self.context().set_title(&target, title)
                {
                    return CommandResponse::err(format!("failed to set session title: {err}"));
                }
                self.publish_event(
                    wor_event::EventKind::MemoryUpdated,
                    json!({
                        "action": "import",
                        "session": target,
                        "imported": count,
                        "replaced": replace,
                    }),
                );
                CommandResponse::ok_data(
                    format!("imported {count} message(s) into session '{target}'"),
                    json!({
                        "session": target,
                        "imported": count,
                        "title": title,
                        "replaced": replace,
                    }),
                )
            }
            other => CommandResponse::err(format!(
                "unknown session action '{other}'. usage: session <export|import> ..."
            )),
        }
    }

    fn cmd_settings(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("get");
        match sub {
            "get" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let custom = self.custom_instructions();
                let shortcuts = Core::shortcuts();
                let accent = self.ui_accent();
                let density = self.ui_density();
                let text = format!(
                    "custom_instructions: {}\nshortcuts: {}\nui_accent: {}\nui_density: {}",
                    if custom.trim().is_empty() {
                        "(empty)".to_string()
                    } else {
                        custom.clone()
                    },
                    shortcuts.len(),
                    if accent.is_empty() {
                        "(theme default)"
                    } else {
                        &accent
                    },
                    density
                );
                CommandResponse::ok_data(
                    text,
                    json!({
                        "custom_instructions": custom,
                        "shortcuts": shortcuts,
                        "ui_accent": accent,
                        "ui_density": density,
                    }),
                )
            }
            "shortcuts" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let shortcuts = Core::shortcuts();
                let mut text = String::new();
                for (index, item) in shortcuts.iter().enumerate() {
                    if index > 0 {
                        text.push('\n');
                    }
                    text.push_str(&format!(
                        "{}: {}",
                        item["keys"].as_str().unwrap_or(""),
                        item["action"].as_str().unwrap_or("")
                    ));
                }
                CommandResponse::ok_data(text, json!({"shortcuts": shortcuts}))
            }
            "set" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(key) = command.arg(1) else {
                    return missing_arg(
                        "settings set <custom_instructions|ui_accent|ui_density> <value>",
                    );
                };
                if !matches!(key, "custom_instructions" | "ui_accent" | "ui_density") {
                    return CommandResponse::err(format!(
                        "unknown setting '{key}': supported settings: custom_instructions, ui_accent, ui_density"
                    ));
                }
                let cleared = command.flag_bool("clear");
                if command.args.len() < 3 && !cleared {
                    return missing_arg(&format!("settings set {key} <value> (or --clear)"));
                }
                let value = if cleared {
                    String::new()
                } else {
                    command.args[2..].join(" ")
                };
                match key {
                    "ui_accent" => match self.set_ui_accent(&value) {
                        Ok(saved) => CommandResponse::ok_data(
                            format!(
                                "ui_accent saved ({})",
                                if saved.is_empty() {
                                    "theme default"
                                } else {
                                    &saved
                                }
                            ),
                            json!({
                                "key": "ui_accent",
                                "ui_accent": saved,
                                "cleared": saved.is_empty(),
                            }),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    },
                    "ui_density" => match self.set_ui_density(&value) {
                        Ok(saved) => CommandResponse::ok_data(
                            format!("ui_density saved ({saved})"),
                            json!({
                                "key": "ui_density",
                                "ui_density": saved,
                            }),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    },
                    _ => match self.set_custom_instructions(&value) {
                        Ok(saved) => CommandResponse::ok_data(
                            format!(
                                "custom_instructions saved ({} chars)",
                                saved.chars().count()
                            ),
                            json!({
                                "key": "custom_instructions",
                                "custom_instructions": saved,
                                "length": saved.chars().count(),
                            }),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    },
                }
            }
            other => CommandResponse::err(format!(
                "unknown settings action '{other}'. usage: settings <get|set|shortcuts> ..."
            )),
        }
    }

    fn cmd_mcp(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "list" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let servers = self.mcp_servers();
                let text = if servers.is_empty() {
                    "no MCP servers configured".to_string()
                } else {
                    let mut text = format!(
                        "{:<18} {:<8} {:<10} {}",
                        "NAME", "ENABLED", "KEY_ENV", "URL"
                    );
                    for item in &servers {
                        text.push_str(&format!(
                            "\n{:<18} {:<8} {:<10} {}",
                            item.name,
                            if item.enabled { "yes" } else { "no" },
                            item.api_key_env.as_deref().unwrap_or("-"),
                            item.url
                        ));
                    }
                    text
                };
                let mut items = to_value(&servers);
                if let Some(list) = items.as_array_mut() {
                    for item in list {
                        let name = item["name"].as_str().unwrap_or("").to_string();
                        if let Some(account) = self.mcp_oauth_account(&name) {
                            item["oauth"] = crate::mcp::oauth_summary(&account);
                        }
                    }
                }
                CommandResponse::ok_data(text, items)
            }
            "add" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let (Some(name), Some(url)) = (command.arg(1), command.arg(2)) else {
                    return missing_arg("mcp add <name> <url> [--api-key-env=VAR]");
                };
                match self.add_mcp_server(name, url, command.flag("api-key-env")) {
                    Ok(config) => CommandResponse::ok_data(
                        format!("MCP server '{}' added ({})", config.name, config.url),
                        to_value(&config),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "remove" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp remove <name>");
                };
                match self.remove_mcp_server(name) {
                    Ok(()) => CommandResponse::ok_data(
                        format!("removed MCP server '{name}'"),
                        json!({"name": name, "removed": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "enable" | "disable" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp enable|disable <name>");
                };
                match self.set_mcp_enabled(name, sub == "enable") {
                    Ok(config) => CommandResponse::ok_data(
                        format!(
                            "MCP server '{}' {}",
                            config.name,
                            if config.enabled {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        ),
                        to_value(&config),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "test" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp test <name>");
                };
                match self.test_mcp_server(name) {
                    Ok(result) => {
                        let tools = result["tools"].as_array().cloned().unwrap_or_default();
                        let names: Vec<String> = tools
                            .iter()
                            .map(|tool| {
                                let name = tool["name"].as_str().unwrap_or("");
                                let description = tool["description"].as_str().unwrap_or("");
                                if description.is_empty() {
                                    name.to_string()
                                } else {
                                    format!("{name} ({description})")
                                }
                            })
                            .collect();
                        CommandResponse::ok_data(
                            format!(
                                "MCP server '{name}' ok: {} tool(s) — {}",
                                result["count"].as_u64().unwrap_or(0),
                                names.join(", ")
                            ),
                            result,
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "tools" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp tools <name>");
                };
                match self.mcp_tools(name) {
                    Ok(tools) => {
                        let text = if tools.is_empty() {
                            "no tools reported".to_string()
                        } else {
                            tools
                                .iter()
                                .map(|tool| {
                                    if tool.description.is_empty() {
                                        tool.name.clone()
                                    } else {
                                        format!("{} — {}", tool.name, tool.description)
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("\n")
                        };
                        CommandResponse::ok_data(text, json!({"server": name, "tools": tools}))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "call" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let (Some(name), Some(tool)) = (command.arg(1), command.arg(2)) else {
                    return missing_arg("mcp call <server> <tool> [json-arguments]");
                };
                let arguments: Value = if command.args.len() > 3 {
                    match serde_json::from_str(&command.args[3..].join(" ")) {
                        Ok(value) => value,
                        Err(err) => {
                            return CommandResponse::err(format!(
                                "tool arguments must be valid JSON: {err}"
                            ));
                        }
                    }
                } else {
                    json!({})
                };
                match self.mcp_call_tool(name, tool, arguments) {
                    Ok(result) => {
                        let text = crate::mcp::content_text(&result);
                        let shown = if text.is_empty() {
                            serde_json::to_string_pretty(&result).unwrap_or_default()
                        } else {
                            text
                        };
                        CommandResponse::ok_data(
                            shown,
                            json!({"server": name, "tool": tool, "result": result}),
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "login" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg(
                        "mcp login <name> [--client-id=] [--client-secret=] [--scope=] [--redirect-uri=]",
                    );
                };
                match self.mcp_login_start(
                    name,
                    command.flag("client-id"),
                    command.flag("client-secret"),
                    command.flag("scope"),
                    command.flag("redirect-uri"),
                ) {
                    Ok(public) => {
                        let url = public["authorization_url"].as_str().unwrap_or("");
                        CommandResponse::ok_data(
                            format!(
                                "MCP OAuth login for '{name}' started — open this URL in a browser, then run 'mcp complete {name} <code-or-redirect-url>':\n{url}"
                            ),
                            public,
                        )
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "complete" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let (Some(name), Some(input)) = (command.arg(1), command.arg(2)) else {
                    return missing_arg("mcp complete <name> <code-or-redirect-url> [--state=]");
                };
                match self.mcp_login_complete(name, input, command.flag("state")) {
                    Ok(result) => CommandResponse::ok_data(
                        format!("MCP server '{name}' OAuth login complete"),
                        result,
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "account" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp account <name>");
                };
                if self.mcp_server(name).is_none() {
                    return CommandResponse::err(format!("error: MCP server '{name}' not found"));
                }
                match self.mcp_oauth_account(name) {
                    Some(account) => {
                        let summary = crate::mcp::oauth_summary(&account);
                        CommandResponse::ok_data(
                            format!(
                                "MCP server '{name}' account: oauth (scope: {}, expired: {})",
                                summary["scope"].as_str().unwrap_or("-"),
                                summary["expired"].as_bool().unwrap_or(false)
                            ),
                            summary,
                        )
                    }
                    None => CommandResponse::ok_data(
                        format!("MCP server '{name}' has no OAuth account"),
                        json!({"type": "none"}),
                    ),
                }
            }
            "logout" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(name) = command.arg(1) else {
                    return missing_arg("mcp logout <name>");
                };
                match self.mcp_logout(name) {
                    Ok(()) => CommandResponse::ok_data(
                        format!("MCP server '{name}' OAuth account removed"),
                        json!({"server": name, "logged_out": true}),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown mcp action '{other}'. usage: mcp <list|add|test|tools|call|login|complete|account|logout|remove|enable|disable> ..."
            )),
        }
    }

    fn cmd_git(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("status");
        let repo = command.flag("repo");
        match sub {
            "status" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                match crate::git::status(repo) {
                    Ok(status) => {
                        let mut text = format!(
                            "branch: {} ({})",
                            status.branch,
                            if status.clean {
                                "clean".to_string()
                            } else {
                                format!("{} change(s)", status.entries.len())
                            }
                        );
                        if let Some(upstream) = &status.upstream {
                            text.push_str(&format!(
                                " upstream: {upstream} (+{} -{})",
                                status.ahead, status.behind
                            ));
                        }
                        for entry in &status.entries {
                            text.push_str(&format!(
                                "\n{}{} {}",
                                entry.index, entry.worktree, entry.path
                            ));
                        }
                        CommandResponse::ok_data(text, to_value(&status))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "diff" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let staged = command.has_flag("staged");
                match crate::git::diff(repo, command.arg(1), staged) {
                    Ok(diff) => {
                        let extra = if diff.staged { " (staged)" } else { "" };
                        let text = if diff.diff.trim().is_empty() {
                            format!("(no diff{extra})")
                        } else {
                            diff.diff.clone()
                        };
                        CommandResponse::ok_data(text, to_value(&diff))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "stage" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let paths = command.args.get(1..).unwrap_or(&[]).to_vec();
                if paths.is_empty() {
                    return missing_arg("git stage <path...> [--repo=path]");
                }
                match crate::git::stage(repo, &paths) {
                    Ok(status) => CommandResponse::ok_data(
                        format!(
                            "staged {} path(s); {} change(s) remaining",
                            paths.len(),
                            status.entries.len()
                        ),
                        to_value(&status),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "unstage" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let paths = command.args.get(1..).unwrap_or(&[]).to_vec();
                if paths.is_empty() {
                    return missing_arg("git unstage <path...> [--repo=path]");
                }
                match crate::git::unstage(repo, &paths) {
                    Ok(status) => CommandResponse::ok_data(
                        format!(
                            "unstaged {} path(s); {} change(s) remaining",
                            paths.len(),
                            status.entries.len()
                        ),
                        to_value(&status),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "commit" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let message = command.args.get(1..).unwrap_or(&[]).join(" ");
                if message.trim().is_empty() {
                    return missing_arg("git commit <message> [--repo=path]");
                }
                match crate::git::commit(repo, &message) {
                    Ok(result) => CommandResponse::ok_data(
                        format!(
                            "committed {} on {}: {}",
                            result.short_hash, result.branch, result.message
                        ),
                        to_value(&result),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "log" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                let limit = command
                    .flag("limit")
                    .and_then(|raw| raw.trim().parse::<usize>().ok())
                    .unwrap_or(20);
                match crate::git::log(repo, limit) {
                    Ok(commits) => {
                        let text = if commits.is_empty() {
                            "no commits".to_string()
                        } else {
                            let mut text = format!(
                                "{:<10} {:<20} {:<18} {}",
                                "COMMIT", "DATE", "AUTHOR", "SUBJECT"
                            );
                            for commit in &commits {
                                let date = commit.date.chars().take(16).collect::<String>();
                                text.push_str(&format!(
                                    "\n{:<10} {:<20} {:<18} {}",
                                    commit.short_hash, date, commit.author, commit.subject
                                ));
                            }
                            text
                        };
                        CommandResponse::ok_data(text, to_value(&commits))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "branches" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                match crate::git::branches(repo) {
                    Ok(result) => {
                        let text = if result.branches.is_empty() {
                            "no branches".to_string()
                        } else {
                            let mut lines = Vec::new();
                            for branch in &result.branches {
                                lines.push(format!(
                                    "{} {}{}",
                                    if branch.current { "*" } else { " " },
                                    branch.name,
                                    branch
                                        .upstream
                                        .as_deref()
                                        .map(|upstream| format!(" -> {upstream}"))
                                        .unwrap_or_default()
                                ));
                            }
                            lines.join("\n")
                        };
                        CommandResponse::ok_data(text, to_value(&result))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "checkout" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let Some(branch) = command.arg(1) else {
                    return missing_arg("git checkout <branch> [--repo=path]");
                };
                match crate::git::checkout(repo, branch) {
                    Ok(result) => CommandResponse::ok_data(
                        format!(
                            "switched branch {} -> {}",
                            if result.previous.is_empty() {
                                "-"
                            } else {
                                &result.previous
                            },
                            result.branch
                        ),
                        to_value(&result),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown git action '{other}'. usage: git <status|diff|stage|unstage|commit|log|branches|checkout> ... [--repo=path]"
            )),
        }
    }

    fn cmd_update(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("check");
        let manifest = command.flag("manifest");
        match sub {
            "check" => {
                if let Err(resp) = require(&ctx.principal, Permission::Read) {
                    return resp;
                }
                match crate::update::check(manifest) {
                    Ok(result) => {
                        let text = if result.update_available {
                            format!(
                                "update available: {} (current {}, channel {}){}",
                                result.latest,
                                result.current,
                                result.channel,
                                result
                                    .notes
                                    .as_deref()
                                    .map(|notes| format!(" — {notes}"))
                                    .unwrap_or_default()
                            )
                        } else {
                            format!(
                                "up to date: {} (latest {}, channel {})",
                                result.current, result.latest, result.channel
                            )
                        };
                        CommandResponse::ok_data(text, to_value(&result))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "download" => {
                if let Err(resp) = require(&ctx.principal, Permission::Execute) {
                    return resp;
                }
                let output = command.flag("output").unwrap_or("");
                if output.trim().is_empty() {
                    return missing_arg("update download --manifest=url --output=path");
                }
                match crate::update::download(manifest, output) {
                    Ok(result) => CommandResponse::ok_data(
                        format!(
                            "downloaded update {} to {} ({} bytes, sha256 verified)",
                            result.version, result.path, result.bytes
                        ),
                        to_value(&result),
                    ),
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown update action '{other}'. usage: update <check|download> [--manifest=url] [--output=path]"
            )),
        }
    }

    fn cmd_whoami(&self, ctx: &CommandContext) -> CommandResponse {
        let principal = &ctx.principal;
        CommandResponse::ok_data(
            format!(
                "{} ({}, via {})",
                principal.name, principal.role, principal.source
            ),
            to_value(principal),
        )
    }
}

/// Unit tests for command formatting helpers.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_in_utc() {
        assert_eq!(format_ts(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_ts(1_712_600_400_000), "2024-04-08T18:20:00Z");
        assert_eq!(format_ts(wor_model::now_ms()).len(), 20);
    }

    #[test]
    fn renders_outputs() {
        assert_eq!(render_output(None), "(no output)");
        assert_eq!(render_output(Some(&json!("hello"))), "hello");
        assert_eq!(
            render_output(Some(&json!({"formatted": "42", "value": 42.0}))),
            "42"
        );
        assert!(render_output(Some(&json!({"a": 1}))).contains("\"a\": 1"));
    }
}
