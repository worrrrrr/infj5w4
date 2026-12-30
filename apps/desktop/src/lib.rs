//! Native desktop interface for WOR (eframe/egui).
//!
//! Like every other frontend this is presentation only: it reads snapshots
//! from the core and forwards user actions to the shared command language and
//! the agent runtime. The [`DesktopApp`] state machine is kept independent
//! from window creation so a headless summary ([`headless_report`]) can verify
//! the startup path on machines without a display.

pub mod workspace;
pub use workspace::{run_workspace, serve_workspace, workspace_report};

use std::time::{Duration, Instant};
use wor_agent::{AgentRuntime, RunReport};
use wor_command::CommandContext;
use wor_core::{Core, VERSION};
use wor_event::Event;
use wor_model::{
    BackendInfo, Capability, CapabilityInfo, CommandResponse, Principal, Task, TaskRequest,
    TaskStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Reading,
    Backends,
    Capabilities,
    Tasks,
    Events,
    Command,
    Agent,
}

impl Tab {
    pub const ALL: [Tab; 8] = [
        Tab::Overview,
        Tab::Reading,
        Tab::Backends,
        Tab::Capabilities,
        Tab::Tasks,
        Tab::Events,
        Tab::Command,
        Tab::Agent,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Reading => "Reading",
            Tab::Backends => "Backends",
            Tab::Capabilities => "Capabilities",
            Tab::Tasks => "Tasks",
            Tab::Events => "Events",
            Tab::Command => "Command",
            Tab::Agent => "Agent",
        }
    }
}

/// Snapshot of core state rendered by the UI. Refreshed on a timer and after
/// every mutating action.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub status: serde_json::Value,
    pub backends: Vec<BackendInfo>,
    pub capabilities: Vec<CapabilityInfo>,
    pub tasks: Vec<Task>,
    pub events: Vec<Event>,
    pub warnings: Vec<String>,
}

/// Application state shared by the egui view and headless checks.
pub struct DesktopApp {
    core: std::sync::Arc<Core>,
    agent: std::sync::Arc<AgentRuntime>,
    pub tab: Tab,
    pub snapshot: Snapshot,
    last_refresh: Option<Instant>,
    pub command_input: String,
    pub command_result: Option<CommandResponse>,
    pub agent_input: String,
    pub agent_session: String,
    pub agent_report: Option<Result<RunReport, String>>,
    pub last_error: Option<String>,
    pub reading_date: String,
    pub reading_time: String,
    pub reading_city: String,
    pub reading_gender: String,
    pub reading_result: Option<serde_json::Value>,
    pub reading_error: Option<String>,
    refresh_interval: Duration,
}

impl DesktopApp {
    pub fn new(core: std::sync::Arc<Core>, agent: std::sync::Arc<AgentRuntime>) -> Self {
        let mut app = Self {
            core,
            agent,
            tab: Tab::Overview,
            snapshot: Snapshot::default(),
            last_refresh: None,
            command_input: String::new(),
            command_result: None,
            agent_input: String::new(),
            agent_session: "desktop".to_string(),
            agent_report: None,
            last_error: None,
            reading_date: "1992-08-08".to_string(),
            reading_time: "16:49".to_string(),
            reading_city: "ยะลา".to_string(),
            reading_gender: "male".to_string(),
            reading_result: None,
            reading_error: None,
            refresh_interval: Duration::from_millis(1000),
        };
        app.refresh();
        app
    }

    pub fn core(&self) -> &Core {
        self.core.as_ref()
    }

    /// Pull fresh state from the core. Individual failures degrade to an
    /// error message rather than crashing the UI.
    pub fn refresh(&mut self) {
        let principal = Principal::local_admin();
        self.snapshot.status = self.core.status_value(&principal);
        self.snapshot.backends = self.core.backends();
        self.snapshot.capabilities = self.core.capabilities();
        self.snapshot.tasks = self.core.list_tasks(50).unwrap_or_default();
        self.snapshot.events = self.core.events(50).unwrap_or_default();
        self.snapshot.warnings = self.core.startup_warnings();
        self.last_refresh = Some(Instant::now());
    }

    /// Refresh when the polling interval has elapsed.
    pub fn maybe_refresh(&mut self) {
        let due = self
            .last_refresh
            .map(|t| t.elapsed() >= self.refresh_interval)
            .unwrap_or(true);
        if due {
            self.refresh();
        }
    }

    /// Execute a command line through the shared command language.
    pub fn run_command(&mut self, line: &str) -> &CommandResponse {
        let response = self.core.execute_line(&CommandContext::local(), line);
        self.command_result = Some(response);
        self.refresh();
        self.command_result.as_ref().expect("just set")
    }

    /// Run a goal through the agent runtime in the configured session.
    pub fn run_agent(&mut self, goal: &str) {
        let session = self.agent_session.trim();
        let session = if session.is_empty() {
            "desktop"
        } else {
            session
        };
        let result = self.agent.run(goal, session).map_err(|err| err.to_string());
        self.agent_report = Some(result);
        self.refresh();
    }

    /// Run the combined detailed reading (BaZi, Vedic, Western, Human Design).
    pub fn run_reading(&mut self) {
        self.reading_result = None;
        self.reading_error = None;
        let date = self.reading_date.trim();
        let city = self.reading_city.trim();
        if date.is_empty() {
            self.reading_error = Some("กรุณากรอกวันเกิด (YYYY-MM-DD)".to_string());
            return;
        }
        if city.is_empty() {
            self.reading_error = Some("กรุณากรอกเมือง/จังหวัดที่เกิด".to_string());
            return;
        }
        let time = if self.reading_time.trim().is_empty() {
            "12:00"
        } else {
            self.reading_time.trim()
        };
        let mut input = serde_json::json!({
            "date": date,
            "time": time,
            "city": city,
        });
        if !self.reading_gender.trim().is_empty() {
            input["gender"] = serde_json::Value::String(self.reading_gender.trim().to_string());
        }
        let capability = match Capability::new("astro.reading") {
            Ok(capability) => capability,
            Err(err) => {
                self.reading_error = Some(err.to_string());
                return;
            }
        };
        let request = TaskRequest::new(capability, input);
        match self.core.execute_task(request, Some("desktop".to_string())) {
            Ok(task) if task.status == TaskStatus::Succeeded => {
                self.reading_result = task.output;
            }
            Ok(task) => {
                self.reading_error = Some(
                    task.error
                        .map(|err| format!("{}: {}", err.code, err.message))
                        .unwrap_or_else(|| format!("reading failed: {}", task.status)),
                );
            }
            Err(err) => self.reading_error = Some(err.to_string()),
        }
        self.refresh();
    }

    /// One-line summary used by `--check` and smoke tests.
    pub fn summary(&self) -> String {
        format!(
            "WOR {} desktop ready: {} backend(s), {} capability(ies), {} task(s), {} event(s), {} session(s){}",
            self.snapshot
                .status
                .get("version")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(VERSION),
            self.snapshot.backends.len(),
            self.snapshot.capabilities.len(),
            self.snapshot.tasks.len(),
            self.snapshot.events.len(),
            self.core.context().sessions().len(),
            if self.snapshot.warnings.is_empty() {
                String::new()
            } else {
                format!(", {} startup warning(s)", self.snapshot.warnings.len())
            }
        )
    }
}

/// Run a headless startup check: build the UI state, exercise the command and
/// agent paths through it, and return a human-readable summary. No window or
/// display server is required.
pub fn headless_report(
    core: &std::sync::Arc<Core>,
    agent: &std::sync::Arc<AgentRuntime>,
) -> Result<String, String> {
    let mut app = DesktopApp::new(std::sync::Arc::clone(core), std::sync::Arc::clone(agent));

    // Every tab must be selectable.
    for tab in Tab::ALL {
        app.tab = tab;
    }
    app.tab = Tab::Overview;

    // The command path must work.
    let version = app.run_command("version");
    if !version.ok {
        return Err(format!("desktop command check failed: {}", version.output));
    }

    // The agent path must work end to end (rule planner, no AI needed).
    app.run_agent("calculate 6 * 7");
    match &app.agent_report {
        Some(Ok(report)) if report.ok => {}
        Some(Ok(report)) => return Err(format!("agent check failed: {}", report.summary)),
        Some(Err(err)) => return Err(format!("agent check failed: {err}")),
        None => return Err("agent check produced no report".to_string()),
    }

    if app.snapshot.backends.is_empty() {
        return Err("no backends registered".to_string());
    }
    if app.snapshot.capabilities.is_empty() {
        return Err("no capabilities available".to_string());
    }
    Ok(app.summary())
}

// ---------------------------------------------------------------------------
// egui view
// ---------------------------------------------------------------------------

fn health_label(state: wor_model::HealthState) -> &'static str {
    match state {
        wor_model::HealthState::Healthy => "healthy",
        wor_model::HealthState::Degraded => "degraded",
        wor_model::HealthState::Unhealthy => "unhealthy",
        wor_model::HealthState::Unknown => "unknown",
    }
}

fn draw_overview(ui: &mut eframe::egui::Ui, app: &DesktopApp) {
    use eframe::egui::{Grid, RichText};
    let status = &app.snapshot.status;
    ui.heading("WOR");
    ui.label(
        RichText::new("Modular orchestration core - autonomous by default, optional AI planner")
            .weak(),
    );
    ui.add_space(8.0);
    Grid::new("overview_grid")
        .num_columns(2)
        .spacing([24.0, 6.0])
        .show(ui, |ui| {
            let get = |key: &str| {
                status
                    .get(key)
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_else(|| "-".to_string())
            };
            let nested = |path: &[&str]| {
                let mut current = status;
                for key in path {
                    match current.get(*key) {
                        Some(value) => current = value,
                        None => return "-".to_string(),
                    }
                }
                match current {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                }
            };
            ui.label("State");
            ui.label(get("state"));
            ui.label("Mode");
            ui.label(get("mode"));
            ui.label("Version");
            ui.label(get("version"));
            ui.label("Data directory");
            ui.label(get("data_dir"));
            ui.label("Config file");
            ui.label(get("config_path"));
            ui.label("Backends");
            ui.label(format!(
                "{} total / {} healthy / {} degraded / {} unhealthy",
                nested(&["backends", "total"]),
                nested(&["backends", "healthy"]),
                nested(&["backends", "degraded"]),
                nested(&["backends", "unhealthy"]),
            ));
            ui.label("Capabilities");
            ui.label(nested(&["capabilities"]));
            ui.label("Tasks");
            ui.label(nested(&["tasks", "total"]));
            ui.label("Memory sessions");
            ui.label(nested(&["memory", "sessions"]));
            ui.label("AI planner");
            ui.label(get("ai"));
        });
    if !app.snapshot.warnings.is_empty() {
        ui.add_space(8.0);
        ui.colored_label(
            eframe::egui::Color32::YELLOW,
            format!("Startup warnings: {}", app.snapshot.warnings.join("; ")),
        );
    }
    ui.add_space(8.0);
    ui.label("Use the tabs above to inspect backends, capabilities, tasks and events, or to run commands and agent goals.");
}

fn draw_backends(ui: &mut eframe::egui::Ui, app: &DesktopApp) {
    use eframe::egui::{Grid, RichText};
    ui.heading("Backends");
    if app.snapshot.backends.is_empty() {
        ui.label("No backends registered.");
        return;
    }
    Grid::new("backends_grid")
        .striped(true)
        .num_columns(6)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for header in [
                "ID",
                "Kind",
                "State",
                "Tasks (ok/total)",
                "Capabilities",
                "Message",
            ] {
                ui.label(RichText::new(header).strong());
            }
            ui.end_row();
            for backend in &app.snapshot.backends {
                ui.label(&backend.descriptor.id);
                ui.label(backend.descriptor.kind.to_string());
                let color = match backend.state {
                    wor_model::HealthState::Healthy => eframe::egui::Color32::LIGHT_GREEN,
                    wor_model::HealthState::Degraded | wor_model::HealthState::Unknown => {
                        eframe::egui::Color32::YELLOW
                    }
                    wor_model::HealthState::Unhealthy => eframe::egui::Color32::LIGHT_RED,
                };
                ui.colored_label(color, health_label(backend.state));
                ui.label(format!(
                    "{}/{}",
                    backend.stats.tasks_succeeded, backend.stats.tasks_total
                ));
                ui.label(
                    backend
                        .descriptor
                        .capabilities
                        .iter()
                        .map(|c| c.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
                ui.label(match &backend.last_error {
                    Some(err) => format!("{}: {}", err.code, err.message),
                    None => backend.status_message.clone(),
                });
                ui.end_row();
            }
        });
}

fn draw_capabilities(ui: &mut eframe::egui::Ui, app: &DesktopApp) {
    use eframe::egui::{Grid, RichText};
    ui.heading("Capabilities");
    if app.snapshot.capabilities.is_empty() {
        ui.label("No capabilities available.");
        return;
    }
    Grid::new("caps_grid")
        .striped(true)
        .num_columns(3)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for header in ["Capability", "Backends", "Preferred"] {
                ui.label(RichText::new(header).strong());
            }
            ui.end_row();
            for info in &app.snapshot.capabilities {
                ui.label(info.capability.as_str());
                ui.label(info.backends.join(", "));
                ui.label(info.preferred.as_deref().unwrap_or("-"));
                ui.end_row();
            }
        });
}

fn draw_tasks(ui: &mut eframe::egui::Ui, app: &DesktopApp) {
    use eframe::egui::{Grid, RichText};
    ui.heading("Tasks");
    ui.label(
        "Recent tasks (newest first). Use the Command tab to submit, wait for or cancel tasks.",
    );
    if app.snapshot.tasks.is_empty() {
        ui.label("No tasks yet.");
        return;
    }
    Grid::new("tasks_grid")
        .striped(true)
        .num_columns(6)
        .spacing([14.0, 4.0])
        .show(ui, |ui| {
            for header in [
                "ID",
                "Status",
                "Capability",
                "Backend",
                "Requested by",
                "Error",
            ] {
                ui.label(RichText::new(header).strong());
            }
            ui.end_row();
            for task in &app.snapshot.tasks {
                ui.label(&task.id);
                ui.label(task.status.to_string());
                ui.label(task.capability.as_str());
                ui.label(task.backend_id.as_deref().unwrap_or("-"));
                ui.label(task.requested_by.as_deref().unwrap_or("-"));
                ui.label(
                    task.error
                        .as_ref()
                        .map(|e| format!("{}: {}", e.code, e.message))
                        .unwrap_or_default(),
                );
                ui.end_row();
            }
        });
}

fn draw_events(ui: &mut eframe::egui::Ui, app: &DesktopApp) {
    use eframe::egui::RichText;
    ui.heading("Events");
    if app.snapshot.events.is_empty() {
        ui.label("No events recorded yet.");
        return;
    }
    for event in &app.snapshot.events {
        ui.horizontal_wrapped(|ui| {
            ui.monospace(RichText::new(event.kind.as_str()).strong());
            ui.label(format!("[{}]", event.source));
            ui.label(event.data.to_string());
        });
    }
}

fn draw_reading(ui: &mut eframe::egui::Ui, app: &mut DesktopApp) {
    use eframe::egui::RichText;
    ui.heading("Reading / ดูดวง");
    ui.label("BaZi · Vedic · Western · Human Design — กรอกวันเกิด เวลา และเมือง (77 จังหวัดไทย + เมืองใหญ่ทั่วโลก)");
    ui.horizontal(|ui| {
        ui.label("วันเกิด:");
        ui.add(
            eframe::egui::TextEdit::singleline(&mut app.reading_date)
                .hint_text("1992-08-08")
                .desired_width(110.0),
        );
        ui.label("เวลา:");
        ui.add(
            eframe::egui::TextEdit::singleline(&mut app.reading_time)
                .hint_text("16:49")
                .desired_width(60.0),
        );
        ui.label("เมือง:");
        ui.add(
            eframe::egui::TextEdit::singleline(&mut app.reading_city)
                .hint_text("ยะลา / Bangkok / Tokyo / London")
                .desired_width(200.0),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Gender:");
        ui.add(eframe::egui::TextEdit::singleline(&mut app.reading_gender).desired_width(90.0));
        if ui.button("ทำนายดวง").clicked() {
            app.run_reading();
        }
    });
    ui.separator();
    if let Some(err) = &app.reading_error {
        ui.colored_label(eframe::egui::Color32::LIGHT_RED, err);
    }
    if let Some(result) = &app.reading_result {
        eframe::egui::ScrollArea::vertical()
            .max_height(520.0)
            .show(ui, |ui| {
                if let Some(overview) = result["overview"].as_str() {
                    ui.label(RichText::new("ภาพรวมดวงชะตา").strong());
                    ui.add(
                        eframe::egui::Label::new(RichText::new(overview).monospace())
                            .selectable(true),
                    );
                    ui.separator();
                }
                if let Some(sections) = result["sections"].as_array() {
                    for section in sections {
                        ui.label(
                            RichText::new(section["title"].as_str().unwrap_or(""))
                                .heading()
                                .strong(),
                        );
                        ui.add(
                            eframe::egui::Label::new(
                                RichText::new(section["summary"].as_str().unwrap_or("")).strong(),
                            )
                            .selectable(true),
                        );
                        if let Some(details) = section["details"].as_array() {
                            for detail in details {
                                if let Some(line) = detail.as_str() {
                                    ui.add(
                                        eframe::egui::Label::new(RichText::new(format!(
                                            "• {line}"
                                        )))
                                        .selectable(true),
                                    );
                                }
                            }
                        }
                        ui.separator();
                    }
                }
            });
    }
}

fn draw_command(ui: &mut eframe::egui::Ui, app: &mut DesktopApp) {
    use eframe::egui::RichText;
    ui.heading("Command");
    ui.label("Run any WOR command (try: help, status, backends, capabilities, run math.evaluate expression=6*7).");
    ui.horizontal(|ui| {
        let response = ui.add(
            eframe::egui::TextEdit::singleline(&mut app.command_input)
                .hint_text("command...")
                .desired_width(520.0),
        );
        let submitted =
            response.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
        let clicked = ui.button("Run").clicked();
        if clicked || submitted {
            let line = app.command_input.trim().to_string();
            if !line.is_empty() {
                app.run_command(&line);
                app.command_input.clear();
            }
        }
    });
    ui.separator();
    if let Some(result) = &app.command_result {
        ui.label(if result.ok {
            RichText::new("ok").color(eframe::egui::Color32::LIGHT_GREEN)
        } else {
            RichText::new("failed").color(eframe::egui::Color32::LIGHT_RED)
        });
        eframe::egui::ScrollArea::vertical()
            .max_height(420.0)
            .show(ui, |ui| {
                ui.add(
                    eframe::egui::Label::new(RichText::new(&result.output).monospace())
                        .selectable(true),
                );
                if !result.data.is_null() {
                    ui.separator();
                    ui.label(RichText::new("data").strong());
                    ui.add(
                        eframe::egui::Label::new(
                            RichText::new(
                                serde_json::to_string_pretty(&result.data)
                                    .unwrap_or_else(|_| result.data.to_string()),
                            )
                            .monospace(),
                        )
                        .selectable(true),
                    );
                }
            });
    }
}

fn draw_agent(ui: &mut eframe::egui::Ui, app: &mut DesktopApp) {
    use eframe::egui::RichText;
    ui.heading("Agent");
    ui.label("Describe a goal. The rule planner runs fully offline; configure an external AI planner with `config set ai.command <program>` and `config set ai.enabled true`.");
    ui.horizontal(|ui| {
        ui.label("Session:");
        ui.add(eframe::egui::TextEdit::singleline(&mut app.agent_session).desired_width(140.0));
    });
    ui.horizontal(|ui| {
        let response = ui.add(
            eframe::egui::TextEdit::singleline(&mut app.agent_input)
                .hint_text("e.g. what is the sun sign on 2024-04-08?")
                .desired_width(520.0),
        );
        let submitted =
            response.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
        let clicked = ui.button("Run goal").clicked();
        if clicked || submitted {
            let goal = app.agent_input.trim().to_string();
            if !goal.is_empty() {
                app.run_agent(&goal);
                app.agent_input.clear();
            }
        }
    });
    ui.separator();
    match &app.agent_report {
        None => {
            ui.label("No goal has been run in this window yet.");
        }
        Some(Err(err)) => {
            ui.colored_label(eframe::egui::Color32::LIGHT_RED, err);
        }
        Some(Ok(report)) => {
            ui.label(if report.ok {
                RichText::new(format!("Goal succeeded ({} planner)", report.plan.planner))
                    .color(eframe::egui::Color32::LIGHT_GREEN)
            } else {
                RichText::new(format!("Goal incomplete ({} planner)", report.plan.planner))
                    .color(eframe::egui::Color32::YELLOW)
            });
            ui.add(
                eframe::egui::Label::new(RichText::new(&report.summary).monospace())
                    .selectable(true),
            );
        }
    }
}

impl eframe::App for DesktopApp {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
        self.maybe_refresh();
        // Keep polling for fresh state while idle.
        ui.ctx().request_repaint_after(Duration::from_millis(250));

        eframe::egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("WOR");
                ui.label(format!("v{VERSION}"));
                ui.separator();
                for tab in Tab::ALL {
                    if ui.selectable_label(self.tab == tab, tab.title()).clicked() {
                        self.tab = tab;
                    }
                }
                ui.with_layout(
                    eframe::egui::Layout::right_to_left(eframe::egui::Align::Center),
                    |ui| {
                        if ui.button("Refresh").clicked() {
                            self.refresh();
                        }
                    },
                );
            });
            ui.add_space(4.0);
        });

        eframe::egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Overview => draw_overview(ui, self),
            Tab::Reading => draw_reading(ui, self),
            Tab::Backends => draw_backends(ui, self),
            Tab::Capabilities => draw_capabilities(ui, self),
            Tab::Tasks => draw_tasks(ui, self),
            Tab::Events => draw_events(ui, self),
            Tab::Command => draw_command(ui, self),
            Tab::Agent => draw_agent(ui, self),
        });
    }
}

/// Launch the native desktop window. Blocks until the window is closed.
pub fn run(core: std::sync::Arc<Core>, agent: std::sync::Arc<AgentRuntime>) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([760.0, 480.0])
            .with_title("WOR"),
        ..Default::default()
    };
    eframe::run_native(
        "WOR",
        options,
        Box::new(move |_cc| Ok(Box::new(DesktopApp::new(core, agent)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_for_tests() -> (DesktopApp, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut config = wor_config::Config::default();
        config.data_dir = dir.path().join("data");
        config.path = Some(config.data_dir.join("config.json"));
        let core = std::sync::Arc::new(Core::bootstrap(config).unwrap());
        core.initialize().unwrap();
        let agent = wor_agent::attach(&core);
        (DesktopApp::new(std::sync::Arc::clone(&core), agent), dir)
    }

    #[test]
    fn reading_tab_runs_detailed_reading_through_the_core() {
        let (mut app, _dir) = app_for_tests();
        app.run_reading();
        assert!(app.reading_error.is_none(), "{:?}", app.reading_error);
        let result = app.reading_result.as_ref().expect("reading result");
        assert_eq!(result["system"], "reading");
        assert_eq!(result["sections"].as_array().unwrap().len(), 4);
        assert_eq!(result["charts"]["bazi"]["system"], "bazi");
    }

    #[test]
    fn tabs_have_unique_titles() {
        let mut titles: Vec<&str> = Tab::ALL.iter().map(|t| t.title()).collect();
        titles.sort_unstable();
        titles.dedup();
        assert_eq!(titles.len(), Tab::ALL.len());
    }

    #[test]
    fn snapshot_and_actions_go_through_the_core() {
        let (mut app, _dir) = app_for_tests();
        assert_eq!(app.snapshot.backends.len(), 4);
        assert!(app.snapshot.capabilities.len() >= 6);
        assert_eq!(app.snapshot.status["state"], "running");
        assert!(app.snapshot.warnings.is_empty());

        let version = app.run_command("version").clone();
        assert!(version.ok);
        assert!(version.output.starts_with("WOR "));

        let math = app.run_command("run math.evaluate expression=6*7").clone();
        assert!(math.ok, "{}", math.output);
        assert_eq!(math.output, "42");
        // The task created by the command shows up after the refresh.
        assert!(
            app.snapshot
                .tasks
                .iter()
                .any(|t| t.capability.as_str() == "math.evaluate")
        );
        assert!(
            app.snapshot
                .events
                .iter()
                .any(|e| e.kind.as_str() == "task_succeeded")
        );

        app.agent_session = "desktop-test".into();
        app.run_agent("calculate 6 * 7");
        let report = app.agent_report.as_ref().unwrap().as_ref().unwrap();
        assert!(report.ok, "{}", report.summary);
        assert_eq!(report.session, "desktop-test");
        assert!(app.core().context().session("desktop-test").is_some());

        // Partially resolvable goals execute what they can and report the rest.
        app.run_agent("calculate 6 * 7 and tell me a joke");
        let report = app.agent_report.as_ref().unwrap().as_ref().unwrap();
        assert!(!report.ok);
        assert!(report.summary.contains("Unresolved: tell me a joke"));
        assert_eq!(report.steps.len(), 1);
        assert!(report.steps[0].ok);

        // Completely unplannable goals surface a clear error in the UI state.
        app.run_agent("tell me a joke");
        match app.agent_report.as_ref().unwrap() {
            Err(err) => assert!(err.contains("planning failed"), "{err}"),
            Ok(report) => panic!("expected planning error, got {:?}", report.summary),
        }

        let text = app.summary();
        assert!(text.starts_with("WOR "));
        assert!(text.contains("desktop ready"));
        assert!(text.contains("backend(s)"));

        app.core().shutdown().unwrap();
    }

    #[test]
    fn headless_report_works_without_a_window() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = wor_config::Config::default();
        config.data_dir = dir.path().join("data");
        config.path = Some(config.data_dir.join("config.json"));
        let core = std::sync::Arc::new(Core::bootstrap(config).unwrap());
        core.initialize().unwrap();
        let agent = wor_agent::attach(&core);
        let report = headless_report(&core, &agent).unwrap();
        assert!(report.contains("4 backend(s)"), "{report}");
        assert!(report.contains("task(s)"), "{report}");
        core.shutdown().unwrap();
        drop(core);
    }
}
