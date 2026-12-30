//! Deterministic rule planner and optional external (AI) planner protocol.
//!
//! The rule planner works entirely offline: it splits a goal into clauses,
//! recognises explicit capability calls, arithmetic, astrology and shell
//! intents, and reports anything it cannot map as *unresolved*.
//!
//! The external planner is any executable that reads a prompt on stdin and
//! prints a JSON plan (`{"steps":[{"capability","input","description"}]}`) on
//! stdout. It is optional; failures fall back to the rule planner when
//! `ai.fallback_to_rules` is enabled.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wor_command::{parse_input, tokenize_line};
use wor_config::AiConfig;
use wor_context::Message;
use wor_model::Capability;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlanStep {
    pub capability: String,
    #[serde(default)]
    pub input: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub goal: String,
    pub steps: Vec<PlanStep>,
    #[serde(default)]
    pub unresolved: Vec<String>,
    /// `rules` or `external`.
    pub planner: String,
    /// Set when an external planner failed and the rule planner was used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

const MATH_IDENTIFIERS: &[&str] = &[
    "pi", "e", "tau", "phi", "sqrt", "abs", "sin", "cos", "tan", "asin", "acos", "atan", "atan2",
    "ln", "log", "log10", "log2", "exp", "floor", "ceil", "round", "min", "max", "pow", "hypot",
    "sign",
];

const FILLERS: &[&str] = &[
    "please ",
    "can you ",
    "could you ",
    "would you ",
    "i want to ",
    "i need to ",
    "i'd like to ",
    "let's ",
    "lets ",
    "then ",
    "also ",
    "and ",
    "pls ",
];

const SHELL_PREFIXES: &[&str] = &[
    "shell:",
    "shell ",
    "exec ",
    "execute ",
    "command ",
    "terminal ",
    "run ",
    "$ ",
];

const MATH_PREFIXES: &[&str] = &[
    "math:",
    "calc:",
    "calculate ",
    "compute ",
    "evaluate ",
    "solve ",
    "what is ",
    "what's ",
    "whats ",
];

fn strip_prefix_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() || !text.is_char_boundary(prefix.len()) {
        return None;
    }
    let head = &text[..prefix.len()];
    if head.eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    (year as i32, month as u32, day as u32)
}

/// Current UTC date as `YYYY-MM-DD`.
pub fn today_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Split a goal into candidate clauses on newlines, `;` and the word `and`.
fn split_clauses(goal: &str) -> Vec<String> {
    let mut clauses = Vec::new();
    for line in goal.lines() {
        for segment in line.split(';') {
            let segment = segment.trim();
            if segment.is_empty() {
                continue;
            }
            if has_shell_prefix(segment) || starts_with_explicit_capability(segment) {
                clauses.push(segment.to_string());
                continue;
            }
            let lower = segment.to_ascii_lowercase();
            let mut start = 0usize;
            let mut search_from = 0usize;
            while let Some(found) = lower[search_from..].find(" and ") {
                let index = search_from + found;
                clauses.push(segment[start..index].trim().to_string());
                start = index + " and ".len();
                search_from = start;
            }
            clauses.push(segment[start..].trim().to_string());
        }
    }
    clauses
}

fn strip_fillers(mut clause: &str) -> &str {
    for _ in 0..6 {
        let mut stripped = false;
        for filler in FILLERS {
            if let Some(rest) = strip_prefix_ci(clause, filler) {
                clause = rest.trim_start();
                stripped = true;
                break;
            }
        }
        if !stripped {
            break;
        }
    }
    clause.trim_end_matches(['?', '!']).trim()
}

/// Find a `YYYY-MM-DD[THH:MM[:SS][Z|±HH:MM]]` token in free text.
pub fn extract_date(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 10 <= bytes.len() {
        let candidate = &bytes[i..i + 10];
        let looks_like_date = candidate[..4].iter().all(u8::is_ascii_digit)
            && candidate[4] == b'-'
            && candidate[5..7].iter().all(u8::is_ascii_digit)
            && candidate[7] == b'-'
            && candidate[8..10].iter().all(u8::is_ascii_digit)
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric());
        if looks_like_date {
            let mut end = i + 10;
            while end < bytes.len() {
                let b = bytes[end];
                let allowed = b.is_ascii_alphanumeric() || matches!(b, b':' | b'+' | b'-' | b'.');
                if !allowed {
                    break;
                }
                end += 1;
            }
            return Some(text[i..end].to_string());
        }
        i += 1;
    }
    None
}

fn is_math_identifier(ident: &str) -> bool {
    MATH_IDENTIFIERS.contains(&ident)
}

/// True when `expr` is plausibly a calculator expression: only numbers,
/// known math functions/constants and operators.
fn looks_like_math(expr: &str) -> bool {
    let expr = expr.trim().trim_end_matches(['?', '!']).trim();
    if expr.is_empty() {
        return false;
    }
    let lower = expr.to_ascii_lowercase();
    let mut has_value = false;
    let mut chars = lower.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() {
            has_value = true;
        } else if c.is_ascii_alphabetic() || c == '_' {
            let mut ident = String::new();
            ident.push(c);
            while let Some(&next) = chars.peek() {
                if next.is_ascii_alphanumeric() || next == '_' {
                    ident.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if !is_math_identifier(&ident) {
                return false;
            }
            has_value = true;
        } else if matches!(
            c,
            ' ' | '\t' | '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')' | '.' | ','
        ) {
            // allowed punctuation
        } else {
            return false;
        }
    }
    has_value
}

fn has_bare_math_operator(expr: &str) -> bool {
    let expr = expr.trim_end_matches(['?', '!']).trim();
    if extract_date(expr).is_some_and(|date| date.len() == expr.len()) {
        return false;
    }
    expr.chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '^' | '(' | ')'))
}

fn math_expression(clause: &str) -> Option<String> {
    let trimmed = clause.trim();
    for prefix in MATH_PREFIXES {
        if let Some(rest) = strip_prefix_ci(trimmed, prefix) {
            let mut candidate = rest.trim();
            if let Some(value_of) = strip_prefix_ci(candidate, "the value of ") {
                candidate = value_of.trim();
            }
            if looks_like_math(candidate) {
                return Some(candidate.trim_end_matches(['?', '!']).trim().to_string());
            }
            return None;
        }
    }
    if looks_like_math(trimmed) && has_bare_math_operator(trimmed) {
        let first = trimmed.chars().next()?;
        if first.is_ascii_digit()
            || matches!(first, '.' | '(' | '-' | '+')
            || first.is_ascii_alphabetic()
        {
            return Some(trimmed.trim_end_matches(['?', '!']).trim().to_string());
        }
    }
    None
}

fn contains_word(haystack_lower: &str, word: &str) -> bool {
    let bytes = haystack_lower.as_bytes();
    let needle = word.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let mut i = 0;
    while i + needle.len() <= bytes.len() {
        if &bytes[i..i + needle.len()] == needle {
            let before_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            let after = i + needle.len();
            let after_ok = after == bytes.len() || !bytes[after].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn astro_capability(clause_lower: &str) -> Option<&'static str> {
    let planet_words = [
        "planet", "planets", "mercury", "venus", "mars", "jupiter", "saturn", "uranus", "neptune",
    ];
    let chart_words = ["chart", "natal", "birth"];
    let vedic_words = ["vedic", "jyotish", "nakshatra", "dasha", "sidereal"];
    let western_words = ["western"];
    if clause_lower.contains("ดูดวง")
        || contains_word(clause_lower, "divination")
        || contains_word(clause_lower, "reading")
    {
        return Some("astro.reading");
    }
    if contains_word(clause_lower, "bazi")
        || clause_lower.contains("八字")
        || clause_lower.contains("four pillars")
    {
        return Some("astro.bazi");
    }
    if vedic_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.vedic");
    }
    if western_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.western");
    }
    if clause_lower.contains("human design")
        || contains_word(clause_lower, "humandesign")
        || contains_word(clause_lower, "bodygraph")
    {
        return Some("astro.humandesign");
    }
    let moon_words = ["moon", "phase"];
    let sun_words = [
        "sun",
        "zodiac",
        "horoscope",
        "astrology",
        "astrological",
        "astro",
        "sign",
        "constellation",
    ];
    if planet_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.planets");
    }
    if chart_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.chart");
    }
    if moon_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.moon");
    }
    if sun_words.iter().any(|w| contains_word(clause_lower, w)) {
        return Some("astro.sun");
    }
    None
}

fn has_shell_prefix(clause: &str) -> bool {
    SHELL_PREFIXES
        .iter()
        .any(|prefix| strip_prefix_ci(clause, prefix).is_some_and(|rest| !rest.trim().is_empty()))
}

fn shell_command(clause: &str) -> Option<String> {
    for prefix in SHELL_PREFIXES {
        if let Some(rest) = strip_prefix_ci(clause.trim(), prefix) {
            let rest = rest.trim();
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

fn first_token(clause: &str) -> Option<(&str, &str)> {
    let trimmed = clause.trim_start();
    let end = trimmed.find(char::is_whitespace).unwrap_or(trimmed.len());
    let token = &trimmed[..end];
    let rest = trimmed[end..].trim_start();
    Some((token, rest))
}

fn explicit_capability(clause: &str, available: &[String]) -> Option<PlanStep> {
    let trimmed = clause.trim();
    // Accept an optional leading "run" verb before `<namespace>.<action>`.
    let without_run = strip_prefix_ci(trimmed, "run ")
        .map(str::trim_start)
        .unwrap_or(trimmed);
    let (token, rest) = first_token(without_run)?;
    let token = token.trim_end_matches(':');
    if !token.contains('.') {
        return None;
    }
    if Capability::new(token).is_err() {
        return None;
    }
    if !available.iter().any(|cap| cap == token) {
        return None;
    }
    let rest = rest.trim();
    let input = if rest.is_empty() {
        json!({})
    } else if rest.starts_with('{') {
        let parsed: Value = serde_json::from_str(rest).ok()?;
        if !parsed.is_object() {
            return None;
        }
        parsed
    } else if rest.contains('=') {
        let tokens = tokenize_line(rest).ok()?;
        match parse_input(&tokens) {
            Ok(value) => value,
            Err(_) => return None,
        }
    } else if token == "math.evaluate" {
        json!({"expression": rest})
    } else if token == "shell.exec" {
        json!({"command": rest})
    } else if token.starts_with("astro.") {
        json!({"date": rest})
    } else {
        json!({"input": rest})
    };
    Some(PlanStep {
        capability: token.to_string(),
        input,
        description: Some(format!("Run {token}")),
    })
}

fn starts_with_explicit_capability(clause: &str) -> bool {
    let trimmed = strip_prefix_ci(clause.trim(), "run ")
        .map(str::trim_start)
        .unwrap_or(clause.trim());
    match first_token(trimmed) {
        Some((token, _)) => {
            let token = token.trim_end_matches(':');
            token.contains('.') && Capability::new(token).is_ok()
        }
        None => false,
    }
}

fn classify_clause(
    clause: &str,
    available: &[String],
    global_date: Option<&str>,
) -> Option<PlanStep> {
    if let Some(step) = explicit_capability(clause, available) {
        return Some(step);
    }
    if let Some(expression) = math_expression(clause) {
        if !available.iter().any(|cap| cap == "math.evaluate") {
            return None;
        }
        return Some(PlanStep {
            capability: "math.evaluate".to_string(),
            input: json!({"expression": expression}),
            description: Some(format!("Evaluate {expression}")),
        });
    }
    let lower = clause.to_ascii_lowercase();
    if let Some(capability) = astro_capability(&lower) {
        if !available.iter().any(|cap| cap == capability) {
            return None;
        }
        let date = extract_date(clause).or_else(|| global_date.map(str::to_string));
        let input = match &date {
            Some(date) => json!({"date": date}),
            None => json!({}),
        };
        let description = match &date {
            Some(date) => format!("Astrology {capability} for {date}"),
            None => format!("Astrology {capability} for now"),
        };
        return Some(PlanStep {
            capability: capability.to_string(),
            input,
            description: Some(description),
        });
    }
    if let Some(command) = shell_command(clause) {
        if !available.iter().any(|cap| cap == "shell.exec") {
            return None;
        }
        return Some(PlanStep {
            capability: "shell.exec".to_string(),
            input: json!({"command": command}),
            description: Some(format!("Run shell command: {command}")),
        });
    }
    None
}

/// Deterministically plan `goal` using only `available` capabilities.
pub fn rule_plan(goal: &str, available: &[String], default_date: Option<&str>) -> Plan {
    let global_date = extract_date(goal).or_else(|| default_date.map(str::to_string));
    let mut steps = Vec::new();
    let mut unresolved = Vec::new();
    for raw in split_clauses(goal) {
        let clause = strip_fillers(&raw);
        if clause.is_empty() {
            continue;
        }
        match classify_clause(clause, available, global_date.as_deref()) {
            Some(step) => steps.push(step),
            None => unresolved.push(clause.to_string()),
        }
    }
    Plan {
        goal: goal.trim().to_string(),
        steps,
        unresolved,
        planner: "rules".to_string(),
        fallback_reason: None,
    }
}

// ---------------------------------------------------------------------------
// External planner protocol
// ---------------------------------------------------------------------------

fn capability_hint(capability: &str) -> &'static str {
    match capability {
        "math.evaluate" => r#"{"expression": "<arithmetic expression>"}"#,
        "shell.exec" => {
            r#"{"command": "<shell command>", "cwd": "<optional dir>", "timeout_ms": 1000}"#
        }
        "astro.sun" | "astro.moon" | "astro.planets" | "astro.chart" => {
            r#"{"date": "YYYY-MM-DD"} (optional, defaults to now)"#
        }
        "astro.western" | "astro.vedic" | "astro.humandesign" | "astro.reading" => {
            r#"{"date": "YYYY-MM-DDTHH:MM:SS±HH:MM", "latitude": 13.75, "longitude": 100.5}"#
        }
        "astro.bazi" => {
            r#"{"date": "YYYY-MM-DDTHH:MM:SS±HH:MM", "gender": "male|female", "longitude": 100.5}"#
        }
        _ => r#"{"...":"capability-specific input"}"#,
    }
}

/// Build the prompt sent to an external planner on stdin.
pub fn build_external_prompt(goal: &str, available: &[String], recent: &[Message]) -> String {
    let mut prompt = String::new();
    prompt.push_str(
        "You are the planning component of WOR, a tool orchestration system.\n\
         Convert the user's goal into a JSON plan that uses only the available capabilities.\n\n\
         Available capabilities:\n",
    );
    for capability in available {
        prompt.push_str(&format!(
            "- {capability}: input {}\n",
            capability_hint(capability)
        ));
    }
    prompt.push_str(
        "\nRules:\n\
         - Reply with exactly one JSON object and nothing else.\n\
         - Shape: {\"steps\":[{\"capability\":\"<name>\",\"input\":{...},\"description\":\"<short text>\"}]}\n\
         - Each step's input must be a JSON object accepted by the capability.\n\
         - Use as few steps as needed. If nothing fits, return {\"steps\":[]}.\n",
    );
    if !recent.is_empty() {
        prompt.push_str("\nRecent conversation:\n");
        for message in recent {
            let content: String = message.content.chars().take(600).collect();
            prompt.push_str(&format!("[{}] {}\n", message.role, content));
        }
    }
    prompt.push_str("\nUser goal:\n");
    prompt.push_str(goal.trim());
    prompt.push('\n');
    prompt
}

#[derive(Debug, Deserialize)]
struct ExternalPlan {
    #[serde(default)]
    steps: Vec<PlanStep>,
}

fn parse_external_plan(stdout: &str, available: &[String]) -> Result<Vec<PlanStep>, String> {
    let start = stdout
        .find('{')
        .ok_or_else(|| "planner output did not contain a JSON object".to_string())?;
    let end = stdout
        .rfind('}')
        .ok_or_else(|| "planner output did not contain a JSON object".to_string())?;
    if end < start {
        return Err("planner output did not contain a valid JSON object".to_string());
    }
    let parsed: ExternalPlan = serde_json::from_str(&stdout[start..=end])
        .map_err(|e| format!("planner returned invalid plan JSON: {e}"))?;
    if parsed.steps.is_empty() {
        return Err("planner returned a plan with no steps".to_string());
    }
    let mut steps = Vec::with_capacity(parsed.steps.len());
    for mut step in parsed.steps {
        let capability = step.capability.trim().to_string();
        Capability::new(&capability)
            .map_err(|e| format!("planner proposed an invalid capability '{capability}': {e}"))?;
        if !available.iter().any(|cap| cap == &capability) {
            return Err(format!(
                "planner proposed unavailable capability '{capability}'"
            ));
        }
        if step.input.is_null() {
            step.input = json!({});
        }
        if !step.input.is_object() {
            return Err(format!(
                "planner input for '{capability}' must be a JSON object"
            ));
        }
        step.capability = capability;
        steps.push(step);
    }
    Ok(steps)
}

fn read_all<R: Read + Send + 'static>(mut reader: R) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = reader.read_to_end(&mut buffer);
        buffer
    })
}

/// Invoke the configured external planner command and parse its plan.
pub fn external_plan(
    cfg: &AiConfig,
    command: &str,
    goal: &str,
    available: &[String],
    recent: &[Message],
) -> Result<Plan, String> {
    let prompt = build_external_prompt(goal, available, recent);
    let mut child = Command::new(command)
        .args(&cfg.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to start planner command '{command}': {e}"))?;

    let writer = child.stdin.take().map(|mut stdin| {
        thread::spawn(move || {
            let _ = stdin.write_all(prompt.as_bytes());
            let _ = stdin.flush();
        })
    });
    let stdout_reader = child.stdout.take().map(read_all);
    let stderr_reader = child.stderr.take().map(read_all);

    let timeout = Duration::from_millis(cfg.timeout_ms.clamp(100, 600_000));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(handle) = writer {
                        let _ = handle.join();
                    }
                    if let Some(handle) = stdout_reader {
                        let _ = handle.join();
                    }
                    if let Some(handle) = stderr_reader {
                        let _ = handle.join();
                    }
                    return Err(format!(
                        "planner command timed out after {} ms",
                        timeout.as_millis()
                    ));
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("failed while waiting for planner command: {err}"));
            }
        }
    };
    if let Some(handle) = writer {
        let _ = handle.join();
    }
    let stdout = stdout_reader
        .and_then(|handle| handle.join().ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    let stderr = stderr_reader
        .and_then(|handle| handle.join().ok())
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default();
    if !status.success() {
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("planner command exited with {status}")
        } else {
            format!("planner command exited with {status}: {detail}")
        });
    }
    let steps = parse_external_plan(&stdout, available)?;
    Ok(Plan {
        goal: goal.trim().to_string(),
        steps,
        unresolved: Vec::new(),
        planner: "external".to_string(),
        fallback_reason: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps() -> Vec<String> {
        [
            "math.evaluate",
            "shell.exec",
            "astro.sun",
            "astro.moon",
            "astro.planets",
            "astro.chart",
            "astro.western",
            "astro.vedic",
            "astro.bazi",
            "astro.humandesign",
            "astro.reading",
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    }

    #[test]
    fn plans_math_from_various_phrasings() {
        let cases = [
            ("calculate 2 + 2", "2 + 2"),
            ("What is 2+2?", "2+2"),
            ("compute sqrt(16)", "sqrt(16)"),
            ("evaluate the value of 3 * 7", "3 * 7"),
            ("math: pi", "pi"),
            ("2+2", "2+2"),
            ("please solve 10 / 4", "10 / 4"),
        ];
        for (goal, expected) in cases {
            let plan = rule_plan(goal, &caps(), Some("2026-01-01"));
            assert_eq!(plan.steps.len(), 1, "goal: {goal} -> {plan:?}");
            assert_eq!(plan.steps[0].capability, "math.evaluate");
            assert_eq!(plan.steps[0].input["expression"], expected);
            assert!(plan.unresolved.is_empty());
        }
    }

    #[test]
    fn plans_astro_with_dates_and_defaults() {
        let plan = rule_plan(
            "what is the sun sign for 2024-04-08?",
            &caps(),
            Some("2026-01-01"),
        );
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].capability, "astro.sun");
        assert_eq!(plan.steps[0].input["date"], "2024-04-08");

        let plan = rule_plan("moon phase", &caps(), Some("2026-01-01"));
        assert_eq!(plan.steps[0].capability, "astro.moon");
        assert_eq!(plan.steps[0].input["date"], "2026-01-01");

        let plan = rule_plan(
            "show the planets on 2024-04-08",
            &caps(),
            Some("2026-01-01"),
        );
        assert_eq!(plan.steps[0].capability, "astro.planets");
        assert_eq!(plan.steps[0].input["date"], "2024-04-08");

        let plan = rule_plan(
            "birth chart 2000-01-01T12:00:00Z",
            &caps(),
            Some("2026-01-01"),
        );
        assert_eq!(plan.steps[0].capability, "astro.chart");
        assert_eq!(plan.steps[0].input["date"], "2000-01-01T12:00:00Z");

        let plan = rule_plan("bazi chart on 1990-05-15", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.bazi");
        assert_eq!(plan.steps[0].input["date"], "1990-05-15");
        let plan = rule_plan("vedic chart on 1990-05-15", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.vedic");
        let plan = rule_plan("western chart on 1990-05-15", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.western");
        let plan = rule_plan("human design on 1990-05-15", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.humandesign");
        let plan = rule_plan("ดูดวง 1990-05-15", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.reading");
    }

    #[test]
    fn global_date_fills_other_clauses() {
        let plan = rule_plan(
            "what is the sun sign and moon sign on 2024-04-08",
            &caps(),
            Some("2026-01-01"),
        );
        assert_eq!(plan.steps.len(), 2, "plan: {plan:?}");
        assert_eq!(plan.steps[0].capability, "astro.sun");
        assert_eq!(plan.steps[0].input["date"], "2024-04-08");
        assert_eq!(plan.steps[1].capability, "astro.moon");
        assert_eq!(plan.steps[1].input["date"], "2024-04-08");
    }

    #[test]
    fn plans_shell_and_explicit_capabilities() {
        let plan = rule_plan("run echo hello world", &caps(), None);
        assert_eq!(plan.steps[0].capability, "shell.exec");
        assert_eq!(plan.steps[0].input["command"], "echo hello world");

        let plan = rule_plan("shell: echo hi && echo bye", &caps(), None);
        assert_eq!(plan.steps[0].input["command"], "echo hi && echo bye");

        let plan = rule_plan("math.evaluate expression=6*7", &caps(), None);
        assert_eq!(plan.steps[0].capability, "math.evaluate");
        assert_eq!(plan.steps[0].input["expression"], "6*7");

        let plan = rule_plan(r#"run math.evaluate {"expression":"1+2"}"#, &caps(), None);
        assert_eq!(plan.steps[0].capability, "math.evaluate");
        assert_eq!(plan.steps[0].input["expression"], "1+2");

        let plan = rule_plan("astro.sun 2024-04-08", &caps(), None);
        assert_eq!(plan.steps[0].capability, "astro.sun");
        assert_eq!(plan.steps[0].input["date"], "2024-04-08");

        let plan = rule_plan("run shell.exec command=\"echo hi\"", &caps(), None);
        assert_eq!(plan.steps[0].capability, "shell.exec");
        assert_eq!(plan.steps[0].input["command"], "echo hi");
    }

    #[test]
    fn splits_compound_goals_and_tracks_unresolved() {
        let plan = rule_plan(
            "calculate 2+2 and run echo hi; tell me a joke and write a poem",
            &caps(),
            Some("2026-01-01"),
        );
        assert_eq!(plan.steps.len(), 2, "plan: {plan:?}");
        assert_eq!(plan.steps[0].capability, "math.evaluate");
        assert_eq!(plan.steps[1].capability, "shell.exec");
        assert_eq!(
            plan.unresolved,
            vec!["tell me a joke".to_string(), "write a poem".to_string()]
        );
        // Unrelated dates are not mistaken for arithmetic.
        let plan = rule_plan("tell me about 2024-04-08", &caps(), None);
        assert!(plan.steps.is_empty());
        assert_eq!(plan.unresolved.len(), 1);
        // A shell command containing "and" is not split.
        let plan = rule_plan("run echo hi and echo bye", &caps(), None);
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].input["command"], "echo hi and echo bye");
    }

    #[test]
    fn dates_are_extracted_from_text() {
        assert_eq!(
            extract_date("sun sign 2024-04-08?"),
            Some("2024-04-08".into())
        );
        assert_eq!(
            extract_date("chart 2024-04-08T18:00:00Z please"),
            Some("2024-04-08T18:00:00Z".into())
        );
        assert_eq!(extract_date("no date here"), None);
        assert_eq!(extract_date("12024-04-081"), None);
    }

    #[test]
    fn prompts_list_available_capabilities() {
        let prompt = build_external_prompt("do it", &caps(), &[]);
        assert!(prompt.contains("math.evaluate"));
        assert!(prompt.contains("shell.exec"));
        assert!(prompt.contains("User goal:\ndo it"));
        assert!(prompt.contains("\"steps\""));
    }

    #[test]
    fn parses_and_validates_external_plans() {
        let json = r#"Here is the plan:
        {"steps":[{"capability":"math.evaluate","input":{"expression":"2+2"},"description":"add"}]}
        done."#;
        let steps = parse_external_plan(json, &caps()).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].input["expression"], "2+2");

        assert!(parse_external_plan("no json", &caps()).is_err());
        assert!(parse_external_plan(r#"{"steps":[]}"#, &caps()).is_err());
        assert!(
            parse_external_plan(
                r#"{"steps":[{"capability":"evil.cap","input":{}}]}"#,
                &caps()
            )
            .is_err()
        );
        assert!(
            parse_external_plan(
                r#"{"steps":[{"capability":"math.evaluate","input":[1,2]}]}"#,
                &caps()
            )
            .is_err()
        );
        // Missing input defaults to an empty object.
        let steps =
            parse_external_plan(r#"{"steps":[{"capability":"astro.sun"}]}"#, &caps()).unwrap();
        assert_eq!(steps[0].input, json!({}));
    }

    #[test]
    fn today_is_iso_date() {
        let today = today_utc();
        assert_eq!(today.len(), 10);
        assert_eq!(today.as_bytes()[4], b'-');
        assert_eq!(today.as_bytes()[7], b'-');
    }
}
