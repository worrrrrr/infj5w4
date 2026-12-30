//! Authentication tokens and role-based access control.
//!
//! Tokens are shown exactly once when created; only their SHA-256 hash is
//! persisted. Tokens are compared in constant time.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;
use wor_model::{Principal, Role, now_ms};

#[derive(Debug, thiserror::Error)]
pub enum SecurityError {
    #[error("security store error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid security store: {0}")]
    Serialization(String),
    #[error("token name must be between 1 and 64 characters")]
    InvalidName,
    #[error("invalid or revoked API token")]
    InvalidToken,
    #[error("authentication required: this operation needs an API token")]
    Unauthenticated,
}

/// Public metadata for an issued token. The secret and its hash are never
/// exposed through this view in normal output (the hash is persisted only).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TokenRecord {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub created_at_ms: i64,
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredToken {
    id: String,
    name: String,
    role: Role,
    token_hash: String,
    created_at_ms: i64,
}

impl StoredToken {
    fn record(&self) -> TokenRecord {
        TokenRecord {
            id: self.id.clone(),
            name: self.name.clone(),
            role: self.role,
            created_at_ms: self.created_at_ms,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedTokens {
    #[serde(default)]
    tokens: Vec<StoredToken>,
}

/// In-memory token registry with optional JSON-file persistence.
#[derive(Debug)]
pub struct SecurityManager {
    path: Option<PathBuf>,
    tokens: Vec<StoredToken>,
}

impl SecurityManager {
    /// In-memory manager (no persistence), useful for tests.
    pub fn in_memory() -> Self {
        Self {
            path: None,
            tokens: Vec::new(),
        }
    }

    /// Load tokens from `path`; a missing file means an empty registry.
    pub fn load(path: &Path) -> Result<Self, SecurityError> {
        let tokens = if path.exists() {
            let text = fs::read_to_string(path).map_err(|source| SecurityError::Io {
                path: path.to_path_buf(),
                source,
            })?;
            let persisted: PersistedTokens = if text.trim().is_empty() {
                PersistedTokens::default()
            } else {
                serde_json::from_str(&text)
                    .map_err(|e| SecurityError::Serialization(e.to_string()))?
            };
            persisted.tokens
        } else {
            Vec::new()
        };
        Ok(Self {
            path: Some(path.to_path_buf()),
            tokens,
        })
    }

    /// Issue a new token. Returns the public record and the one-time secret.
    pub fn create_token(
        &mut self,
        name: &str,
        role: Role,
    ) -> Result<(TokenRecord, String), SecurityError> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(SecurityError::InvalidName);
        }
        let secret = generate_token();
        let stored = StoredToken {
            id: format!("tok_{}", &Uuid::new_v4().simple().to_string()[..12]),
            name: name.to_string(),
            role,
            token_hash: hash_token(&secret),
            created_at_ms: now_ms(),
        };
        let record = stored.record();
        self.tokens.push(stored);
        if let Err(err) = self.save() {
            // Roll back so memory never diverges from disk.
            self.tokens.pop();
            return Err(err);
        }
        Ok((record, secret))
    }

    /// Verify a raw token; returns the token's principal on success.
    pub fn authenticate(&self, token: &str) -> Option<Principal> {
        let digest = hash_token(token);
        self.tokens
            .iter()
            .find(|stored| constant_time_eq(stored.token_hash.as_bytes(), digest.as_bytes()))
            .map(|stored| Principal::token(stored.id.clone(), stored.name.clone(), stored.role))
    }

    /// Resolve an optional bearer token into a principal, applying the
    /// configured anonymous role when no token is supplied.
    pub fn resolve(
        &self,
        token: Option<&str>,
        anonymous_role: Option<Role>,
    ) -> Result<Principal, SecurityError> {
        match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(raw) => self.authenticate(raw).ok_or(SecurityError::InvalidToken),
            None => anonymous_role
                .map(Principal::anonymous)
                .ok_or(SecurityError::Unauthenticated),
        }
    }

    pub fn list(&self) -> Vec<TokenRecord> {
        self.tokens.iter().map(StoredToken::record).collect()
    }

    /// Revoke a token by id. Returns the revoked record if it existed.
    pub fn revoke(&mut self, id: &str) -> Result<Option<TokenRecord>, SecurityError> {
        let Some(index) = self.tokens.iter().position(|t| t.id == id) else {
            return Ok(None);
        };
        let removed = self.tokens.remove(index);
        if let Err(err) = self.save() {
            self.tokens.insert(index, removed);
            return Err(err);
        }
        Ok(Some(removed.record()))
    }

    pub fn save(&self) -> Result<(), SecurityError> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let persisted = PersistedTokens {
            tokens: self
                .tokens
                .iter()
                .map(|t| StoredToken {
                    id: t.id.clone(),
                    name: t.name.clone(),
                    role: t.role,
                    token_hash: t.token_hash.clone(),
                    created_at_ms: t.created_at_ms,
                })
                .collect(),
        };
        let json = serde_json::to_string_pretty(&persisted)
            .map_err(|e| SecurityError::Serialization(e.to_string()))?;
        write_atomic(path, json.as_bytes())
    }
}

/// Hash a raw token with SHA-256 and return lowercase hex.
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn generate_token() -> String {
    format!("wor_{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SecurityError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|source| SecurityError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "security".to_string());
    let tmp = path.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp, bytes).map_err(|source| SecurityError::Io {
        path: tmp.clone(),
        source,
    })?;
    fs::rename(&tmp, path).map_err(|source| SecurityError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_authenticate_and_revoke() {
        let mut mgr = SecurityManager::in_memory();
        let (record, secret) = mgr.create_token("ci", Role::Operator).unwrap();
        assert!(secret.starts_with("wor_"));
        assert_eq!(secret.len(), 4 + 64);
        assert_eq!(record.role, Role::Operator);
        assert_eq!(mgr.list().len(), 1);

        let principal = mgr.authenticate(&secret).unwrap();
        assert_eq!(principal.name, "ci");
        assert_eq!(principal.role, Role::Operator);
        assert!(principal.can(wor_model::Permission::Execute));
        assert!(!principal.can(wor_model::Permission::Manage));

        assert!(mgr.authenticate("wor_wrong").is_none());

        let revoked = mgr.revoke(&record.id).unwrap().unwrap();
        assert_eq!(revoked.id, record.id);
        assert!(mgr.authenticate(&secret).is_none());
        assert!(mgr.revoke(&record.id).unwrap().is_none());
    }

    #[test]
    fn persists_only_hashes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("security.json");
        let (record, secret) = {
            let mut mgr = SecurityManager::load(&path).unwrap();
            mgr.create_token("web", Role::Admin).unwrap()
        };
        let text = fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&secret));
        assert!(text.contains("token_hash"));

        let mgr = SecurityManager::load(&path).unwrap();
        let principal = mgr.authenticate(&secret).unwrap();
        assert_eq!(principal.id, record.id);
        assert_eq!(principal.role, Role::Admin);
        assert!(principal.can(wor_model::Permission::Manage));
    }

    #[test]
    fn resolve_applies_anonymous_role() {
        let mgr = SecurityManager::in_memory();
        let anon = mgr.resolve(None, Some(Role::Viewer)).unwrap();
        assert_eq!(anon.role, Role::Viewer);
        assert_eq!(anon.source, "anonymous");
        assert!(matches!(
            mgr.resolve(None, None),
            Err(SecurityError::Unauthenticated)
        ));
        assert!(matches!(
            mgr.resolve(Some("bogus"), Some(Role::Admin)),
            Err(SecurityError::InvalidToken)
        ));
    }

    #[test]
    fn rejects_invalid_names() {
        let mut mgr = SecurityManager::in_memory();
        assert!(matches!(
            mgr.create_token("  ", Role::Admin),
            Err(SecurityError::InvalidName)
        ));
        assert!(mgr.create_token(&"x".repeat(65), Role::Admin).is_err());
    }
}
