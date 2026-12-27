use std::cell::RefCell;

use super::*;
use crate::drivers::DbError;

/// A folder of its own, removed when dropped.
struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("teiu-uninstall-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("app")).unwrap();
        Self(dir)
    }

    fn app(&self) -> PathBuf {
        self.0.join("app")
    }

    fn write(&self, path: &str, contents: &str) -> PathBuf {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn connection(&self) {
        self.write("app/connections.json", r#"[{"id":"one","name":"a"}]"#);
    }

    fn purge(&self) -> bool {
        purge(&self.app(), &[self.app()], |_| Ok(()))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn removes_the_app_folder() {
    // Arrange
    let temporary = Temporary::new();
    temporary.write("app/tools/bin/pg_dump", "x");

    // Act
    temporary.purge();

    // Assert
    assert!(!temporary.app().exists());
}

#[test]
fn forgets_the_passwords_of_every_saved_connection() {
    // Arrange
    let temporary = Temporary::new();
    temporary.connection();
    let forgotten = RefCell::new(Vec::new());

    // Act
    purge(&temporary.app(), &[temporary.app()], |id| {
        forgotten.borrow_mut().push(id.to_string());
        Ok(())
    });

    // Assert
    assert_eq!(*forgotten.borrow(), ["one"]);
}

#[test]
fn forgets_the_key_of_tabs_that_waited_for_an_update() {
    // Arrange
    let temporary = Temporary::new();
    temporary.write("app/update-session.age", "x");
    let forgotten = RefCell::new(Vec::new());

    // Act
    purge(&temporary.app(), &[temporary.app()], |id| {
        forgotten.borrow_mut().push(id.to_string());
        Ok(())
    });

    // Assert
    assert_eq!(*forgotten.borrow(), ["update-session"]);
}

#[test]
fn keeps_the_list_of_connections_when_a_password_stays() {
    // Arrange
    let temporary = Temporary::new();
    temporary.connection();

    // Act
    purge(&temporary.app(), &[temporary.app()], |_| {
        Err(DbError::other("locked"))
    });

    // Assert
    assert!(temporary.app().join("connections.json").exists());
}

#[test]
fn keeps_a_sql_file() {
    // Arrange
    let temporary = Temporary::new();
    let script = temporary.write("app/scripts/report.SQL", "select 1");

    // Act
    temporary.purge();

    // Assert
    assert!(script.exists());
}

#[test]
fn keeps_an_encrypted_backup() {
    // Arrange
    let temporary = Temporary::new();
    let backup = temporary.write("app/shop.dump.age", "x");

    // Act
    temporary.purge();

    // Assert
    assert!(backup.exists());
}

#[test]
fn keeps_the_chosen_backup_folder() {
    // Arrange
    let temporary = Temporary::new();
    let notes = temporary.write("app/mine/notes.txt", "x");
    let chosen = serde_json::to_string(&[temporary.app().join("mine")]).unwrap();
    temporary.write("app/backup_folder.json", &chosen);

    // Act
    temporary.purge();

    // Assert
    assert!(notes.exists());
}

#[cfg(unix)]
#[test]
fn does_not_follow_a_link_out_of_the_app_folder() {
    // Arrange
    let temporary = Temporary::new();
    let outside = temporary.write("outside/file.txt", "x");
    std::os::unix::fs::symlink(outside.parent().unwrap(), temporary.app().join("link")).unwrap();

    // Act
    temporary.purge();

    // Assert
    assert!(outside.exists());
}
