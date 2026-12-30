use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A capability names an operation a backend can perform, e.g. `math.evaluate`.
///
/// Capabilities are lowercase, dot-separated and must contain at least a
/// namespace and an action (`<namespace>.<action>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Capability(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapabilityError {
    #[error("capability must not be empty")]
    Empty,
    #[error("capability '{0}' is too long (maximum 64 characters)")]
    TooLong(String),
    #[error(
        "capability '{0}' must have the form '<namespace>.<action>' using lowercase letters, digits, '_' or '-'"
    )]
    Invalid(String),
}

impl Capability {
    pub fn new(raw: impl AsRef<str>) -> Result<Self, CapabilityError> {
        let raw = raw.as_ref();
        if raw.is_empty() {
            return Err(CapabilityError::Empty);
        }
        if raw.len() > 64 {
            return Err(CapabilityError::TooLong(raw.to_string()));
        }
        let segments: Vec<&str> = raw.split('.').collect();
        if segments.len() < 2 {
            return Err(CapabilityError::Invalid(raw.to_string()));
        }
        for segment in &segments {
            let valid = !segment.is_empty()
                && segment
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
            if !valid {
                return Err(CapabilityError::Invalid(raw.to_string()));
            }
        }
        Ok(Self(raw.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Capability {
    type Err = CapabilityError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Capability::new(s)
    }
}

impl TryFrom<&str> for Capability {
    type Error = CapabilityError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Capability::new(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_capabilities() {
        assert_eq!(
            Capability::new("math.evaluate").unwrap().as_str(),
            "math.evaluate"
        );
        assert_eq!(
            Capability::new("astro.chart").unwrap().as_str(),
            "astro.chart"
        );
        assert_eq!(
            Capability::new("shell.exec").unwrap().as_str(),
            "shell.exec"
        );
        assert_eq!(Capability::new("a.b-c.d_e").unwrap().as_str(), "a.b-c.d_e");
        assert!(Capability::new("a.b.c").is_ok());
    }

    #[test]
    fn rejects_invalid_capabilities() {
        assert!(matches!(Capability::new(""), Err(CapabilityError::Empty)));
        assert!(Capability::new("math").is_err());
        assert!(Capability::new("math.").is_err());
        assert!(Capability::new(".evaluate").is_err());
        assert!(Capability::new("Math.Evaluate").is_err());
        assert!(Capability::new("math.eval uate").is_err());
        assert!(Capability::new("a".repeat(70)).is_err());
    }

    #[test]
    fn round_trips_through_json() {
        let cap = Capability::new("math.evaluate").unwrap();
        let json = serde_json::to_string(&cap).unwrap();
        assert_eq!(json, "\"math.evaluate\"");
        let back: Capability = serde_json::from_str(&json).unwrap();
        assert_eq!(cap, back);
    }
}
