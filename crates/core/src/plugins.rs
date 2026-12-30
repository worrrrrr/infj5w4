//! Plugin manager: installed manifests under `<data_dir>/plugins/<name>/plugin.json`
//! (plus workspace `plugins/`) that add command aliases to the shared WOR
//! command language.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

pub const PLUGIN_FILE: &str = "plugin.json";

fn default_version() -> String {
    "0.1.0".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManifest {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// Command alias -> WOR command line (supports `{args}` placeholder).
    #[serde(default)]
    pub commands: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub path: String,
    /// `data` or `workspace`.
    pub source: String,
    pub enabled: bool,
    pub installed: bool,
    pub commands: BTreeMap<String, String>,
}

pub fn validate_plugin_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 40
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err("invalid plugin name: use 1-40 ascii letters, digits, '_' or '-'".to_string());
    }
    Ok(())
}

pub fn validate_alias(alias: &str) -> Result<(), String> {
    let mut chars = alias.chars();
    let valid_start = chars.next().is_some_and(|ch| ch.is_ascii_lowercase());
    let valid_rest =
        chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-');
    if !valid_start || !valid_rest || alias.len() > 32 {
        return Err(format!(
            "invalid command alias '{alias}': use lowercase letters, digits, '_' or '-' (1-32 chars, starting with a letter)"
        ));
    }
    Ok(())
}

pub fn parse_manifest(raw: &str) -> Result<PluginManifest, String> {
    let mut manifest: PluginManifest =
        serde_json::from_str(raw).map_err(|err| format!("invalid plugin manifest JSON: {err}"))?;
    manifest.name = manifest.name.trim().to_string();
    validate_plugin_name(&manifest.name)?;
    for (alias, command) in &manifest.commands {
        validate_alias(alias)?;
        if command.trim().is_empty() {
            return Err(format!("command alias '{alias}' has an empty command line"));
        }
        let first = command.split_whitespace().next().unwrap_or("");
        if first.eq_ignore_ascii_case("plugin") {
            return Err(format!(
                "command alias '{alias}' must not invoke the 'plugin' command"
            ));
        }
    }
    Ok(manifest)
}

pub fn plugin_roots(data_dir: &Path, root: Option<&str>) -> Vec<(PathBuf, &'static str, bool)> {
    let base = match root.map(str::trim).filter(|value| !value.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    vec![
        (data_dir.join("plugins"), "data", true),
        (base.join("plugins"), "workspace", false),
    ]
}

pub fn discover(
    data_dir: &Path,
    root: Option<&str>,
    state: &HashMap<String, bool>,
) -> Vec<PluginInfo> {
    let mut found: Vec<PluginInfo> = Vec::new();
    for (dir, source, installed) in plugin_roots(data_dir, root) {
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
            let file = dir.join(&dir_name).join(PLUGIN_FILE);
            if !file.is_file() {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&file) else {
                continue;
            };
            let Ok(manifest) = parse_manifest(&raw) else {
                continue;
            };
            if found.iter().any(|item| item.name == manifest.name) {
                continue;
            }
            let enabled = state.get(&manifest.name).copied().unwrap_or(true);
            found.push(PluginInfo {
                name: manifest.name,
                version: manifest.version,
                description: manifest.description,
                path: file.display().to_string(),
                source: source.to_string(),
                enabled,
                installed,
                commands: manifest.commands,
            });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Expand `{args}` in a plugin command template.
pub fn expand_template(template: &str, args: &str) -> String {
    if template.contains("{args}") {
        template.replace("{args}", args.trim())
    } else {
        template.to_string()
    }
}
