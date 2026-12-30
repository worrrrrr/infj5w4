//! Agent runtime: turns a goal into a plan, executes the plan's steps
//! through the core and records the conversation in session memory.

use crate::planner::{Plan, PlanStep, external_plan, rule_plan, today_utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use wor_context::MessageRole;
use wor_core::Core;
use wor_model::{Capability, TaskRequest, TaskStatus};

#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("the core is no longer available")]
    CoreUnavailable,
    #[error("planning failed: {0}")]
    Planning(String),
    #[error("memory error: {0}")]
    Memory(String),
}

impl From<wor_context::ContextError> for AgentError {
    fn from(err: wor_context::ContextError) -> Self {
        AgentError::Memory(err.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepResult {
    pub step: PlanStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TaskStatus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ok: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunReport {
    pub goal: String,
    pub session: String,
    pub plan: Plan,
    pub steps: Vec<StepResult>,
    pub summary: String,
    pub ok: bool,
}

/// Result of a free-form AI chat completion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatReport {
    pub message: String,
    pub reply: String,
    pub model: String,
    pub reasoning_effort: Option<String>,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<crate::llm::TokenUsage>,
    /// Number of image content parts sent with this request.
    #[serde(default)]
    pub images: usize,
}

/// Model catalog reported by the configured AI provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelReport {
    pub models: Vec<String>,
    pub default: String,
    pub base_url: String,
}

/// Options for [`AgentRuntime::run_team_with`].
#[derive(Debug, Clone, Default)]
pub struct TeamOptions {
    /// Run members concurrently on scoped threads (order is preserved).
    pub parallel: bool,
    /// Run a reviewer/synthesis pass after members finish.
    pub review: bool,
    /// Optional initial shared scratchpad note.
    pub scratchpad: Option<String>,
}

fn member_outcome_line(member: &crate::team::TeamMember) -> &str {
    member
        .summary
        .lines()
        .find(|line| line.contains("succeeded") || line.contains("failed"))
        .or_else(|| member.summary.lines().next())
        .unwrap_or("")
}

fn rule_synthesis(
    members: &[crate::team::TeamMember],
    status: &str,
    ok: bool,
    fallback_reason: Option<String>,
) -> crate::team::TeamSynthesis {
    let total = members.len();
    let succeeded = members.iter().filter(|member| member.ok).count();
    let mut findings = vec![format!("{succeeded}/{total} members succeeded ({status})")];
    for (index, member) in members.iter().enumerate() {
        if !member.ok {
            findings.push(format!(
                "member {} failed: {} — {}",
                index + 1,
                member.goal,
                member_outcome_line(member)
            ));
        }
    }
    let recommendations = if succeeded == total {
        vec!["No follow-up required: every member goal completed.".to_string()]
    } else {
        vec![format!(
            "Review {} failed member(s) and retry with narrower goals.",
            total - succeeded
        )]
    };
    let summary = match &fallback_reason {
        Some(reason) => {
            format!("{status}: {succeeded}/{total} members succeeded (rule fallback: {reason})")
        }
        None => format!("{status}: {succeeded}/{total} members succeeded"),
    };
    crate::team::TeamSynthesis {
        reviewer: "rule".to_string(),
        ok,
        verdict: status.to_string(),
        summary,
        findings,
        recommendations,
        fallback_reason,
        created_at_ms: wor_model::now_ms(),
    }
}

fn run_team_member(
    runtime: &AgentRuntime,
    index: usize,
    goal: &str,
    parent_session: &str,
    scratchpad: &Arc<Mutex<Vec<crate::team::TeamScratchEntry>>>,
) -> crate::team::TeamMember {
    let effective_goal = {
        let guard = scratchpad
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if goal.contains("{{scratchpad}}") {
            goal.replace("{{scratchpad}}", &crate::team::render_scratchpad(&guard))
        } else {
            goal.to_string()
        }
    };
    match runtime.run_subagent(&effective_goal, parent_session) {
        Ok(record) => {
            let detail = record
                .summary
                .lines()
                .find(|line| line.contains("succeeded") || line.contains("failed"))
                .or_else(|| record.summary.lines().next())
                .unwrap_or("")
                .to_string();
            scratchpad
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(crate::team::TeamScratchEntry {
                    author: record.id.clone(),
                    text: format!("{goal} -> {detail}"),
                    created_at_ms: wor_model::now_ms(),
                });
            crate::team::TeamMember {
                subagent_id: record.id,
                goal: goal.to_string(),
                ok: record.ok,
                status: record.status,
                steps: record.steps,
                summary: record.summary,
            }
        }
        Err(err) => {
            scratchpad
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(crate::team::TeamScratchEntry {
                    author: format!("member-{}", index + 1),
                    text: format!("{goal} -> error: {err}"),
                    created_at_ms: wor_model::now_ms(),
                });
            crate::team::TeamMember {
                subagent_id: String::new(),
                goal: goal.to_string(),
                ok: false,
                status: "failed".to_string(),
                steps: 0,
                summary: format!("error: {err}"),
            }
        }
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max).collect();
        out.push('…');
        out
    }
}

fn render_step_output(output: Option<&Value>) -> String {
    match output {
        None | Some(Value::Null) => "(no output)".to_string(),
        Some(Value::String(text)) => truncate_chars(text, 400),
        Some(value) => {
            if let Some(formatted) = value.get("formatted").and_then(Value::as_str) {
                return formatted.to_string();
            }
            truncate_chars(
                &serde_json::to_string(value).unwrap_or_else(|_| value.to_string()),
                400,
            )
        }
    }
}

/// Agent runtime. Holds only a `Weak` reference to the core so the
/// core -> extension -> runtime -> core chain never forms a strong cycle.
pub struct AgentRuntime {
    core: Weak<Core>,
    /// Plans created by `plan` and waiting for `approve` or `reject`,
    /// keyed by session id.
    pending: Mutex<HashMap<String, Plan>>,
}

impl AgentRuntime {
    pub fn new(core: &Arc<Core>) -> Arc<Self> {
        Arc::new(Self {
            core: Arc::downgrade(core),
            pending: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn core(&self) -> Result<Arc<Core>, AgentError> {
        self.core.upgrade().ok_or(AgentError::CoreUnavailable)
    }

    /// Run `goal` as a subagent in its own child session (`sub-...`),
    /// inheriting the parent session's permission preset and approval mode.
    /// The record is persisted so `subagent list/show` can inspect it later.
    pub fn run_subagent(
        &self,
        goal: &str,
        parent_session: &str,
    ) -> Result<crate::subagent::SubagentRecord, AgentError> {
        let goal = goal.trim();
        if goal.is_empty() {
            return Err(AgentError::Planning(
                "subagent goal must not be empty".to_string(),
            ));
        }
        let core = self.core()?;
        let id = crate::subagent::new_id();
        let created_at_ms = wor_model::now_ms();
        let preset = core.session_permission(parent_session);
        let _ = core.set_session_permission(&id, &preset);
        let approval = core.approval_mode(parent_session);
        let _ = core.set_approval_mode(&id, &approval);
        core.publish_event(
            wor_event::EventKind::SubagentStarted,
            json!({
                "id": id,
                "session": id,
                "parent_session": parent_session,
                "goal": goal,
            }),
        );
        let mut record = crate::subagent::SubagentRecord {
            id: id.clone(),
            session: id.clone(),
            parent_session: parent_session.to_string(),
            goal: goal.to_string(),
            status: "failed".to_string(),
            ok: false,
            summary: String::new(),
            steps: 0,
            created_at_ms,
            finished_at_ms: created_at_ms,
            error: None,
        };
        match self.run(goal, &id) {
            Ok(report) => {
                record.ok = report.ok;
                record.status = if report.ok { "completed" } else { "failed" }.to_string();
                record.summary = report.summary;
                record.steps = report.steps.len();
                record.finished_at_ms = wor_model::now_ms();
            }
            Err(err) => {
                record.summary = format!("error: {err}");
                record.error = Some(err.to_string());
                record.finished_at_ms = wor_model::now_ms();
            }
        }
        crate::subagent::append(&core, &record);
        core.publish_event(
            if record.ok {
                wor_event::EventKind::SubagentCompleted
            } else {
                wor_event::EventKind::SubagentFailed
            },
            json!({
                "id": record.id,
                "parent_session": record.parent_session,
                "ok": record.ok,
                "steps": record.steps,
                "summary": record.summary,
            }),
        );
        Ok(record)
    }

    /// All persisted subagent records (oldest first).
    pub fn list_subagents(&self) -> Result<Vec<crate::subagent::SubagentRecord>, AgentError> {
        let core = self.core()?;
        Ok(crate::subagent::load(core.as_ref()))
    }

    /// Run an agent team sequentially with default options.
    pub fn run_team(
        &self,
        goals: &[String],
        parent_session: &str,
    ) -> Result<crate::team::TeamRecord, AgentError> {
        self.run_team_with(goals, parent_session, &TeamOptions::default())
    }

    /// Run an agent team: one subagent per goal, aggregating member outcomes
    /// into a persisted [`TeamRecord`]. With `options.parallel` members run
    /// concurrently on scoped threads; every member reads/updates a shared
    /// scratchpad, and `options.review` adds a reviewer/synthesis pass over
    /// the outcomes. A failing member does not stop the remaining members.
    pub fn run_team_with(
        &self,
        goals: &[String],
        parent_session: &str,
        options: &TeamOptions,
    ) -> Result<crate::team::TeamRecord, AgentError> {
        let goals: Vec<String> = goals
            .iter()
            .map(|goal| goal.trim().to_string())
            .filter(|goal| !goal.is_empty())
            .collect();
        if goals.is_empty() {
            return Err(AgentError::Planning(
                "team needs at least one goal".to_string(),
            ));
        }
        let core = self.core()?;
        let id = crate::team::new_id();
        let created_at_ms = wor_model::now_ms();
        core.publish_event(
            wor_event::EventKind::TeamStarted,
            json!({
                "id": id,
                "parent_session": parent_session,
                "goals": goals,
                "parallel": options.parallel,
                "review": options.review,
            }),
        );
        let scratchpad = Arc::new(Mutex::new(Vec::<crate::team::TeamScratchEntry>::new()));
        if let Some(seed) = options
            .scratchpad
            .as_deref()
            .map(str::trim)
            .filter(|seed| !seed.is_empty())
        {
            scratchpad
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(crate::team::TeamScratchEntry {
                    author: "lead".to_string(),
                    text: seed.to_string(),
                    created_at_ms,
                });
        }
        let members: Vec<crate::team::TeamMember> = if options.parallel && goals.len() > 1 {
            std::thread::scope(|scope| {
                let handles: Vec<_> = goals
                    .iter()
                    .enumerate()
                    .map(|(index, goal)| {
                        let shared = Arc::clone(&scratchpad);
                        let goal = goal.clone();
                        scope.spawn(move || {
                            run_team_member(self, index, &goal, parent_session, &shared)
                        })
                    })
                    .collect();
                handles
                    .into_iter()
                    .enumerate()
                    .map(|(index, handle)| match handle.join() {
                        Ok(member) => member,
                        Err(_) => crate::team::TeamMember {
                            subagent_id: String::new(),
                            goal: goals[index].clone(),
                            ok: false,
                            status: "failed".to_string(),
                            steps: 0,
                            summary: "error: subagent thread panicked".to_string(),
                        },
                    })
                    .collect()
            })
        } else {
            goals
                .iter()
                .enumerate()
                .map(|(index, goal)| {
                    run_team_member(self, index, goal, parent_session, &scratchpad)
                })
                .collect()
        };
        let total = members.len();
        let succeeded = members.iter().filter(|member| member.ok).count();
        let ok = succeeded == total;
        let status = if ok {
            "completed"
        } else if succeeded > 0 {
            "partial"
        } else {
            "failed"
        };
        let mut lines = vec![format!(
            "Team {id}: {succeeded}/{total} members succeeded ({status}){}",
            if options.parallel { " [parallel]" } else { "" }
        )];
        for (index, member) in members.iter().enumerate() {
            // Prefer the line that carries the outcome (e.g. "math.evaluate -
            // succeeded: 4"); fall back to the first line for planning errors.
            let detail = member_outcome_line(member);
            lines.push(format!("{}. {} - {}", index + 1, member.goal, detail));
        }
        let scratchpad_entries = scratchpad
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let synthesis = if options.review {
            let synthesis = Self::synthesize_team(
                &core,
                &id,
                &goals,
                &members,
                &scratchpad_entries,
                status,
                ok,
            );
            lines.push(format!(
                "Synthesis ({}): {}",
                synthesis.reviewer, synthesis.summary
            ));
            Some(synthesis)
        } else {
            None
        };
        let record = crate::team::TeamRecord {
            id: id.clone(),
            parent_session: parent_session.to_string(),
            goals,
            members,
            status: status.to_string(),
            ok,
            summary: lines.join("\n"),
            parallel: options.parallel,
            scratchpad: scratchpad_entries,
            synthesis,
            created_at_ms,
            finished_at_ms: wor_model::now_ms(),
        };
        crate::team::append(&core, &record);
        core.publish_event(
            if record.ok {
                wor_event::EventKind::TeamCompleted
            } else {
                wor_event::EventKind::TeamFailed
            },
            json!({
                "id": record.id,
                "parent_session": record.parent_session,
                "status": record.status,
                "members": record.members.len(),
                "succeeded": succeeded,
                "parallel": record.parallel,
                "reviewed": record.synthesis.is_some(),
            }),
        );
        Ok(record)
    }

    fn synthesize_team(
        core: &Arc<Core>,
        team_id: &str,
        goals: &[String],
        members: &[crate::team::TeamMember],
        scratchpad: &[crate::team::TeamScratchEntry],
        status: &str,
        ok: bool,
    ) -> crate::team::TeamSynthesis {
        let config = core.config();
        if !config.ai.enabled || !crate::llm::chat_configured(&config.ai) {
            return rule_synthesis(members, status, ok, None);
        }
        let member_lines = members
            .iter()
            .enumerate()
            .map(|(index, member)| {
                format!(
                    "Member {}: goal={} | {} | {}",
                    index + 1,
                    member.goal,
                    member.status,
                    member_outcome_line(member)
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let system = "You are the team reviewer for WOR. Review the member results and shared scratchpad, then give a concise synthesis with risks or next steps. Answer in the user's language.".to_string();
        let user = format!(
            "Team {team_id} status: {status} ({} of {} members succeeded)\nGoals: {}\nMember results:\n{member_lines}\nShared scratchpad:\n{}\nWrite a concise reviewer synthesis.",
            members.iter().filter(|member| member.ok).count(),
            members.len(),
            goals.join(" ;; "),
            crate::team::render_scratchpad(scratchpad)
        );
        let messages = vec![("system".to_string(), system), ("user".to_string(), user)];
        match crate::llm::complete_with(&config.ai, &messages, &crate::llm::ChatOptions::default())
        {
            Ok(reply) if !reply.trim().is_empty() => {
                let reviewer = config.ai.model.clone().unwrap_or_else(|| "ai".to_string());
                let mut synthesis = rule_synthesis(members, status, ok, None);
                synthesis.reviewer = reviewer;
                synthesis.summary = reply.trim().to_string();
                synthesis
            }
            Ok(_) => rule_synthesis(
                members,
                status,
                ok,
                Some("AI reviewer returned an empty reply".to_string()),
            ),
            Err(err) => rule_synthesis(members, status, ok, Some(err)),
        }
    }

    /// Append a note to a persisted team's scratchpad.
    pub fn append_team_scratchpad(
        &self,
        id: &str,
        text: &str,
    ) -> Result<crate::team::TeamRecord, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("scratchpad note must not be empty".to_string());
        }
        let core = self.core().map_err(|err| err.to_string())?;
        let mut list = crate::team::load(&core);
        let Some(record) = list.iter_mut().find(|item| item.id == id) else {
            return Err(format!("team '{id}' not found"));
        };
        record.scratchpad.push(crate::team::TeamScratchEntry {
            author: "user".to_string(),
            text: text.to_string(),
            created_at_ms: wor_model::now_ms(),
        });
        let updated = record.clone();
        crate::team::save(&core, list);
        Ok(updated)
    }

    /// All persisted team records (oldest first).
    pub fn list_teams(&self) -> Result<Vec<crate::team::TeamRecord>, AgentError> {
        let core = self.core()?;
        Ok(crate::team::load(core.as_ref()))
    }

    fn pending_map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Plan>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Remember a plan for `session` so it can be approved or rejected later.
    pub fn store_plan(&self, session: &str, plan: &Plan) {
        self.pending_map().insert(session.to_string(), plan.clone());
    }

    /// Return the pending plan for `session`, if any.
    pub fn pending_plan(&self, session: &str) -> Option<Plan> {
        self.pending_map().get(session).cloned()
    }

    /// Discard the pending plan for `session` and return it.
    pub fn discard_plan(&self, session: &str) -> Option<Plan> {
        self.pending_map().remove(session)
    }

    /// Approve and execute the pending plan for `session`. The plan is
    /// consumed even if a step fails.
    pub fn approve(&self, session: &str) -> Result<RunReport, AgentError> {
        let Some(plan) = self.discard_plan(session) else {
            return Err(AgentError::Planning(format!(
                "no pending plan for session '{session}'"
            )));
        };
        if plan.steps.is_empty() {
            return Err(AgentError::Planning(
                "the pending plan has no executable steps".to_string(),
            ));
        }
        let core = self.core()?;
        core.context().append(
            session,
            MessageRole::User,
            format!("approve: {}", plan.goal),
        )?;
        self.execute_plan(plan, session)
    }

    /// Build a plan for `goal`. Uses the external planner only when AI mode
    /// is explicitly enabled with a configured command; otherwise (or on
    /// failure when `ai.fallback_to_rules` is set) uses the rule planner.
    pub fn plan(&self, goal: &str, session: Option<&str>) -> Result<Plan, AgentError> {
        let goal = goal.trim();
        if goal.is_empty() {
            return Err(AgentError::Planning("goal must not be empty".to_string()));
        }
        let core = self.core()?;
        let config = core.config();
        let available: Vec<String> = core
            .capabilities()
            .into_iter()
            .map(|info| info.capability.as_str().to_string())
            .collect();
        let today = today_utc();
        let recent = match session {
            Some(id) if !id.is_empty() => {
                core.context().recent(id, config.ai.session_window.max(1))
            }
            _ => Vec::new(),
        };

        if config.ai.enabled
            && let Some(command) = config
                .ai
                .command
                .as_deref()
                .map(str::trim)
                .filter(|c| !c.is_empty())
        {
            match external_plan(&config.ai, command, goal, &available, &recent) {
                Ok(plan) => return Ok(plan),
                Err(err) => {
                    if !config.ai.fallback_to_rules {
                        return Err(AgentError::Planning(err));
                    }
                    let mut plan = rule_plan(goal, &available, Some(&today));
                    plan.fallback_reason = Some(err);
                    return Ok(plan);
                }
            }
        }
        Ok(rule_plan(goal, &available, Some(&today)))
    }

    /// Fetch the model catalog from the configured OpenAI-compatible provider.
    pub fn list_models(&self) -> Result<ModelReport, AgentError> {
        let core = self.core()?;
        let config = core.config();
        if !crate::llm::chat_configured(&config.ai) {
            return Err(AgentError::Planning(
                "AI chat is not configured: set ai.base_url, ai.model, ai.api_key_env and ai.enabled=true"
                    .to_string(),
            ));
        }
        let models = crate::llm::list_models(&config.ai).map_err(AgentError::Planning)?;
        Ok(ModelReport {
            models,
            default: config.ai.model.clone().unwrap_or_default(),
            base_url: config.ai.base_url.clone().unwrap_or_default(),
        })
    }

    /// Transcribe an audio file/data URL through the configured
    /// OpenAI-compatible `/audio/transcriptions` endpoint.
    pub fn transcribe_audio(
        &self,
        input: &str,
        model: Option<&str>,
        language: Option<&str>,
    ) -> Result<crate::llm::Transcription, AgentError> {
        let core = self.core()?;
        let config = core.config();
        if !crate::llm::chat_configured(&config.ai) {
            return Err(AgentError::Planning(
                "AI provider is not configured: set ai.base_url, ai.model, ai.api_key_env and ai.enabled=true"
                    .to_string(),
            ));
        }
        crate::llm::transcribe(&config.ai, input, model, language).map_err(AgentError::Planning)
    }

    /// Generate an image from a prompt using the configured OpenAI-compatible
    /// image endpoint (derived from `ai.base_url`).
    pub fn generate_image(
        &self,
        prompt: &str,
        model: Option<&str>,
        size: Option<&str>,
    ) -> Result<crate::llm::GeneratedImage, AgentError> {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err(AgentError::Planning(
                "image prompt must not be empty".to_string(),
            ));
        }
        let core = self.core()?;
        let config = core.config();
        if !crate::llm::chat_configured(&config.ai) {
            return Err(AgentError::Planning(
                "AI provider is not configured: set ai.base_url, ai.model, ai.api_key_env and ai.enabled=true"
                    .to_string(),
            ));
        }
        crate::llm::generate_image(&config.ai, prompt, model, size).map_err(AgentError::Planning)
    }

    /// Send a free-form message to the configured OpenAI-compatible chat
    /// model and record both sides of the exchange in session memory.
    pub fn chat(&self, message: &str, session: &str) -> Result<ChatReport, AgentError> {
        self.chat_with(message, session, &crate::llm::ChatOptions::default())
    }

    /// Like [`chat`](Self::chat) with a per-request model override and
    /// optional reasoning effort.
    pub fn chat_with(
        &self,
        message: &str,
        session: &str,
        options: &crate::llm::ChatOptions,
    ) -> Result<ChatReport, AgentError> {
        let message = message.trim();
        if message.is_empty() {
            return Err(AgentError::Planning(
                "message must not be empty".to_string(),
            ));
        }
        let core = self.core()?;
        let config = core.config();
        if !crate::llm::chat_configured(&config.ai) {
            return Err(AgentError::Planning(
                "AI chat is not configured: set ai.base_url, ai.model, ai.api_key_env and ai.enabled=true"
                    .to_string(),
            ));
        }
        core.context().append(session, MessageRole::User, message)?;
        let recent = core
            .context()
            .recent(session, config.ai.session_window.max(1));
        let mut system = format!(
            "You are WOR, a helpful AI assistant inside the WOR workspace. Answer in the user's language. Be concise, accurate and useful. Today (UTC): {}. This is a plain text conversation: answer directly and do not call tools, functions or emit tool-call syntax.",
            today_utc()
        );
        let custom_instructions = core.custom_instructions();
        if !custom_instructions.trim().is_empty() {
            system.push_str("\n\nUser custom instructions (follow these):\n");
            system.push_str(custom_instructions.trim());
        }
        let mut messages: Vec<(String, String)> = vec![("system".to_string(), system)];
        for item in recent {
            let role = match item.role {
                MessageRole::Assistant => "assistant",
                MessageRole::System => "system",
                MessageRole::User | MessageRole::Tool => "user",
            };
            messages.push((role.to_string(), item.content));
        }
        let model = options
            .model
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| config.ai.model.clone().unwrap_or_default());
        let reasoning_effort = options
            .reasoning_effort
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
            .map(str::to_string);
        let images: Vec<String> = options
            .images
            .iter()
            .map(|image| image.trim().to_string())
            .filter(|image| !image.is_empty())
            .collect();
        let effective = crate::llm::ChatOptions {
            model: Some(model.clone()),
            reasoning_effort: reasoning_effort.clone(),
            images: images.clone(),
        };
        let (reply, usage) = crate::llm::complete_with_usage(&config.ai, &messages, &effective)
            .map_err(AgentError::Planning)?;
        core.context().append_with_metadata(
            session,
            MessageRole::Assistant,
            reply.clone(),
            Some(json!({
                "agent": true,
                "planner": "llm",
                "model": model,
                "reasoning_effort": reasoning_effort,
                "usage": usage,
                "images": images.len(),
                "ok": true,
            })),
        )?;
        core.publish_event(
            wor_event::EventKind::AgentRunCompleted,
            json!({
                "goal": message,
                "session": session,
                "planner": "llm",
                "model": model,
                "reasoning_effort": reasoning_effort,
                "usage": usage,
                "images": images.len(),
                "steps": 0,
            }),
        );
        Ok(ChatReport {
            message: message.to_string(),
            reply,
            model,
            reasoning_effort,
            session: session.to_string(),
            usage,
            images: images.len(),
        })
    }

    /// Plan and execute `goal`, recording both sides of the exchange in the
    /// named session. Steps run sequentially; a failing step does not stop
    /// later steps, and the report's `ok` is true only if every step
    /// succeeded and every clause of the goal was resolved.
    pub fn run(&self, goal: &str, session: &str) -> Result<RunReport, AgentError> {
        let goal = goal.trim();
        if goal.is_empty() {
            return Err(AgentError::Planning("goal must not be empty".to_string()));
        }
        let core = self.core()?;
        core.context().append(session, MessageRole::User, goal)?;

        let plan = match self.plan(goal, Some(session)) {
            Ok(plan) => plan,
            Err(err) => {
                let summary = format!("I could not plan that goal: {err}");
                let _ = core
                    .context()
                    .append(session, MessageRole::Assistant, summary.clone());
                core.publish_event(
                    wor_event::EventKind::AgentRunFailed,
                    json!({
                        "goal": goal,
                        "session": session,
                        "error": err.to_string(),
                    }),
                );
                return Err(err);
            }
        };

        if plan.steps.is_empty() {
            let reason = if plan.unresolved.is_empty() {
                "the plan has no executable steps".to_string()
            } else {
                format!(
                    "no executable steps; unresolved: {}",
                    plan.unresolved.join("; ")
                )
            };
            core.publish_event(
                wor_event::EventKind::AgentPlanCreated,
                json!({
                    "goal": goal,
                    "session": session,
                    "planner": plan.planner,
                    "steps": plan.steps,
                    "unresolved": plan.unresolved,
                }),
            );
            let summary = format!("I could not execute that goal: {reason}");
            let _ = core
                .context()
                .append(session, MessageRole::Assistant, summary);
            core.publish_event(
                wor_event::EventKind::AgentRunFailed,
                json!({
                    "goal": goal,
                    "session": session,
                    "error": reason,
                    "unresolved": plan.unresolved,
                }),
            );
            return Err(AgentError::Planning(reason));
        }

        core.publish_event(
            wor_event::EventKind::AgentPlanCreated,
            json!({
                "goal": goal,
                "session": session,
                "planner": plan.planner,
                "fallback_reason": plan.fallback_reason,
                "steps": plan.steps,
                "unresolved": plan.unresolved,
            }),
        );

        self.execute_plan(plan, session)
    }

    fn execute_plan(&self, plan: Plan, session: &str) -> Result<RunReport, AgentError> {
        let core = self.core()?;
        let goal = plan.goal.clone();
        let mut results = Vec::with_capacity(plan.steps.len());
        for step in &plan.steps {
            if let Err(reason) = core.check_permission_preset(session, &step.capability) {
                results.push(StepResult {
                    step: step.clone(),
                    task_id: None,
                    status: None,
                    output: None,
                    error: Some(format!("permission denied: {reason}")),
                    ok: false,
                });
                continue;
            }
            // Tool-level approval gate: in `ask` mode mutating agent steps
            // become pending requests instead of executing immediately.
            if core.approval_mode(session) == "ask"
                && wor_core::approvals::requires_approval(&step.capability)
            {
                let request = core.request_approval(
                    session,
                    &step.capability,
                    step.input.clone(),
                    Some("agent".to_string()),
                );
                results.push(StepResult {
                    step: step.clone(),
                    task_id: None,
                    status: None,
                    output: None,
                    error: Some(format!(
                        "approval required: request {} (use 'approvals allow {}' or 'approvals deny {}')",
                        request.id, request.id, request.id
                    )),
                    ok: false,
                });
                continue;
            }
            let capability = match Capability::new(&step.capability) {
                Ok(capability) => capability,
                Err(err) => {
                    results.push(StepResult {
                        step: step.clone(),
                        task_id: None,
                        status: None,
                        output: None,
                        error: Some(format!("invalid capability: {err}")),
                        ok: false,
                    });
                    continue;
                }
            };
            let request = TaskRequest::new(capability, step.input.clone());
            match core.execute_task(request, Some("agent".to_string())) {
                Ok(task) => {
                    let ok = task.status == TaskStatus::Succeeded;
                    let error = task
                        .error
                        .as_ref()
                        .map(|err| format!("{}: {}", err.code, err.message));
                    results.push(StepResult {
                        step: step.clone(),
                        task_id: Some(task.id),
                        status: Some(task.status),
                        output: task.output,
                        error,
                        ok,
                    });
                }
                Err(err) => {
                    results.push(StepResult {
                        step: step.clone(),
                        task_id: None,
                        status: None,
                        output: None,
                        error: Some(err.to_string()),
                        ok: false,
                    });
                }
            }
        }

        let all_steps_ok = results.iter().all(|result| result.ok);
        let ok = all_steps_ok && plan.unresolved.is_empty();
        let mut lines = vec![format!(
            "Plan ({} planner, {} step{}):",
            plan.planner,
            plan.steps.len(),
            if plan.steps.len() == 1 { "" } else { "s" }
        )];
        for (index, result) in results.iter().enumerate() {
            let outcome = if result.ok {
                format!("succeeded: {}", render_step_output(result.output.as_ref()))
            } else {
                format!(
                    "failed: {}",
                    result
                        .error
                        .clone()
                        .unwrap_or_else(|| "unknown error".to_string())
                )
            };
            lines.push(format!(
                "{}. {} — {}",
                index + 1,
                result.step.capability,
                outcome
            ));
        }
        if !plan.unresolved.is_empty() {
            lines.push(format!("Unresolved: {}", plan.unresolved.join("; ")));
        }
        let summary = lines.join("\n");

        let _ = core.context().append_with_metadata(
            session,
            MessageRole::Assistant,
            summary.clone(),
            Some(json!({
                "agent": true,
                "ok": ok,
                "planner": plan.planner,
                "fallback_reason": plan.fallback_reason,
                "steps": results,
            })),
        );

        if ok {
            core.publish_event(
                wor_event::EventKind::AgentRunCompleted,
                json!({
                    "goal": goal.as_str(),
                    "session": session,
                    "planner": plan.planner,
                    "steps": results.len(),
                }),
            );
        } else {
            let failed_steps = results.iter().filter(|r| !r.ok).count();
            let error = if failed_steps > 0 {
                format!("{failed_steps} of {} step(s) failed", results.len())
            } else {
                "some parts of the goal were unresolved".to_string()
            };
            core.publish_event(
                wor_event::EventKind::AgentRunFailed,
                json!({
                    "goal": goal.as_str(),
                    "session": session,
                    "planner": plan.planner,
                    "error": error,
                    "failed_steps": failed_steps,
                    "unresolved": plan.unresolved,
                }),
            );
        }

        Ok(RunReport {
            goal,
            session: session.to_string(),
            plan,
            steps: results,
            summary,
            ok,
        })
    }
}
