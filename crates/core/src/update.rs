//! Release manifest / update check and verified artifact download.
//!
//! The manifest is a small JSON document (for example produced by
//! `scripts/package-desktop.mjs`) with a semantic `version` plus optional
//! `channel`, `notes`, `published_at`, `url`, `sha256` and `size` fields.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::io::{Read, Write};
use std::time::Duration;

const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current: String,
    pub latest: String,
    pub channel: String,
    pub update_available: bool,
    pub up_to_date: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub manifest_url: String,
    pub checked_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateDownloadResult {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
    pub verified: bool,
    pub version: String,
    pub manifest_url: String,
}

fn parse_version(raw: &str) -> (Vec<u64>, Option<String>) {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre.to_string())),
        None => (without_build, None),
    };
    let numbers = core
        .split('.')
        .map(|part| {
            let digits: String = part.chars().take_while(|ch| ch.is_ascii_digit()).collect();
            digits.parse::<u64>().unwrap_or(0)
        })
        .collect();
    (numbers, pre)
}

/// Compare two semantic-ish version strings (`0.1.0`, `v1.2.3`, `2.0.0-rc.1`).
/// Prerelease versions sort before the corresponding release.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (mut left, left_pre) = parse_version(a);
    let (mut right, right_pre) = parse_version(b);
    let len = left.len().max(right.len());
    left.resize(len, 0);
    right.resize(len, 0);
    match left.cmp(&right) {
        Ordering::Equal => {}
        other => return other,
    }
    match (left_pre, right_pre) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left_pre), Some(right_pre)) => left_pre.cmp(&right_pre),
    }
}

pub fn validate_manifest(manifest: &UpdateManifest) -> Result<(), String> {
    let version = manifest.version.trim();
    if version.is_empty() {
        return Err("update manifest has an empty 'version'".to_string());
    }
    if !version.chars().any(|ch| ch.is_ascii_digit()) {
        return Err(format!(
            "update manifest version '{version}' is not a valid version number"
        ));
    }
    if let Some(sha) = manifest.sha256.as_deref() {
        let normalized = sha
            .trim()
            .trim_start_matches("sha256:")
            .to_ascii_lowercase();
        if !normalized.is_empty()
            && (normalized.len() != 64 || !normalized.chars().all(|ch| ch.is_ascii_hexdigit()))
        {
            return Err(
                "update manifest 'sha256' must be a 64-character hex string (optional 'sha256:' prefix)"
                    .to_string(),
            );
        }
    }
    Ok(())
}

fn origin_of(url: &str) -> String {
    let scheme_end = url.find("://").map(|index| index + 3).unwrap_or(0);
    match url[scheme_end..].find('/') {
        Some(index) => url[..scheme_end + index].to_string(),
        None => url.to_string(),
    }
}

/// Resolve the manifest URL from an explicit flag or `WOR_UPDATE_MANIFEST_URL`.
pub fn resolve_manifest_url(explicit: Option<&str>) -> Result<String, String> {
    let raw = match explicit.map(str::trim).filter(|value| !value.is_empty()) {
        Some(value) => value.to_string(),
        None => std::env::var("WOR_UPDATE_MANIFEST_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                "no update manifest URL configured: pass --manifest=<url> or set WOR_UPDATE_MANIFEST_URL"
                    .to_string()
            })?,
    };
    let lower = raw.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "update manifest URL must start with http:// or https://: {raw}"
        ));
    }
    Ok(raw)
}

/// Fetch and validate a release manifest.
pub fn fetch_manifest(manifest_url: &str) -> Result<UpdateManifest, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();
    let response = match agent
        .get(manifest_url)
        .set("Accept", "application/json")
        .call()
    {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(300).collect();
            return Err(format!("update manifest returned HTTP {code}: {text}"));
        }
        Err(err) => return Err(format!("update manifest request failed: {err}")),
    };
    let manifest: UpdateManifest = response
        .into_json()
        .map_err(|err| format!("update manifest is not valid JSON: {err}"))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Check the release manifest against the running version.
pub fn check(explicit_manifest: Option<&str>) -> Result<UpdateCheckResult, String> {
    let manifest_url = resolve_manifest_url(explicit_manifest)?;
    let manifest = fetch_manifest(&manifest_url)?;
    let current = crate::VERSION.to_string();
    let latest = manifest.version.trim().to_string();
    let update_available = compare_versions(&latest, &current) == Ordering::Greater;
    Ok(UpdateCheckResult {
        current,
        latest,
        channel: manifest.channel.unwrap_or_else(|| "stable".to_string()),
        update_available,
        up_to_date: !update_available,
        notes: manifest.notes,
        url: manifest.url,
        sha256: manifest.sha256,
        published_at: manifest.published_at,
        manifest_url,
        checked_at_ms: wor_model::now_ms(),
    })
}

fn resolve_artifact_url(manifest_url: &str, raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("update manifest has no 'url' for the release artifact".to_string());
    }
    let lower = raw.to_ascii_lowercase();
    let resolved = if lower.starts_with("http://") || lower.starts_with("https://") {
        raw.to_string()
    } else if lower.starts_with("//") {
        return Err("update artifact URL must be absolute or relative to the manifest".to_string());
    } else {
        let origin = origin_of(manifest_url);
        format!("{origin}/{}", raw.trim_start_matches('/'))
    };
    Ok(resolved)
}

fn normalize_sha256(raw: &str) -> String {
    raw.trim()
        .trim_start_matches("sha256:")
        .to_ascii_lowercase()
}

/// Download the release artifact from the manifest, verify its SHA-256 and
/// write it to `output`.
pub fn download(
    explicit_manifest: Option<&str>,
    output: &str,
) -> Result<UpdateDownloadResult, String> {
    let output = output.trim();
    if output.is_empty() {
        return Err("update download requires --output=path".to_string());
    }
    let manifest_url = resolve_manifest_url(explicit_manifest)?;
    let manifest = fetch_manifest(&manifest_url)?;
    let artifact_url = resolve_artifact_url(&manifest_url, manifest.url.as_deref().unwrap_or(""))?;
    let expected = manifest
        .sha256
        .as_deref()
        .map(normalize_sha256)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            "update manifest has no 'sha256' checksum; refusing to download an unverified artifact"
                .to_string()
        })?;
    if expected.len() != 64 || !expected.chars().all(|ch| ch.is_ascii_hexdigit()) {
        return Err("update manifest 'sha256' is not a 64-character hex string".to_string());
    }
    let destination = std::path::Path::new(output);
    if let Some(parent) = destination.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create output directory: {err}"))?;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build();
    let response = match agent.get(&artifact_url).call() {
        Ok(response) => response,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let text: String = text.chars().take(200).collect();
            return Err(format!("update artifact returned HTTP {code}: {text}"));
        }
        Err(err) => return Err(format!("update artifact download failed: {err}")),
    };
    let mut file = std::fs::File::create(destination)
        .map_err(|err| format!("cannot create '{}': {err}", output))?;
    let mut reader = response.into_reader().take(MAX_ARTIFACT_BYTES + 1);
    let mut hasher = Sha256::new();
    let mut bytes: u64 = 0;
    let mut buffer = [0u8; 64 * 1024];
    let result = (|| -> Result<(), String> {
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|err| format!("failed to read update artifact: {err}"))?;
            if read == 0 {
                break;
            }
            bytes += read as u64;
            if bytes > MAX_ARTIFACT_BYTES {
                return Err(format!(
                    "update artifact exceeds the {MAX_ARTIFACT_BYTES} byte limit"
                ));
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])
                .map_err(|err| format!("failed to write '{}': {err}", output))?;
        }
        Ok(())
    })();
    drop(file);
    if let Err(err) = result {
        let _ = std::fs::remove_file(destination);
        return Err(err);
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected {
        let _ = std::fs::remove_file(destination);
        return Err(format!(
            "update artifact sha256 mismatch: expected {expected}, got {actual}"
        ));
    }
    Ok(UpdateDownloadResult {
        path: output.to_string(),
        bytes,
        sha256: actual,
        verified: true,
        version: manifest.version.trim().to_string(),
        manifest_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions_semantically() {
        assert_eq!(compare_versions("0.1.0", "0.1.0"), Ordering::Equal);
        assert_eq!(compare_versions("v0.1.0", "0.1"), Ordering::Equal);
        assert_eq!(compare_versions("0.2.0", "0.1.9"), Ordering::Greater);
        assert_eq!(compare_versions("9.9.9", "0.1.0"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0", "1.0.0-rc.1"), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0+build5", "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn validates_manifests_and_resolves_urls() {
        let good = UpdateManifest {
            version: "0.1.0".into(),
            channel: Some("stable".into()),
            notes: None,
            published_at: None,
            url: None,
            sha256: Some(format!("sha256:{}", "a".repeat(64))),
            size: None,
        };
        assert!(validate_manifest(&good).is_ok());
        let mut bad = good.clone();
        bad.version = " ".into();
        assert!(validate_manifest(&bad).is_err());
        bad.version = "nightly".into();
        assert!(validate_manifest(&bad).is_err());
        bad.version = "1.2.3".into();
        bad.sha256 = Some("xyz".into());
        assert!(validate_manifest(&bad).is_err());

        assert!(resolve_manifest_url(None).is_err());
        assert!(resolve_manifest_url(Some("file:///etc/passwd")).is_err());
        assert_eq!(
            resolve_manifest_url(Some(" http://127.0.0.1:1/update.json ")).unwrap(),
            "http://127.0.0.1:1/update.json"
        );
        assert_eq!(
            resolve_artifact_url("http://127.0.0.1:8787/releases/update.json", "app.zip").unwrap(),
            "http://127.0.0.1:8787/app.zip"
        );
        assert_eq!(
            resolve_artifact_url(
                "http://127.0.0.1:8787/update.json",
                "https://cdn.test/a.zip"
            )
            .unwrap(),
            "https://cdn.test/a.zip"
        );
        assert!(resolve_artifact_url("http://127.0.0.1:8787/update.json", "").is_err());
        assert!(download(Some("http://127.0.0.1:1/update.json"), "").is_err());
    }
}
