//! Git worktrees for isolated sessions/branches.
//!
//! Worktrees are created from a git repository (`--repo` or the process
//! working directory) under `<data_dir>/worktrees/<name>` on a new branch
//! (default `wor/<name>`). Records are persisted in core KV so the UI and
//! `worktree` commands can list/remove them.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Persisted record of one managed worktree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorktreeRecord {
    pub name: String,
    pub branch: String,
    pub path: String,
    pub session: String,
    pub created_at_ms: i64,
}

/// Strip the Windows verbatim `\\?\` prefix so paths passed to git stay
/// portable across git versions.
pub fn clean_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy().into_owned();
    match text.strip_prefix(r"\\?\") {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
    }
}

pub fn validate_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 40
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(
            "invalid worktree name: use 1-40 ascii letters, digits, '_' or '-'".to_string(),
        );
    }
    Ok(())
}

fn run_git(args: &[&str], cwd: &Path) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .map_err(|err| format!("failed to run git: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else if stderr.is_empty() {
        Err(format!("git {:?} failed with {}", args, output.status))
    } else {
        Err(stderr)
    }
}

/// Resolve the git repository root for `repo` (or the current directory).
pub fn repo_root(repo: Option<&str>) -> Result<PathBuf, String> {
    let base = match repo.map(str::trim).filter(|value| !value.is_empty()) {
        Some(path) => PathBuf::from(path),
        None => std::env::current_dir()
            .map_err(|err| format!("cannot determine working directory: {err}"))?,
    };
    let base = std::fs::canonicalize(&base).map_err(|err| {
        format!(
            "repository path '{}' is not accessible: {err}",
            base.display()
        )
    })?;
    let root = run_git(&["rev-parse", "--show-toplevel"], &base)
        .map_err(|err| format!("'{}' is not a git repository: {err}", base.display()))?;
    std::fs::canonicalize(root.trim())
        .map(clean_path)
        .map_err(|err| format!("cannot resolve repository root '{root}': {err}"))
}

/// List paths reported by `git worktree list`.
pub fn git_worktree_paths(root: &Path) -> Result<Vec<String>, String> {
    let output = run_git(&["worktree", "list", "--porcelain"], root)?;
    Ok(output
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(str::to_string)
        .collect())
}

/// Create a worktree at `target` on a new branch. `repo` may point to any
/// directory inside the repository; `target` is created under the data dir.
pub fn add(repo: Option<&str>, target: &Path, branch: &str, base: &str) -> Result<PathBuf, String> {
    let root = repo_root(repo)?;
    if target.exists() {
        return Err(format!(
            "worktree path '{}' already exists",
            target.display()
        ));
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create worktree directory: {err}"))?;
    }
    let target_str = target
        .to_str()
        .ok_or_else(|| "worktree path is not valid UTF-8".to_string())?;
    run_git(&["worktree", "add", "-b", branch, target_str, base], &root)?;
    Ok(root)
}

/// Remove a worktree path and delete its branch (best effort for branch).
pub fn remove(repo: Option<&str>, target: &Path, branch: &str, force: bool) -> Result<(), String> {
    let root = repo_root(repo)?;
    let target_str = target
        .to_str()
        .ok_or_else(|| "worktree path is not valid UTF-8".to_string())?;
    if target.exists() {
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(target_str);
        run_git(&args, &root)?;
    }
    let _ = run_git(&["worktree", "prune"], &root);
    let _ = run_git(&["branch", "-D", branch], &root);
    Ok(())
}
