//! Connection profiles in a JSON file; passwords only in the system's password store.

use std::fs;
use std::path::PathBuf;

use crate::drivers::{DbError, Profile, Result};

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
        match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(DbError::other),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(DbError::other(e)),
        }
    }

    pub fn get(&self, id: &str) -> Result<Profile> {
        self.list()?
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| DbError::other("Unknown connection"))
    }

    fn write(&self, profiles: &[Profile]) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(DbError::other)?;
        }
        let json = serde_json::to_vec_pretty(profiles).map_err(DbError::other)?;
        // Write aside and rename, so a crash never leaves half a file.
        let temporary = self.path.with_extension("tmp");
        fs::write(&temporary, json).map_err(DbError::other)?;
        fs::rename(&temporary, &self.path).map_err(DbError::other)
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
        self.write(&profiles)?;
        Ok(profile)
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        let mut profiles = self.list()?;
        profiles.retain(|p| p.id != id);
        self.write(&profiles)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{Environment, SslMode};

    #[test]
    fn saves_updates_and_removes_without_a_password_field() {
        let dir = std::env::temp_dir().join(format!("teiu-store-{}", uuid::Uuid::new_v4()));
        let store = Store::new(dir.clone());
        assert!(store.list().unwrap().is_empty());
        let mut saved = store
            .save(Profile {
                id: String::new(),
                name: "shop_dev".into(),
                host: "localhost".into(),
                port: 5432,
                database: "shop_dev".into(),
                user: "app".into(),
                ssl: SslMode::Prefer,
                environment: Environment::Development,
                read_only: false,
                ssh: None,
            })
            .unwrap();
        saved.name = "renamed".into();
        store.save(saved.clone()).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert_eq!(store.get(&saved.id).unwrap().name, "renamed");
        assert!(
            !fs::read_to_string(dir.join("connections.json"))
                .unwrap()
                .contains("password")
        );
        store.remove(&saved.id).unwrap();
        assert!(store.list().unwrap().is_empty());
        fs::remove_dir_all(dir).unwrap();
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
