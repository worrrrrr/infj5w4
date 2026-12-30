//! Skills manager: discover `SKILL.md` bundles (data dir, workspace `skills/`
//! and `.agents/skills/`), install/remove managed skills, enable/disable.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SKILL_FILE: &str = "SKILL.md";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub path: String,
    /// `data`, `workspace` or `agents`.
    pub source: String,
    pub enabled: bool,
    /// True when the skill lives in `<data_dir>/skills`.
    pub installed: bool,
}

pub fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 48
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err("invalid skill name: use 1-48 ascii letters, digits, '_' or '-'".to_string());
    }
    Ok(())
}

fn trim_quotes(value: &str) -> String {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        value[1..value.len() - 1].to_string()
    } else {
        value.to_string()
    }
}

/// Parse minimal YAML frontmatter (`name:` / `description:`) with sensible
/// fallbacks when frontmatter is missing.
pub fn parse_skill(content: &str, fallback_name: &str) -> (String, String) {
    let mut name = fallback_name.to_string();
    let mut description = String::new();
    let mut consumed_frontmatter = false;
    let lines: Vec<&str> = content.lines().collect();
    if lines.first().map(|line| line.trim()) == Some("---") {
        for line in lines.iter().skip(1) {
            let trimmed = line.trim();
            if trimmed == "---" {
                consumed_frontmatter = true;
                break;
            }
            if let Some(rest) = trimmed.strip_prefix("name:") {
                let value = trim_quotes(rest);
                if !value.is_empty() {
                    name = value;
                }
            } else if let Some(rest) = trimmed.strip_prefix("description:") {
                description = trim_quotes(rest);
            }
        }
    }
    if description.is_empty() {
        let skip = usize::from(consumed_frontmatter);
        for line in lines.iter().skip(skip) {
            let trimmed = line.trim();
            if trimmed == "---" || trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            description = trimmed.chars().take(240).collect();
            break;
        }
    }
    (name.trim().to_string(), description)
}

pub fn base_dir(root: Option<&str>) -> PathBuf {
    match root.map(str::trim).filter(|value| !value.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    }
}

pub fn skill_roots(data_dir: &Path, root: Option<&str>) -> Vec<(PathBuf, &'static str, bool)> {
    let base = base_dir(root);
    vec![
        (data_dir.join("skills"), "data", true),
        (base.join("skills"), "workspace", false),
        (base.join(".agents").join("skills"), "agents", false),
    ]
}

pub fn discover(
    data_dir: &Path,
    root: Option<&str>,
    state: &HashMap<String, bool>,
) -> Vec<SkillInfo> {
    let mut found: Vec<SkillInfo> = Vec::new();
    for (dir, source, installed) in skill_roots(data_dir, root) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for dir_name in names {
            let skill_dir = dir.join(&dir_name);
            let file = skill_dir.join(SKILL_FILE);
            if !file.is_file() {
                continue;
            }
            let Ok(content) = fs::read_to_string(&file) else {
                continue;
            };
            let (name, description) = parse_skill(&content, &dir_name);
            if name.is_empty() || found.iter().any(|item| item.name == name) {
                continue;
            }
            let enabled = state.get(&name).copied().unwrap_or(true);
            found.push(SkillInfo {
                name,
                description,
                path: file.display().to_string(),
                source: source.to_string(),
                enabled,
                installed,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Rewrite/prepend YAML frontmatter so the installed skill reports `name`.
pub fn ensure_name(content: &str, name: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.lines().collect();
    if lines.first().map(|line| line.trim()) == Some("---")
        && let Some(close) = lines
            .iter()
            .enumerate()
            .skip(1)
            .find(|(_, line)| line.trim() == "---")
            .map(|(index, _)| index)
    {
        let mut out: Vec<String> = Vec::with_capacity(lines.len() + 1);
        out.push("---".to_string());
        let mut replaced = false;
        for line in lines.iter().take(close).skip(1) {
            if line.trim_start().starts_with("name:") {
                out.push(format!("name: {name}"));
                replaced = true;
            } else {
                out.push((*line).to_string());
            }
        }
        if !replaced {
            out.insert(1, format!("name: {name}"));
        }
        out.push("---".to_string());
        out.extend(lines.iter().skip(close + 1).map(|line| (*line).to_string()));
        return out.join("\n");
    }
    format!("---\nname: {name}\n---\n\n{normalized}")
}

/// Resolve a source path (directory containing SKILL.md or a markdown file).
pub fn read_source(source: &str) -> Result<(PathBuf, String), String> {
    let raw = PathBuf::from(source.trim());
    let path = if raw.is_absolute() {
        raw
    } else {
        std::env::current_dir()
            .map_err(|err| format!("cannot determine working directory: {err}"))?
            .join(raw)
    };
    if path.is_dir() {
        let file = path.join(SKILL_FILE);
        let content = fs::read_to_string(&file)
            .map_err(|err| format!("cannot read '{}': {err}", file.display()))?;
        return Ok((file, content));
    }
    if path.is_file() {
        let content = fs::read_to_string(&path)
            .map_err(|err| format!("cannot read '{}': {err}", path.display()))?;
        return Ok((path, content));
    }
    Err(format!("skill source '{}' not found", source.trim()))
}
