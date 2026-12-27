//! The saved queries and their folders, kept only on this computer. Never log a
//! query: its text may hold sensitive values.

use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::drivers::{DbError, Engine, ErrorKind, Result};
use crate::json_file;
use crate::redact::may_hold_secret;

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
    /// Held by whoever changes the two files. The assistants' server is another
    /// process, which a mutex does not reach.
    lock_file: PathBuf,
    lock: Mutex<()>,
}

/// The right to use the files, given back when dropped.
struct Locked<'a> {
    _file: File,
    _guard: MutexGuard<'a, ()>,
}

impl SavedQueries {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            queries: dir.join("saved_queries.json"),
            folders: dir.join("saved_folders.json"),
            lock_file: dir.join("saved.lock"),
            lock: Mutex::new(()),
        }
    }

    fn locked(&self) -> Result<Locked<'_>> {
        let guard = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(dir) = self.lock_file.parent() {
            std::fs::create_dir_all(dir).map_err(DbError::other)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&self.lock_file)
            .map_err(DbError::other)?;
        match file.lock() {
            // Some network folders have no locks: the app still works there.
            Err(e) if e.kind() != std::io::ErrorKind::Unsupported => Err(DbError::other(e)),
            _ => Ok(Locked {
                _file: file,
                _guard: guard,
            }),
        }
    }

    pub fn list(&self) -> Result<Library> {
        let _guard = self.locked()?;
        Ok(Library {
            queries: json_file::read(&self.queries)?,
            folders: json_file::read(&self.folders)?,
        })
    }

    /// Adds a query, or replaces the one with the same id, keeping when it last ran.
    /// An empty id gets a new one. A query that may hold a password is refused:
    /// masking it, as the history does, would save a query that no longer works.
    #[cfg(test)]
    fn save(&self, query: SavedQuery) -> Result<SavedQuery> {
        self.save_for(Some(Engine::Postgres), query)
    }

    /// As [`SavedQueries::save`], for a query written for `engine`, or for one that
    /// is no longer known.
    pub fn save_for(&self, engine: Option<Engine>, mut query: SavedQuery) -> Result<SavedQuery> {
        query.name = query.name.trim().to_owned();
        query.folder = query.folder.trim().to_owned();
        if query.name.is_empty() {
            return Err(DbError::new(ErrorKind::Other, "Give the query a name"));
        }
        if may_hold_secret(engine, &query.sql) {
            return Err(DbError::new(
                ErrorKind::Other,
                "This query may contain a password or secret, so it was not saved.",
            ));
        }
        if query.id.is_empty() {
            query.id = uuid::Uuid::new_v4().to_string();
        }
        let _guard = self.locked()?;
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
        let _guard = self.locked()?;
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

    /// An id that is not there changes nothing.
    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = self.locked()?;
        let mut queries: Vec<SavedQuery> = json_file::read(&self.queries)?;
        queries.retain(|q| q.id != id);
        json_file::write(&self.queries, &queries)
    }

    /// Takes the folder's queries with it. A name already in use is refused, so two
    /// folders are never merged by accident.
    pub fn rename_folder(&self, from: &str, to: &str) -> Result<()> {
        let to = to.trim();
        if to.is_empty() {
            return Err(DbError::new(ErrorKind::Other, "Give the folder a name"));
        }
        if to == from {
            return Ok(());
        }
        let _guard = self.locked()?;
        let mut folders: Vec<String> = json_file::read(&self.folders)?;
        if folders.iter().any(|f| f == to) {
            return Err(DbError::new(
                ErrorKind::Other,
                "A folder with this name already exists",
            ));
        }
        let Some(folder) = folders.iter_mut().find(|f| *f == from) else {
            return Ok(());
        };
        *folder = to.to_owned();
        // The new name is listed before any query points at it, and the old one stays
        // until none does, so a failure in between never leaves a query in no list.
        self.add_folder(to)?;
        self.move_queries(from, to)?;
        json_file::write(&self.folders, &folders)
    }

    /// The folder's queries are kept, in no folder.
    pub fn delete_folder(&self, name: &str) -> Result<()> {
        let _guard = self.locked()?;
        self.move_queries(name, "")?;
        let mut folders: Vec<String> = json_file::read(&self.folders)?;
        folders.retain(|f| f != name);
        json_file::write(&self.folders, &folders)
    }

    fn move_queries(&self, from: &str, to: &str) -> Result<()> {
        let mut queries: Vec<SavedQuery> = json_file::read(&self.queries)?;
        for query in queries.iter_mut().filter(|q| q.folder == from) {
            query.folder = to.to_owned();
        }
        json_file::write(&self.queries, &queries)
    }

    pub fn mark_run(&self, id: &str, at: u64) -> Result<()> {
        let _guard = self.locked()?;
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
    fn refuses_an_oracle_password_when_the_engine_is_not_known() {
        // Arrange
        let temp = Temp::new();
        let sql = "CREATE USER bob IDENTIFIED BY s3cret";

        // Act
        let result = temp.saved().save_for(None, query(sql));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_redis_password_when_the_engine_is_not_known() {
        // Arrange
        let temp = Temp::new();

        // Act
        let result = temp.saved().save_for(None, query("PING\nAUTH s3cret"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn saves_a_harmless_query_when_the_engine_is_not_known() {
        // Arrange
        let temp = Temp::new();

        // Act
        let result = temp.saved().save_for(None, query("SELECT * FROM orders"));

        // Assert
        assert!(result.is_ok());
    }

    #[test]
    fn keeps_every_query_when_two_processes_save_at_once() {
        // Arrange
        let temp = Temp::new();
        // Each has a mutex of its own, as two processes have.
        let writers = [temp.saved(), temp.saved()];

        // Act
        std::thread::scope(|scope| {
            for saved in &writers {
                scope.spawn(move || {
                    for _ in 0..50 {
                        saved.save(query("SELECT 1")).unwrap();
                    }
                });
            }
        });

        // Assert
        assert_eq!(temp.saved().list().unwrap().queries.len(), 100);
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

    fn filed(folder: &str) -> SavedQuery {
        SavedQuery {
            folder: folder.into(),
            ..query("SELECT 1")
        }
    }

    #[test]
    fn deletes_only_the_chosen_query() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        let gone = saved.save(query("SELECT 1")).unwrap();
        let kept = saved.save(query("SELECT 2")).unwrap();

        // Act
        saved.delete(&gone.id).unwrap();

        // Assert
        let ids: Vec<_> = saved
            .list()
            .unwrap()
            .queries
            .into_iter()
            .map(|q| q.id)
            .collect();
        assert_eq!(ids, [kept.id]);
    }

    #[test]
    fn renames_a_folder_in_place() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.create_folder("Reports").unwrap();
        saved.create_folder("Maintenance").unwrap();

        // Act
        saved.rename_folder("Reports", " Finance ").unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().folders, ["Finance", "Maintenance"]);
    }

    #[test]
    fn moves_the_queries_of_a_renamed_folder() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.save(filed("Reports")).unwrap();

        // Act
        saved.rename_folder("Reports", "Finance").unwrap();

        // Assert
        assert_eq!(saved.list().unwrap().queries[0].folder, "Finance");
    }

    #[test]
    fn refuses_to_rename_a_folder_to_one_that_exists() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.create_folder("Reports").unwrap();
        saved.create_folder("Finance").unwrap();

        // Act
        let result = saved.rename_folder("Reports", "Finance");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_folder_without_a_name() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.create_folder("Reports").unwrap();

        // Act
        let result = saved.rename_folder("Reports", "  ");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn removes_a_deleted_folder() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.create_folder("Reports").unwrap();

        // Act
        saved.delete_folder("Reports").unwrap();

        // Assert
        assert!(saved.list().unwrap().folders.is_empty());
    }

    #[test]
    fn keeps_the_queries_of_a_deleted_folder_in_no_folder() {
        // Arrange
        let temp = Temp::new();
        let saved = temp.saved();
        saved.save(filed("Reports")).unwrap();

        // Act
        saved.delete_folder("Reports").unwrap();

        // Assert
        let folders: Vec<_> = saved
            .list()
            .unwrap()
            .queries
            .into_iter()
            .map(|q| q.folder)
            .collect();
        assert_eq!(folders, [""]);
    }
}
