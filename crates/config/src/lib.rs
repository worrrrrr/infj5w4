//! Typed configuration for WOR.
//!
//! Precedence (lowest to highest): built-in defaults, JSON config file,
//! environment variables, explicit CLI overrides. The config file lives at
//! `<data_dir>/config.json` unless `WOR_CONFIG` or an explicit path is given.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use wor_model::{Capability, Role};

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("failed to read or write config at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid JSON in config file {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("serialization error: {0}")]
    Serialization(String),
    #[error("invalid configuration: {0}")]
    Validation(String),
    #[error("unknown config key: {0}")]
    UnknownKey(String),
    #[error("invalid value for '{key}': {message}")]
    InvalidValue { key: String, message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Runtime data directory. Never persisted: derived from CLI/env/default.
    #[serde(skip)]
    pub data_dir: PathBuf,
    /// Path of the config file this configuration was loaded from.
    #[serde(skip)]
    pub path: Option<PathBuf>,
    pub logging: LoggingConfig,
    pub scheduler: SchedulerConfig,
    pub routing: RoutingConfig,
    pub ai: AiConfig,
    pub server: ServerConfig,
    pub security: SecurityConfig,
    pub storage: StorageConfig,
    pub external_backends: Vec<ExternalBackendConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LoggingConfig {
    pub level: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SchedulerConfig {
    pub workers: usize,
    pub task_timeout_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RoutingConfig {
    /// Maps a capability name to the preferred backend id.
    pub preferred: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiConfig {
    pub enabled: bool,
    /// Optional external planner executable. When set (and `enabled`), the
    /// agent layer delegates planning to it; otherwise a deterministic rule
    /// planner is used. The core never depends on either.
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    pub timeout_ms: u64,
    /// Number of recent session messages passed to the planner as context.
    pub session_window: usize,
    /// Fall back to the deterministic rule planner if the external planner
    /// fails or returns an invalid plan.
    pub fallback_to_rules: bool,
    /// OpenAI-compatible chat completions endpoint (e.g.
    /// `https://api.groq.com/openai/v1/chat/completions`).
    #[serde(default)]
    pub base_url: Option<String>,
    /// Chat model id sent to the endpoint.
    #[serde(default)]
    pub model: Option<String>,
    /// Name of the environment variable holding the API key. The key itself is
    /// never persisted in the config file.
    #[serde(default)]
    pub api_key_env: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ServerConfig {
    pub addr: String,
    pub static_dir: Option<PathBuf>,
    /// Optional CORS origin for browser clients not using the dev proxy.
    pub cors_origin: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SecurityConfig {
    /// Role granted to unauthenticated callers: viewer, operator, admin or
    /// `none` to require a token for every remote API call.
    pub anonymous_role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct StorageConfig {
    /// Maximum events returned by `list_events` in one call.
    pub event_history: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ExternalBackendConfig {
    pub id: String,
    /// `process` or `remote`.
    pub strategy: String,
    /// Executable path (process) or `host:port` (remote).
    pub endpoint: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

fn default_true() -> bool {
    true
}

pub fn default_workers() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 8))
        .unwrap_or(2)
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            level: "info".to_string(),
        }
    }
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            workers: default_workers(),
            task_timeout_ms: 30_000,
        }
    }
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            command: None,
            args: Vec::new(),
            timeout_ms: 30_000,
            session_window: 20,
            fallback_to_rules: true,
            base_url: None,
            model: None,
            api_key_env: None,
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: "127.0.0.1:8787".to_string(),
            static_dir: None,
            cors_origin: None,
        }
    }
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            anonymous_role: "operator".to_string(),
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            event_history: 1000,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            data_dir: default_data_dir(),
            path: None,
            logging: LoggingConfig::default(),
            scheduler: SchedulerConfig::default(),
            routing: RoutingConfig::default(),
            ai: AiConfig::default(),
            server: ServerConfig::default(),
            security: SecurityConfig::default(),
            storage: StorageConfig::default(),
            external_backends: Vec::new(),
        }
    }
}

impl Config {
    /// Default data directory: `WOR_DATA_DIR`, else `<home>/.wor`, else
    /// `./.wor` when no home directory can be determined.
    pub fn default_data_dir() -> PathBuf {
        default_data_dir()
    }

    /// Load the effective configuration.
    ///
    /// * `config_path` – explicit config file (overrides `WOR_CONFIG`).
    /// * `data_dir_override` – explicit data directory (overrides `WOR_DATA_DIR`).
    ///
    /// A missing config file is not an error: defaults are used and the path
    /// is remembered so `config set` / `save` can create the file.
    pub fn load(
        config_path: Option<&Path>,
        data_dir_override: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        let data_dir = data_dir_override
            .map(Path::to_path_buf)
            .or_else(|| env_non_empty("WOR_DATA_DIR").map(PathBuf::from))
            .unwrap_or_else(default_data_dir);

        let path = config_path
            .map(Path::to_path_buf)
            .or_else(|| env_non_empty("WOR_CONFIG").map(PathBuf::from))
            .unwrap_or_else(|| data_dir.join("config.json"));

        let mut config = if path.exists() {
            Self::read_file(&path)?
        } else {
            Config::default()
        };
        config.data_dir = data_dir;
        config.path = Some(path);
        config.apply_env()?;
        config.validate()?;
        Ok(config)
    }

    /// Load a config file, or return defaults if it does not exist. The
    /// returned config remembers `path` for later `save()` calls.
    pub fn load_file(path: &Path) -> Result<Self, ConfigError> {
        let mut config = if path.exists() {
            Self::read_file(path)?
        } else {
            Config::default()
        };
        config.path = Some(path.to_path_buf());
        config.validate()?;
        Ok(config)
    }

    fn read_file(path: &Path) -> Result<Self, ConfigError> {
        let text = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        serde_json::from_str(&text).map_err(|err| ConfigError::Parse {
            path: path.to_path_buf(),
            message: err.to_string(),
        })
    }

    /// Apply environment overrides on top of file/default values.
    pub fn apply_env(&mut self) -> Result<(), ConfigError> {
        if let Some(level) = env_non_empty("WOR_LOG_LEVEL") {
            self.logging.level = level.to_ascii_lowercase();
        }
        if let Some(addr) = env_non_empty("WOR_API_ADDR") {
            self.server.addr = addr;
        }
        if let Some(dir) = env_non_empty("WOR_STATIC_DIR") {
            self.server.static_dir = Some(PathBuf::from(dir));
        }
        if let Some(origin) = env_non_empty("WOR_CORS_ORIGIN") {
            self.server.cors_origin = Some(origin);
        }
        if let Some(role) = env_non_empty("WOR_ANONYMOUS_ROLE") {
            self.security.anonymous_role = role.to_ascii_lowercase();
        }
        if let Some(enabled) = env_non_empty("WOR_AI_ENABLED") {
            self.ai.enabled =
                parse_bool_str(&enabled).ok_or_else(|| ConfigError::InvalidValue {
                    key: "WOR_AI_ENABLED".to_string(),
                    message: format!("expected true/false, got '{enabled}'"),
                })?;
        }
        if let Some(command) = env_non_empty("WOR_AI_COMMAND") {
            self.ai.command = Some(command);
            self.ai.enabled = true;
        }
        if let Some(base_url) = env_non_empty("WOR_AI_BASE_URL") {
            self.ai.base_url = Some(base_url);
        }
        if let Some(model) = env_non_empty("WOR_AI_MODEL") {
            self.ai.model = Some(model);
        }
        if let Some(key_env) = env_non_empty("WOR_AI_API_KEY_ENV") {
            self.ai.api_key_env = Some(key_env);
        }
        Ok(())
    }

    /// Validate semantic constraints. Called by `load` and before saving.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.scheduler.workers == 0 || self.scheduler.workers > 64 {
            return Err(ConfigError::Validation(format!(
                "scheduler.workers must be between 1 and 64 (got {})",
                self.scheduler.workers
            )));
        }
        if self.scheduler.task_timeout_ms == 0 || self.scheduler.task_timeout_ms > 3_600_000 {
            return Err(ConfigError::Validation(format!(
                "scheduler.task_timeout_ms must be between 1 and 3600000 (got {})",
                self.scheduler.task_timeout_ms
            )));
        }
        if !["error", "warn", "info", "debug", "trace"].contains(&self.logging.level.as_str()) {
            return Err(ConfigError::Validation(format!(
                "logging.level must be one of error, warn, info, debug, trace (got '{}')",
                self.logging.level
            )));
        }
        if self.server.addr.parse::<std::net::SocketAddr>().is_err() {
            return Err(ConfigError::Validation(format!(
                "server.addr must be a socket address like 127.0.0.1:8787 (got '{}')",
                self.server.addr
            )));
        }
        if !["viewer", "operator", "admin", "none"].contains(&self.security.anonymous_role.as_str())
        {
            return Err(ConfigError::Validation(format!(
                "security.anonymous_role must be viewer, operator, admin or none (got '{}')",
                self.security.anonymous_role
            )));
        }
        if self.ai.enabled {
            if self.ai.timeout_ms < 100 || self.ai.timeout_ms > 600_000 {
                return Err(ConfigError::Validation(format!(
                    "ai.timeout_ms must be between 100 and 600000 (got {})",
                    self.ai.timeout_ms
                )));
            }
            if self.ai.session_window == 0 || self.ai.session_window > 200 {
                return Err(ConfigError::Validation(format!(
                    "ai.session_window must be between 1 and 200 (got {})",
                    self.ai.session_window
                )));
            }
            if let Some(command) = &self.ai.command
                && command.trim().is_empty()
            {
                return Err(ConfigError::Validation(
                    "ai.command must not be empty when set".to_string(),
                ));
            }
            if let Some(base_url) = &self.ai.base_url
                && !(base_url.starts_with("http://") || base_url.starts_with("https://"))
            {
                return Err(ConfigError::Validation(
                    "ai.base_url must start with http:// or https://".to_string(),
                ));
            }
            if let Some(model) = &self.ai.model
                && model.trim().is_empty()
            {
                return Err(ConfigError::Validation(
                    "ai.model must not be empty when set".to_string(),
                ));
            }
        }
        if self.storage.event_history == 0 {
            return Err(ConfigError::Validation(
                "storage.event_history must be at least 1".to_string(),
            ));
        }
        for (capability, backend) in &self.routing.preferred {
            if Capability::new(capability).is_err() {
                return Err(ConfigError::Validation(format!(
                    "routing.preferred key '{capability}' is not a valid capability"
                )));
            }
            if backend.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "routing.preferred.{capability} must name a backend"
                )));
            }
        }
        for backend in &self.external_backends {
            if backend.id.trim().is_empty() {
                return Err(ConfigError::Validation(
                    "external backend id must not be empty".to_string(),
                ));
            }
            if !["process", "remote"].contains(&backend.strategy.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "external backend '{}' has unknown strategy '{}' (expected process or remote)",
                    backend.id, backend.strategy
                )));
            }
            if backend.endpoint.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "external backend '{}' must define an endpoint",
                    backend.id
                )));
            }
        }
        Ok(())
    }

    /// Serialize the config without runtime-only fields (`data_dir`, `path`).
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Persist to the remembered path, or `<data_dir>/config.json`.
    pub fn save(&self) -> Result<(), ConfigError> {
        let path = self
            .path
            .clone()
            .unwrap_or_else(|| self.data_dir.join("config.json"));
        self.save_to(&path)?;
        Ok(())
    }

    /// Atomically write the config to `path`.
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| ConfigError::Serialization(e.to_string()))?;
        write_atomic(path, json.as_bytes())
    }

    /// Read a config value by dotted key.
    pub fn get_value(&self, key: &str) -> Result<Value, ConfigError> {
        if let Some(cap) = key.strip_prefix("routing.preferred.") {
            return Ok(self
                .routing
                .preferred
                .get(cap)
                .map(|v| Value::String(v.clone()))
                .unwrap_or(Value::Null));
        }
        let value = match key {
            "data_dir" => Value::String(self.data_dir.display().to_string()),
            "config_path" => Value::String(
                self.path
                    .clone()
                    .unwrap_or_else(|| self.data_dir.join("config.json"))
                    .display()
                    .to_string(),
            ),
            "logging.level" => Value::String(self.logging.level.clone()),
            "scheduler.workers" => Value::from(self.scheduler.workers),
            "scheduler.task_timeout_ms" => Value::from(self.scheduler.task_timeout_ms),
            "ai.enabled" => Value::Bool(self.ai.enabled),
            "ai.command" => self
                .ai
                .command
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            "ai.args" => Value::Array(self.ai.args.iter().cloned().map(Value::String).collect()),
            "ai.timeout_ms" => Value::from(self.ai.timeout_ms),
            "ai.session_window" => Value::from(self.ai.session_window),
            "ai.fallback_to_rules" => Value::Bool(self.ai.fallback_to_rules),
            "ai.base_url" => self
                .ai
                .base_url
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            "ai.model" => self
                .ai
                .model
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            "ai.api_key_env" => self
                .ai
                .api_key_env
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            "server.addr" => Value::String(self.server.addr.clone()),
            "server.static_dir" => self
                .server
                .static_dir
                .clone()
                .map(|p| Value::String(p.display().to_string()))
                .unwrap_or(Value::Null),
            "server.cors_origin" => self
                .server
                .cors_origin
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
            "security.anonymous_role" => Value::String(self.security.anonymous_role.clone()),
            "storage.event_history" => Value::from(self.storage.event_history),
            _ => return Err(ConfigError::UnknownKey(key.to_string())),
        };
        Ok(value)
    }

    /// Update a config value from its string form, validating the result.
    pub fn set_value(&mut self, key: &str, raw: &str) -> Result<Value, ConfigError> {
        let mut candidate = self.clone();
        let display_value = match key {
            "logging.level" => {
                let value = raw.trim().to_ascii_lowercase();
                candidate.logging.level = value.clone();
                Value::String(value)
            }
            "scheduler.workers" => {
                let value = parse_usize(key, raw)?;
                candidate.scheduler.workers = value;
                Value::from(value)
            }
            "scheduler.task_timeout_ms" => {
                let value = parse_u64(key, raw)?;
                candidate.scheduler.task_timeout_ms = value;
                Value::from(value)
            }
            "ai.enabled" => {
                let value =
                    parse_bool_str(raw.trim()).ok_or_else(|| ConfigError::InvalidValue {
                        key: key.to_string(),
                        message: format!("expected true or false, got '{raw}'"),
                    })?;
                candidate.ai.enabled = value;
                Value::Bool(value)
            }
            "ai.command" => {
                let value = raw.trim();
                candidate.ai.command = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                candidate
                    .ai
                    .command
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            }
            "ai.args" => {
                let parsed: Value =
                    serde_json::from_str(raw).map_err(|e| ConfigError::InvalidValue {
                        key: key.to_string(),
                        message: format!("expected a JSON array of strings: {e}"),
                    })?;
                let arr = parsed.as_array().ok_or_else(|| ConfigError::InvalidValue {
                    key: key.to_string(),
                    message: "expected a JSON array of strings".to_string(),
                })?;
                let mut args = Vec::with_capacity(arr.len());
                for item in arr {
                    let s = item.as_str().ok_or_else(|| ConfigError::InvalidValue {
                        key: key.to_string(),
                        message: "all ai.args entries must be strings".to_string(),
                    })?;
                    args.push(s.to_string());
                }
                candidate.ai.args = args;
                Value::Array(
                    candidate
                        .ai
                        .args
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                )
            }
            "ai.timeout_ms" => {
                let value = parse_u64(key, raw)?;
                candidate.ai.timeout_ms = value;
                Value::from(value)
            }
            "ai.session_window" => {
                let value = parse_usize(key, raw)?;
                candidate.ai.session_window = value;
                Value::from(value)
            }
            "ai.fallback_to_rules" => {
                let value =
                    parse_bool_str(raw.trim()).ok_or_else(|| ConfigError::InvalidValue {
                        key: key.to_string(),
                        message: format!("expected true or false, got '{raw}'"),
                    })?;
                candidate.ai.fallback_to_rules = value;
                Value::Bool(value)
            }
            "ai.base_url" => {
                let value = raw.trim();
                candidate.ai.base_url = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                candidate
                    .ai
                    .base_url
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            }
            "ai.model" => {
                let value = raw.trim();
                candidate.ai.model = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                candidate
                    .ai
                    .model
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            }
            "ai.api_key_env" => {
                let value = raw.trim();
                candidate.ai.api_key_env = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                candidate
                    .ai
                    .api_key_env
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            }
            "server.addr" => {
                let value = raw.trim().to_string();
                candidate.server.addr = value.clone();
                Value::String(value)
            }
            "server.static_dir" => {
                let value = raw.trim();
                candidate.server.static_dir = if value.is_empty() {
                    None
                } else {
                    Some(PathBuf::from(value))
                };
                candidate
                    .server
                    .static_dir
                    .clone()
                    .map(|p| Value::String(p.display().to_string()))
                    .unwrap_or(Value::Null)
            }
            "server.cors_origin" => {
                let value = raw.trim();
                candidate.server.cors_origin = if value.is_empty() {
                    None
                } else {
                    Some(value.to_string())
                };
                candidate
                    .server
                    .cors_origin
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            }
            "security.anonymous_role" => {
                let value = raw.trim().to_ascii_lowercase();
                candidate.security.anonymous_role = value.clone();
                Value::String(value)
            }
            "storage.event_history" => {
                let value = parse_usize(key, raw)?;
                candidate.storage.event_history = value;
                Value::from(value)
            }
            _ => {
                if let Some(cap) = key.strip_prefix("routing.preferred.") {
                    Capability::new(cap).map_err(|e| ConfigError::InvalidValue {
                        key: key.to_string(),
                        message: e.to_string(),
                    })?;
                    let backend = raw.trim();
                    if backend.is_empty() {
                        candidate.routing.preferred.remove(cap);
                        Value::Null
                    } else {
                        candidate
                            .routing
                            .preferred
                            .insert(cap.to_string(), backend.to_string());
                        Value::String(backend.to_string())
                    }
                } else {
                    return Err(ConfigError::UnknownKey(key.to_string()));
                }
            }
        };
        candidate.validate()?;
        *self = candidate;
        Ok(display_value)
    }
}

fn default_data_dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    match home {
        Some(home) if !home.as_os_str().is_empty() => home.join(".wor"),
        _ => PathBuf::from(".wor"),
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

fn parse_bool_str(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn parse_usize(key: &str, raw: &str) -> Result<usize, ConfigError> {
    raw.trim()
        .parse::<usize>()
        .map_err(|e| ConfigError::InvalidValue {
            key: key.to_string(),
            message: format!("expected a non-negative integer: {e}"),
        })
}

fn parse_u64(key: &str, raw: &str) -> Result<u64, ConfigError> {
    raw.trim()
        .parse::<u64>()
        .map_err(|e| ConfigError::InvalidValue {
            key: key.to_string(),
            message: format!("expected a non-negative integer: {e}"),
        })
}

/// Write `bytes` atomically by writing a sibling temp file and renaming it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp, bytes).map_err(|source| ConfigError::Io {
        path: tmp.clone(),
        source,
    })?;
    fs::rename(&tmp, path).map_err(|source| ConfigError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
}

/// Convenience: validate that a string is a known role or `none`.
pub fn parse_optional_role(raw: &str) -> Result<Option<Role>, String> {
    if raw.eq_ignore_ascii_case("none") {
        Ok(None)
    } else {
        Role::parse(raw).map(Some).ok_or_else(|| {
            format!("unknown role '{raw}' (expected viewer, operator, admin or none)")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let cfg = Config::default();
        cfg.validate().unwrap();
        assert_eq!(cfg.scheduler.task_timeout_ms, 30_000);
        assert_eq!(cfg.server.addr, "127.0.0.1:8787");
        assert!(!cfg.ai.enabled);
        assert_eq!(cfg.security.anonymous_role, "operator");
    }

    #[test]
    fn load_missing_file_returns_defaults_with_paths() {
        let dir = tempfile::tempdir().unwrap();
        let data_dir = dir.path().join("data");
        let config_path = data_dir.join("config.json");
        let cfg = Config::load(Some(&config_path), Some(&data_dir)).unwrap();
        assert_eq!(cfg.data_dir, data_dir);
        assert_eq!(cfg.path.as_deref(), Some(config_path.as_path()));
        assert_eq!(cfg.to_json().get("data_dir"), None);
    }

    #[test]
    fn save_and_reload_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let mut cfg = Config::load(Some(&path), Some(dir.path())).unwrap();
        cfg.set_value("scheduler.workers", "3").unwrap();
        cfg.set_value("scheduler.task_timeout_ms", "12345").unwrap();
        cfg.set_value("ai.command", "planner").unwrap();
        cfg.set_value("ai.args", r#"["--flag", "value"]"#).unwrap();
        cfg.set_value("server.cors_origin", "http://localhost:5173")
            .unwrap();
        cfg.save().unwrap();

        let loaded = Config::load(Some(&path), Some(dir.path())).unwrap();
        assert_eq!(loaded.scheduler.workers, 3);
        assert_eq!(loaded.scheduler.task_timeout_ms, 12_345);
        assert_eq!(loaded.ai.command.as_deref(), Some("planner"));
        assert_eq!(loaded.ai.args, vec!["--flag", "value"]);
        assert_eq!(
            loaded.server.cors_origin.as_deref(),
            Some("http://localhost:5173")
        );
    }

    #[test]
    fn set_value_validates_and_rejects_unknown_keys() {
        let mut cfg = Config::default();
        assert!(matches!(
            cfg.set_value("scheduler.workers", "0"),
            Err(ConfigError::Validation(_))
        ));
        assert!(cfg.set_value("scheduler.workers", "abc").is_err());
        assert!(matches!(
            cfg.set_value("nope.key", "1"),
            Err(ConfigError::UnknownKey(_))
        ));
        assert!(cfg.set_value("server.addr", "not-an-addr").is_err());
        assert!(cfg.set_value("security.anonymous_role", "root").is_err());
        // Failed updates leave the config untouched.
        assert_eq!(cfg.scheduler.workers, Config::default().scheduler.workers);
    }

    #[test]
    fn routing_preference_can_be_set_and_cleared() {
        let mut cfg = Config::default();
        cfg.set_value("routing.preferred.shell.exec", "process.shell")
            .unwrap();
        assert_eq!(
            cfg.get_value("routing.preferred.shell.exec").unwrap(),
            Value::String("process.shell".into())
        );
        cfg.set_value("routing.preferred.shell.exec", "").unwrap();
        assert_eq!(
            cfg.get_value("routing.preferred.shell.exec").unwrap(),
            Value::Null
        );
        assert!(
            cfg.set_value("routing.preferred.not-a-capability", "x")
                .is_err()
        );
    }

    #[test]
    fn parse_optional_role_handles_none() {
        assert_eq!(parse_optional_role("none").unwrap(), None);
        assert_eq!(parse_optional_role("Admin").unwrap(), Some(Role::Admin));
        assert!(parse_optional_role("superuser").is_err());
    }
}
