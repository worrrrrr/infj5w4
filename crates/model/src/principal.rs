use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Role assigned to a principal. Roles are cumulative: Admin can do
/// everything Operator can do, Operator can do everything Viewer can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}

impl Role {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "viewer" => Some(Role::Viewer),
            "operator" => Some(Role::Operator),
            "admin" => Some(Role::Admin),
            _ => None,
        }
    }

    pub fn permissions(self) -> &'static [Permission] {
        match self {
            Role::Viewer => &[Permission::Read],
            Role::Operator => &[Permission::Read, Permission::Execute],
            Role::Admin => &[Permission::Read, Permission::Execute, Permission::Manage],
        }
    }

    pub fn can(self, permission: Permission) -> bool {
        self.permissions().contains(&permission)
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Admin => "admin",
        })
    }
}

impl FromStr for Role {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Role::parse(s)
            .ok_or_else(|| format!("unknown role '{s}' (expected viewer, operator, admin or none)"))
    }
}

/// Coarse-grained permissions checked by the core before sensitive actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Inspect system state (status, health, tasks, events, capabilities).
    Read,
    /// Submit and cancel tasks, mutate memory.
    Execute,
    /// Register backends, change configuration, manage tokens.
    Manage,
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Permission::Read => "read",
            Permission::Execute => "execute",
            Permission::Manage => "manage",
        })
    }
}

/// An authenticated (or explicitly anonymous) caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Principal {
    pub id: String,
    pub name: String,
    pub role: Role,
    pub source: String,
}

impl Principal {
    /// The trusted local operator: interfaces running in-process (CLI, TUI,
    /// desktop) act as this principal.
    pub fn local_admin() -> Self {
        Self {
            id: "local".to_string(),
            name: "local".to_string(),
            role: Role::Admin,
            source: "local".to_string(),
        }
    }

    pub fn anonymous(role: Role) -> Self {
        Self {
            id: "anonymous".to_string(),
            name: "anonymous".to_string(),
            role,
            source: "anonymous".to_string(),
        }
    }

    pub fn token(id: impl Into<String>, name: impl Into<String>, role: Role) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            role,
            source: "token".to_string(),
        }
    }

    pub fn can(&self, permission: Permission) -> bool {
        self.role.can(permission)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_are_cumulative() {
        assert!(Role::Admin.can(Permission::Manage));
        assert!(Role::Admin.can(Permission::Execute));
        assert!(Role::Admin.can(Permission::Read));
        assert!(!Role::Operator.can(Permission::Manage));
        assert!(Role::Operator.can(Permission::Execute));
        assert!(!Role::Viewer.can(Permission::Execute));
        assert!(Role::Viewer.can(Permission::Read));
    }

    #[test]
    fn parses_roles_case_insensitively() {
        assert_eq!(Role::parse("Operator"), Some(Role::Operator));
        assert_eq!("admin".parse::<Role>().unwrap(), Role::Admin);
        assert!("none".parse::<Role>().is_err());
    }

    #[test]
    fn local_admin_can_manage() {
        assert!(Principal::local_admin().can(Permission::Manage));
        assert!(!Principal::anonymous(Role::Viewer).can(Permission::Execute));
    }
}
