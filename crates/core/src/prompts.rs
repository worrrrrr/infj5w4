//! Prompt template library: named, persisted prompt snippets with `{args}`
//! placeholders that can be rendered from the CLI/API or expanded from slash
//! commands (`/name args`) in the workspace composer.

use serde::{Deserialize, Serialize};

const MAX_BODY_CHARS: usize = 8000;
const KV_KEY: &str = "prompt_templates";
const MAX_TEMPLATES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptTemplate {
    pub name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptRender {
    pub name: String,
    pub title: String,
    pub args: String,
    pub text: String,
    pub chars: usize,
}

pub fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    let mut chars = name.chars();
    let valid_start = chars.next().is_some_and(|ch| ch.is_ascii_lowercase());
    let valid_rest =
        chars.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-');
    if !valid_start || !valid_rest || name.len() > 32 {
        return Err(format!(
            "invalid prompt template name '{name}': use 1-32 lowercase letters, digits, '_' or '-' starting with a letter"
        ));
    }
    Ok(())
}

/// Expand `{{args}}` / `{args}` placeholders. Templates without a placeholder
/// get non-empty arguments appended on a new paragraph.
pub fn expand(body: &str, args: &str) -> String {
    let args = args.trim();
    if body.contains("{{args}}") {
        return body.replace("{{args}}", args);
    }
    if body.contains("{args}") {
        return body.replace("{args}", args);
    }
    if args.is_empty() {
        body.to_string()
    } else {
        format!("{}\n\n{args}", body.trim_end())
    }
}

pub fn validate_fields(
    name: &str,
    title: &str,
    description: &str,
    body: &str,
    tags: &[String],
) -> Result<(), String> {
    validate_name(name)?;
    let body = body.trim();
    if body.is_empty() {
        return Err("prompt template body must not be empty".to_string());
    }
    if body.chars().count() > MAX_BODY_CHARS {
        return Err(format!(
            "prompt template body is too long (maximum {MAX_BODY_CHARS} characters)"
        ));
    }
    if title.chars().count() > 120 {
        return Err("prompt template title is too long (maximum 120 characters)".to_string());
    }
    if description.chars().count() > 400 {
        return Err("prompt template description is too long (maximum 400 characters)".to_string());
    }
    if tags.len() > 20 {
        return Err("prompt template supports at most 20 tags".to_string());
    }
    if let Some(tag) = tags.iter().find(|tag| tag.chars().count() > 40) {
        return Err(format!(
            "prompt template tag '{tag}' is too long (maximum 40 characters)"
        ));
    }
    Ok(())
}

pub fn load(core: &crate::Core) -> Vec<PromptTemplate> {
    let mut list: Vec<PromptTemplate> = core
        .get_state(KV_KEY)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

pub fn save(core: &crate::Core, mut list: Vec<PromptTemplate>) {
    list.sort_by(|a, b| a.name.cmp(&b.name));
    if list.len() > MAX_TEMPLATES {
        list.truncate(MAX_TEMPLATES);
    }
    if let Ok(raw) = serde_json::to_string(&list) {
        core.set_state(KV_KEY, &raw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_names_and_expands_placeholders() {
        assert!(validate_name("summarize").is_ok());
        assert!(validate_name("code-review_2").is_ok());
        for bad in [
            "",
            "Upper",
            "1start",
            "has space",
            "bad/slash",
            &"a".repeat(33),
        ] {
            assert!(validate_name(bad).is_err(), "expected reject: {bad:?}");
        }
        assert_eq!(expand("Summarize: {args}", " alpha "), "Summarize: alpha");
        assert_eq!(expand("Line {{args}} end", "beta"), "Line beta end");
        assert_eq!(
            expand("Explain this code", "fn main() {}"),
            "Explain this code\n\nfn main() {}"
        );
        assert_eq!(expand("Explain this code", "  "), "Explain this code");
        assert!(validate_fields("ok", "title", "", "body", &[]).is_ok());
        assert!(validate_fields("ok", "title", "", "   ", &[]).is_err());
        assert!(validate_fields("ok", &"t".repeat(121), "", "body", &[]).is_err());
        assert!(validate_fields("ok", "", "", "body", &["x".repeat(41)]).is_err());
        assert!(validate_fields("ok", "", "", &"b".repeat(8001), &[]).is_err());
    }
}
