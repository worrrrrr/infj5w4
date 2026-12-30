//! Optional agent layer for WOR.
//!
//! The agent lives *above* the core: it plans goals and executes the
//! resulting steps through the core's task API, so every backend, security
//! check and persistence guarantee still applies. When no AI planner is
//! configured it runs fully autonomously with a deterministic rule planner;
//! when `ai.enabled` and `ai.command` are set, planning is delegated to an
//! external process speaking a small JSON protocol (with optional fallback).

mod commands;
pub mod llm;
mod planner;
mod runtime;
pub mod subagent;
pub mod team;

pub use commands::{AgentCommands, DEFAULT_SESSION};
pub use llm::{ChatOptions, TokenUsage};
pub use planner::{
    Plan, PlanStep, build_external_prompt, external_plan, extract_date, rule_plan, today_utc,
};
pub use runtime::{AgentError, AgentRuntime, ChatReport, ModelReport, RunReport, StepResult};
pub use subagent::SubagentRecord;
pub use team::{TeamMember, TeamRecord};

use std::sync::Arc;
use wor_core::Core;

/// Attach the agent's `ask` / `plan` commands to `core` and return the
/// runtime. The core itself never depends on this crate.
pub fn attach(core: &Arc<Core>) -> Arc<AgentRuntime> {
    let runtime = AgentRuntime::new(core);
    core.register_extension(Arc::new(AgentCommands::new(Arc::clone(&runtime))));
    runtime
}
