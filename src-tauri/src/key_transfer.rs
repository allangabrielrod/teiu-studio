//! Writes keys to a JSON file and reads them back.
//!
//! ```json
//! {"format":"teiu-redis-keys","version":1,"keys":[
//! {"key":"cart:1","ttlMs":null,"value":{"type":"list","items":["a"]}}
//! ]}
//! ```
//!
//! Keys and values are text as the keys screen shows them: a backslash written
//! twice and a byte that is not UTF-8 as `\xNN`.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::drivers::keys::{Dump, KeyStore, KeyValue, StoredKey};
use crate::drivers::{DbError, ErrorKind, Result};
use crate::export::PartFile;

const FORMAT: &str = "teiu-redis-keys";
const VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
struct Stored {
    format: String,
    version: u32,
    keys: Vec<StoredKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Exported {
    pub keys: u64,
    /// Keys left out, since their type is not exported.
    pub skipped: u64,
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Query cancelled")
}

fn unwritten(error: impl std::fmt::Display) -> DbError {
    DbError::new(ErrorKind::Other, "Could not write the file: {0}").arg(error)
}

/// Writes every key that matches `pattern`. The file appears only when complete.
pub async fn export(
    store: &dyn KeyStore,
    pattern: &str,
    path: &Path,
    cancel: watch::Receiver<bool>,
) -> Result<Exported> {
    let part = PartFile::beside(path);
    let mut file = BufWriter::new(File::create(&part.0).map_err(unwritten)?);
    write!(
        file,
        "{{\"format\":\"{FORMAT}\",\"version\":{VERSION},\"keys\":["
    )
    .map_err(unwritten)?;
    let mut done = Exported {
        keys: 0,
        skipped: 0,
    };
    // `SCAN` may give a key twice.
    let mut seen = HashSet::new();
    let mut cursor = None;
    loop {
        let page = store.scan(pattern, cursor.as_deref()).await?;
        for info in page.keys {
            if *cancel.borrow() {
                return Err(cancelled());
            }
            if !seen.insert(info.key.clone()) {
                continue;
            }
            match store.dump(&info.key).await? {
                Dump::Gone => {}
                Dump::Unsupported => done.skipped += 1,
                Dump::Key(key) => {
                    let line = serde_json::to_string(&key).map_err(unwritten)?;
                    let comma = if done.keys == 0 { "" } else { "," };
                    write!(file, "{comma}\n{line}").map_err(unwritten)?;
                    done.keys += 1;
                }
            }
        }
        if *cancel.borrow() {
            return Err(cancelled());
        }
        cursor = page.cursor;
        if cursor.is_none() {
            break;
        }
    }
    write!(file, "\n]}}\n").map_err(unwritten)?;
    file.into_inner().map_err(unwritten)?;
    fs::rename(&part.0, path).map_err(unwritten)?;
    Ok(done)
}

/// Writes keys already in hand, in the format [`parse`] reads.
pub fn write_keys(keys: &[StoredKey], path: &Path) -> Result<()> {
    let part = PartFile::beside(path);
    let mut file = BufWriter::new(File::create_new(&part.0).map_err(unwritten)?);
    write!(
        file,
        "{{\"format\":\"{FORMAT}\",\"version\":{VERSION},\"keys\":["
    )
    .map_err(unwritten)?;
    for (at, key) in keys.iter().enumerate() {
        let line = serde_json::to_string(key).map_err(unwritten)?;
        let comma = if at == 0 { "" } else { "," };
        write!(file, "{comma}\n{line}").map_err(unwritten)?;
    }
    write!(file, "\n]}}\n").map_err(unwritten)?;
    file.into_inner().map_err(unwritten)?;
    fs::rename(&part.0, path).map_err(unwritten)
}

/// What keeps a key from being written, if anything does.
fn wrong(entry: &StoredKey) -> bool {
    let empty = match &entry.value {
        KeyValue::String { .. } => false,
        KeyValue::Hash { fields } => fields.is_empty(),
        KeyValue::List { items } => items.is_empty(),
        KeyValue::Set { members } => members.is_empty(),
        KeyValue::Zset { members } => {
            members.is_empty()
                || members
                    .iter()
                    .any(|(_, score)| score.parse::<f64>().map_or(true, f64::is_nan))
        }
        KeyValue::Other => true,
    };
    empty || entry.ttl_ms == Some(0)
}

/// Reads a whole file before any of it is written.
pub fn parse(text: &str) -> Result<Vec<StoredKey>> {
    let stored: Stored = serde_json::from_str(text).map_err(|error| {
        DbError::new(ErrorKind::Other, "This is not a file of Redis keys: {0}").arg(error)
    })?;
    if stored.format != FORMAT || stored.version != VERSION {
        return Err(DbError::other(
            "This file of Redis keys is of another version",
        ));
    }
    let mut seen = HashSet::new();
    for entry in &stored.keys {
        if wrong(entry) || !seen.insert(&entry.key) {
            return Err(DbError::other("The key {0} cannot be written").arg(&entry.key));
        }
    }
    Ok(stored.keys)
}

/// Writes the keys one by one, replacing only those in `replace`. A failure or a
/// cancel leaves the ones already written, and the error says so.
pub async fn import(
    store: &dyn KeyStore,
    keys: &[StoredKey],
    replace: &HashSet<String>,
    cancel: watch::Receiver<bool>,
) -> Result<u64> {
    let mut written = 0u64;
    for entry in keys {
        let outcome = if *cancel.borrow() {
            Err(cancelled())
        } else {
            match store.restore(entry, replace.contains(&entry.key)).await {
                Ok(true) => Ok(()),
                Ok(false) => Err(DbError::other(
                    "The key {0} was created meanwhile, so it was not replaced",
                )
                .arg(&entry.key)),
                Err(error) => Err(error),
            }
        };
        if let Err(mut error) = outcome {
            error.values.partial = written > 0;
            return Err(error);
        }
        written += 1;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(keys: &str) -> String {
        format!("{{\"format\":\"{FORMAT}\",\"version\":1,\"keys\":[{keys}]}}")
    }

    #[test]
    fn reads_a_key_and_its_expiry() {
        // Arrange
        let text = file(r#"{"key":"k","ttlMs":5,"value":{"type":"set","members":["a"]}}"#);

        // Act
        let keys = parse(&text).unwrap();

        // Assert
        assert_eq!(keys[0].ttl_ms, Some(5));
    }

    #[test]
    fn refuses_a_file_that_writes_a_key_twice() {
        // Arrange
        let key = r#"{"key":"k","value":{"type":"string","value":"a"}}"#;

        // Act
        let result = parse(&file(&format!("{key},{key}")));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_an_empty_collection() {
        // Act
        let result = parse(&file(r#"{"key":"k","value":{"type":"list","items":[]}}"#));

        // Assert
        assert!(result.is_err());
    }
}
