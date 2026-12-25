//! Connection profiles in a JSON file; passwords only in the system's password store.

use std::path::PathBuf;

use crate::drivers::{DbError, Profile, Result};
use crate::json_file;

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

pub fn password(id: &str) -> Result<String> {
    match entry(id)?.get_password() {
        Ok(password) => Ok(password),
        Err(keyring::Error::NoEntry) => Ok(String::new()),
        Err(e) => Err(DbError::other(e)),
    }
}

/// An empty password removes the stored one.
pub fn set_password(id: &str, password: &str) -> Result<()> {
    let entry = entry(id)?;
    let result = if password.is_empty() {
        match entry.delete_credential() {
            Err(keyring::Error::NoEntry) => Ok(()),
            other => other,
        }
    } else {
        entry.set_password(password)
    };
    result.map_err(DbError::other)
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
