//! Semantic session search over message content using embeddings.
//!
//! Two providers are supported:
//! - `local` (default): deterministic feature-hashed word + character-trigram
//!   vectors (128 dimensions, L2-normalized) — no network or model needed.
//! - `remote`: OpenAI-compatible `POST /embeddings` endpoint derived from
//!   `ai.base_url` with a caller-supplied embedding model id.

use crate::Core;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use wor_config::AiConfig;

pub const EMBEDDING_DIM: usize = 128;
const MAX_SNIPPET_CHARS: usize = 180;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSearchHit {
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub score: f64,
    pub snippet: String,
    pub role: String,
    pub timestamp_ms: i64,
    pub matched_by: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSearchResult {
    pub query: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub limit: usize,
    #[serde(default)]
    pub min_score: f64,
    pub candidates: usize,
    pub results: Vec<SessionSearchHit>,
    pub generated_at_ms: i64,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn add_feature(vector: &mut [f32], feature: &str, weight: f32) {
    let index = (fnv1a(feature.as_bytes()) as usize) % vector.len();
    vector[index] += weight;
}

/// Local deterministic embedding: word tokens (weight 2) + character trigrams
/// (weight 1), hashed into 128 buckets and L2-normalized.
pub fn embed_local(text: &str) -> Vec<f32> {
    let lower = text.to_lowercase();
    let mut vector = vec![0.0f32; EMBEDDING_DIM];
    for token in lower
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
    {
        add_feature(&mut vector, &format!("w:{token}"), 2.0);
    }
    let chars: Vec<char> = lower.chars().filter(|ch| !ch.is_whitespace()).collect();
    for window in chars.windows(3) {
        let gram: String = window.iter().collect();
        add_feature(&mut vector, &format!("g:{gram}"), 1.0);
    }
    normalize(&mut vector);
    vector
}

fn normalize(vector: &mut [f32]) {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 0.0 {
        for value in vector.iter_mut() {
            *value /= norm;
        }
    }
}

/// Cosine similarity between two vectors (0 when either is zero/empty).
pub fn cosine_similarity(left: &[f32], right: &[f32]) -> f32 {
    if left.is_empty() || right.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut left_norm = 0.0f32;
    let mut right_norm = 0.0f32;
    for index in 0..left.len().min(right.len()) {
        dot += left[index] * right[index];
        left_norm += left[index] * left[index];
        right_norm += right[index] * right[index];
    }
    let denom = left_norm.sqrt() * right_norm.sqrt();
    if denom > 0.0 { dot / denom } else { 0.0 }
}

fn embeddings_url(config: &AiConfig) -> Option<String> {
    let base = config.base_url.as_deref()?.trim().trim_end_matches('/');
    if base.is_empty() {
        return None;
    }
    if let Some(prefix) = base.strip_suffix("/chat/completions") {
        return Some(format!("{prefix}/embeddings"));
    }
    if base.ends_with("/v1") {
        return Some(format!("{base}/embeddings"));
    }
    None
}

fn api_key(config: &AiConfig) -> Result<String, String> {
    let nonempty = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    if let Some(name) = config
        .api_key_env
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return nonempty(name).ok_or_else(|| {
            format!("environment variable '{name}' is not set (configured by ai.api_key_env)")
        });
    }
    if let Some(key) = nonempty("WOR_AI_API_KEY") {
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
        if let Some(key) = nonempty(candidate) {
            return Ok(key);
        }
    }
    Err("AI API key not found: set WOR_AI_API_KEY or configure ai.api_key_env".to_string())
}

fn parse_embedding(value: &Value) -> Result<Vec<f32>, String> {
    let items = value
        .as_array()
        .ok_or_else(|| "embedding entry is not an array of numbers".to_string())?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let number = item
            .as_f64()
            .ok_or_else(|| "embedding entry contains a non-numeric value".to_string())?;
        out.push(number as f32);
    }
    if out.is_empty() {
        return Err("embedding is empty".to_string());
    }
    Ok(out)
}

/// Request embeddings from an OpenAI-compatible `/embeddings` endpoint.
pub fn embed_remote(
    config: &AiConfig,
    model: &str,
    inputs: &[String],
) -> Result<Vec<Vec<f32>>, String> {
    let model = model.trim();
    if model.is_empty() {
        return Err("remote embeddings require --model=<embedding-model>".to_string());
    }
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let url = embeddings_url(config).ok_or_else(|| {
        "cannot derive embeddings endpoint from ai.base_url: expected an OpenAI-compatible '.../chat/completions' or '.../v1' URL"
            .to_string()
    })?;
    let key = api_key(config)?;
    let timeout = Duration::from_millis(config.timeout_ms.clamp(1000, 600_000));
    let agent = ureq::AgentBuilder::new().timeout(timeout).build();
    let payload = json!({"model": model, "input": inputs});
    let response = agent
        .post(&url)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_string(&payload.to_string());
    let value: Value = match response {
        Ok(response) => response
            .into_json()
            .map_err(|err| format!("embeddings provider returned invalid JSON: {err}"))?,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(300).collect();
            return Err(format!("embeddings provider returned HTTP {code}: {text}"));
        }
        Err(err) => return Err(format!("embeddings request failed: {err}")),
    };
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("embeddings response had no 'data' array: {value}"))?;
    let mut slots: Vec<Option<Vec<f32>>> = vec![None; inputs.len()];
    for (position, entry) in data.iter().enumerate() {
        let index = entry
            .get("index")
            .and_then(Value::as_u64)
            .map(|value| value as usize)
            .unwrap_or(position);
        let embedding = entry
            .get("embedding")
            .ok_or_else(|| "embeddings response entry has no 'embedding'".to_string())
            .and_then(parse_embedding)?;
        if index >= slots.len() {
            return Err(format!(
                "embeddings response index {index} is out of range for {} input(s)",
                inputs.len()
            ));
        }
        slots[index] = Some(embedding);
    }
    slots
        .into_iter()
        .enumerate()
        .map(|(index, slot)| {
            slot.ok_or_else(|| format!("embeddings response was missing index {index}"))
        })
        .collect()
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn snippet_from(collapsed: &str) -> String {
    if collapsed.chars().count() <= MAX_SNIPPET_CHARS {
        collapsed.to_string()
    } else {
        let mut out: String = collapsed.chars().take(MAX_SNIPPET_CHARS).collect();
        out.push('…');
        out
    }
}

fn local_words(text: &str) -> std::collections::HashSet<String> {
    text.to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

fn local_trigrams(text: &str) -> std::collections::HashSet<String> {
    let chars: Vec<char> = text
        .to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    chars
        .windows(3)
        .map(|window| window.iter().collect())
        .collect()
}

/// Local hashed embeddings can collide in 128 buckets; require at least one
/// real shared word or character trigram so pure hash collisions score 0.
fn local_has_overlap(query: &str, text: &str) -> bool {
    let query_words = local_words(query);
    let text_words = local_words(text);
    if query_words.iter().any(|word| text_words.contains(word)) {
        return true;
    }
    let query_grams = local_trigrams(query);
    let text_grams = local_trigrams(text);
    query_grams.iter().any(|gram| text_grams.contains(gram))
}

fn round4(value: f32) -> f64 {
    ((value as f64) * 10_000.0).round() / 10_000.0
}

/// Rank sessions by embedding similarity of their messages to `query`.
pub fn search_sessions(
    core: &Core,
    query: &str,
    limit: usize,
    provider: &str,
    model: Option<&str>,
    min_score: f64,
) -> Result<SessionSearchResult, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("search query must not be empty".to_string());
    }
    let provider = provider.trim().to_ascii_lowercase();
    if !matches!(provider.as_str(), "local" | "remote") {
        return Err(format!(
            "unsupported embeddings provider '{provider}': supported local, remote"
        ));
    }
    let remote_model = if provider == "remote" {
        Some(
            model
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "remote embeddings require --model=<embedding-model>".to_string())?
                .to_string(),
        )
    } else {
        None
    };
    let limit = limit.clamp(1, 50);
    struct Candidate {
        session: String,
        title: Option<String>,
        snippet: String,
        full_text: String,
        role: String,
        timestamp_ms: i64,
    }
    let mut candidates: Vec<Candidate> = Vec::new();
    for summary in core.context().sessions() {
        let Some(session) = core.context().session(&summary.id) else {
            continue;
        };
        for message in &session.messages {
            let text = message.content.trim();
            if text.is_empty() {
                continue;
            }
            let collapsed = collapse_whitespace(text);
            candidates.push(Candidate {
                session: session.id.clone(),
                title: session.title.clone(),
                snippet: snippet_from(&collapsed),
                full_text: collapsed,
                role: message.role.to_string(),
                timestamp_ms: message.timestamp_ms,
            });
        }
    }
    let candidate_count = candidates.len();
    let query_vector = if provider == "remote" {
        let config = core.config();
        let model = remote_model.as_deref().unwrap_or("");
        embed_remote(&config.ai, model, &[query.to_string()])?
            .into_iter()
            .next()
            .ok_or_else(|| "embeddings provider returned no query vector".to_string())?
    } else {
        embed_local(query)
    };
    let vectors: Vec<Vec<f32>> = if provider == "remote" {
        let config = core.config();
        let texts: Vec<String> = candidates
            .iter()
            .map(|item| item.full_text.clone())
            .collect();
        embed_remote(&config.ai, remote_model.as_deref().unwrap_or(""), &texts)?
    } else {
        candidates
            .iter()
            .map(|item| embed_local(&item.full_text))
            .collect()
    };
    let mut best_by_session: std::collections::BTreeMap<String, SessionSearchHit> =
        std::collections::BTreeMap::new();
    for (candidate, vector) in candidates.iter().zip(vectors.iter()) {
        if provider == "local" && !local_has_overlap(query, &candidate.full_text) {
            continue;
        }
        let score = cosine_similarity(&query_vector, vector) as f64;
        if !score.is_finite() || score <= 0.0 || score < min_score {
            continue;
        }
        let replace = match best_by_session.get(&candidate.session) {
            Some(existing) => score > existing.score,
            None => true,
        };
        if replace {
            best_by_session.insert(
                candidate.session.clone(),
                SessionSearchHit {
                    session: candidate.session.clone(),
                    title: candidate.title.clone(),
                    score: round4(score as f32),
                    snippet: candidate.snippet.clone(),
                    role: candidate.role.clone(),
                    timestamp_ms: candidate.timestamp_ms,
                    matched_by: provider.clone(),
                },
            );
        }
    }
    let mut results: Vec<SessionSearchHit> = best_by_session.into_values().collect();
    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.session.cmp(&b.session))
    });
    results.truncate(limit);
    Ok(SessionSearchResult {
        query: query.to_string(),
        provider,
        model: remote_model,
        limit,
        min_score,
        candidates: candidate_count,
        results,
        generated_at_ms: wor_model::now_ms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_embeddings_rank_related_text_above_unrelated() {
        let query = embed_local("describe this pixel art robot");
        let image = embed_local("describe image pixel robot art");
        let finance = embed_local("quarterly financial budget spreadsheet");
        assert_eq!(query.len(), EMBEDDING_DIM);
        assert!((query.iter().map(|v| v * v).sum::<f32>().sqrt() - 1.0).abs() < 1e-4);
        let related = cosine_similarity(&query, &image);
        let unrelated = cosine_similarity(&query, &finance);
        assert!(related > 0.3, "related={related}");
        assert!(
            related > unrelated + 0.1,
            "related={related} unrelated={unrelated}"
        );
        assert_eq!(cosine_similarity(&query, &embed_local("")), 0.0);
        assert_eq!(embed_local(""), vec![0.0; EMBEDDING_DIM]);
        // Thai substring matching via character trigrams.
        let thai = cosine_similarity(
            &embed_local("ภาษาไทย"),
            &embed_local("สวัสดีครับ ทดสอบภาษาไทย"),
        );
        assert!(thai > 0.2, "thai={thai}");
    }

    #[test]
    fn derives_embeddings_url_and_clean_snippets() {
        let mut config = AiConfig {
            base_url: Some("https://api.example.test/v1/chat/completions".into()),
            ..AiConfig::default()
        };
        assert_eq!(
            embeddings_url(&config).unwrap(),
            "https://api.example.test/v1/embeddings"
        );
        config.base_url = Some("https://api.example.test/v1/".into());
        assert_eq!(
            embeddings_url(&config).unwrap(),
            "https://api.example.test/v1/embeddings"
        );
        config.base_url = Some("https://api.example.test/other".into());
        assert_eq!(embeddings_url(&config), None);
        assert_eq!(collapse_whitespace("  a\n\tb   c  "), "a b c");
        assert!(snippet_from(&collapse_whitespace(&"x".repeat(200))).ends_with('…'));
    }
}
