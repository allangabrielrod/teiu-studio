//! Connection profiles in a JSON file; passwords only in the system's password store.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use crate::drivers::{DbError, Profile, Result};
use crate::json_file;

mod vault;

use vault::{Items, Vault};

const SERVICE: &str = "studio.teiu.app";

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            path: dir.join("connections.json"),
        }
    }

    pub fn list(&self) -> Result<Vec<Profile>> {
        json_file::read(&self.path)
    }

    pub fn get(&self, id: &str) -> Result<Profile> {
        self.list()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| DbError::other("Unknown connection"))
    }

    /// Adds or replaces a profile. An empty id gets a new one.
    pub fn save(&self, mut profile: Profile) -> Result<Profile> {
        let mut profiles = self.list()?;
        if profile.id.is_empty() {
            profile.id = uuid::Uuid::new_v4().to_string();
        }
        match profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(existing) => *existing = profile.clone(),
            None => profiles.push(profile.clone()),
        }
        json_file::write(&self.path, &profiles)?;
        Ok(profile)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut profiles = self.list()?;
        profiles.retain(|p| p.id != id);
        json_file::write(&self.path, &profiles)
    }
}

fn entry(id: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, id).map_err(DbError::other)
}

/// Keyring account of the SSH key passphrase of a connection.
fn passphrase_account(id: &str) -> String {
    format!("{id}:ssh-passphrase")
}

pub fn passphrase(id: &str) -> Result<String> {
    password(&passphrase_account(id))
}

/// An empty passphrase removes the stored one.
pub fn set_passphrase(id: &str, passphrase: &str) -> Result<()> {
    set_password(&passphrase_account(id), passphrase)
}

/// Keyring account of the SSH password of a connection, apart from the
/// passphrase so that one is never sent as the other.
fn ssh_password_account(id: &str) -> String {
    format!("{id}:ssh-password")
}

pub fn ssh_password(id: &str) -> Result<String> {
    password(&ssh_password_account(id))
}

/// An empty password removes the stored one.
pub fn set_ssh_password(id: &str, password: &str) -> Result<()> {
    set_password(&ssh_password_account(id), password)
}

/// The secrets already read, so that the system asks for the password store's password
/// once, not at each operation. Only in memory, and gone when the app closes.
#[derive(Default)]
struct Secrets(Mutex<HashMap<String, String>>);

static SECRETS: LazyLock<Secrets> = LazyLock::new(Secrets::default);

impl Secrets {
    fn known(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lock is held while reading, so that two operations at once ask only once.
    /// A failed or refused read is asked for again.
    fn get(&self, id: &str, read: impl FnOnce() -> Result<String>) -> Result<String> {
        let mut known = self.known();
        if let Some(secret) = known.get(id) {
            return Ok(secret.clone());
        }
        let secret = read()?;
        known.insert(id.to_owned(), secret.clone());
        Ok(secret)
    }

    /// Forgets the value first, so that a failed write is not hidden by the old one.
    fn set(&self, id: &str, secret: &str, write: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut known = self.known();
        known.remove(id);
        write()?;
        known.insert(id.to_owned(), secret.to_owned());
        Ok(())
    }
}

/// The system's password store, an item per account.
struct System;

impl Items for System {
    fn read(&self, account: &str) -> Result<Option<String>> {
        match entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(DbError::other(e)),
        }
    }

    fn write(&self, account: &str, value: &str) -> Result<()> {
        entry(account)?.set_password(value).map_err(DbError::other)
    }

    fn delete(&self, account: &str) -> Result<()> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(DbError::other(e)),
        }
    }
}

/// On macOS every secret is kept in one item. Elsewhere each has its own: Windows limits
/// the size of an item.
static VAULT: LazyLock<Option<Vault<System>>> = LazyLock::new(|| {
    let lock_file = crate::mcp::config::app_dir().map(|dir| dir.join("vault.lock"));
    cfg!(target_os = "macos").then(|| Vault::new(System, lock_file))
});

pub fn password(id: &str) -> Result<String> {
    SECRETS.get(id, || match &*VAULT {
        Some(vault) => vault.get(id),
        None => Ok(System.read(id)?.unwrap_or_default()),
    })
}

/// An empty password removes the stored one.
pub fn set_password(id: &str, password: &str) -> Result<()> {
    SECRETS.set(id, password, || match &*VAULT {
        Some(vault) => vault.set(id, password),
        None if password.is_empty() => System.delete(id),
        None => System.write(id, password),
    })
}

/// Removes every password kept for a connection.
pub fn forget_secrets(id: &str) -> Result<()> {
    // All three are tried, whatever happens to one of them.
    let password = set_password(id, "");
    let passphrase = set_passphrase(id, "");
    let ssh_password = set_ssh_password(id, "");
    password.and(passphrase).and(ssh_password)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::drivers::{Environment, SshMethod, SslMode};

    /// A store in a folder of its own, removed when dropped.
    struct Temporary {
        store: Store,
        dir: PathBuf,
    }

    impl Temporary {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("teiu-store-{}", uuid::Uuid::new_v4()));
            Self {
                store: Store::new(dir.clone()),
                dir,
            }
        }

        fn saved(&self) -> Profile {
            self.store.save(unsaved()).unwrap()
        }
    }

    impl Drop for Temporary {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn reads_a_secret_from_the_password_store_once() {
        // Arrange
        let secrets = Secrets::default();
        secrets.get("c", || Ok("first".into())).unwrap();

        // Act
        let again = secrets.get("c", || panic!("read twice"));

        // Assert
        assert_eq!(again.unwrap(), "first");
    }

    #[test]
    fn asks_again_after_a_refused_read() {
        // Arrange
        let secrets = Secrets::default();
        let _ = secrets.get("c", || Err(DbError::other("denied")));

        // Act
        let again = secrets.get("c", || Ok("allowed".into()));

        // Assert
        assert_eq!(again.unwrap(), "allowed");
    }

    #[test]
    fn gives_the_new_secret_after_it_changes() {
        // Arrange
        let secrets = Secrets::default();
        secrets.get("c", || Ok("old".into())).unwrap();
        secrets.set("c", "new", || Ok(())).unwrap();

        // Act
        let found = secrets.get("c", || panic!("read twice"));

        // Assert
        assert_eq!(found.unwrap(), "new");
    }

    #[test]
    fn reads_again_after_a_failed_write() {
        // Arrange
        let secrets = Secrets::default();
        secrets.get("c", || Ok("old".into())).unwrap();
        let _ = secrets.set("c", "new", || Err(DbError::other("denied")));

        // Act
        let found = secrets.get("c", || Ok("stored".into()));

        // Assert
        assert_eq!(found.unwrap(), "stored");
    }

    fn unsaved() -> Profile {
        Profile {
            id: String::new(),
            name: "shop_dev".into(),
            host: "localhost".into(),
            port: 5432,
            engine: Default::default(),
            database: "shop_dev".into(),
            user: "app".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    #[test]
    fn lists_nothing_before_anything_is_saved() {
        // Arrange
        let temporary = Temporary::new();

        // Act
        let profiles = temporary.store.list();

        // Assert
        assert!(profiles.unwrap().is_empty());
    }

    #[test]
    fn gives_a_new_profile_an_id() {
        // Arrange
        let temporary = Temporary::new();

        // Act
        let saved = temporary.store.save(unsaved());

        // Assert
        assert!(!saved.unwrap().id.is_empty());
    }

    #[test]
    fn replaces_a_profile_saved_again() {
        // Arrange
        let temporary = Temporary::new();
        let renamed = Profile {
            name: "renamed".into(),
            ..temporary.saved()
        };

        // Act
        temporary.store.save(renamed).unwrap();

        // Assert
        let names: Vec<String> = temporary
            .store
            .list()
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["renamed"]);
    }

    #[test]
    fn writes_no_password_field_to_the_file() {
        // Arrange
        let temporary = Temporary::new();

        // Act
        temporary.saved();

        // Assert
        let file = fs::read_to_string(temporary.dir.join("connections.json")).unwrap();
        assert!(!file.contains("password"));
    }

    #[test]
    fn removes_a_profile() {
        // Arrange
        let temporary = Temporary::new();
        let id = temporary.saved().id;

        // Act
        temporary.store.remove(&id).unwrap();

        // Assert
        assert!(temporary.store.list().unwrap().is_empty());
    }

    #[test]
    fn loads_a_tunnel_saved_without_a_method_as_key_sign_in() {
        // Arrange
        let temporary = Temporary::new();
        fs::create_dir_all(&temporary.dir).unwrap();
        let json = r#"[{"id":"a","name":"n","host":"h","port":5432,"database":"d",
            "user":"u","ssl":"prefer","environment":"development","readOnly":false,
            "ssh":{"host":"b","port":22,"user":"deploy","keyFile":"/k"}}]"#;
        fs::write(temporary.dir.join("connections.json"), json).unwrap();

        // Act
        let loaded = temporary.store.get("a");

        // Assert
        assert_eq!(loaded.unwrap().ssh.unwrap().method, SshMethod::Key);
    }

    #[test]
    fn loads_a_profile_saved_without_ssh_settings() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("teiu-store-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let json = r#"[{"id":"a","name":"n","host":"h","port":5432,"database":"d",
            "user":"u","ssl":"prefer","environment":"development","readOnly":false}]"#;
        fs::write(dir.join("connections.json"), json).unwrap();

        // Act
        let loaded = Store::new(dir.clone()).get("a");

        // Assert
        assert!(loaded.unwrap().ssh.is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
