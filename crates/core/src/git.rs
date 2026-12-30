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

/// One commit entry in `git log`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCommit {
    pub hash: String,
    pub short_hash: String,
    pub author: String,
    pub email: String,
    pub date: String,
    pub timestamp_ms: i64,
    pub refs: Vec<String>,
    pub subject: String,
}

/// One local branch entry in `git branches`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranch {
    pub name: String,
    pub current: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub head: String,
    #[serde(default)]
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitBranches {
    pub current: String,
    pub branches: Vec<GitBranch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitCheckoutResult {
    pub branch: String,
    pub previous: String,
    pub status: GitStatus,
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

/// Validate a branch name for checkout (local branch names only).
pub fn validate_branch_name(raw: &str) -> Result<String, String> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 120 {
        return Err("invalid branch name: must be 1-120 characters".to_string());
    }
    if name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
    {
        return Err(format!("invalid branch name '{name}'"));
    }
    for segment in name.split('/') {
        if segment.is_empty()
            || segment.starts_with('.')
            || segment.ends_with(".lock")
            || !segment
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        {
            return Err(format!(
                "invalid branch name '{name}': use letters, digits, '/', '-', '_' or '.'"
            ));
        }
    }
    Ok(name.to_string())
}

/// Recent commit history (`git log`) newest first, bounded to 1..=200 entries.
pub fn log(repo: Option<&str>, limit: usize) -> Result<Vec<GitCommit>, String> {
    let root = repo_root(repo)?;
    let limit = limit.clamp(1, 200);
    let format = "--pretty=format:%H%x1f%h%x1f%an%x1f%ae%x1f%aI%x1f%at%x1f%D%x1f%s";
    let raw = match run_git(&["log", &format!("-n{limit}"), format], &root) {
        Ok(raw) => raw,
        Err(err) => {
            let lower = err.to_ascii_lowercase();
            if lower.contains("does not have any commits")
                || lower.contains("unknown revision")
                || lower.contains("bad default revision")
            {
                return Ok(Vec::new());
            }
            return Err(err);
        }
    };
    let mut commits = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\x1f').collect();
        if fields.len() < 8 {
            continue;
        }
        let refs = fields[6]
            .split(", ")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .collect();
        commits.push(GitCommit {
            hash: fields[0].trim().to_string(),
            short_hash: fields[1].trim().to_string(),
            author: fields[2].trim().to_string(),
            email: fields[3].trim().to_string(),
            date: fields[4].trim().to_string(),
            timestamp_ms: fields[5].trim().parse::<i64>().unwrap_or(0) * 1000,
            refs,
            subject: fields[7].trim().to_string(),
        });
    }
    Ok(commits)
}

/// Local branches with current/upstream/head/subject info.
pub fn branches(repo: Option<&str>) -> Result<GitBranches, String> {
    let root = repo_root(repo)?;
    let current = run_git(&["rev-parse", "--abbrev-ref", "HEAD"], &root)
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    // `git branch --format` does not expand `%x1f`; use literal tabs instead.
    let raw = run_git(
        &[
            "branch",
            "--format=%(HEAD)\t%(refname:short)\t%(upstream:short)\t%(objectname:short)\t%(subject)",
        ],
        &root,
    )?;
    let mut list = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 2 || fields[1].trim().is_empty() {
            continue;
        }
        list.push(GitBranch {
            name: fields[1].trim().to_string(),
            current: fields[0].trim() == "*",
            upstream: fields
                .get(2)
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            head: fields
                .get(3)
                .map(|value| value.trim().to_string())
                .unwrap_or_default(),
            subject: fields
                .get(4..)
                .map(|rest| rest.join("\t").trim().to_string())
                .unwrap_or_default(),
        });
    }
    Ok(GitBranches {
        current,
        branches: list,
    })
}

/// Switch to an existing local branch and return the fresh status.
pub fn checkout(repo: Option<&str>, branch: &str) -> Result<GitCheckoutResult, String> {
    let branch = validate_branch_name(branch)?;
    let root = repo_root(repo)?;
    let previous = run_git(&["rev-parse", "--abbrev-ref", "HEAD"], &root)
        .map(|value| value.trim().to_string())
        .unwrap_or_default();
    run_git(&["checkout", &branch], &root)?;
    let status = parse_status(&root)?;
    Ok(GitCheckoutResult {
        branch,
        previous,
        status,
    })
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
        for good in ["main", "feature/x-1", "fix_2.0"] {
            assert_eq!(validate_branch_name(good).unwrap(), good);
        }
        for bad in [
            "",
            "-x",
            "bad name",
            "a..b",
            "feat//x",
            "/lead",
            "trail.",
            "seg/.hidden",
            "x.lock",
            "a@{b}",
        ] {
            assert!(
                validate_branch_name(bad).is_err(),
                "expected reject: {bad:?}"
            );
        }
    }
}
