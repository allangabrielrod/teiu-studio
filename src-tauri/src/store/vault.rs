//! One item of the password store that holds every secret, for macOS. The system allows
//! each item to each build of the app apart, so an item per secret asked for the user's
//! password once per secret, and again after every update.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use crate::drivers::{DbError, Result};

/// The account of the item.
const ACCOUNT: &str = "vault";

/// The items of the password store, by account.
pub(super) trait Items {
    fn read(&self, account: &str) -> Result<Option<String>>;
    fn write(&self, account: &str, value: &str) -> Result<()>;
    /// Removing what is not there is not an error.
    fn delete(&self, account: &str) -> Result<()>;
}

type Secrets = BTreeMap<String, String>;

/// Secrets kept by earlier versions, each in an item of its own, move into the vault
/// the first time they are read.
pub(super) struct Vault<I> {
    items: I,
    /// Kept by the app and by `teiu-studio mcp`, which both change the item.
    lock_file: Option<PathBuf>,
    /// The item as last read.
    read: Mutex<Option<Secrets>>,
}

impl<I: Items> Vault<I> {
    pub(super) fn new(items: I, lock_file: Option<PathBuf>) -> Self {
        Self {
            items,
            lock_file,
            read: Mutex::new(None),
        }
    }

    /// The secret of `account`, empty when there is none.
    pub(super) fn get(&self, account: &str) -> Result<String> {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(secret) = read.as_ref().and_then(|secrets| secrets.get(account)) {
            return Ok(secret.clone());
        }
        // It is not in what was read: another process may have added it since.
        let _lock = self.locked();
        let mut secrets = self.load()?;
        let found = match secrets.get(account) {
            Some(secret) => secret.clone(),
            None => match self.items.read(account)? {
                Some(old) => {
                    secrets.insert(account.to_owned(), old.clone());
                    // Should it not move now, it stays where it was and is still used.
                    if self.save(&secrets).is_ok() {
                        let _ = self.items.delete(account);
                    }
                    old
                }
                None => String::new(),
            },
        };
        *read = Some(secrets);
        Ok(found)
    }

    /// An empty secret removes the stored one.
    pub(super) fn set(&self, account: &str, secret: &str) -> Result<()> {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        *read = None;
        let _lock = self.locked();
        // Read anew, so nothing another process stored is lost, and nothing is written
        // over an item that cannot be read.
        let mut secrets = self.load()?;
        if secret.is_empty() {
            // The old item goes first: left behind, it would be moved in again.
            self.items.delete(account)?;
            if secrets.remove(account).is_some() {
                self.save(&secrets)?;
            }
        } else {
            secrets.insert(account.to_owned(), secret.to_owned());
            self.save(&secrets)?;
            // The vault is read first, so one left behind is never used.
            let _ = self.items.delete(account);
        }
        *read = Some(secrets);
        Ok(())
    }

    fn load(&self) -> Result<Secrets> {
        match self.items.read(ACCOUNT)? {
            // The parser's message could quote a secret.
            Some(text) => serde_json::from_str(&text)
                .map_err(|_| DbError::other("The stored passwords could not be read")),
            None => Ok(Secrets::new()),
        }
    }

    fn save(&self, secrets: &Secrets) -> Result<()> {
        if secrets.is_empty() {
            return self.items.delete(ACCOUNT);
        }
        let text = serde_json::to_string(secrets).map_err(DbError::other)?;
        self.items.write(ACCOUNT, &text)
    }

    /// Held until dropped. Without a folder for the lock, the app still works.
    fn locked(&self) -> Option<File> {
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.lock_file.as_ref()?)
            .ok()?;
        file.lock().ok()?;
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::*;

    /// A password store in memory, shared by its clones.
    #[derive(Clone, Default)]
    struct Memory {
        items: Rc<RefCell<BTreeMap<String, String>>>,
        refuses_writes: Rc<Cell<bool>>,
    }

    impl Memory {
        fn with(items: &[(&str, &str)]) -> Self {
            let memory = Self::default();
            for (account, value) in items {
                memory
                    .items
                    .borrow_mut()
                    .insert((*account).into(), (*value).into());
            }
            memory
        }

        fn item(&self, account: &str) -> Option<String> {
            self.items.borrow().get(account).cloned()
        }
    }

    impl Items for Memory {
        fn read(&self, account: &str) -> Result<Option<String>> {
            Ok(self.item(account))
        }

        fn write(&self, account: &str, value: &str) -> Result<()> {
            if self.refuses_writes.get() {
                return Err(DbError::other("denied"));
            }
            self.items.borrow_mut().insert(account.into(), value.into());
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<()> {
            self.items.borrow_mut().remove(account);
            Ok(())
        }
    }

    fn vault(memory: &Memory) -> Vault<Memory> {
        Vault::new(memory.clone(), None)
    }

    #[test]
    fn keeps_every_secret_in_one_item() {
        // Arrange
        let memory = Memory::default();
        let vault = vault(&memory);
        vault.set("a", "one").unwrap();

        // Act
        vault.set("b", "two").unwrap();

        // Assert
        let items: Vec<String> = memory.items.borrow().keys().cloned().collect();
        assert_eq!(items, [ACCOUNT]);
    }

    #[test]
    fn moves_an_old_item_into_the_vault_when_it_is_read() {
        // Arrange
        let memory = Memory::with(&[("c", "old")]);

        // Act
        let found = vault(&memory).get("c");

        // Assert
        assert_eq!(found.unwrap(), "old");
        assert_eq!(memory.item("c"), None);
        assert_eq!(memory.item(ACCOUNT).unwrap(), r#"{"c":"old"}"#);
    }

    #[test]
    fn keeps_the_old_item_when_the_vault_cannot_be_written() {
        // Arrange
        let memory = Memory::with(&[("c", "old")]);
        memory.refuses_writes.set(true);

        // Act
        let found = vault(&memory).get("c");

        // Assert
        assert_eq!(found.unwrap(), "old");
        assert_eq!(memory.item("c").unwrap(), "old");
    }

    #[test]
    fn writes_nothing_over_a_vault_that_cannot_be_read() {
        // Arrange
        let memory = Memory::with(&[(ACCOUNT, "not JSON")]);

        // Act
        let stored = vault(&memory).set("c", "new");

        // Assert
        assert!(stored.is_err());
        assert_eq!(memory.item(ACCOUNT).unwrap(), "not JSON");
    }

    #[test]
    fn removes_a_secret_from_the_vault_and_from_its_old_item() {
        // Arrange
        let memory = Memory::with(&[(ACCOUNT, r#"{"c":"new","d":"kept"}"#), ("c", "old")]);

        // Act
        vault(&memory).set("c", "").unwrap();

        // Assert
        assert_eq!(memory.item("c"), None);
        assert_eq!(memory.item(ACCOUNT).unwrap(), r#"{"d":"kept"}"#);
    }

    #[test]
    fn removes_the_item_with_its_last_secret() {
        // Arrange
        let memory = Memory::with(&[(ACCOUNT, r#"{"c":"one"}"#)]);

        // Act
        vault(&memory).set("c", "").unwrap();

        // Assert
        assert_eq!(memory.item(ACCOUNT), None);
    }

    #[test]
    fn reads_the_item_once_for_two_of_its_secrets() {
        // Arrange
        let memory = Memory::with(&[(ACCOUNT, r#"{"a":"one","b":"two"}"#)]);
        let vault = vault(&memory);
        vault.get("a").unwrap();
        memory.items.borrow_mut().clear();

        // Act
        let found = vault.get("b");

        // Assert
        assert_eq!(found.unwrap(), "two");
    }

    #[test]
    fn finds_a_secret_that_another_process_stored() {
        // Arrange
        let memory = Memory::default();
        let app = vault(&memory);
        app.get("c").unwrap();
        vault(&memory).set("c", "added").unwrap();

        // Act
        let found = app.get("c");

        // Assert
        assert_eq!(found.unwrap(), "added");
    }

    #[test]
    fn keeps_what_another_process_stored_when_it_writes() {
        // Arrange
        let memory = Memory::default();
        let app = vault(&memory);
        app.set("a", "one").unwrap();
        vault(&memory).set("b", "two").unwrap();

        // Act
        app.set("c", "three").unwrap();

        // Assert
        assert_eq!(
            memory.item(ACCOUNT).unwrap(),
            r#"{"a":"one","b":"two","c":"three"}"#
        );
    }
}
