//! Persistent storage backed by the embedded `redb` key-value database.
//!
//! Four tables are maintained:
//! * `tasks`       – task id -> JSON task record
//! * `task_index`  – `{created_ms:013}:{task_id}` -> task id (ordered listing)
//! * `events`      – `{timestamp_ms:016}:{event_id}` -> JSON event
//! * `kv`          – arbitrary UTF-8 key/value pairs for other subsystems

use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use std::fs;
use std::path::{Path, PathBuf};
use wor_event::Event;
use wor_model::Task;

const TASKS: TableDefinition<&str, &[u8]> = TableDefinition::new("tasks");
const TASK_INDEX: TableDefinition<&str, &str> = TableDefinition::new("task_index");
const EVENTS: TableDefinition<&str, &[u8]> = TableDefinition::new("events");
const KV: TableDefinition<&str, &[u8]> = TableDefinition::new("kv");

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("storage error: {0}")]
    Database(String),
    #[error("storage serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("failed to prepare storage directory {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

fn db_err<E: std::fmt::Display>(err: E) -> StorageError {
    StorageError::Database(err.to_string())
}

/// Handle to the embedded database. Cheap to share behind an `Arc`.
pub struct Storage {
    db: Database,
    path: PathBuf,
}

impl Storage {
    /// Open or create the database at `path`, ensuring all tables exist.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| StorageError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
        }
        let db = Database::create(path).map_err(db_err)?;
        let write_txn = db.begin_write().map_err(db_err)?;
        {
            write_txn.open_table(TASKS).map_err(db_err)?;
            write_txn.open_table(TASK_INDEX).map_err(db_err)?;
            write_txn.open_table(EVENTS).map_err(db_err)?;
            write_txn.open_table(KV).map_err(db_err)?;
        }
        write_txn.commit().map_err(db_err)?;
        Ok(Self {
            db,
            path: path.to_path_buf(),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Insert or replace a task record and its ordering index entry.
    pub fn save_task(&self, task: &Task) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec(task)?;
        let index_key = format!("{:013}:{}", task.created_at_ms, task.id);
        let write_txn = self.db.begin_write().map_err(db_err)?;
        {
            let mut tasks = write_txn.open_table(TASKS).map_err(db_err)?;
            tasks
                .insert(task.id.as_str(), bytes.as_slice())
                .map_err(db_err)?;
            let mut index = write_txn.open_table(TASK_INDEX).map_err(db_err)?;
            index
                .insert(index_key.as_str(), task.id.as_str())
                .map_err(db_err)?;
        }
        write_txn.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_task(&self, id: &str) -> Result<Option<Task>, StorageError> {
        let read_txn = self.db.begin_read().map_err(db_err)?;
        let table = read_txn.open_table(TASKS).map_err(db_err)?;
        match table.get(id).map_err(db_err)? {
            Some(guard) => Ok(Some(serde_json::from_slice(guard.value())?)),
            None => Ok(None),
        }
    }

    /// Tasks ordered by creation time, newest first.
    pub fn list_tasks(&self, limit: usize) -> Result<Vec<Task>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let read_txn = self.db.begin_read().map_err(db_err)?;
        let index = read_txn.open_table(TASK_INDEX).map_err(db_err)?;
        let tasks_table = read_txn.open_table(TASKS).map_err(db_err)?;
        let mut tasks = Vec::new();
        for item in index.range(..).map_err(db_err)?.rev().take(limit) {
            let (_, id_guard) = item.map_err(db_err)?;
            let id = id_guard.value();
            if let Some(bytes) = tasks_table.get(id).map_err(db_err)? {
                tasks.push(serde_json::from_slice(bytes.value())?);
            }
        }
        Ok(tasks)
    }

    /// Append an event to the durable event log.
    pub fn append_event(&self, event: &Event) -> Result<(), StorageError> {
        let bytes = serde_json::to_vec(event)?;
        let key = format!("{:016}:{}", event.timestamp_ms, event.id);
        let write_txn = self.db.begin_write().map_err(db_err)?;
        {
            let mut events = write_txn.open_table(EVENTS).map_err(db_err)?;
            events
                .insert(key.as_str(), bytes.as_slice())
                .map_err(db_err)?;
        }
        write_txn.commit().map_err(db_err)?;
        Ok(())
    }

    /// Most recent `limit` events in chronological order (oldest first).
    pub fn list_events(&self, limit: usize) -> Result<Vec<Event>, StorageError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let read_txn = self.db.begin_read().map_err(db_err)?;
        let events = read_txn.open_table(EVENTS).map_err(db_err)?;
        let mut out = Vec::new();
        for item in events.range(..).map_err(db_err)?.rev().take(limit) {
            let (_, bytes) = item.map_err(db_err)?;
            out.push(serde_json::from_slice(bytes.value())?);
        }
        out.reverse();
        Ok(out)
    }

    pub fn put_kv(&self, key: &str, value: &str) -> Result<(), StorageError> {
        let write_txn = self.db.begin_write().map_err(db_err)?;
        {
            let mut kv = write_txn.open_table(KV).map_err(db_err)?;
            kv.insert(key, value.as_bytes()).map_err(db_err)?;
        }
        write_txn.commit().map_err(db_err)?;
        Ok(())
    }

    pub fn get_kv(&self, key: &str) -> Result<Option<String>, StorageError> {
        let read_txn = self.db.begin_read().map_err(db_err)?;
        let kv = read_txn.open_table(KV).map_err(db_err)?;
        match kv.get(key).map_err(db_err)? {
            Some(guard) => Ok(Some(String::from_utf8_lossy(guard.value()).into_owned())),
            None => Ok(None),
        }
    }

    pub fn delete_kv(&self, key: &str) -> Result<bool, StorageError> {
        let write_txn = self.db.begin_write().map_err(db_err)?;
        let existed;
        {
            let mut kv = write_txn.open_table(KV).map_err(db_err)?;
            existed = kv.remove(key).map_err(db_err)?.is_some();
        }
        write_txn.commit().map_err(db_err)?;
        Ok(existed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wor_event::EventKind;
    use wor_model::now_ms;
    use wor_model::{Capability, TaskStatus};

    fn sample_task(id: &str, created_at_ms: i64) -> Task {
        Task {
            id: id.to_string(),
            capability: Capability::new("math.evaluate").unwrap(),
            input: json!({"expression": "1+1"}),
            timeout_ms: Some(1000),
            status: TaskStatus::Succeeded,
            backend_id: Some("embedded.calc".into()),
            output: Some(json!({"value": 2.0})),
            error: None,
            created_at_ms,
            started_at_ms: Some(created_at_ms),
            finished_at_ms: Some(created_at_ms + 1),
            requested_by: Some("local".into()),
        }
    }

    #[test]
    fn persists_tasks_in_order_and_reloads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wor.redb");
        {
            let storage = Storage::open(&path).unwrap();
            storage.save_task(&sample_task("t1", 100)).unwrap();
            storage.save_task(&sample_task("t2", 300)).unwrap();
            storage.save_task(&sample_task("t3", 200)).unwrap();

            let one = storage.get_task("t2").unwrap().unwrap();
            assert_eq!(one.id, "t2");
            assert_eq!(one.output, Some(json!({"value": 2.0})));
            assert!(storage.get_task("missing").unwrap().is_none());

            let listed: Vec<String> = storage
                .list_tasks(10)
                .unwrap()
                .into_iter()
                .map(|t| t.id)
                .collect();
            assert_eq!(listed, vec!["t2", "t3", "t1"]);
            assert_eq!(storage.list_tasks(2).unwrap().len(), 2);
            assert!(storage.list_tasks(0).unwrap().is_empty());
        }
        let reopened = Storage::open(&path).unwrap();
        assert_eq!(reopened.list_tasks(10).unwrap().len(), 3);
    }

    #[test]
    fn persists_events_chronologically() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("wor.redb")).unwrap();
        let mut first = Event::new(EventKind::SystemStarting, "core", json!({"n": 1}));
        first.timestamp_ms = 1000;
        let mut second = Event::new(EventKind::SystemStarted, "core", json!({"n": 2}));
        second.timestamp_ms = 2000;
        let mut third = Event::new(EventKind::SystemStopped, "core", json!({"n": 3}));
        third.timestamp_ms = 3000;
        // Insert out of order to verify key ordering.
        storage.append_event(&second).unwrap();
        storage.append_event(&first).unwrap();
        storage.append_event(&third).unwrap();

        let all = storage.list_events(10).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].kind, EventKind::SystemStarting);
        assert_eq!(all[1].kind, EventKind::SystemStarted);
        assert_eq!(all[2].kind, EventKind::SystemStopped);

        let last_two = storage.list_events(2).unwrap();
        assert_eq!(last_two.len(), 2);
        assert_eq!(last_two[0].kind, EventKind::SystemStarted);
        assert_eq!(last_two[1].kind, EventKind::SystemStopped);
    }

    #[test]
    fn key_value_store_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("wor.redb")).unwrap();
        assert_eq!(storage.get_kv("missing").unwrap(), None);
        storage.put_kv("greeting", "hello").unwrap();
        assert_eq!(
            storage.get_kv("greeting").unwrap().as_deref(),
            Some("hello")
        );
        storage.put_kv("greeting", "updated").unwrap();
        assert_eq!(
            storage.get_kv("greeting").unwrap().as_deref(),
            Some("updated")
        );
        assert!(storage.delete_kv("greeting").unwrap());
        assert!(!storage.delete_kv("greeting").unwrap());
        let _ = now_ms();
    }
}
