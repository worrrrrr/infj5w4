use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CommandError {
    #[error("command is empty")]
    Empty,
    #[error("missing command name")]
    MissingName,
    #[error("unterminated {0} quote")]
    UnterminatedQuote(char),
    #[error("invalid flag '{0}'")]
    InvalidFlag(String),
}

/// A parsed WOR command: a name, positional arguments and `--flag[=value]`
/// options. Flags are stored lowercase without leading dashes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub flags: BTreeMap<String, String>,
}

impl Command {
    /// Parse a command line with quoting and backslash escapes.
    pub fn parse_line(input: &str) -> Result<Self, CommandError> {
        let tokens = tokenize_line(input)?;
        if tokens.is_empty() {
            return Err(CommandError::Empty);
        }
        Self::from_tokens(tokens)
    }

    /// Parse process arguments (already split by the OS shell).
    pub fn from_argv(argv: &[String]) -> Result<Self, CommandError> {
        if argv.is_empty() {
            return Err(CommandError::MissingName);
        }
        Self::from_tokens(argv.to_vec())
    }

    fn from_tokens(tokens: Vec<String>) -> Result<Self, CommandError> {
        let mut name: Option<String> = None;
        let mut args = Vec::new();
        let mut flags = BTreeMap::new();
        let mut positional_only = false;

        for token in tokens {
            if !positional_only && token == "--" {
                positional_only = true;
                continue;
            }
            if !positional_only && token.starts_with("--") && token.len() > 2 {
                let body = &token[2..];
                let (key, value) = match body.split_once('=') {
                    Some((k, v)) => (k, v.to_string()),
                    None => (body, "true".to_string()),
                };
                if key.is_empty() {
                    return Err(CommandError::InvalidFlag(token));
                }
                flags.insert(key.to_ascii_lowercase(), value);
            } else if !positional_only
                && token.starts_with('-')
                && token.len() > 1
                && token != "-"
                && !token[1..].starts_with(|c: char| c.is_ascii_digit())
            {
                let body = &token[1..];
                let (key, value) = match body.split_once('=') {
                    Some((k, v)) => (k, v.to_string()),
                    None if body.len() == 1 => (body, "true".to_string()),
                    None => (body, "true".to_string()),
                };
                if key.is_empty() {
                    return Err(CommandError::InvalidFlag(token));
                }
                flags.insert(key.to_ascii_lowercase(), value);
            } else if name.is_none() {
                name = Some(token.to_ascii_lowercase());
            } else {
                args.push(token);
            }
        }

        let name = name.ok_or(CommandError::MissingName)?;
        Ok(Self { name, args, flags })
    }

    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(String::as_str)
    }

    pub fn has_flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }

    pub fn flag_bool(&self, name: &str) -> bool {
        self.flag(name)
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on"))
            .unwrap_or(false)
    }

    pub fn arg(&self, index: usize) -> Option<&str> {
        self.args.get(index).map(String::as_str)
    }

    /// Common `--json` output switch honoured by the CLI.
    pub fn wants_json(&self) -> bool {
        self.flag_bool("json")
    }
}

/// Split a line into tokens, honouring single quotes, double quotes and
/// backslash escapes (including `\"`, `\\`, `\n`, `\t`, `\r`).
pub fn tokenize_line(input: &str) -> Result<Vec<String>, CommandError> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_token = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match c {
            // A JSON object literal is kept verbatim as one token, including
            // its quotes and inner whitespace, so `run cap {"a": 1}` works
            // without shell-style quoting.
            '{' if !in_token => {
                let mut depth = 1usize;
                let mut in_string = false;
                let mut escaped = false;
                current.push('{');
                for next in chars.by_ref() {
                    current.push(next);
                    if in_string {
                        if escaped {
                            escaped = false;
                        } else if next == '\\' {
                            escaped = true;
                        } else if next == '"' {
                            in_string = false;
                        }
                    } else {
                        match next {
                            '"' => in_string = true,
                            '{' => depth += 1,
                            '}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                tokens.push(std::mem::take(&mut current));
                in_token = false;
            }
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            '\'' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => current.push(ch),
                        None => return Err(CommandError::UnterminatedQuote('\'')),
                    }
                }
            }
            '"' => {
                in_token = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => current.push('\n'),
                            Some('t') => current.push('\t'),
                            Some('r') => current.push('\r'),
                            Some(other) => current.push(other),
                            None => return Err(CommandError::UnterminatedQuote('"')),
                        },
                        Some(ch) => current.push(ch),
                        None => return Err(CommandError::UnterminatedQuote('"')),
                    }
                }
            }
            '\\' => {
                in_token = true;
                match chars.next() {
                    Some(next) => current.push(next),
                    None => current.push('\\'),
                }
            }
            other => {
                in_token = true;
                current.push(other);
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Quote an arbitrary string so `parse_line` yields it as a single token.
pub fn quote_arg(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// Parse task input from positional command tokens.
///
/// * no tokens -> `{}`
/// * a single JSON object -> parsed object
/// * otherwise `key=value` pairs, where values are parsed as JSON scalars
///   (numbers, booleans, null, quoted strings, objects/arrays) and fall back
///   to plain strings.
pub fn parse_input(args: &[String]) -> Result<Value, String> {
    if args.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    if args.len() == 1 {
        let first = args[0].trim();
        if first.starts_with('{') {
            let value: Value =
                serde_json::from_str(first).map_err(|e| format!("invalid JSON input: {e}"))?;
            if !value.is_object() {
                return Err("input JSON must be an object".to_string());
            }
            return Ok(value);
        }
    }
    let mut map = Map::new();
    for token in args {
        let (key, raw_value) = token.split_once('=').ok_or_else(|| {
            format!("invalid input token '{token}': expected key=value or a JSON object")
        })?;
        let key = key.trim();
        if key.is_empty() {
            return Err(format!("invalid input token '{token}': empty key"));
        }
        let value = serde_json::from_str::<Value>(raw_value)
            .unwrap_or_else(|_| Value::String(raw_value.to_string()));
        map.insert(key.to_string(), value);
    }
    Ok(Value::Object(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_commands_with_args_flags_and_quotes() {
        let cmd =
            Command::parse_line(r#"run math.evaluate expression="2 + 2" --json --limit=10 -v"#)
                .unwrap();
        assert_eq!(cmd.name, "run");
        assert_eq!(cmd.args, vec!["math.evaluate", "expression=2 + 2"]);
        assert_eq!(cmd.flag("json"), Some("true"));
        assert_eq!(cmd.flag("limit"), Some("10"));
        assert!(cmd.flag_bool("json"));
        assert!(cmd.flag_bool("v"));
        assert!(cmd.wants_json());

        let cmd = Command::parse_line("ask 'what is the sun sign?' --session=work").unwrap();
        assert_eq!(cmd.name, "ask");
        assert_eq!(cmd.args, vec!["what is the sun sign?"]);
        assert_eq!(cmd.flag("session"), Some("work"));
    }

    #[test]
    fn reports_parse_errors() {
        assert!(matches!(
            Command::parse_line("   "),
            Err(CommandError::Empty)
        ));
        assert!(matches!(
            Command::parse_line("ask \"unterminated"),
            Err(CommandError::UnterminatedQuote('"'))
        ));
        assert!(matches!(
            Command::parse_line("ask 'unterminated"),
            Err(CommandError::UnterminatedQuote('\''))
        ));
        assert!(matches!(
            Command::from_argv(&[]),
            Err(CommandError::MissingName)
        ));
        assert!(matches!(
            Command::parse_line("--json"),
            Err(CommandError::MissingName)
        ));
    }

    #[test]
    fn double_dash_stops_flag_parsing() {
        let cmd = Command::parse_line("task show -- --weird-id").unwrap();
        assert_eq!(cmd.name, "task");
        assert_eq!(cmd.args, vec!["show", "--weird-id"]);
        assert!(cmd.flags.is_empty());
    }

    #[test]
    fn negative_numbers_remain_positional() {
        let cmd = Command::parse_line("math -5").unwrap();
        assert_eq!(cmd.name, "math");
        assert_eq!(cmd.args, vec!["-5"]);
    }

    #[test]
    fn quote_arg_round_trips_through_parser() {
        for original in [
            "plain",
            "with spaces",
            "quotes \"inside\" and \\ backslash",
            "line\nbreak\ttab",
            "",
        ] {
            let line = format!("ask {}", quote_arg(original));
            let cmd = Command::parse_line(&line).unwrap();
            assert_eq!(cmd.name, "ask");
            assert_eq!(cmd.args, vec![original.to_string()], "for {original:?}");
        }
    }

    #[test]
    fn parses_input_forms() {
        let none: Vec<String> = vec![];
        assert_eq!(parse_input(&none).unwrap(), json!({}));

        let json_args = vec![r#"{"expression":"1+1","precision":2}"#.to_string()];
        assert_eq!(
            parse_input(&json_args).unwrap(),
            json!({"expression": "1+1", "precision": 2})
        );

        let kv = vec![
            "expression=2+2".to_string(),
            "count=3".to_string(),
            "flag=true".to_string(),
            "date=2024-04-08".to_string(),
            "spaced=hello world".to_string(),
        ];
        assert_eq!(
            parse_input(&kv).unwrap(),
            json!({
                "expression": "2+2",
                "count": 3,
                "flag": true,
                "date": "2024-04-08",
                "spaced": "hello world"
            })
        );

        assert!(parse_input(&["not-a-pair".to_string()]).is_err());
        assert!(parse_input(&["=x".to_string()]).is_err());
        assert!(parse_input(&["{bad json".to_string()]).is_err());
        assert!(parse_input(&["[1,2]".to_string()]).is_err());
    }

    #[test]
    fn from_argv_handles_os_arguments() {
        let argv: Vec<String> = ["run", "math.evaluate", "expression=2+2", "--json"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let cmd = Command::from_argv(&argv).unwrap();
        assert_eq!(cmd.name, "run");
        assert_eq!(cmd.args, vec!["math.evaluate", "expression=2+2"]);
        assert!(cmd.wants_json());
    }
}
