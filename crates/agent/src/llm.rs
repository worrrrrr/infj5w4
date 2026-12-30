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
    /// Image data URLs (`data:image/png;base64,...`) sent as vision content
    /// parts on the final user message.
    #[serde(default)]
    pub images: Vec<String>,
}

/// Token usage reported by an OpenAI-compatible provider response.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
}

/// Extract `usage` from a chat completion response, accepting both
/// `prompt_tokens`/`completion_tokens` and `input_tokens`/`output_tokens`.
pub fn extract_usage(value: &Value) -> Option<TokenUsage> {
    let usage = value.get("usage")?;
    if !usage.is_object() {
        return None;
    }
    let prompt = usage
        .get("prompt_tokens")
        .or_else(|| usage.get("input_tokens"))
        .and_then(Value::as_u64);
    let completion = usage
        .get("completion_tokens")
        .or_else(|| usage.get("output_tokens"))
        .and_then(Value::as_u64);
    let total = usage
        .get("total_tokens")
        .and_then(Value::as_u64)
        .or_else(|| match (prompt, completion) {
            (Some(prompt), Some(completion)) => Some(prompt + completion),
            _ => None,
        });
    if prompt.is_none() && completion.is_none() && total.is_none() {
        return None;
    }
    Some(TokenUsage {
        prompt_tokens: prompt.unwrap_or(0),
        completion_tokens: completion.unwrap_or(0),
        total_tokens: total.unwrap_or(0),
    })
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

/// Derived image generation result with raw bytes (kept out of serialization).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GeneratedImage {
    pub model: String,
    pub prompt: String,
    pub size: String,
    pub mime: String,
    pub bytes: usize,
    pub data_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised_prompt: Option<String>,
    #[serde(skip)]
    pub raw: Vec<u8>,
}

/// Derive the image generations endpoint from the chat completions endpoint.
///
/// `.../v1/chat/completions` becomes `.../v1/images/generations`; an endpoint
/// ending in `/v1` gets `/images/generations` appended. `None` when invalid.
pub fn images_url(config: &AiConfig) -> Option<String> {
    let base = config.base_url.as_deref()?.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    if let Some(prefix) = base.strip_suffix("/chat/completions") {
        return Some(format!("{prefix}/images/generations"));
    }
    if base.ends_with("/v1") {
        return Some(format!("{base}/images/generations"));
    }
    None
}

fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn decode_image_base64(raw: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    let trimmed = raw.trim();
    let payload = match trimmed.find(";base64,") {
        Some(index) if trimmed.starts_with("data:image/") => &trimmed[index + 8..],
        _ => trimmed,
    };
    let compact: String = payload.chars().filter(|ch| !ch.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(compact.as_bytes())
        .map_err(|err| format!("provider returned invalid base64 image data: {err}"))
}

fn fetch_image_url(url: &str, timeout: Duration) -> Result<Vec<u8>, String> {
    const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
    let lower = url.trim().to_ascii_lowercase();
    if lower.starts_with("data:image/") {
        let payload = url
            .split_once(";base64,")
            .map(|(_, data)| data)
            .ok_or_else(|| "image data URL must be base64 encoded".to_string())?;
        return decode_image_base64(payload);
    }
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "image URL must start with http://, https:// or data:image/: {url}"
        ));
    }
    use std::io::Read as _;
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let response = match agent.get(url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => return Err(http_error(code, response)),
        Err(err) => return Err(format!("image download failed: {err}")),
    };
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((MAX_IMAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("failed to read downloaded image: {err}"))?;
    if bytes.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "downloaded image exceeds the {MAX_IMAGE_BYTES} byte limit"
        ));
    }
    Ok(bytes)
}

/// Generate an image through an OpenAI-compatible `/images/generations`
/// provider. Accepts `b64_json` responses, image URLs and data URLs.
pub fn generate_image(
    config: &AiConfig,
    prompt: &str,
    model_override: Option<&str>,
    size_override: Option<&str>,
) -> Result<GeneratedImage, String> {
    use base64::Engine as _;
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return Err("image prompt must not be empty".to_string());
    }
    if prompt.chars().count() > 4_000 {
        return Err("image prompt is too long (maximum 4000 characters)".to_string());
    }
    if !chat_configured(config) {
        return Err(
            "AI provider is not configured: set ai.base_url, ai.model, ai.api_key_env and ai.enabled=true"
                .to_string(),
        );
    }
    let url = images_url(config).ok_or_else(|| {
        "cannot derive image endpoint from ai.base_url: expected an OpenAI-compatible '.../chat/completions' or '.../v1' URL"
            .to_string()
    })?;
    let size = size_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("1024x1024")
        .to_string();
    let size_parts: Vec<&str> = size.split('x').collect();
    let valid_size = size_parts.len() == 2
        && size_parts.iter().all(|part| {
            part.parse::<u32>()
                .is_ok_and(|value| (64..=4096).contains(&value))
        });
    if !valid_size {
        return Err(format!(
            "invalid image size '{size}': expected WIDTHxHEIGHT, e.g. 1024x1024"
        ));
    }
    let model = model_override
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| config.model.clone())
        .unwrap_or_default();
    let api_key = resolve_api_key(config)?;
    let timeout = Duration::from_millis(config.timeout_ms.clamp(1000, 600_000));
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let payload = json!({
        "model": model,
        "prompt": prompt,
        "size": size,
        "n": 1,
        "response_format": "b64_json"
    });
    let response = agent
        .post(&url)
        .set("Authorization", &format!("Bearer {api_key}"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&payload.to_string());
    let value: Value = match response {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("image provider returned invalid JSON: {err}"))?,
        Err(ureq::Error::Status(code, response)) => return Err(http_error(code, response)),
        Err(err) => return Err(format!("image generation request failed: {err}")),
    };
    let first = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .ok_or_else(|| format!("image provider response had no 'data' entries: {value}"))?;
    let raw = if let Some(encoded) = first.get("b64_json").and_then(Value::as_str) {
        decode_image_base64(encoded)?
    } else if let Some(image_url) = first.get("url").and_then(Value::as_str) {
        fetch_image_url(image_url, timeout)?
    } else {
        return Err(format!(
            "image provider response had neither 'b64_json' nor 'url': {first}"
        ));
    };
    if raw.is_empty() {
        return Err("image provider returned no image bytes".to_string());
    }
    let mime = image_mime(&raw).ok_or_else(|| {
        "image provider returned data that is not a PNG, JPEG, GIF or WebP image".to_string()
    })?;
    Ok(GeneratedImage {
        model,
        prompt: prompt.to_string(),
        size,
        mime: mime.to_string(),
        bytes: raw.len(),
        data_url: format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&raw)
        ),
        revised_prompt: first
            .get("revised_prompt")
            .and_then(Value::as_str)
            .map(str::to_string),
        raw,
    })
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
    complete_with_usage(config, messages, options).map(|(reply, _usage)| reply)
}

/// Like [`complete_with`] but also returns token usage when the provider
/// includes a `usage` object in its response.
pub fn complete_with_usage(
    config: &AiConfig,
    messages: &[(String, String)],
    options: &ChatOptions,
) -> Result<(String, Option<TokenUsage>), String> {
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
    let images: Vec<&String> = options
        .images
        .iter()
        .filter(|image| !image.trim().is_empty())
        .collect();
    let last_index = messages.len().saturating_sub(1);
    let payload_messages: Vec<Value> = messages
        .iter()
        .enumerate()
        .map(|(index, (role, content))| {
            if index == last_index && role == "user" && !images.is_empty() {
                let mut parts = vec![json!({"type": "text", "text": content})];
                for image in &images {
                    parts.push(json!({
                        "type": "image_url",
                        "image_url": {"url": image}
                    }));
                }
                json!({"role": role, "content": parts})
            } else {
                json!({"role": role, "content": content})
            }
        })
        .collect();
    let mut payload = json!({
        "model": model,
        "messages": payload_messages,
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
            let usage = extract_usage(&value);
            let content = extract_content(&value)
                .ok_or_else(|| format!("AI provider response had no message content: {value}"))?;
            Ok((content, usage))
        }
        Err(ureq::Error::Status(code, response)) => Err(http_error(code, response)),
        Err(err) => Err(format!("AI request failed: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_token_usage_from_provider_variants() {
        let openai = serde_json::json!({
            "usage": {"prompt_tokens": 10, "completion_tokens": 4, "total_tokens": 14}
        });
        let usage = extract_usage(&openai).unwrap();
        assert_eq!(
            (
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.total_tokens
            ),
            (10, 4, 14)
        );

        // Providers using input/output aliases without total_tokens.
        let alias = serde_json::json!({"usage": {"input_tokens": 3, "output_tokens": 5}});
        let usage = extract_usage(&alias).unwrap();
        assert_eq!(
            (
                usage.prompt_tokens,
                usage.completion_tokens,
                usage.total_tokens
            ),
            (3, 5, 8)
        );

        assert!(extract_usage(&serde_json::json!({})).is_none());
        assert!(extract_usage(&serde_json::json!({"usage": {}})).is_none());
    }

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
