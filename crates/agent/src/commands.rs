//! `ask` and `plan` commands registered into the core as a command extension.

use crate::planner::Plan;
use crate::runtime::AgentRuntime;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use wor_command::{Command, CommandContext, CommandExtension, CommandResponse, CommandSpec};
use wor_model::Permission;

pub const DEFAULT_SESSION: &str = "default";

/// Command extension exposing the agent through the shared command language.
pub struct AgentCommands {
    runtime: Arc<AgentRuntime>,
}

impl AgentCommands {
    pub fn new(runtime: Arc<AgentRuntime>) -> Self {
        Self { runtime }
    }

    pub fn runtime(&self) -> &Arc<AgentRuntime> {
        &self.runtime
    }

    fn ask(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'ask' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let goal = command.args.join(" ");
        if goal.trim().is_empty() {
            return CommandResponse::err("missing goal. usage: ask <goal> [--session=name]");
        }
        let session = command
            .flag("session")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SESSION);
        match self.runtime.run(&goal, session) {
            Ok(report) => {
                let data = to_value(&report);
                if report.ok {
                    CommandResponse::ok_data(report.summary.clone(), data)
                } else {
                    CommandResponse::err_data(report.summary.clone(), data)
                }
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn chat(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'chat' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let message = command.args.join(" ");
        if message.trim().is_empty() {
            return CommandResponse::err(
                "missing message. usage: chat <message> [--session=name] [--model=id] [--effort=low|medium|high] [--image=path|data-url] [--images=url1|url2]",
            );
        }
        let session = command
            .flag("session")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SESSION);
        let mut images: Vec<String> = Vec::new();
        if let Some(raw) = command.flag("images") {
            for part in raw
                .split('|')
                .map(str::trim)
                .filter(|part| !part.is_empty())
            {
                match resolve_image_input(part) {
                    Ok(url) => images.push(url),
                    Err(err) => return CommandResponse::err(format!("error: {err}")),
                }
            }
        }
        if let Some(raw) = command.flag("image") {
            match resolve_image_input(raw) {
                Ok(url) => images.push(url),
                Err(err) => return CommandResponse::err(format!("error: {err}")),
            }
        }
        let options = crate::ChatOptions {
            model: command.flag("model").map(str::to_string),
            reasoning_effort: command.flag("effort").map(str::to_string),
            images,
        };
        match self.runtime.chat_with(&message, session, &options) {
            Ok(report) => CommandResponse::ok_data(report.reply.clone(), to_value(&report)),
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn voice(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'voice' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let sub = command.arg(0).unwrap_or("");
        if sub != "transcribe" {
            return CommandResponse::err(
                "usage: voice transcribe <audio-path|data-url> [--model=id] [--language=code]",
            );
        }
        let input = command.args.get(1..).unwrap_or(&[]).join(" ");
        if input.trim().is_empty() {
            return CommandResponse::err(
                "missing audio input. usage: voice transcribe <audio-path|data-url> [--model=id] [--language=code]",
            );
        }
        match self
            .runtime
            .transcribe_audio(&input, command.flag("model"), command.flag("language"))
        {
            Ok(transcription) => {
                CommandResponse::ok_data(transcription.text.clone(), to_value(&transcription))
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn image(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'image' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let sub = command.arg(0).unwrap_or("");
        if sub != "generate" {
            return CommandResponse::err(
                "usage: image generate <prompt> [--model=id] [--size=WxH] [--output=path]",
            );
        }
        let prompt = command.args.get(1..).unwrap_or(&[]).join(" ");
        if prompt.trim().is_empty() {
            return CommandResponse::err(
                "missing prompt. usage: image generate <prompt> [--model=id] [--size=WxH] [--output=path]",
            );
        }
        let model = command.flag("model");
        let size = command.flag("size");
        match self.runtime.generate_image(&prompt, model, size) {
            Ok(image) => {
                let mut saved_path: Option<String> = None;
                if let Some(output) = command
                    .flag("output")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                {
                    match std::fs::write(output, &image.raw) {
                        Ok(()) => saved_path = Some(output.to_string()),
                        Err(err) => {
                            return CommandResponse::err(format!(
                                "error: cannot write image to '{output}': {err}"
                            ));
                        }
                    }
                }
                let text = match &saved_path {
                    Some(path) => format!(
                        "saved image: {path} ({}, {} bytes, model={}, size={})",
                        image.mime, image.bytes, image.model, image.size
                    ),
                    None => format!(
                        "generated image: {} ({} bytes, model={}, size={})",
                        image.mime, image.bytes, image.model, image.size
                    ),
                };
                let mut data = to_value(&image);
                if let Some(path) = &saved_path {
                    data["saved_path"] = Value::String(path.clone());
                }
                CommandResponse::ok_data(text, data)
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn subagent(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "spawn" => {
                if !ctx.principal.can(Permission::Execute) {
                    return CommandResponse::err(format!(
                        "permission denied: 'subagent' requires the 'execute' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                let goal = command.args[1..].join(" ");
                if goal.trim().is_empty() {
                    return CommandResponse::err(
                        "missing goal. usage: subagent spawn <goal> [--session=parent]",
                    );
                }
                let parent = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_SESSION);
                match self.runtime.run_subagent(&goal, parent) {
                    Ok(record) => {
                        let data = to_value(&record);
                        if record.ok {
                            CommandResponse::ok_data(
                                format!(
                                    "subagent {} (session {}) completed: {}",
                                    record.id, record.session, record.summary
                                ),
                                data,
                            )
                        } else {
                            CommandResponse::err_data(
                                format!(
                                    "subagent {} (session {}) failed: {}",
                                    record.id, record.session, record.summary
                                ),
                                data,
                            )
                        }
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "list" => {
                if !ctx.principal.can(Permission::Read) {
                    return CommandResponse::err(format!(
                        "permission denied: 'subagent' requires the 'read' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                match self.runtime.list_subagents() {
                    Ok(list) => {
                        let text = if list.is_empty() {
                            "no subagents".to_string()
                        } else {
                            let mut text = format!(
                                "{:<14} {:<10} {:<16} {:<6} {}",
                                "ID", "STATUS", "PARENT", "STEPS", "GOAL"
                            );
                            for item in &list {
                                text.push_str(&format!(
                                    "\n{:<14} {:<10} {:<16} {:<6} {}",
                                    item.id,
                                    item.status,
                                    item.parent_session,
                                    item.steps,
                                    item.goal
                                ));
                            }
                            text
                        };
                        CommandResponse::ok_data(text, to_value(&list))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "show" => {
                if !ctx.principal.can(Permission::Read) {
                    return CommandResponse::err(format!(
                        "permission denied: 'subagent' requires the 'read' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                let Some(id) = command.arg(1) else {
                    return CommandResponse::err("missing id. usage: subagent show <id>");
                };
                match self.runtime.list_subagents() {
                    Ok(list) => match list.into_iter().find(|item| item.id == id) {
                        Some(record) => CommandResponse::ok_data(
                            format!(
                                "subagent {} ({}) session {} parent {}\n{}",
                                record.id,
                                record.status,
                                record.session,
                                record.parent_session,
                                record.summary
                            ),
                            to_value(&record),
                        ),
                        None => CommandResponse::err(format!("subagent '{id}' not found")),
                    },
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown subagent action '{other}'. usage: subagent <spawn|list|show> ..."
            )),
        }
    }

    fn team(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        let sub = command.arg(0).unwrap_or("list");
        match sub {
            "spawn" => {
                if !ctx.principal.can(Permission::Execute) {
                    return CommandResponse::err(format!(
                        "permission denied: 'team' requires the 'execute' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                let raw = command.args[1..].join(" ");
                let goals: Vec<String> = raw
                    .split(";;")
                    .map(|goal| goal.trim().to_string())
                    .filter(|goal| !goal.is_empty())
                    .collect();
                if goals.is_empty() {
                    return CommandResponse::err(
                        "missing goals. usage: team spawn <goal> ;; <goal> [--session=parent] [--parallel] [--review] [--scratchpad=notes]",
                    );
                }
                let parent = command
                    .flag("session")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(DEFAULT_SESSION);
                let options = crate::runtime::TeamOptions {
                    parallel: command.has_flag("parallel"),
                    review: command.has_flag("review"),
                    scratchpad: command
                        .flag("scratchpad")
                        .or_else(|| command.flag("notes"))
                        .map(str::to_string),
                };
                match self.runtime.run_team_with(&goals, parent, &options) {
                    Ok(record) => {
                        let data = to_value(&record);
                        if record.ok {
                            CommandResponse::ok_data(record.summary.clone(), data)
                        } else {
                            CommandResponse::err_data(record.summary.clone(), data)
                        }
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "scratchpad" => {
                let Some(id) = command.arg(1) else {
                    return CommandResponse::err("missing id. usage: team scratchpad <id> [note]");
                };
                let note = command.args.get(2..).unwrap_or(&[]).join(" ");
                if note.trim().is_empty() {
                    if !ctx.principal.can(Permission::Read) {
                        return CommandResponse::err(format!(
                            "permission denied: 'team' requires the 'read' permission (principal '{}' has role '{}')",
                            ctx.principal.name, ctx.principal.role
                        ));
                    }
                    match self.runtime.list_teams() {
                        Ok(list) => match list.into_iter().find(|item| item.id == id) {
                            Some(record) => CommandResponse::ok_data(
                                format!(
                                    "team '{id}' scratchpad: {} note(s)",
                                    record.scratchpad.len()
                                ),
                                to_value(&record.scratchpad),
                            ),
                            None => CommandResponse::err(format!("team '{id}' not found")),
                        },
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    }
                } else {
                    if !ctx.principal.can(Permission::Execute) {
                        return CommandResponse::err(format!(
                            "permission denied: 'team' requires the 'execute' permission (principal '{}' has role '{}')",
                            ctx.principal.name, ctx.principal.role
                        ));
                    }
                    match self.runtime.append_team_scratchpad(id, &note) {
                        Ok(record) => CommandResponse::ok_data(
                            format!(
                                "team '{id}' scratchpad updated ({} note(s))",
                                record.scratchpad.len()
                            ),
                            to_value(&record),
                        ),
                        Err(err) => CommandResponse::err(format!("error: {err}")),
                    }
                }
            }
            "list" => {
                if !ctx.principal.can(Permission::Read) {
                    return CommandResponse::err(format!(
                        "permission denied: 'team' requires the 'read' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                match self.runtime.list_teams() {
                    Ok(list) => {
                        let text = if list.is_empty() {
                            "no teams".to_string()
                        } else {
                            let mut text = format!(
                                "{:<16} {:<10} {:<8} {:<18} {}",
                                "ID", "STATUS", "MEMBERS", "PARENT", "GOALS"
                            );
                            for item in &list {
                                text.push_str(&format!(
                                    "\n{:<16} {:<10} {:<8} {:<18} {}",
                                    item.id,
                                    item.status,
                                    item.members.len(),
                                    item.parent_session,
                                    item.goals.join(" ;; ")
                                ));
                            }
                            text
                        };
                        CommandResponse::ok_data(text, to_value(&list))
                    }
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            "show" => {
                if !ctx.principal.can(Permission::Read) {
                    return CommandResponse::err(format!(
                        "permission denied: 'team' requires the 'read' permission (principal '{}' has role '{}')",
                        ctx.principal.name, ctx.principal.role
                    ));
                }
                let Some(id) = command.arg(1) else {
                    return CommandResponse::err("missing id. usage: team show <id>");
                };
                match self.runtime.list_teams() {
                    Ok(list) => match list.into_iter().find(|item| item.id == id) {
                        Some(record) => {
                            CommandResponse::ok_data(record.summary.clone(), to_value(&record))
                        }
                        None => CommandResponse::err(format!("team '{id}' not found")),
                    },
                    Err(err) => CommandResponse::err(format!("error: {err}")),
                }
            }
            other => CommandResponse::err(format!(
                "unknown team action '{other}'. usage: team <spawn|list|show|scratchpad> ..."
            )),
        }
    }

    fn models(&self, ctx: &CommandContext, _command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Read) {
            return CommandResponse::err(format!(
                "permission denied: 'models' requires the 'read' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        match self.runtime.list_models() {
            Ok(report) => {
                let mut text = format!("default: {}\n", report.default);
                for model in &report.models {
                    let marker = if model == &report.default { "*" } else { " " };
                    text.push_str(&format!("{marker} {model}\n"));
                }
                CommandResponse::ok_data(text.trim_end().to_string(), to_value(&report))
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn plan(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Read) {
            return CommandResponse::err(format!(
                "permission denied: 'plan' requires the 'read' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let goal = command.args.join(" ");
        if goal.trim().is_empty() {
            return CommandResponse::err("missing goal. usage: plan <goal> [--session=name]");
        }
        let session = command
            .flag("session")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SESSION);
        match self.runtime.plan(&goal, Some(session)) {
            Ok(plan) => {
                let data = to_value(&plan);
                let text = render_plan(&plan);
                if plan.steps.is_empty() {
                    CommandResponse::err_data(text, data)
                } else {
                    // Keep the plan pending so `approve` can execute exactly
                    // what the user reviewed, and `reject` can discard it.
                    self.runtime.store_plan(session, &plan);
                    CommandResponse::ok_data(text, data)
                }
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn approve(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'approve' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let session = command
            .flag("session")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SESSION);
        match self.runtime.approve(session) {
            Ok(report) => {
                let data = to_value(&report);
                if report.ok {
                    CommandResponse::ok_data(report.summary.clone(), data)
                } else {
                    CommandResponse::err_data(report.summary.clone(), data)
                }
            }
            Err(err) => CommandResponse::err(format!("error: {err}")),
        }
    }

    fn reject(&self, ctx: &CommandContext, command: &Command) -> CommandResponse {
        if !ctx.principal.can(Permission::Execute) {
            return CommandResponse::err(format!(
                "permission denied: 'reject' requires the 'execute' permission (principal '{}' has role '{}')",
                ctx.principal.name, ctx.principal.role
            ));
        }
        let session = command
            .flag("session")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_SESSION);
        match self.runtime.discard_plan(session) {
            Some(plan) => CommandResponse::ok_data(
                format!(
                    "rejected pending plan for session '{session}': {}",
                    plan.goal
                ),
                serde_json::json!({"session": session, "goal": plan.goal, "rejected": true}),
            ),
            None => CommandResponse::err(format!("no pending plan for session '{session}'")),
        }
    }
}

fn to_value<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Resolve an image flag value into a data URL. Accepts an image file path
/// (png/jpg/jpeg/webp/gif, max 5 MB) or an existing `data:image/...;base64,...`
/// URL (e.g. from the web composer).
fn resolve_image_input(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("image input must not be empty".to_string());
    }
    if raw.starts_with("data:image/") {
        let Some((meta, payload)) = raw.split_once(',') else {
            return Err(
                "invalid image data URL: expected data:image/<type>;base64,<data>".to_string(),
            );
        };
        if !meta.ends_with(";base64") || payload.trim().is_empty() {
            return Err(
                "invalid image data URL: expected data:image/<type>;base64,<data>".to_string(),
            );
        }
        return Ok(raw.to_string());
    }
    let path = std::path::Path::new(raw);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|err| format!("cannot determine working directory: {err}"))?
            .join(path)
    };
    let ext = resolved
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        _ => {
            return Err(format!(
                "unsupported image type '.{ext}': supported png, jpg/jpeg, webp, gif"
            ));
        }
    };
    let bytes = std::fs::read(&resolved)
        .map_err(|err| format!("cannot read image '{}': {err}", resolved.display()))?;
    if bytes.is_empty() {
        return Err(format!("image '{}' is empty", resolved.display()));
    }
    if bytes.len() > 5 * 1024 * 1024 {
        return Err(format!(
            "image is too large ({} bytes, maximum 5242880)",
            bytes.len()
        ));
    }
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{mime};base64,{encoded}"))
}

fn render_plan(plan: &Plan) -> String {
    let mut lines = vec![format!(
        "Plan ({} planner, {} step{}):",
        plan.planner,
        plan.steps.len(),
        if plan.steps.len() == 1 { "" } else { "s" }
    )];
    for (index, step) in plan.steps.iter().enumerate() {
        let description = step
            .description
            .as_deref()
            .map(|d| format!(" — {d}"))
            .unwrap_or_default();
        lines.push(format!(
            "{}. {} {}{}",
            index + 1,
            step.capability,
            step.input,
            description
        ));
    }
    if !plan.unresolved.is_empty() {
        lines.push(format!("Unresolved: {}", plan.unresolved.join("; ")));
    }
    if let Some(reason) = &plan.fallback_reason {
        lines.push(format!(
            "Note: external planner failed ({reason}); used rule planner."
        ));
    }
    if plan.steps.is_empty() {
        lines.push("No executable steps.".to_string());
    }
    lines.join("\n")
}

impl CommandExtension for AgentCommands {
    fn specs(&self) -> Vec<CommandSpec> {
        vec![
            CommandSpec::new(
                "ask",
                "ask <goal> [--session=name]",
                "Plan and execute a goal with the agent (rule-based unless an AI planner is configured)",
            ),
            CommandSpec::new(
                "plan",
                "plan <goal> [--session=name]",
                "Show how the agent would plan a goal without executing it (kept pending for approve/reject)",
            ),
            CommandSpec::new(
                "approve",
                "approve [--session=name]",
                "Execute the plan most recently created with plan for the session",
            ),
            CommandSpec::new(
                "reject",
                "reject [--session=name]",
                "Discard the plan most recently created with plan for the session",
            ),
            CommandSpec::new(
                "chat",
                "chat <message> [--session=name] [--model=id] [--effort=level] [--image=path|data-url] [--images=url1|url2]",
                "Chat with the configured OpenAI-compatible AI model (optional image attachments for vision models)",
            ),
            CommandSpec::new(
                "models",
                "models",
                "List models available from the configured AI provider",
            ),
            CommandSpec::new(
                "image",
                "image generate <prompt> [--model=id] [--size=WxH] [--output=path]",
                "Generate an image with the configured OpenAI-compatible images endpoint and optionally save it",
            ),
            CommandSpec::new(
                "voice",
                "voice transcribe <audio-path|data-url> [--model=id] [--language=code]",
                "Transcribe audio with the configured OpenAI-compatible /audio/transcriptions endpoint",
            ),
            CommandSpec::new(
                "subagent",
                "subagent <spawn|list|show> ...",
                "Run a goal in an isolated child session (subagent) and inspect results",
            ),
            CommandSpec::new(
                "team",
                "team <spawn|list|show|scratchpad> ...",
                "Run multiple subagents as a team (goals separated by ';;'; --parallel, --review, --scratchpad) and inspect results",
            ),
        ]
    }

    fn run(&self, ctx: &CommandContext, command: &Command) -> Option<CommandResponse> {
        match command.name.as_str() {
            "ask" => Some(self.ask(ctx, command)),
            "plan" => Some(self.plan(ctx, command)),
            "approve" => Some(self.approve(ctx, command)),
            "reject" => Some(self.reject(ctx, command)),
            "chat" => Some(self.chat(ctx, command)),
            "models" => Some(self.models(ctx, command)),
            "image" => Some(self.image(ctx, command)),
            "voice" => Some(self.voice(ctx, command)),
            "subagent" => Some(self.subagent(ctx, command)),
            "team" => Some(self.team(ctx, command)),
            _ => None,
        }
    }
}
