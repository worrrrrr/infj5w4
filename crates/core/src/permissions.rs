//! Session permission presets: constrain which capabilities a session may run.
//!
//! Presets mirror modern agent desktops: Read Only (safe compute/read tools),
//! Workspace Write (embedded workspace tools including shell and file writes)
//! and Full access (any registered capability, including external backends;
//! must be confirmed explicitly).

use serde_json::{Value, json};

pub const DEFAULT_PRESET: &str = "workspace_write";
pub const FULL_ACCESS_PRESET: &str = "full_access";

/// (name, label, description)
pub const PRESETS: [(&str, &str, &str); 3] = [
    (
        "read_only",
        "Read Only",
        "Only math, astro and files.list/files.read. Blocks shell.exec, files.write, schedules and other tools.",
    ),
    (
        "workspace_write",
        "Workspace Write",
        "Embedded workspace capabilities: math, astro, files.* and shell.exec. External backends are blocked.",
    ),
    (
        "full_access",
        "Full access",
        "Any registered capability including external process/remote backends. Requires explicit --confirm acknowledgement.",
    ),
];

/// Normalize user spellings to a canonical preset name.
pub fn canonical(raw: &str) -> Option<&'static str> {
    match raw
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "read_only" | "readonly" | "read" => Some("read_only"),
        "workspace_write" | "workspace" | "write" | "default" => Some("workspace_write"),
        FULL_ACCESS_PRESET | "full" | "fullaccess" => Some(FULL_ACCESS_PRESET),
        _ => None,
    }
}

pub fn is_known(preset: &str) -> bool {
    canonical(preset).is_some()
}

/// Whether `capability` may run under `preset`.
pub fn capability_allowed(preset: &str, capability: &str) -> bool {
    match preset {
        FULL_ACCESS_PRESET => true,
        "read_only" => {
            capability.starts_with("math.")
                || capability.starts_with("astro.")
                || matches!(
                    capability,
                    "files.list" | "files.read" | "browser.fetch" | "document.preview"
                )
        }
        _ => {
            capability.starts_with("math.")
                || capability.starts_with("astro.")
                || capability.starts_with("files.")
                || matches!(
                    capability,
                    "shell.exec" | "browser.fetch" | "browser.automate" | "document.preview"
                )
        }
    }
}

pub fn blocked_message(preset: &str, capability: &str) -> String {
    match preset {
        "read_only" => format!(
            "blocked by read_only permission preset: capability '{capability}' is not a read-only tool (switch session permission to workspace_write or full_access)"
        ),
        _ => format!(
            "blocked by workspace_write permission preset: capability '{capability}' is not an embedded workspace capability (switch session permission to full_access --confirm)"
        ),
    }
}

/// Return `Ok(())` if `capability` is allowed for `preset`, otherwise a
/// human-readable denial message.
pub fn check(preset: &str, capability: &str) -> Result<(), String> {
    if capability_allowed(preset, capability) {
        Ok(())
    } else {
        Err(blocked_message(preset, capability))
    }
}

pub fn describe_presets() -> Value {
    json!(
        PRESETS
            .iter()
            .map(|(name, label, description)| json!({
                "name": name,
                "label": label,
                "description": description,
            }))
            .collect::<Vec<_>>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_aliases() {
        assert_eq!(canonical("read-only"), Some("read_only"));
        assert_eq!(canonical("Read Only"), Some("read_only"));
        assert_eq!(canonical("workspace"), Some("workspace_write"));
        assert_eq!(canonical("full-access"), Some("full_access"));
        assert_eq!(canonical("bogus"), None);
    }

    #[test]
    fn enforces_capability_matrix() {
        assert!(capability_allowed("read_only", "math.evaluate"));
        assert!(capability_allowed("read_only", "astro.reading"));
        assert!(capability_allowed("read_only", "files.read"));
        assert!(capability_allowed("read_only", "browser.fetch"));
        assert!(!capability_allowed("read_only", "browser.automate"));
        assert!(capability_allowed("read_only", "document.preview"));
        assert!(capability_allowed("workspace_write", "browser.fetch"));
        assert!(capability_allowed("workspace_write", "browser.automate"));
        assert!(capability_allowed("workspace_write", "document.preview"));
        assert!(!capability_allowed("read_only", "files.write"));
        assert!(!capability_allowed("read_only", "shell.exec"));
        assert!(capability_allowed("workspace_write", "files.write"));
        assert!(capability_allowed("workspace_write", "shell.exec"));
        assert!(!capability_allowed("workspace_write", "remote.echo"));
        assert!(capability_allowed("full_access", "remote.echo"));
    }
}
