//! `teiu-studio purge-app-data`, run by the Windows uninstaller while the app
//! is still installed, when the user asks to delete the app's data. It removes
//! the stored passwords, then the app's own folders. Backups and `.sql` files
//! are kept, and links are removed without being followed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::Deserialize;

use crate::drivers::Result;
use crate::updates::session;
use crate::{json_file, store};

const APP: &str = "studio.teiu.app";

/// The endings of backups and scripts, which are the user's even inside the
/// app's folders.
const KEPT: &[&str] = &[
    ".sql",
    ".sql.gz",
    ".sql.age",
    ".sql.gz.age",
    ".dump",
    ".dump.age",
    ".backup",
    ".bak",
    ".bacpac",
    ".dmp",
    ".archive",
    ".archive.gz",
    ".archive.age",
    ".archive.gz.age",
];

/// Returns the process's exit code, which the uninstaller reads.
pub fn run() -> i32 {
    let Some(config) = dirs::config_dir().map(|dir| dir.join(APP)) else {
        return 1;
    };
    let mut folders = vec![config.clone()];
    folders.extend(dirs::data_local_dir().map(|dir| dir.join(APP)));
    i32::from(!purge(&config, &folders, store::forget_secrets))
}

/// Says whether everything that had to go is gone. `forget` removes the stored
/// passwords of one connection.
fn purge(config: &Path, folders: &[PathBuf], forget: impl Fn(&str) -> Result<()>) -> bool {
    // Only the ids are read, so a profile this version cannot parse still loses
    // its passwords. Every connection is tried.
    let connections = config.join("connections.json");
    let mut forgotten = true;
    match json_file::read::<Connection>(&connections) {
        Ok(saved) => {
            for connection in saved {
                forgotten &= forget(&connection.id).is_ok();
            }
        }
        Err(_) => forgotten = false,
    }
    // Tabs that waited for an update have a key of their own.
    if config.join(session::FILE).exists() {
        forgotten &= forget(session::ACCOUNT).is_ok();
    }
    // The list of connections names the passwords still stored, so it stays
    // when one of them could not be removed.
    let mut kept: Vec<PathBuf> =
        json_file::read(&config.join("backup_folder.json")).unwrap_or_default();
    if !forgotten {
        kept.push(connections);
    }
    let mut removed = true;
    for folder in folders {
        // WebView2 can hold its files for a moment after the app has closed.
        removed &= (0..5).any(|attempt| {
            if attempt > 0 {
                thread::sleep(Duration::from_millis(500));
            }
            remove(folder, &kept).is_ok()
        });
    }
    forgotten && removed
}

#[derive(Deserialize)]
struct Connection {
    id: String,
}

/// Removes `path` and what is in it, except for what is the user's. A folder
/// that still holds something stays.
fn remove(path: &Path, kept: &[PathBuf]) -> io::Result<()> {
    let kind = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata.file_type(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if kept.iter().any(|keep| keep == path) {
        return Ok(());
    }
    // A link to a folder, or a Windows junction, is removed like a folder.
    if kind.is_symlink() {
        return fs::remove_file(path).or_else(|_| fs::remove_dir(path));
    }
    if !kind.is_dir() {
        return if users_file(path) {
            Ok(())
        } else {
            fs::remove_file(path)
        };
    }
    let mut result = Ok(());
    for entry in fs::read_dir(path)? {
        result = result.and(remove(&entry?.path(), kept));
    }
    if fs::read_dir(path)?.next().is_none() {
        fs::remove_dir(path)?;
    }
    result
}

fn users_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    KEPT.iter().any(|ending| name.ends_with(ending))
}

#[cfg(test)]
mod tests;
