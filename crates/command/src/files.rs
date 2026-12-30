//! Embedded workspace files backend: list directories, read files and write
//! files. All paths are resolved inside a workspace root (the server working
//! directory by default, or an explicit `root`/`cwd` input) and cannot escape
//! it with `..`, absolute paths or symlinks.

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;
use wor_interface::{Backend, BackendError};
use wor_model::{BackendDescriptor, BackendKind, Capability, HealthReport, Task};

pub const FILES_LIST_CAPABILITY: &str = "files.list";
pub const FILES_READ_CAPABILITY: &str = "files.read";
pub const FILES_WRITE_CAPABILITY: &str = "files.write";

const MAX_LIST_ENTRIES: usize = 2000;
const DEFAULT_LIST_ENTRIES: usize = 500;
const MAX_READ_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_READ_BYTES: usize = 256 * 1024;
const MAX_WRITE_BYTES: usize = 4 * 1024 * 1024;
const HEAVY_DIRS: &[&str] = &[".git", "node_modules", "target"];

/// Embedded backend that browses and edits files inside the workspace.
pub struct FilesBackend {
    descriptor: BackendDescriptor,
}

impl FilesBackend {
    pub fn embedded() -> Self {
        Self::custom("embedded.files", BackendKind::Embedded, "Files")
    }

    pub fn custom(id: &str, kind: BackendKind, name: &str) -> Self {
        Self {
            descriptor: BackendDescriptor::new(
                id,
                name,
                env!("CARGO_PKG_VERSION"),
                kind,
                "Lists, reads and writes files inside the workspace directory",
                vec![
                    Capability::new(FILES_LIST_CAPABILITY).expect("valid built-in capability"),
                    Capability::new(FILES_READ_CAPABILITY).expect("valid built-in capability"),
                    Capability::new(FILES_WRITE_CAPABILITY).expect("valid built-in capability"),
                    Capability::new(crate::document::DOCUMENT_PREVIEW_CAPABILITY)
                        .expect("valid built-in capability"),
                ],
            ),
        }
    }
}

impl Backend for FilesBackend {
    fn descriptor(&self) -> BackendDescriptor {
        self.descriptor.clone()
    }

    fn execute(&self, task: &Task) -> Result<Value, BackendError> {
        match task.capability.as_str() {
            FILES_LIST_CAPABILITY => list(task),
            FILES_READ_CAPABILITY => read(task),
            FILES_WRITE_CAPABILITY => write(task),
            crate::document::DOCUMENT_PREVIEW_CAPABILITY => crate::document::preview(task),
            other => Err(BackendError::unsupported(format!(
                "{} does not support {other}",
                self.descriptor.id
            ))),
        }
    }

    fn health(&self) -> HealthReport {
        HealthReport::healthy("filesystem available")
    }
}

pub(crate) fn root_for(task: &Task) -> Result<PathBuf, BackendError> {
    let base = std::env::current_dir()
        .map_err(|e| BackendError::execution(format!("cannot determine working directory: {e}")))?;
    let raw = task
        .input
        .get("root")
        .or_else(|| task.input.get("cwd"))
        .and_then(Value::as_str);
    let root = match raw {
        Some(dir) if !dir.trim().is_empty() => {
            let path = Path::new(dir);
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                base.join(path)
            }
        }
        _ => base,
    };
    let root = fs::canonicalize(&root).map_err(|e| {
        BackendError::invalid_input(format!(
            "workspace directory '{}' is not accessible: {e}",
            root.display()
        ))
    })?;
    if !root.is_dir() {
        return Err(BackendError::invalid_input(format!(
            "workspace '{}' is not a directory",
            root.display()
        )));
    }
    Ok(root)
}

/// Normalize `raw` as a workspace-relative path, rejecting absolute paths and
/// any `..` component.
pub(crate) fn relative_path(raw: Option<&str>) -> Result<PathBuf, BackendError> {
    let raw = raw.unwrap_or("").trim().replace('\\', "/");
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "." {
        return Ok(PathBuf::new());
    }
    // Reject rooted or drive-qualified paths before treating them as relative.
    if trimmed.starts_with('/') || trimmed.as_bytes().get(1).is_some_and(|byte| *byte == b':') {
        return Err(BackendError::invalid_input(format!(
            "path '{raw}' must stay inside the workspace (no absolute paths or '..')"
        )));
    }
    let mut out = PathBuf::new();
    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(BackendError::invalid_input(format!(
                    "path '{raw}' must stay inside the workspace (no absolute paths or '..')"
                )));
            }
        }
    }
    Ok(out)
}

pub(crate) fn resolve(root: &Path, rel: &Path) -> Result<PathBuf, BackendError> {
    let joined = root.join(rel);
    let canonical = fs::canonicalize(&joined)
        .map_err(|e| BackendError::execution(format!("cannot access '{}': {e}", rel.display())))?;
    if !canonical.starts_with(root) {
        return Err(BackendError::invalid_input(format!(
            "path '{}' escapes the workspace",
            rel.display()
        )));
    }
    Ok(canonical)
}

/// POSIX-style path relative to the workspace root, used in API payloads.
pub(crate) fn display_rel(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Render the canonical root without the Windows verbatim `\\?\` prefix.
fn display_root(root: &Path) -> String {
    let text = root.display().to_string();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

fn modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|dur| dur.as_millis() as u64)
}

fn list(task: &Task) -> Result<Value, BackendError> {
    let root = root_for(task)?;
    let rel = relative_path(task.input.get("path").and_then(Value::as_str))?;
    let dir = resolve(&root, &rel)?;
    if !dir.is_dir() {
        return Err(BackendError::invalid_input(format!(
            "'{}' is not a directory",
            display_rel(&root, &dir)
        )));
    }
    let include_hidden = task
        .input
        .get("include_hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let limit = task
        .input
        .get("max_entries")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, MAX_LIST_ENTRIES))
        .unwrap_or(DEFAULT_LIST_ENTRIES);

    let mut entries: Vec<(bool, String, Value)> = Vec::new();
    let mut truncated = false;
    let read_dir = fs::read_dir(&dir).map_err(|e| {
        BackendError::execution(format!("cannot list '{}': {e}", display_rel(&root, &dir)))
    })?;
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && !include_hidden {
            continue;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let is_dir = meta.is_dir();
        if is_dir && HEAVY_DIRS.contains(&name.as_str()) && !include_hidden {
            continue;
        }
        let rel_path = display_rel(&root, &path);
        let item = json!({
            "name": name,
            "path": rel_path,
            "kind": if is_dir { "dir" } else { "file" },
            "size": if is_dir { Value::Null } else { json!(meta.len()) },
            "modified_ms": modified_ms(&meta),
        });
        entries.push((is_dir, name, item));
        if entries.len() > limit {
            truncated = true;
            entries.sort_by(|a, b| match (a.0, b.0) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.1.to_lowercase().cmp(&b.1.to_lowercase()),
            });
            entries.truncate(limit);
            break;
        }
    }
    entries.sort_by(|a, b| match (a.0, b.0) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.1.to_lowercase().cmp(&b.1.to_lowercase()),
    });
    if entries.len() > limit {
        entries.truncate(limit);
        truncated = true;
    }
    let items: Vec<Value> = entries.into_iter().map(|(_, _, item)| item).collect();
    Ok(json!({
        "root": display_root(&root),
        "path": display_rel(&root, &dir),
        "entries": items,
        "truncated": truncated,
    }))
}

fn read(task: &Task) -> Result<Value, BackendError> {
    let root = root_for(task)?;
    let rel = relative_path(task.input.get("path").and_then(Value::as_str))?;
    if rel.as_os_str().is_empty() {
        return Err(BackendError::invalid_input(
            "files.read requires a non-empty 'path'",
        ));
    }
    let file = resolve(&root, &rel)?;
    let meta = fs::metadata(&file).map_err(|e| {
        BackendError::execution(format!("cannot stat '{}': {e}", display_rel(&root, &file)))
    })?;
    if !meta.is_file() {
        return Err(BackendError::invalid_input(format!(
            "'{}' is not a file",
            display_rel(&root, &file)
        )));
    }
    let max_bytes = task
        .input
        .get("max_bytes")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, MAX_READ_BYTES))
        .unwrap_or(DEFAULT_READ_BYTES);
    let bytes = fs::read(&file).map_err(|e| {
        BackendError::execution(format!("cannot read '{}': {e}", display_rel(&root, &file)))
    })?;
    let truncated = bytes.len() > max_bytes;
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let binary = slice.iter().take(8192).any(|b| *b == 0);
    let content = if binary {
        String::new()
    } else {
        String::from_utf8_lossy(slice).into_owned()
    };
    Ok(json!({
        "root": display_root(&root),
        "path": display_rel(&root, &file),
        "size": meta.len(),
        "content": content,
        "binary": binary,
        "truncated": truncated,
        "modified_ms": modified_ms(&meta),
    }))
}

fn write(task: &Task) -> Result<Value, BackendError> {
    let root = root_for(task)?;
    let rel = relative_path(task.input.get("path").and_then(Value::as_str))?;
    if rel.as_os_str().is_empty() {
        return Err(BackendError::invalid_input(
            "files.write requires a non-empty 'path'",
        ));
    }
    let Some(content) = task.input.get("content").and_then(Value::as_str) else {
        return Err(BackendError::invalid_input(
            "input must contain a string field 'content'",
        ));
    };
    if content.len() > MAX_WRITE_BYTES {
        return Err(BackendError::invalid_input(format!(
            "content is too large ({} bytes, maximum {MAX_WRITE_BYTES})",
            content.len()
        )));
    }
    let target = root.join(&rel);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            BackendError::execution(format!(
                "cannot create directory for '{}': {e}",
                rel.display()
            ))
        })?;
        let canonical_parent = fs::canonicalize(parent).map_err(|e| {
            BackendError::execution(format!(
                "cannot resolve directory for '{}': {e}",
                rel.display()
            ))
        })?;
        if !canonical_parent.starts_with(&root) {
            return Err(BackendError::invalid_input(format!(
                "path '{}' escapes the workspace",
                rel.display()
            )));
        }
    }
    if target.exists() {
        let canonical = fs::canonicalize(&target).map_err(|e| {
            BackendError::execution(format!("cannot access '{}': {e}", rel.display()))
        })?;
        if !canonical.starts_with(&root) {
            return Err(BackendError::invalid_input(format!(
                "path '{}' escapes the workspace",
                rel.display()
            )));
        }
        if canonical.is_dir() {
            return Err(BackendError::invalid_input(format!(
                "'{}' is a directory",
                rel.display()
            )));
        }
    }
    let existed = target.exists();
    let mut file = fs::File::create(&target)
        .map_err(|e| BackendError::execution(format!("cannot write '{}': {e}", rel.display())))?;
    file.write_all(content.as_bytes())
        .map_err(|e| BackendError::execution(format!("cannot write '{}': {e}", rel.display())))?;
    Ok(json!({
        "root": display_root(&root),
        "path": display_rel(&root, &target),
        "size": content.len(),
        "created": !existed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wor_model::{TaskRequest, TaskStatus};

    fn file_task(capability: &str, input: Value) -> Task {
        let request = TaskRequest::new(Capability::new(capability).unwrap(), input);
        Task {
            id: "test-task".into(),
            capability: request.capability,
            input: request.input,
            timeout_ms: Some(10_000),
            status: TaskStatus::Running,
            backend_id: Some("embedded.files".into()),
            output: None,
            error: None,
            created_at_ms: 0,
            started_at_ms: None,
            finished_at_ms: None,
            requested_by: None,
        }
    }

    fn temp_root() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().display().to_string();
        fs::create_dir_all(dir.path().join("src/nested")).unwrap();
        fs::write(dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(dir.path().join("README.md"), "hello\n").unwrap();
        fs::write(dir.path().join(".hidden"), "secret").unwrap();
        fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        (dir, root)
    }

    #[test]
    fn lists_directories_first_and_hides_heavy_and_hidden_dirs() {
        let (_dir, root) = temp_root();
        let backend = FilesBackend::embedded();
        let output = backend
            .execute(&file_task(FILES_LIST_CAPABILITY, json!({"root": root})))
            .unwrap();
        let names: Vec<&str> = output["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["src", "README.md"]);
        assert_eq!(output["entries"][0]["kind"], "dir");
        assert_eq!(output["entries"][1]["kind"], "file");
        assert_eq!(output["truncated"], false);

        let nested = backend
            .execute(&file_task(
                FILES_LIST_CAPABILITY,
                json!({"root": root, "path": "src"}),
            ))
            .unwrap();
        assert_eq!(nested["path"], "src");
        assert_eq!(nested["entries"][0]["name"], "nested");
        assert_eq!(nested["entries"][0]["kind"], "dir");
        assert_eq!(nested["entries"][1]["name"], "main.rs");
        assert_eq!(nested["entries"][1]["path"], "src/main.rs");

        let all = backend
            .execute(&file_task(
                FILES_LIST_CAPABILITY,
                json!({"root": root, "include_hidden": true}),
            ))
            .unwrap();
        assert!(
            all["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == ".hidden")
        );
        assert!(
            all["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == "node_modules")
        );
    }

    #[test]
    fn reads_text_and_reports_binary_and_truncation() {
        let (dir, root) = temp_root();
        let backend = FilesBackend::embedded();
        let output = backend
            .execute(&file_task(
                FILES_READ_CAPABILITY,
                json!({"root": root, "path": "src/main.rs"}),
            ))
            .unwrap();
        assert_eq!(output["content"], "fn main() {}\n");
        assert_eq!(output["binary"], false);
        assert_eq!(output["truncated"], false);
        assert_eq!(output["size"], 13);

        let truncated = backend
            .execute(&file_task(
                FILES_READ_CAPABILITY,
                json!({"root": root, "path": "src/main.rs", "max_bytes": 4}),
            ))
            .unwrap();
        assert_eq!(truncated["content"], "fn m");
        assert_eq!(truncated["truncated"], true);

        fs::write(dir.path().join("blob.bin"), [0u8, 1, 2, 3]).unwrap();
        let binary = backend
            .execute(&file_task(
                FILES_READ_CAPABILITY,
                json!({"root": root, "path": "blob.bin"}),
            ))
            .unwrap();
        assert_eq!(binary["binary"], true);
        assert_eq!(binary["content"], "");
    }

    #[test]
    fn writes_and_creates_parent_directories() {
        let (_dir, root) = temp_root();
        let backend = FilesBackend::embedded();
        let created = backend
            .execute(&file_task(
                FILES_WRITE_CAPABILITY,
                json!({"root": root, "path": "notes/todo.txt", "content": "write tests\n"}),
            ))
            .unwrap();
        assert_eq!(created["created"], true);
        assert_eq!(created["size"], 12);
        let updated = backend
            .execute(&file_task(
                FILES_WRITE_CAPABILITY,
                json!({"root": root, "path": "notes/todo.txt", "content": "done\n"}),
            ))
            .unwrap();
        assert_eq!(updated["created"], false);
        let read_back = backend
            .execute(&file_task(
                FILES_READ_CAPABILITY,
                json!({"root": root, "path": "notes/todo.txt"}),
            ))
            .unwrap();
        assert_eq!(read_back["content"], "done\n");
    }

    #[test]
    fn rejects_paths_outside_the_workspace() {
        let (_dir, root) = temp_root();
        let backend = FilesBackend::embedded();
        for bad in ["../outside.txt", "src/../../outside.txt", "/etc/passwd"] {
            let err = backend
                .execute(&file_task(
                    FILES_READ_CAPABILITY,
                    json!({"root": root, "path": bad}),
                ))
                .unwrap_err();
            assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        }
        let err = backend
            .execute(&file_task(
                FILES_WRITE_CAPABILITY,
                json!({"root": root, "path": "../escape.txt", "content": "no"}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);
        let err = backend
            .execute(&file_task(
                FILES_LIST_CAPABILITY,
                json!({"root": root, "path": "missing-dir"}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Execution);
    }

    #[test]
    fn rejects_bad_input_and_unknown_capability() {
        let (_dir, root) = temp_root();
        let backend = FilesBackend::embedded();
        let err = backend
            .execute(&file_task(FILES_READ_CAPABILITY, json!({"root": root})))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);

        let err = backend
            .execute(&file_task(
                FILES_WRITE_CAPABILITY,
                json!({"root": root, "path": "x.txt"}),
            ))
            .unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::InvalidInput);

        let mut task = file_task(FILES_LIST_CAPABILITY, json!({"root": root}));
        task.capability = Capability::new("math.evaluate").unwrap();
        let err = backend.execute(&task).unwrap_err();
        assert_eq!(err.kind, wor_interface::BackendErrorKind::Unsupported);

        let descriptor = backend.descriptor();
        assert_eq!(descriptor.id, "embedded.files");
        assert_eq!(descriptor.capabilities.len(), 4);
    }
}
