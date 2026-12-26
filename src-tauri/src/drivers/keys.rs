//! What a key-value engine offers instead of scripts and tables.
//!
//! Keys travel as text: valid UTF-8 as it is, with a backslash written twice,
//! and any other byte as `\xNN`, so that a binary key can be named again.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{DbError, Result};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInfo {
    pub key: String,
    pub kind: String,
}

/// Some of the keys that match a pattern.
#[derive(Debug, Clone, Serialize)]
pub struct KeyPage {
    pub keys: Vec<KeyInfo>,
    /// Where to go on from; `None` when every key was looked at.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum KeyValue {
    String {
        value: String,
    },
    Hash {
        fields: Vec<(String, String)>,
    },
    List {
        items: Vec<String>,
    },
    Set {
        members: Vec<String>,
    },
    /// Members with their scores, the highest first.
    Zset {
        members: Vec<(String, String)>,
    },
    /// A type whose value is not read, such as a stream.
    Other,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyDetails {
    pub key: String,
    pub kind: String,
    /// Seconds left; `None` when the key does not expire.
    pub ttl: Option<u64>,
    pub value: KeyValue,
    /// Only the start of the value was read.
    pub truncated: bool,
    /// Some of it is not text, and is shown escaped.
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SaveOutcome {
    Done,
    /// The new value drops elements, and nothing was written.
    NeedsConfirmation {
        removed: usize,
    },
}

/// A key as it is written to a file and read back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredKey {
    pub key: String,
    /// Milliseconds it had left; `None` when it did not expire.
    #[serde(default)]
    pub ttl_ms: Option<u64>,
    pub value: KeyValue,
}

/// A whole key, read to be written to a file.
#[derive(Debug, PartialEq)]
pub enum Dump {
    Gone,
    /// A type that is not exported, such as a stream.
    Unsupported,
    Key(StoredKey),
}

/// One command of the server's slow log.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowCommand {
    /// Seconds since the Unix epoch.
    pub at: u64,
    pub micros: u64,
    pub command: String,
    /// The address of the client that sent it, and its name if it gave one.
    pub client: String,
    /// The node that ran it, in a cluster.
    pub node: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SlowLog {
    /// Commands slower than this are logged; `None` when the server does not say.
    pub threshold_micros: Option<i64>,
    /// The slowest first.
    pub commands: Vec<SlowCommand>,
}

/// The operations of the keys screen. Every write needs a writable session.
#[async_trait]
pub trait KeyStore: Send + Sync {
    /// Looks at some of the keys, without ever listing them all at once.
    async fn scan(&self, pattern: &str, cursor: Option<&str>) -> Result<KeyPage>;
    async fn read(&self, key: &str) -> Result<KeyDetails>;
    /// `None` makes the key stay until it is deleted.
    async fn set_expiry(&self, key: &str, seconds: Option<u32>) -> Result<()>;
    /// Writes `new` over `old`, unless the key no longer holds `old`.
    async fn save(
        &self,
        key: &str,
        old: &KeyValue,
        new: &KeyValue,
        confirmed: bool,
    ) -> Result<SaveOutcome>;
    /// Writes a new key that expires in `seconds`, or never. One that exists is
    /// left as it is and the answer is an error.
    async fn create(&self, key: &str, value: KeyValue, seconds: Option<u32>) -> Result<()> {
        if seconds == Some(0) {
            return Err(DbError::other("The expiry must be at least 1 second"));
        }
        let entry = StoredKey {
            key: key.into(),
            ttl_ms: seconds.map(|s| u64::from(s) * 1000),
            value,
        };
        if self.restore(&entry, false).await? {
            return Ok(());
        }
        Err(DbError::other("A key with this name already exists."))
    }
    /// Deletes a key. It does nothing unless `confirmed`.
    async fn delete(&self, key: &str, confirmed: bool) -> Result<()>;
    /// Reads all of a key, however long.
    async fn dump(&self, key: &str) -> Result<Dump>;
    /// Those of `keys` that exist.
    async fn existing(&self, keys: &[String]) -> Result<Vec<String>>;
    /// Writes a whole key with its expiry. One that exists is replaced only if
    /// `replace`; otherwise nothing is written and the answer is `false`.
    async fn restore(&self, entry: &StoredKey, replace: bool) -> Result<bool>;
    async fn slowlog(&self) -> Result<SlowLog>;
}
