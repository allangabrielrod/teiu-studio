//! What a key-value engine offers instead of scripts and tables.
//!
//! Keys travel as text: valid UTF-8 as it is, with a backslash written twice,
//! and any other byte as `\xNN`, so that a binary key can be named again.

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::Result;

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
    /// Deletes a key. It does nothing unless `confirmed`.
    async fn delete(&self, key: &str, confirmed: bool) -> Result<()>;
}
