//! Token usage and estimated cost analytics aggregated from session message
//! metadata (`metadata.usage`, `metadata.model`).

use crate::Core;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionUsage {
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(flatten)]
    pub totals: UsageTotals,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_ms: Option<i64>,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub model: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
    pub priced: bool,
    pub prompt_usd_per_million: f64,
    pub completion_usd_per_million: f64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyUsage {
    pub date: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageSummary {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    pub requests: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
    pub average_tokens_per_request: f64,
    pub currency: String,
    pub pricing_note: String,
    pub sessions: Vec<SessionUsage>,
    pub models: Vec<ModelUsage>,
    pub daily: Vec<DailyUsage>,
    pub generated_at_ms: i64,
}

fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// Built-in approximate USD prices per 1M tokens: `(prompt, completion)`.
/// Matching is case-insensitive substring based; unknown models price at 0.
pub fn price_for(model: &str) -> (f64, f64) {
    let model = model.to_ascii_lowercase();
    if model.contains("gpt-4o-mini") {
        (0.15, 0.60)
    } else if model.contains("gpt-4o") {
        (2.50, 10.00)
    } else if model.contains("gpt-4.1-mini") {
        (0.40, 1.60)
    } else if model.contains("gpt-4.1") {
        (2.00, 8.00)
    } else if model.contains("gpt-oss") {
        (0.15, 0.75)
    } else if model.contains("deepseek") {
        (0.27, 1.10)
    } else if model.contains("gemini") {
        (0.10, 0.40)
    } else {
        (0.0, 0.0)
    }
}

pub fn cost_for(
    prompt_tokens: u64,
    completion_tokens: u64,
    prompt_rate: f64,
    completion_rate: f64,
) -> f64 {
    prompt_tokens as f64 / 1_000_000.0 * prompt_rate
        + completion_tokens as f64 / 1_000_000.0 * completion_rate
}

fn utc_date(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn add_usage(target: &mut UsageTotals, prompt: u64, completion: u64, total: u64) {
    target.requests += 1;
    target.prompt_tokens += prompt;
    target.completion_tokens += completion;
    target.total_tokens += total;
}

/// Aggregate token usage and estimated cost from session messages.
pub fn summarize(core: &Core, session_filter: Option<&str>) -> Result<UsageSummary, String> {
    let filter = session_filter
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let sessions = core.context().sessions();
    if let Some(id) = filter
        && !sessions.iter().any(|item| item.id == id)
    {
        return Err(format!("session '{id}' not found"));
    }
    let mut totals = UsageTotals::default();
    let mut total_cost = 0.0;
    let mut session_map: BTreeMap<String, SessionUsage> = BTreeMap::new();
    let mut model_map: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let mut daily_map: BTreeMap<String, DailyUsage> = BTreeMap::new();
    for summary in sessions {
        if let Some(id) = filter
            && summary.id != id
        {
            continue;
        }
        let Some(session) = core.context().session(&summary.id) else {
            continue;
        };
        let mut session_usage = SessionUsage {
            session: session.id.clone(),
            title: session.title.clone(),
            totals: UsageTotals::default(),
            last_used_ms: None,
            estimated_cost_usd: 0.0,
        };
        for message in &session.messages {
            let Some(metadata) = message.metadata.as_ref() else {
                continue;
            };
            let Some(usage) = metadata.get("usage").filter(|value| value.is_object()) else {
                continue;
            };
            let prompt = usage
                .get("prompt_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let completion = usage
                .get("completion_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let total = usage
                .get("total_tokens")
                .and_then(Value::as_u64)
                .unwrap_or(prompt + completion);
            if prompt == 0 && completion == 0 && total == 0 {
                continue;
            }
            let model = metadata
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("unknown")
                .to_string();
            let (prompt_rate, completion_rate) = price_for(&model);
            let cost = cost_for(prompt, completion, prompt_rate, completion_rate);
            add_usage(&mut session_usage.totals, prompt, completion, total);
            session_usage.estimated_cost_usd = round6(session_usage.estimated_cost_usd + cost);
            session_usage.last_used_ms = Some(
                session_usage
                    .last_used_ms
                    .map_or(message.timestamp_ms, |prev| prev.max(message.timestamp_ms)),
            );
            let model_entry = model_map
                .entry(model.clone())
                .or_insert_with(|| ModelUsage {
                    model: model.clone(),
                    totals: UsageTotals::default(),
                    priced: prompt_rate > 0.0 || completion_rate > 0.0,
                    prompt_usd_per_million: prompt_rate,
                    completion_usd_per_million: completion_rate,
                    estimated_cost_usd: 0.0,
                });
            add_usage(&mut model_entry.totals, prompt, completion, total);
            model_entry.estimated_cost_usd = round6(model_entry.estimated_cost_usd + cost);
            let date = utc_date(message.timestamp_ms);
            let daily_entry = daily_map.entry(date.clone()).or_insert_with(|| DailyUsage {
                date,
                totals: UsageTotals::default(),
                estimated_cost_usd: 0.0,
            });
            add_usage(&mut daily_entry.totals, prompt, completion, total);
            daily_entry.estimated_cost_usd = round6(daily_entry.estimated_cost_usd + cost);
            add_usage(&mut totals, prompt, completion, total);
            total_cost += cost;
        }
        if session_usage.totals.requests > 0 {
            session_map.insert(session.id.clone(), session_usage);
        }
    }
    let mut session_list: Vec<SessionUsage> = session_map.into_values().collect();
    session_list.sort_by(|a, b| {
        b.totals
            .total_tokens
            .cmp(&a.totals.total_tokens)
            .then_with(|| a.session.cmp(&b.session))
    });
    let mut model_list: Vec<ModelUsage> = model_map.into_values().collect();
    model_list.sort_by(|a, b| {
        b.totals
            .total_tokens
            .cmp(&a.totals.total_tokens)
            .then_with(|| a.model.cmp(&b.model))
    });
    let daily: Vec<DailyUsage> = daily_map.into_values().collect();
    let average_tokens_per_request = if totals.requests > 0 {
        totals.total_tokens as f64 / totals.requests as f64
    } else {
        0.0
    };
    Ok(UsageSummary {
        scope: filter.map(str::to_string),
        requests: totals.requests,
        prompt_tokens: totals.prompt_tokens,
        completion_tokens: totals.completion_tokens,
        total_tokens: totals.total_tokens,
        estimated_cost_usd: round6(total_cost),
        average_tokens_per_request,
        currency: "USD".to_string(),
        pricing_note: "built-in estimates in USD per 1M tokens; unknown models are priced at 0"
            .to_string(),
        sessions: session_list,
        models: model_list,
        daily,
        generated_at_ms: wor_model::now_ms(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_models_and_formats_utc_dates() {
        assert_eq!(price_for("gpt-4o-mini"), (0.15, 0.60));
        assert_eq!(price_for("OpenAI/GPT-4o"), (2.50, 10.00));
        assert_eq!(price_for("deepseek-chat"), (0.27, 1.10));
        assert_eq!(price_for("unknown-model"), (0.0, 0.0));
        assert!((cost_for(1_000_000, 1_000_000, 0.15, 0.60) - 0.75).abs() < 1e-9);
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(1_712_600_400_000), "2024-04-08");
        assert_eq!(utc_date(1_735_689_600_000), "2025-01-01");
    }
}
