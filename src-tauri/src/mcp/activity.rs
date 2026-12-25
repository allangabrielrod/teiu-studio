//! What assistants asked and what became of it: one JSON object a line, in
//! `mcp_activity.jsonl`. No password and no result data is ever written.
//!
//! Several `teiu-studio mcp` processes may write at once, so entries are
//! appended, each in one write.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::drivers::{DbError, Result};

const FILE: &str = "mcp_activity.jsonl";
const PREVIOUS: &str = "mcp_activity.old.jsonl";
/// The file is set aside at this size, so the two hold at most twice it.
const MAX_BYTES: u64 = 512 * 1024;
const MAX_REQUEST: usize = 2_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// It ran.
    Done,
    /// The user did not approve it.
    Denied,
    /// A permission or a safety rule stopped it.
    Refused,
    /// It ran and the database answered with an error.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Milliseconds since the Unix epoch.
    pub at: u64,
    pub assistant: String,
    /// The connection's name; empty when none was named.
    pub connection: String,
    pub tool: String,
    pub request: String,
    pub outcome: Outcome,
    /// The app's own words for why it was not done, never the server's.
    pub detail: Option<String>,
    /// Rows or documents returned.
    pub rows: Option<u64>,
}

pub fn record(dir: &Path, mut entry: Entry) -> Result<()> {
    if let Some((end, _)) = entry.request.char_indices().nth(MAX_REQUEST) {
        entry.request.truncate(end);
        entry.request.push('…');
    }
    fs::create_dir_all(dir).map_err(DbError::other)?;
    let path = dir.join(FILE);
    if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_BYTES) {
        // Another process may have just done it.
        let _ = fs::rename(&path, dir.join(PREVIOUS));
    }
    let mut line = serde_json::to_vec(&entry).map_err(DbError::other)?;
    line.push(b'\n');
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .and_then(|mut file| file.write_all(&line))
        .map_err(DbError::other)
}

/// The newest entries first.
pub fn list(dir: &Path, limit: usize) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for name in [FILE, PREVIOUS] {
        let text = match fs::read_to_string(dir.join(name)) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(DbError::other(e)),
        };
        // A line cut by a crash is skipped.
        entries.extend(
            text.lines()
                .rev()
                .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
                .take(limit - entries.len()),
        );
    }
    Ok(entries)
}

pub fn clear(dir: &Path) -> Result<()> {
    for name in [FILE, PREVIOUS] {
        match fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(DbError::other(e)),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(request: &str) -> Entry {
        Entry {
            at: 1,
            assistant: "Claude".into(),
            connection: "shop".into(),
            tool: "run_read".into(),
            request: request.into(),
            outcome: Outcome::Done,
            detail: None,
            rows: Some(1),
        }
    }

    fn folder() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("teiu-activity-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn lists_the_newest_entry_first() {
        // Arrange
        let dir = folder();
        record(&dir, entry("SELECT 1")).unwrap();
        record(&dir, entry("SELECT 2")).unwrap();

        // Act
        let listed = list(&dir, 10).unwrap();

        // Assert
        let requests: Vec<_> = listed.iter().map(|e| e.request.as_str()).collect();
        assert_eq!(requests, ["SELECT 2", "SELECT 1"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cuts_a_long_request() {
        // Arrange
        let dir = folder();

        // Act
        record(&dir, entry(&"é".repeat(MAX_REQUEST + 10))).unwrap();

        // Assert
        let written = list(&dir, 1).unwrap().remove(0).request;
        assert_eq!(written.chars().count(), MAX_REQUEST + 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn skips_a_line_that_was_cut() {
        // Arrange
        let dir = folder();
        record(&dir, entry("SELECT 1")).unwrap();
        let mut file = OpenOptions::new()
            .append(true)
            .open(dir.join(FILE))
            .unwrap();
        file.write_all(b"{\"at\":").unwrap();

        // Act
        let listed = list(&dir, 10).unwrap();

        // Assert
        assert_eq!(listed.len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
