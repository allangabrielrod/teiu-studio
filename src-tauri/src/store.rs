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
    use std::fs;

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
}
