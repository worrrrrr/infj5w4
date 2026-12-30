//! OpenAI-compatible chat completions client used by the `chat` command.
//!
//! Works with providers exposing `/chat/completions` such as Groq, Gemini's
//! OpenAI compatibility endpoint, DeepSeek, OpenRouter and OpenAI itself.

use serde_json::{Value, json};
use std::time::Duration;
use wor_config::AiConfig;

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

/// Send a chat completion request. `messages` are `(role, content)` pairs.
pub fn complete(config: &AiConfig, messages: &[(String, String)]) -> Result<String, String> {
    if !chat_configured(config) {
        return Err(
            "AI chat is not configured: set ai.base_url, ai.model and an API key env var"
                .to_string(),
        );
    }
    let base_url = config.base_url.as_deref().unwrap_or("").trim();
    let model = config.model.as_deref().unwrap_or("").trim();
    let api_key = resolve_api_key(config)?;
    let payload = json!({
        "model": model,
        "messages": messages.iter().map(|(role, content)| json!({
            "role": role,
            "content": content,
        })).collect::<Vec<_>>(),
    });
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
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(500).collect();
            Err(format!("AI provider returned HTTP {code}: {text}"))
        }
        Err(err) => Err(format!("AI request failed: {err}")),
    }
}
