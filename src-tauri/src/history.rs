//! The queries that were run, kept only on this computer. Never log an entry:
//! query text may hold sensitive values.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::drivers::{Engine, ErrorKind, Result};
use crate::json_file;
use crate::redact::redact_for;

/// Older entries are dropped.
pub const MAX_ENTRIES: usize = 1000;
/// Longer scripts are not recorded: a cut script could lose its WHERE and still run.
pub const MAX_SQL_BYTES: usize = 100_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub connection_id: String,
    /// Kept with the entry, so it outlives the connection.
    pub connection_name: String,
    pub sql: String,
    /// Milliseconds since the Unix epoch.
    pub started_at: u64,
    pub duration_ms: u64,
    /// Decides how passwords are found in `sql`. Not stored.
    #[serde(skip)]
    pub engine: Engine,
}

pub struct History {
    path: PathBuf,
    /// Queries on different connections finish at the same time.
    lock: Mutex<()>,
}

impl History {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            path: dir.join("history.json"),
            lock: Mutex::new(()),
        }
    }

    fn locked(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let _guard = self.locked();
        json_file::read(&self.path)
    }

    /// Stores a run with its passwords removed. An empty id gets a new one.
    pub fn record(&self, mut entry: Entry) -> Result<()> {
        if entry.sql.trim().is_empty() || entry.sql.len() > MAX_SQL_BYTES {
            return Ok(());
        }
        entry.sql = redact_for(entry.engine, &entry.sql);
        if entry.id.is_empty() {
            entry.id = uuid::Uuid::new_v4().to_string();
        }
        let _guard = self.locked();
        let mut entries: Vec<Entry> = json_file::read(&self.path)?;
        entries.insert(0, entry);
        entries.truncate(MAX_ENTRIES);
        json_file::write(&self.path, &entries)
    }

    /// Records a run that reached the server, whether it worked or not.
    pub fn record_run<T>(&self, entry: Entry, outcome: &Result<T>) -> Result<()> {
        // A busy session ran nothing.
        if matches!(outcome, Err(e) if e.kind == ErrorKind::Busy) {
            return Ok(());
        }
        self.record(entry)
    }

    /// Does not read the file first, so it also recovers from a damaged one.
    pub fn clear(&self) -> Result<()> {
        let _guard = self.locked();
        json_file::write::<Entry>(&self.path, &[])
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::drivers::DbError;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("teiu-history-{}", uuid::Uuid::new_v4())))
        }

        fn history(&self) -> History {
            History::new(self.0.clone())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entry(sql: &str) -> Entry {
        Entry {
            id: String::new(),
            connection_id: "c".into(),
            connection_name: "shop_dev".into(),
            sql: sql.into(),
            started_at: 1,
            duration_ms: 2,
            engine: Engine::Postgres,
        }
    }

    #[test]
    fn lists_the_newest_run_first() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();
        history.record(entry("SELECT 1")).unwrap();

        // Act
        history.record(entry("SELECT 2")).unwrap();

        // Assert
        let sql: Vec<_> = history.list().unwrap().into_iter().map(|e| e.sql).collect();
        assert_eq!(sql, ["SELECT 2", "SELECT 1"]);
    }

    #[test]
    fn drops_the_oldest_entry_past_the_limit() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();
        let full: Vec<_> = (0..MAX_ENTRIES).map(|n| entry(&n.to_string())).collect();
        json_file::write(&history.path, &full).unwrap();

        // Act
        history.record(entry("new")).unwrap();

        // Assert
        let entries = history.list().unwrap();
        assert_eq!(
            (entries.len(), entries.last().unwrap().sql.as_str()),
            (MAX_ENTRIES, "998")
        );
    }

    #[test]
    fn does_not_record_a_script_past_the_size_limit() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();

        // Act
        history
            .record(entry(&"x".repeat(MAX_SQL_BYTES + 1)))
            .unwrap();

        // Assert
        assert!(history.list().unwrap().is_empty());
    }

    #[test]
    fn never_writes_a_password_to_the_file() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();

        // Act
        history
            .record(entry("ALTER ROLE ana PASSWORD 'hunter2'"))
            .unwrap();

        // Assert
        assert!(
            !fs::read_to_string(&history.path)
                .unwrap()
                .contains("hunter2")
        );
    }

    #[test]
    fn records_a_run_that_failed() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();
        let failed: Result<()> = Err(DbError::new(ErrorKind::Sql, "syntax error"));

        // Act
        history.record_run(entry("SELEC 1"), &failed).unwrap();

        // Assert
        assert_eq!(history.list().unwrap().len(), 1);
    }

    #[test]
    fn does_not_record_a_run_refused_by_a_busy_session() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();
        let busy: Result<()> = Err(DbError::new(ErrorKind::Busy, "A query is already running"));

        // Act
        history.record_run(entry("SELECT 1"), &busy).unwrap();

        // Assert
        assert!(history.list().unwrap().is_empty());
    }

    #[test]
    fn clears_a_damaged_file() {
        // Arrange
        let temp = Temp::new();
        let history = temp.history();
        fs::create_dir_all(&temp.0).unwrap();
        fs::write(&history.path, "not json").unwrap();

        // Act
        history.clear().unwrap();

        // Assert
        assert!(history.list().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_file_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        // Arrange
        let temp = Temp::new();
        let history = temp.history();

        // Act
        history.record(entry("SELECT 1")).unwrap();

        // Assert
        let mode = fs::metadata(&history.path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
