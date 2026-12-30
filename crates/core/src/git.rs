//! Git source control helpers for the `git` command and source control UI:
//! status, diff, stage/unstage and commit inside a repository (`--repo` or the
//! process working directory).

use crate::worktrees::repo_root;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};
use std::process::Command;

const MAX_DIFF_CHARS: usize = 200_000;

/// One changed path reported by `git status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitEntry {
    pub path: String,
    pub index: String,
    pub worktree: String,
    pub status: String,
    pub staged: bool,
}

/// Repository status summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatus {
    pub repo_root: String,
    pub branch: String,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub clean: bool,
    pub entries: Vec<GitEntry>,
}

/// Diff for the working tree or the staged index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiff {
    pub path: Option<String>,
    pub staged: bool,
    pub diff: String,
    pub lines: usize,
    pub truncated: bool,
}

/// Result of a successful commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommitResult {
    pub hash: String,
    pub short_hash: String,
    pub message: String,
    pub branch: String,
}

fn git_command(cwd: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn run_git(args: &[&str], cwd: &Path) -> Result<String, String> {
    let output = git_command(cwd)
        .args(args)
        .output()
        .map_err(|err| format!("failed to run git: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        Ok(stdout)
    } else if stderr.is_empty() {
        Err(format!(
            "git {} failed with {}",
            args.join(" "),
            output.status
        ))
    } else {
        Err(stderr)
    }
}

fn validate_rel_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("path must not be empty".to_string());
    }
    if trimmed.starts_with('-') {
        return Err(format!(
            "invalid path '{trimmed}': paths must not start with '-'"
        ));
    }
    if trimmed.contains('\0') || trimmed.contains('\n') || trimmed.contains('\r') {
        return Err(format!(
            "invalid path '{trimmed}': control characters are not allowed"
        ));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(format!(
            "invalid path '{trimmed}': paths must be relative to the repository"
        ));
    }
    for component in path.components() {
        match component {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(format!(
                    "invalid path '{trimmed}': '..' and root components are not allowed"
                ));
            }
        }
    }
    Ok(trimmed.to_string())
}

fn status_label(index: char, worktree: char) -> &'static str {
    if index == '?' && worktree == '?' {
        return "untracked";
    }
    if index == '!' && worktree == '!' {
        return "ignored";
    }
    if index == 'U'
        || worktree == 'U'
        || (index == 'A' && worktree == 'A')
        || (index == 'D' && worktree == 'D')
    {
        return "conflicted";
    }
    let code = if worktree != ' ' && worktree != '?' {
        worktree
    } else {
        index
    };
    match code {
        'M' => "modified",
        'A' => "added",
        'D' => "deleted",
        'R' => "renamed",
        'C' => "copied",
        'T' => "typechange",
        _ => "changed",
    }
}

fn parse_status(root: &Path) -> Result<GitStatus, String> {
    let branch_raw = run_git(&["rev-parse", "--abbrev-ref", "HEAD"], root)
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|_| "HEAD".to_string());
    let detached = branch_raw == "HEAD";
    let branch = if detached {
        run_git(&["rev-parse", "--short", "HEAD"], root)
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|_| "HEAD".to_string())
    } else {
        branch_raw
    };
    let upstream = run_git(
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
        root,
    )
    .ok()
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty());
    let (mut ahead, mut behind) = (0u32, 0u32);
    if upstream.is_some()
        && let Ok(counts) = run_git(
            &["rev-list", "--left-right", "--count", "HEAD...@{upstream}"],
            root,
        )
    {
        let mut parts = counts.split_whitespace();
        ahead = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        behind = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    }
    let raw = run_git(&["status", "--porcelain=v1", "-z"], root)?;
    let records: Vec<&str> = raw.split('\0').collect();
    let mut entries = Vec::new();
    let mut index = 0usize;
    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.len() < 4 {
            continue;
        }
        let chars: Vec<char> = record.chars().collect();
        if chars.len() < 3 || chars[2] != ' ' {
            continue;
        }
        let x = chars[0];
        let y = chars[1];
        let path: String = chars[3..].iter().collect();
        if matches!(x, 'R' | 'C') {
            // Rename/copy entries carry the original path as the next record.
            index += 1;
        }
        entries.push(GitEntry {
            path,
            index: x.to_string(),
            worktree: y.to_string(),
            status: status_label(x, y).to_string(),
            staged: x != ' ' && x != '?' && x != '!',
        });
    }
    let clean = entries.is_empty();
    Ok(GitStatus {
        repo_root: root.display().to_string(),
        branch,
        detached,
        upstream,
        ahead,
        behind,
        clean,
        entries,
    })
}

/// Repository status (branch, upstream, ahead/behind and changed paths).
pub fn status(repo: Option<&str>) -> Result<GitStatus, String> {
    let root = repo_root(repo)?;
    parse_status(&root)
}

/// Unified diff of the working tree (`staged = false`) or the index.
pub fn diff(repo: Option<&str>, path: Option<&str>, staged: bool) -> Result<GitDiff, String> {
    let root = repo_root(repo)?;
    let clean_path = match path.map(str::trim).filter(|value| !value.is_empty()) {
        Some(raw) => Some(validate_rel_path(raw)?),
        None => None,
    };
    let mut args: Vec<&str> = vec!["diff", "--no-color", "--no-ext-diff"];
    if staged {
        args.push("--cached");
    }
    if let Some(path) = &clean_path {
        args.push("--");
        args.push(path.as_str());
    }
    let raw = run_git(&args, &root)?;
    let total_chars = raw.chars().count();
    let truncated = total_chars > MAX_DIFF_CHARS;
    let diff_text = if truncated {
        let mut out: String = raw.chars().take(MAX_DIFF_CHARS).collect();
        out.push_str("\n…[truncated]");
        out
    } else {
        raw
    };
    let lines = diff_text.lines().count();
    Ok(GitDiff {
        path: clean_path,
        staged,
        diff: diff_text,
        lines,
        truncated,
    })
}

fn validate_paths(paths: &[String]) -> Result<Vec<String>, String> {
    if paths.is_empty() {
        return Err("missing path(s)".to_string());
    }
    paths.iter().map(|path| validate_rel_path(path)).collect()
}

/// Stage paths (`git add -A -- <paths>`) and return the fresh status.
pub fn stage(repo: Option<&str>, paths: &[String]) -> Result<GitStatus, String> {
    let paths = validate_paths(paths)?;
    let root = repo_root(repo)?;
    let mut args: Vec<&str> = vec!["add", "-A", "--"];
    args.extend(paths.iter().map(String::as_str));
    run_git(&args, &root)?;
    parse_status(&root)
}

/// Unstage paths and return the fresh status.
pub fn unstage(repo: Option<&str>, paths: &[String]) -> Result<GitStatus, String> {
    let paths = validate_paths(paths)?;
    let root = repo_root(repo)?;
    let mut args: Vec<&str> = vec!["reset", "-q", "HEAD", "--"];
    args.extend(paths.iter().map(String::as_str));
    if let Err(err) = run_git(&args, &root) {
        // Repositories without a HEAD commit cannot `reset HEAD`; fall back to
        // removing the paths from the index.
        let mut fallback: Vec<&str> = vec!["rm", "--cached", "-r", "-q", "--"];
        fallback.extend(paths.iter().map(String::as_str));
        run_git(&fallback, &root).map_err(|_| err)?;
    }
    parse_status(&root)
}

fn has_staged_changes(root: &Path) -> Result<bool, String> {
    let output = git_command(root)
        .args(["diff", "--cached", "--quiet"])
        .output()
        .map_err(|err| format!("failed to run git: {err}"))?;
    match output.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(format!(
            "git diff --cached --quiet failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

/// Commit the staged changes with `git commit -m <message>`.
pub fn commit(repo: Option<&str>, message: &str) -> Result<GitCommitResult, String> {
    let message = message.trim();
    if message.is_empty() {
        return Err("commit message must not be empty".to_string());
    }
    if message.chars().count() > 4000 {
        return Err("commit message is too long (maximum 4000 characters)".to_string());
    }
    let root = repo_root(repo)?;
    if !has_staged_changes(&root)? {
        return Err("nothing staged to commit (run 'git stage <path>' first)".to_string());
    }
    run_git(&["commit", "-m", message], &root)?;
    let hash = run_git(&["rev-parse", "HEAD"], &root)?.trim().to_string();
    let short_hash = run_git(&["rev-parse", "--short", "HEAD"], &root)?
        .trim()
        .to_string();
    let status = parse_status(&root)?;
    Ok(GitCommitResult {
        hash,
        short_hash,
        message: message.to_string(),
        branch: status.branch,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_relative_paths_and_messages() {
        assert_eq!(validate_rel_path("src/lib.rs").unwrap(), "src/lib.rs");
        for bad in [
            "",
            "-x",
            "../escape",
            "a/../../b",
            "/abs/path",
            "line\nbreak",
        ] {
            assert!(validate_rel_path(bad).is_err(), "expected reject: {bad:?}");
        }
        assert!(validate_paths(&[]).is_err());
        assert!(commit(None, "").is_err());
    }
}
