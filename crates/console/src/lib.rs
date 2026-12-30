//! Terminal frontend for WOR.
//!
//! The console is a *frontend*: it only renders state read from the core and
//! forwards every user action to [`Core::execute_line`]. It contains no
//! business logic of its own, so the CLI, TUI and desktop all behave the same.
//!
//! Two modes are provided:
//! * [`run_tui`] – full-screen crossterm interface (needs a TTY).
//! * [`run_scripted`] – line-oriented console over any reader/writer, used
//!   when stdin/stdout are redirected (pipes, tests, automation).

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{execute, queue};
use serde_json::Value;
use std::io::{self, BufRead, IsTerminal, Write};
use std::time::Duration;
use wor_command::CommandContext;
use wor_core::Core;
use wor_model::Principal;

#[derive(Debug, thiserror::Error)]
pub enum ConsoleError {
    #[error("terminal I/O error: {0}")]
    Io(#[from] io::Error),
}

const PROMPT: &str = "wor> ";

/// Mutable state of the interactive console. Kept separate from terminal I/O
/// so rendering and key handling can be tested without a real terminal.
#[derive(Debug, Clone)]
pub struct TuiState {
    pub input: String,
    pub history: Vec<String>,
    pub history_pos: Option<usize>,
    /// Lines of scrollback (commands echoed and their outputs).
    pub output: Vec<String>,
    /// Latest status snapshot taken from the core.
    pub status: Option<Value>,
    /// Number of lines scrolled up from the bottom of the output area.
    pub scroll_back: usize,
    /// Height of the output viewport, updated on every render.
    pub viewport_lines: usize,
    pub should_quit: bool,
}

impl Default for TuiState {
    fn default() -> Self {
        Self::new()
    }
}

impl TuiState {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            history: Vec::new(),
            history_pos: None,
            output: Vec::new(),
            status: None,
            scroll_back: 0,
            viewport_lines: 10,
            should_quit: false,
        }
    }

    /// Pull a fresh status snapshot from the core.
    pub fn refresh(&mut self, core: &Core) {
        self.status = Some(core.status_value(&Principal::local_admin()));
    }

    pub fn push_line(&mut self, line: impl Into<String>) {
        self.output.push(line.into());
    }

    pub fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        for line in text.lines() {
            self.output.push(line.to_string());
        }
    }

    /// Execute one console line against the core and record it in the
    /// scrollback. Local console commands (`clear`, `exit`) are handled here;
    /// everything else goes to the shared command language.
    pub fn submit(&mut self, core: &Core, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        if self.history.last().map(String::as_str) != Some(line) {
            self.history.push(line.to_string());
        }
        self.history_pos = None;
        self.scroll_back = 0;
        match line {
            "clear" | "cls" => {
                self.output.clear();
                return;
            }
            "exit" | "quit" => {
                self.should_quit = true;
                return;
            }
            _ => {}
        }
        self.push_line(format!("{PROMPT}{line}"));
        let response = core.execute_line(&CommandContext::local(), line);
        self.push_text(&response.output);
        self.refresh(core);
    }

    /// Handle a key press. Returns true when the frame needs redrawing.
    pub fn handle_key(&mut self, key: KeyEvent, core: &Core) -> bool {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => {
                self.should_quit = true;
                true
            }
            KeyCode::Char('l') if ctrl => {
                self.output.clear();
                self.scroll_back = 0;
                true
            }
            KeyCode::Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.input.push(c);
                true
            }
            KeyCode::Backspace => {
                self.input.pop();
                true
            }
            KeyCode::Enter => {
                let line = std::mem::take(&mut self.input);
                self.submit(core, &line);
                true
            }
            KeyCode::Esc => {
                self.should_quit = true;
                true
            }
            KeyCode::Up => {
                if !self.history.is_empty() {
                    let next = match self.history_pos {
                        None => self.history.len() - 1,
                        Some(0) => 0,
                        Some(pos) => pos - 1,
                    };
                    self.history_pos = Some(next);
                    self.input = self.history[next].clone();
                }
                true
            }
            KeyCode::Down => {
                match self.history_pos {
                    Some(pos) if pos + 1 < self.history.len() => {
                        let next = pos + 1;
                        self.history_pos = Some(next);
                        self.input = self.history[next].clone();
                    }
                    Some(_) => {
                        self.history_pos = None;
                        self.input.clear();
                    }
                    None => {}
                }
                true
            }
            KeyCode::PageUp => {
                self.scroll_back =
                    (self.scroll_back + self.viewport_lines.max(1)).min(self.output.len());
                true
            }
            KeyCode::PageDown => {
                self.scroll_back = self.scroll_back.saturating_sub(self.viewport_lines.max(1));
                true
            }
            KeyCode::F(5) => {
                self.refresh(core);
                true
            }
            _ => false,
        }
    }
}

/// Truncate or pad `text` to exactly `width` characters (ASCII-safe display).
fn fit(text: &str, width: usize) -> String {
    let mut result: String = text.chars().take(width).collect();
    let len = result.chars().count();
    if len < width {
        result.push_str(&" ".repeat(width - len));
    }
    result
}

/// Wrap one logical line into chunks of at most `width` characters. Empty
/// lines produce one empty row so vertical spacing is preserved.
fn wrap_line(line: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    if line.is_empty() {
        return vec![String::new()];
    }
    let mut rows = Vec::new();
    let mut current = String::new();
    for ch in line.chars() {
        if current.chars().count() >= width {
            rows.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    if !current.is_empty() {
        rows.push(current);
    }
    rows
}

fn status_summary(status: Option<&Value>) -> String {
    let Some(status) = status else {
        return "connecting to core...".to_string();
    };
    let text = |key: &str| status.get(key).and_then(Value::as_str).unwrap_or("?");
    let num = |path: &[&str]| -> String {
        let mut current = status;
        for key in path {
            match current.get(*key) {
                Some(value) => current = value,
                None => return "?".to_string(),
            }
        }
        match current {
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            other => other.to_string(),
        }
    };
    let degraded = num(&["backends", "degraded"]);
    let unhealthy = num(&["backends", "unhealthy"]);
    let anomalies = if degraded == "0" && unhealthy == "0" {
        String::new()
    } else {
        format!(" ({degraded} degraded, {unhealthy} unhealthy)")
    };
    format!(
        "state: {} | mode: {} | backends {}/{} healthy | tasks: {} | caps: {} | sessions: {}{}",
        text("state"),
        text("mode"),
        num(&["backends", "healthy"]),
        num(&["backends", "total"]),
        num(&["tasks", "total"]),
        num(&["capabilities"]),
        num(&["memory", "sessions"]),
        anomalies,
    )
}

/// Render the whole TUI frame as a single string. Pure function: the same
/// state and dimensions always produce the same frame, which makes the layout
/// testable without a terminal.
pub fn render_tui(state: &TuiState, width: usize, height: usize) -> String {
    let width = width.max(40);
    let height = height.max(10);
    let output_rows = height.saturating_sub(5).max(1);

    let mut rows: Vec<String> = Vec::with_capacity(height);

    // Row 0: title bar.
    let left = " WOR - modular orchestration system";
    let right = "TUI ";
    let fill = width.saturating_sub(left.chars().count() + right.chars().count());
    rows.push(fit(&format!("{left}{}{right}", " ".repeat(fill)), width));

    // Row 1: live status summary from the core.
    rows.push(fit(
        &format!(" {}", status_summary(state.status.as_ref())),
        width,
    ));

    // Row 2: separator.
    rows.push("-".repeat(width));

    // Wrapped scrollback, showing the tail minus any scroll-back offset.
    let mut wrapped: Vec<String> = Vec::new();
    for line in &state.output {
        wrapped.extend(wrap_line(line, width.saturating_sub(1)));
    }
    let total = wrapped.len();
    // Scrolling is clamped to the first page so the top of the buffer stays
    // visible instead of scrolling into an empty page.
    let max_scroll = total.saturating_sub(output_rows);
    let scroll = state.scroll_back.min(max_scroll);
    let end = total - scroll;
    let start = end.saturating_sub(output_rows);
    let visible = &wrapped[start..end];
    let pad = output_rows.saturating_sub(visible.len());
    for _ in 0..pad {
        rows.push(String::new());
    }
    for line in visible {
        rows.push(format!(" {}", line));
    }

    // Input line, showing the tail when the input is wider than the screen.
    let prompt_width = PROMPT.chars().count();
    let input_width = width.saturating_sub(prompt_width + 1);
    let input_chars: Vec<char> = state.input.chars().collect();
    let shown_input: String = if input_chars.len() > input_width {
        input_chars[input_chars.len() - input_width..]
            .iter()
            .collect()
    } else {
        state.input.clone()
    };
    let input_line = format!("{PROMPT}{shown_input}");
    let mut input_row = fit(&input_line, width);
    // Keep the last column as a visual cursor marker.
    if let Some(border) = input_row.pop() {
        let _ = border;
        input_row.push('_');
    }
    rows.push(input_row);

    // Hint line.
    let hint = if scroll > 0 {
        format!(
            " Enter: run | Up/Down: history | PgUp/PgDn: scroll ({} more) | F5: refresh | Ctrl+C: quit",
            scroll
        )
    } else {
        " Enter: run | Up/Down: history | PgUp/PgDn: scroll | F5: refresh | Ctrl+C: quit"
            .to_string()
    };
    rows.push(fit(&hint, width));

    debug_assert_eq!(rows.len(), height);
    // Every row must be exactly `width` columns wide so full-screen redraws
    // never leave stale cells from a previous frame.
    rows.iter_mut().for_each(|row| *row = fit(row, width));
    rows.join("\n")
}

struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let mut stdout = io::stdout();
        let _ = execute!(stdout, LeaveAlternateScreen, Show);
    }
}

/// Run the full-screen interactive console. Requires a terminal on stdin and
/// stdout; use [`run_console`] to pick automatically.
pub fn run_tui(core: &Core) -> Result<(), ConsoleError> {
    let mut stdout = io::stdout();
    terminal::enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen, Hide)?;
    let _guard = TerminalGuard;

    let mut state = TuiState::new();
    state.refresh(core);

    loop {
        let (cols, rows) = terminal::size().unwrap_or((100, 30));
        let frame = render_tui(&state, cols as usize, rows as usize);
        queue!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
        for (index, line) in frame.split('\n').enumerate() {
            queue!(
                stdout,
                MoveTo(0, index as u16),
                crossterm::style::Print(line)
            )?;
        }
        stdout.flush()?;

        if state.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(250))? {
            match event::read()? {
                Event::Key(key)
                    if matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) =>
                {
                    state.handle_key(key, core);
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}

/// Run the line-oriented console. Each input line is executed through the
/// shared command language and its output is written to `writer`. Blank lines
/// and lines starting with `#` are ignored. Command failures are printed but
/// do not stop the script.
pub fn run_scripted<R: BufRead, W: Write>(
    core: &Core,
    mut reader: R,
    mut writer: W,
) -> Result<(), ConsoleError> {
    let ctx = CommandContext::local();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let command = line.trim();
        if command.is_empty() || command.starts_with('#') {
            continue;
        }
        if matches!(command, "exit" | "quit") {
            break;
        }
        let response = core.execute_line(&ctx, command);
        writeln!(writer, "{PROMPT}{command}")?;
        if !response.output.is_empty() {
            writeln!(writer, "{}", response.output)?;
        }
        writer.flush()?;
    }
    Ok(())
}

/// Run the console: the interactive TUI on a terminal, scripted mode when
/// stdin or stdout is redirected (pipes, files, automation).
pub fn run_console(core: &Core) -> Result<(), ConsoleError> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        run_tui(core)
    } else {
        let stdin = io::stdin();
        let stdout = io::stdout();
        run_scripted(core, stdin.lock(), stdout.lock())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample_state() -> TuiState {
        let mut state = TuiState::new();
        state.status = Some(json!({
            "state": "running",
            "mode": "autonomous",
            "backends": {"total": 3, "healthy": 3, "degraded": 0, "unhealthy": 0},
            "tasks": {"total": 7},
            "capabilities": 6,
            "memory": {"sessions": 1}
        }));
        state.output.push("wor> version".into());
        state.output.push("WOR 0.1.0".into());
        state
    }

    #[test]
    fn renders_exact_height_and_header() {
        let state = sample_state();
        let frame = render_tui(&state, 80, 24);
        let lines: Vec<&str> = frame.lines().collect();
        assert_eq!(lines.len(), 24);
        assert!(lines.iter().all(|line| line.chars().count() == 80));
        assert!(lines[0].starts_with(" WOR - modular orchestration system"));
        assert!(lines[0].trim_end().ends_with("TUI"));
        assert!(lines[1].contains("state: running"));
        assert!(lines[1].contains("mode: autonomous"));
        assert!(lines[1].contains("tasks: 7"));
        assert!(frame.contains("WOR 0.1.0"));
        assert!(lines[23].contains("Enter: run"));
        assert!(lines[22].starts_with("wor> "));
        // Without a status snapshot the header says so instead of panicking.
        let empty = render_tui(&TuiState::new(), 60, 12);
        assert!(empty.contains("connecting to core"));
    }

    #[test]
    fn wraps_long_lines_and_handles_small_dimensions() {
        let mut state = TuiState::new();
        state.output.push("x".repeat(100));
        state.input = "y".repeat(120);
        let frame = render_tui(&state, 40, 10);
        let lines: Vec<&str> = frame.lines().collect();
        assert_eq!(lines.len(), 10);
        assert!(lines.iter().all(|line| line.chars().count() == 40));
        // The tail of a long input is shown so the cursor stays visible.
        assert!(lines[8].starts_with("wor> "));
        assert!(lines[8].ends_with('_'));
        // Very small requests are clamped to the minimum layout size.
        let tiny = render_tui(&state, 5, 2);
        assert_eq!(tiny.lines().count(), 10);
        assert!(tiny.lines().all(|line| line.chars().count() == 40));
    }

    #[test]
    fn scrollback_pages_through_output() {
        let mut state = TuiState::new();
        for i in 0..30 {
            state.output.push(format!("line-{i:02}"));
        }
        state.viewport_lines = 5;
        let bottom = render_tui(&state, 60, 10);
        assert!(bottom.contains("line-29"));
        assert!(!bottom.contains("line-00"));

        state.scroll_back = 5;
        let scrolled = render_tui(&state, 60, 10);
        assert!(!scrolled.contains("line-29"));
        assert!(scrolled.contains("line-24"));
        assert!(scrolled.contains("5 more"));

        // Scrolling further than the buffer is clamped to the top.
        state.scroll_back = 10_000;
        let top = render_tui(&state, 60, 10);
        assert!(top.contains("line-00"));
    }

    #[test]
    fn handles_keys_for_editing_history_and_scrolling() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = wor_config::Config::default();
        config.data_dir = dir.path().join("data");
        config.path = Some(config.data_dir.join("config.json"));
        let core = Core::bootstrap(config).unwrap();
        core.initialize().unwrap();

        let mut state = TuiState::new();
        state.refresh(&core);
        let press = |state: &mut TuiState, code: KeyCode| {
            state.handle_key(KeyEvent::new(code, KeyModifiers::NONE), &core)
        };
        for ch in "version".chars() {
            press(&mut state, KeyCode::Char(ch));
        }
        press(&mut state, KeyCode::Backspace);
        assert_eq!(state.input, "versio");
        press(&mut state, KeyCode::Char('n'));
        assert_eq!(state.input, "version");
        press(&mut state, KeyCode::Enter);
        assert!(
            state.output.iter().any(|l| l == "WOR 0.1.0"),
            "{:?}",
            state.output
        );
        assert_eq!(state.history, vec!["version".to_string()]);
        assert_eq!(state.input, "");

        press(&mut state, KeyCode::Up);
        assert_eq!(state.input, "version");
        press(&mut state, KeyCode::Down);
        assert_eq!(state.input, "");

        state.output = (0..50).map(|i| i.to_string()).collect();
        state.viewport_lines = 5;
        press(&mut state, KeyCode::PageUp);
        assert_eq!(state.scroll_back, 5);
        press(&mut state, KeyCode::PageDown);
        assert_eq!(state.scroll_back, 0);
        press(&mut state, KeyCode::F(5));

        // Ctrl+C quits; Esc also quits.
        state.handle_key(
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
            &core,
        );
        assert!(state.output.is_empty());
        let changed = state.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &core);
        assert!(changed && state.should_quit);

        // `exit` is a local console command.
        state.should_quit = false;
        state.submit(&core, "exit");
        assert!(state.should_quit);
        core.shutdown().unwrap();
    }

    #[test]
    fn scripted_mode_executes_commands_and_ignores_noise() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = wor_config::Config::default();
        config.data_dir = dir.path().join("data");
        config.path = Some(config.data_dir.join("config.json"));
        let core = Core::bootstrap(config).unwrap();
        core.initialize().unwrap();

        let script = "# comment\n\nversion\nrun math.evaluate expression=6*7\nno-such-command\nexit\nversion\n";
        let mut output = Vec::new();
        run_scripted(&core, script.as_bytes(), &mut output).unwrap();
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("wor> version"));
        assert!(text.contains("WOR 0.1.0"));
        assert!(text.contains("wor> run math.evaluate expression=6*7"));
        assert!(text.contains("\n42\n"));
        assert!(text.contains("unknown command 'no-such-command'"));
        // Everything after `exit` is ignored.
        assert_eq!(text.matches("wor> version").count(), 1);

        // Empty input is fine.
        let mut empty = Vec::new();
        run_scripted(&core, "".as_bytes(), &mut empty).unwrap();
        assert!(empty.is_empty());
        core.shutdown().unwrap();
    }
}
