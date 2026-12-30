//! OpenAI-compatible chat completions client used by the `chat` and `models`
//! commands.
//!
//! Works with providers exposing `/chat/completions` and `/models` such as
//! Groq, Gemini's OpenAI compatibility endpoint, DeepSeek, OpenRouter and
//! OpenAI itself.

use serde_json::{Value, json};
use std::time::Duration;
use wor_config::AiConfig;

/// Per-request model options. Empty fields fall back to the configured defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChatOptions {
    /// Model id override for this request.
    pub model: Option<String>,
    /// Optional reasoning effort (e.g. `low`, `medium`, `high`).
    pub reasoning_effort: Option<String>,
}

pub fn chat_configured(config: &AiConfig) -> bool {
    config
        .base_url
        .as_deref()
        .is_some_and(|value| !value.trim().is_empty())
        && config
            .model
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
}

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub fn resolve_api_key(config: &AiConfig) -> Result<String, String> {
    if let Some(name) = config
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return env_nonempty(name).ok_or_else(|| {
            format!("environment variable '{name}' is not set (configured by ai.api_key_env)")
        });
    }
    if let Some(key) = env_nonempty("WOR_AI_API_KEY") {
        return Ok(key);
    }
    let base = config
        .base_url
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let candidates: &[&str] = if base.contains("groq.com") {
        &["GROQ_API_KEY"]
    } else if base.contains("generativelanguage.googleapis.com") {
        &["GEMINI_API_KEY"]
    } else if base.contains("deepseek") {
        &["DEEPSEEK_API_KEY"]
    } else if base.contains("openrouter") {
        &["OPENROUTER_API_KEY"]
    } else {
        &["OPENAI_API_KEY"]
    };
    for candidate in candidates {
        if let Some(key) = env_nonempty(candidate) {
            return Ok(key);
        }
    }
    Err("AI API key not found: set WOR_AI_API_KEY or configure ai.api_key_env".to_string())
}

/// Derive the model catalog endpoint from the chat completions endpoint.
///
/// `.../v1/chat/completions` becomes `.../v1/models`; an endpoint without the
/// `chat/completions` suffix gets `/models` appended.
pub fn models_url(config: &AiConfig) -> Option<String> {
    let base = config.base_url.as_deref()?.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    if let Some(prefix) = base.strip_suffix("/chat/completions") {
        return Some(format!("{prefix}/models"));
    }
    Some(format!("{base}/models"))
}

fn extract_content(value: &Value) -> Option<String> {
    let content = value
        .get("choices")?
        .as_array()?
        .first()?
        .get("message")?
        .get("content")?;
    if let Some(text) = content.as_str() {
        return Some(text.to_string());
    }
    if let Some(parts) = content.as_array() {
        let text = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("");
        if !text.is_empty() {
            return Some(text);
        }
    }
    None
}

fn http_error(code: u16, response: ureq::Response) -> String {
    let text = response.into_string().unwrap_or_default();
    let text: String = text.chars().take(500).collect();
    format!("AI provider returned HTTP {code}: {text}")
}

/// Fetch the model catalog from the configured provider.
pub fn list_models(config: &AiConfig) -> Result<Vec<String>, String> {
    let url = models_url(config).ok_or_else(|| {
        "AI chat is not configured: set ai.base_url, ai.model and an API key env var".to_string()
    })?;
    let api_key = resolve_api_key(config)?;
    let timeout = Duration::from_millis(config.timeout_ms.clamp(1000, 600_000));
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let response = agent
        .get(&url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .call();
    let value: Value = match response {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("AI provider returned invalid JSON: {err}"))?,
        Err(ureq::Error::Status(code, response)) => return Err(http_error(code, response)),
        Err(err) => return Err(format!("AI model list request failed: {err}")),
    };
    let rows = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| format!("AI provider model list had no 'data' array: {value}"))?;
    let mut models: Vec<String> = rows
        .iter()
        .filter_map(|row| {
            row.get("id")
                .and_then(Value::as_str)
                .or_else(|| row.as_str())
                .map(|id| id.trim().to_string())
                .filter(|id| !id.is_empty())
        })
        .collect();
    models.sort_by_key(|id| id.to_lowercase());
    models.dedup();
    Ok(models)
}

/// Send a chat completion request using the configured model.
pub fn complete(config: &AiConfig, messages: &[(String, String)]) -> Result<String, String> {
    complete_with(config, messages, &ChatOptions::default())
}

/// Send a chat completion request with a per-request model override and
/// optional reasoning effort. `messages` are `(role, content)` pairs.
pub fn complete_with(
    config: &AiConfig,
    messages: &[(String, String)],
    options: &ChatOptions,
) -> Result<String, String> {
    if !chat_configured(config) {
        return Err(
            "AI chat is not configured: set ai.base_url, ai.model and an API key env var"
                .to_string(),
        );
    }
    let base_url = config.base_url.as_deref().unwrap_or("").trim();
    let configured_model = config.model.as_deref().unwrap_or("").trim();
    let model = options
        .model
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or(configured_model);
    let api_key = resolve_api_key(config)?;
    let mut payload = json!({
        "model": model,
        "messages": messages.iter().map(|(role, content)| json!({
            "role": role,
            "content": content,
        })).collect::<Vec<_>>(),
    });
    if let Some(effort) = options
        .reasoning_effort
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("auto"))
    {
        payload["reasoning_effort"] = json!(effort);
    }
    let body = serde_json::to_string(&payload)
        .map_err(|err| format!("failed to encode AI request: {err}"))?;
    let timeout = Duration::from_millis(config.timeout_ms.clamp(1000, 600_000));
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let response = agent
        .post(base_url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .set("Content-Type", "application/json")
        .send_string(&body);
    match response {
        Ok(response) => {
            let value: Value = response
                .into_json()
                .map_err(|err| format!("AI provider returned invalid JSON: {err}"))?;
            extract_content(&value)
                .ok_or_else(|| format!("AI provider response had no message content: {value}"))
        }
        Err(ureq::Error::Status(code, response)) => Err(http_error(code, response)),
        Err(err) => Err(format!("AI request failed: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_models_url_from_chat_endpoint() {
        let mut config = AiConfig::default();
        assert_eq!(models_url(&config), None);
        config.base_url = Some("https://api.groq.com/openai/v1/chat/completions".to_string());
        assert_eq!(
            models_url(&config).unwrap(),
            "https://api.groq.com/openai/v1/models"
        );
        config.base_url = Some("https://example.test/v1/".to_string());
        assert_eq!(
            models_url(&config).unwrap(),
            "https://example.test/v1/models"
        );
    }
}
