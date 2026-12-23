//! The saved queries and their folders, kept only on this computer. Never log a
//! query: its text may hold sensitive values.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::drivers::{DbError, ErrorKind, Result};
use crate::json_file;
use crate::redact::redact;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedQuery {
    pub id: String,
    pub name: String,
    /// Empty when the query is in no folder.
    pub folder: String,
    pub connection_id: String,
    /// Kept with the query, so it outlives the connection.
    pub connection_name: String,
    pub sql: String,
    pub favorite: bool,
    /// Milliseconds since the Unix epoch.
    #[serde(default)]
    pub last_run_at: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Library {
    pub queries: Vec<SavedQuery>,
    pub folders: Vec<String>,
}

pub struct SavedQueries {
    queries: PathBuf,
    folders: PathBuf,
    lock: Mutex<()>,
}

impl SavedQueries {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            queries: dir.join("saved_queries.json"),
            folders: dir.join("saved_folders.json"),
            lock: Mutex::new(()),
        }
    }

    fn locked(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn list(&self) -> Result<Library> {
        let _guard = self.locked();
        Ok(Library {
            queries: json_file::read(&self.queries)?,
            folders: json_file::read(&self.folders)?,
        })
    }

    /// Adds a query, or replaces the one with the same id, keeping when it last ran.
    /// An empty id gets a new one. A query that may hold a password is refused:
    /// masking it, as the history does, would save a query that no longer works.
    pub fn save(&self, mut query: SavedQuery) -> Result<SavedQuery> {
        query.name = query.name.trim().to_owned();
        query.folder = query.folder.trim().to_owned();
        if query.name.is_empty() {
            return Err(DbError::new(ErrorKind::Other, "Give the query a name"));
        }
        if redact(&query.sql) != query.sql {
            return Err(DbError::new(
                ErrorKind::Other,
                "This query may contain a password or secret, so it was not saved.",
            ));
        }
        if query.id.is_empty() {
            query.id = uuid::Uuid::new_v4().to_string();
        }
        let _guard = self.locked();
        let mut queries: Vec<SavedQuery> = json_file::read(&self.queries)?;
        self.add_folder(&query.folder)?;
        match queries.iter_mut().find(|q| q.id == query.id) {
            Some(old) => {
                query.last_run_at = old.last_run_at;
                *old = query.clone();
            }
            None => queries.push(query.clone()),
        }
        json_file::write(&self.queries, &queries)?;
        Ok(query)
    }

    /// A folder that already exists, or a blank name, changes nothing.
    pub fn create_folder(&self, name: &str) -> Result<()> {
        let _guard = self.locked();
        self.add_folder(name.trim())
    }

    fn add_folder(&self, name: &str) -> Result<()> {
        let mut folders: Vec<String> = json_file::read(&self.folders)?;
        if name.is_empty() || folders.iter().any(|f| f == name) {
            return Ok(());
        }
        folders.push(name.to_owned());
        json_file::write(&self.folders, &folders)
    }

    pub fn mark_run(&self, id: &str, at: u64) -> Result<()> {
        let _guard = self.locked();
        let mut queries: Vec<SavedQuery> = json_file::read(&self.queries)?;
        let Some(query) = queries.iter_mut().find(|q| q.id == id) else {
            return Ok(());
        };
        query.last_run_at = Some(at);
        json_file::write(&self.queries, &queries)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("teiu-saved-{}", uuid::Uuid::new_v4())))
        }

        fn saved(&self) -> SavedQueries {
            SavedQueries::new(self.0.clone())
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn query(sql: &str) -> SavedQuery {
        SavedQuery {
            id: String::new(),
            name: "Paid orders".into(),
            folder: String::new(),
            connection_id: "c".into(),
            connection_name: "shop_dev".into(),
            sql: sql.into(),
            favorite: false,
            last_run_at: None,
        }
    }

    #[test]
    fn keeps_a_saved_query_between_launches() {
        // Arrange
        let temp = Temp::new();
        temp.saved().save(query("SELECT 1")).unwrap();

        // Act
        let library = temp.saved().list().unwrap();

        // Assert
        assert_eq!(library.queries[0].sql, "SELECT 1");
    }

    #[test]
    fn replaces_the_query_saved_again() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        let mut first = saved.save(query("SELECT 1")).unwrap();
        first.sql = "SELECT 2".into();

        // Act
        saved.save(first).unwrap();

        // Assert
        let sql: Vec<_> = saved
            .list()
            .unwrap()
            .queries
            .into_iter()
            .map(|q| q.sql)
            .collect();
        assert_eq!(sql, ["SELECT 2"]);
    }

    #[test]
    fn keeps_the_last_run_of_a_query_saved_again() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        let first = saved.save(query("SELECT 1")).unwrap();
        saved.mark_run(&first.id, 5).unwrap();

        // Act
        saved.save(first).unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().queries[0].last_run_at, Some(5));
    }

    #[test]
    fn refuses_a_query_without_a_name() {
        // Arrange
        let temp = Temp::new();
        let unnamed = SavedQuery {
            name: "  ".into(),
            ..query("SELECT 1")
        };

        // Act
        let result = temp.saved().save(unnamed);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn never_writes_a_password_to_the_file() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();

        // Act
        let _ = saved.save(query("ALTER ROLE ana PASSWORD 'hunter2'"));

        // Assert
        let file = fs::read_to_string(&saved.queries).unwrap_or_default();
        assert!(!file.contains("hunter2"));
    }

    #[test]
    fn keeps_the_folder_of_a_saved_query() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        let filed = SavedQuery {
            folder: "Reports".into(),
            ..query("SELECT 1")
        };

        // Act
        saved.save(filed).unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().folders, ["Reports"]);
    }

    #[test]
    fn creates_a_folder_only_once() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.create_folder("Reports").unwrap();

        // Act
        saved.create_folder(" Reports ").unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().folders, ["Reports"]);
    }

    #[test]
    fn records_when_a_query_last_ran() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        let stored = saved.save(query("SELECT 1")).unwrap();

        // Act
        saved.mark_run(&stored.id, 7).unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().queries[0].last_run_at, Some(7));
    }
}
