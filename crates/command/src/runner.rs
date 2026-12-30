use crate::command::Command;
use serde::{Deserialize, Serialize};
use wor_model::{CommandResponse, Principal};

/// Execution context passed to command handlers.
#[derive(Debug, Clone)]
pub struct CommandContext {
    pub principal: Principal,
}

impl CommandContext {
    pub fn new(principal: Principal) -> Self {
        Self { principal }
    }

    /// Context of a local, fully trusted interface (CLI, TUI, desktop).
    pub fn local() -> Self {
        Self {
            principal: Principal::local_admin(),
        }
    }
}

/// Help metadata for one command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandSpec {
    pub name: String,
    pub usage: String,
    pub summary: String,
    #[serde(default)]
    pub admin_only: bool,
}

impl CommandSpec {
    pub fn new(
        name: impl Into<String>,
        usage: impl Into<String>,
        summary: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            usage: usage.into(),
            summary: summary.into(),
            admin_only: false,
        }
    }

    pub fn admin(mut self) -> Self {
        self.admin_only = true;
        self
    }
}

/// A pluggable command group. The agent layer registers its `ask` / `plan`
/// commands this way so the core never depends on the agent crate.
pub trait CommandExtension: Send + Sync {
    fn specs(&self) -> Vec<CommandSpec>;

    /// Return `Some(response)` if this extension handles `command`.
    fn run(&self, ctx: &CommandContext, command: &Command) -> Option<CommandResponse>;
}

/// Anything that can execute the shared WOR command language.
pub trait CommandRunner {
    fn run_command(&self, ctx: &CommandContext, command: &Command) -> CommandResponse;
    fn command_specs(&self) -> Vec<CommandSpec>;
}

/// Parse and execute one command line.
pub fn execute_line(
    runner: &dyn CommandRunner,
    ctx: &CommandContext,
    input: &str,
) -> CommandResponse {
    match Command::parse_line(input) {
        Ok(command) => runner.run_command(ctx, &command),
        Err(err) => CommandResponse::err(format!("error: {err}")),
    }
}

/// Build a command from process arguments and execute it.
pub fn execute_argv(
    runner: &dyn CommandRunner,
    ctx: &CommandContext,
    argv: &[String],
) -> CommandResponse {
    match Command::from_argv(argv) {
        Ok(command) => runner.run_command(ctx, &command),
        Err(err) => CommandResponse::err(format!("error: {err}")),
    }
}

/// Format all command specs as an aligned help page.
pub fn format_help(specs: &[CommandSpec]) -> String {
    let mut sorted = specs.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let width = sorted
        .iter()
        .map(|s| s.usage.chars().count())
        .max()
        .unwrap_or(0)
        .min(44);
    let mut out = String::from("WOR commands:\n");
    for spec in sorted {
        let admin = if spec.admin_only { " [admin]" } else { "" };
        out.push_str(&format!(
            "  {:<width$}  {}{}\n",
            spec.usage,
            spec.summary,
            admin,
            width = width
        ));
    }
    out.push_str("\nRun 'help <command>' for usage details.");
    out
}
