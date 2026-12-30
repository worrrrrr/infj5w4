//! Remote plugin registry ("marketplace"): search a JSON index of plugins and
//! install a chosen plugin from its manifest URL with optional SHA-256
//! verification.

use crate::plugins::{self, PluginInfo, PluginManifest};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::time::Duration;

const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
const MAX_MANIFEST_BYTES: usize = 512 * 1024;

fn default_version() -> String {
    "0.1.0".to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub name: String,
    #[serde(default = "default_version")]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest: Option<PluginManifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<u64>,
    #[serde(default)]
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegistryIndex {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default)]
    pub plugins: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketplaceSearchResult {
    pub registry_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    pub registry_total: usize,
    pub total: usize,
    pub plugins: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegistryInstallSource {
    pub registry_url: String,
    pub manifest_url: Option<String>,
    pub sha256_verified: Option<String>,
    pub manifest: PluginManifest,
    pub raw_manifest: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketplaceInstall {
    pub plugin: PluginInfo,
    pub registry_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manifest_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256_verified: Option<String>,
}

fn origin_of(url: &str) -> String {
    let scheme_end = url.find("://").map(|index| index + 3).unwrap_or(0);
    match url[scheme_end..].find('/') {
        Some(index) => url[..scheme_end + index].to_string(),
        None => url.to_string(),
    }
}

fn resolve_url(base: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("URL must not be empty".to_string());
    }
    let lower = raw.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(raw.to_string());
    }
    if lower.contains("://") {
        return Err(format!("URL must start with http:// or https://: {raw}"));
    }
    Ok(format!(
        "{}/{}",
        origin_of(base),
        raw.trim_start_matches('/')
    ))
}

/// Resolve the registry URL from `--registry` or `WOR_PLUGIN_REGISTRY_URL`.
pub fn resolve_registry_url(explicit: Option<&str>) -> Result<String, String> {
    let raw = match explicit.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.to_string(),
        None => std::env::var("WOR_PLUGIN_REGISTRY_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                "no plugin registry URL configured: pass --registry=<url> or set WOR_PLUGIN_REGISTRY_URL"
                    .to_string()
            })?,
    };
    let lower = raw.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "plugin registry URL must start with http:// or https://: {raw}"
        ));
    }
    Ok(raw)
}

fn normalize_sha256(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("sha256:")
        .to_ascii_lowercase()
}

fn validate_optional_sha256(raw: Option<&str>) -> Result<(), String> {
    if let Some(sha) = raw {
        let normalized = normalize_sha256(sha);
        if !normalized.is_empty()
            && (normalized.len() != 64 || !normalized.chars().all(|ch| ch.is_ascii_hexdigit()))
        {
            return Err("plugin registry 'sha256' must be a 64-character hex string".to_string());
        }
    }
    Ok(())
}

fn fetch_bytes(url: &str, max_bytes: usize, accept: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let response = match agent.get(url).set("Accept", accept).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(300).collect();
            return Err(format!("{url} returned HTTP {code}: {text}"));
        }
        Err(err) => return Err(format!("request to {url} failed: {err}")),
    };
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|err| format!("failed to read response from {url}: {err}"))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "response from {url} exceeds the {max_bytes} byte limit"
        ));
    }
    Ok(bytes)
}

/// Fetch and validate a plugin registry index.
pub fn fetch_registry(registry_url: &str) -> Result<RegistryIndex, String> {
    let bytes = fetch_bytes(registry_url, MAX_INDEX_BYTES, "application/json")?;
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|err| format!("plugin registry is not valid JSON: {err}"))?;
    let (name, version, plugins_value) = match &value {
        Value::Array(items) => (None, None, items.clone()),
        Value::Object(map) => {
            let items = map
                .get("plugins")
                .and_then(Value::as_array)
                .cloned()
                .ok_or_else(|| {
                    "plugin registry must be a JSON array or an object with a 'plugins' array"
                        .to_string()
                })?;
            (
                map.get("name").and_then(Value::as_str).map(str::to_string),
                map.get("version")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                items,
            )
        }
        _ => {
            return Err(
                "plugin registry must be a JSON array or an object with a 'plugins' array"
                    .to_string(),
            );
        }
    };
    let mut entries = Vec::with_capacity(plugins_value.len());
    for raw in plugins_value {
        let entry: RegistryEntry = serde_json::from_value(raw)
            .map_err(|err| format!("invalid plugin registry entry: {err}"))?;
        plugins::validate_plugin_name(&entry.name)?;
        if entry.version.trim().is_empty() {
            return Err(format!(
                "plugin registry entry '{}' has an empty version",
                entry.name
            ));
        }
        validate_optional_sha256(entry.sha256.as_deref())?;
        entries.push(entry);
    }
    Ok(RegistryIndex {
        name,
        version,
        plugins: entries,
    })
}

/// Search the registry, marking entries whose plugin is already installed.
pub fn search(
    query: Option<&str>,
    tag: Option<&str>,
    explicit_registry: Option<&str>,
    installed_names: &[String],
) -> Result<MarketplaceSearchResult, String> {
    let registry_url = resolve_registry_url(explicit_registry)?;
    let index = fetch_registry(&registry_url)?;
    let query_norm = query
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);
    let tag_norm = tag
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_lowercase);
    let registry_total = index.plugins.len();
    let mut matches: Vec<RegistryEntry> = index
        .plugins
        .into_iter()
        .filter(|entry| {
            let tag_ok = tag_norm.as_deref().is_none_or(|wanted| {
                entry
                    .tags
                    .iter()
                    .any(|item| item.eq_ignore_ascii_case(wanted))
            });
            if !tag_ok {
                return false;
            }
            match &query_norm {
                None => true,
                Some(wanted) => {
                    entry.name.to_lowercase().contains(wanted)
                        || entry.description.to_lowercase().contains(wanted)
                        || entry
                            .tags
                            .iter()
                            .any(|item| item.to_lowercase().contains(wanted))
                }
            }
        })
        .map(|mut entry| {
            entry.installed = installed_names.iter().any(|name| name == &entry.name);
            entry
        })
        .collect();
    matches.sort_by(|a, b| a.name.cmp(&b.name));
    let total = matches.len();
    Ok(MarketplaceSearchResult {
        registry_url,
        registry_name: index.name,
        query: query_norm,
        tag: tag_norm,
        registry_total,
        total,
        plugins: matches,
    })
}

/// Resolve registry entry `name`, download/validate its manifest and verify the
/// optional SHA-256 checksum. Installation itself is done by the core.
pub fn prepare_install(
    name: &str,
    explicit_registry: Option<&str>,
) -> Result<RegistryInstallSource, String> {
    let name = name.trim();
    plugins::validate_plugin_name(name)?;
    let registry_url = resolve_registry_url(explicit_registry)?;
    let index = fetch_registry(&registry_url)?;
    let available = index.plugins.len();
    let entry = index
        .plugins
        .into_iter()
        .find(|entry| entry.name == name)
        .ok_or_else(|| {
            format!("plugin '{name}' not found in registry {registry_url} ({available} available)")
        })?;
    let expect_name = |manifest: PluginManifest| -> Result<PluginManifest, String> {
        if manifest.name != entry.name {
            return Err(format!(
                "registry manifest name '{}' does not match entry '{}'",
                manifest.name, entry.name
            ));
        }
        Ok(manifest)
    };
    if let Some(inline) = entry.manifest {
        let inline_raw = serde_json::to_string(&inline)
            .map_err(|err| format!("invalid inline manifest: {err}"))?;
        let manifest = expect_name(plugins::parse_manifest(&inline_raw)?)?;
        let raw_manifest = serde_json::to_string_pretty(&manifest)
            .map_err(|err| format!("manifest encode failed: {err}"))?;
        return Ok(RegistryInstallSource {
            registry_url,
            manifest_url: entry.manifest_url,
            sha256_verified: None,
            manifest,
            raw_manifest,
        });
    }
    let Some(raw_url) = entry
        .manifest_url
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Err(format!(
            "plugin registry entry '{}' has neither 'manifest_url' nor 'manifest'",
            entry.name
        ));
    };
    let manifest_url = resolve_url(&registry_url, raw_url)?;
    let bytes = fetch_bytes(&manifest_url, MAX_MANIFEST_BYTES, "application/json")?;
    let sha256_verified = match entry.sha256.as_deref().map(normalize_sha256) {
        Some(expected) if !expected.is_empty() => {
            let actual = format!("{:x}", Sha256::digest(&bytes));
            if actual != expected {
                return Err(format!(
                    "plugin manifest sha256 mismatch for '{}': expected {expected}, got {actual}",
                    entry.name
                ));
            }
            Some(actual)
        }
        _ => None,
    };
    let raw = String::from_utf8(bytes)
        .map_err(|_| format!("plugin manifest at {manifest_url} is not valid UTF-8"))?;
    let manifest = expect_name(plugins::parse_manifest(&raw)?)?;
    Ok(RegistryInstallSource {
        registry_url,
        manifest_url: Some(manifest_url),
        sha256_verified,
        manifest,
        raw_manifest: raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_registry_and_manifest_urls() {
        assert!(resolve_registry_url(None).is_err());
        assert!(resolve_registry_url(Some("file:///etc/passwd")).is_err());
        assert!(resolve_registry_url(Some("registry.example/index.json")).is_err());
        assert_eq!(
            resolve_registry_url(Some(" https://registry.example/api/index.json ")).unwrap(),
            "https://registry.example/api/index.json"
        );
        assert_eq!(
            resolve_url(
                "https://registry.example/api/index.json",
                "plugins/calc.json"
            )
            .unwrap(),
            "https://registry.example/plugins/calc.json"
        );
        assert_eq!(
            resolve_url("https://registry.example/api/index.json", "/abs/calc.json").unwrap(),
            "https://registry.example/abs/calc.json"
        );
        assert!(resolve_url("https://registry.example/api/index.json", "ftp://x/y").is_err());
        assert!(resolve_url("https://registry.example/api/index.json", "").is_err());
        assert!(validate_optional_sha256(Some("abc")).is_err());
        assert!(validate_optional_sha256(Some(&format!("sha256:{}", "a".repeat(64)))).is_ok());
    }
}
