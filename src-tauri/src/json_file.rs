//! A list kept in a JSON file in the app's configuration folder.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::drivers::{DbError, Result};

/// A file that does not exist yet is an empty list.
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<Vec<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(DbError::other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(DbError::other(e)),
    }
}

/// Only the user can read the file.
pub fn write<T: Serialize>(path: &Path, items: &[T]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(DbError::other)?;
    }
    let json = serde_json::to_vec_pretty(items).map_err(DbError::other)?;
    // Write aside and rename, so a crash never leaves half a file.
    let temporary = path.with_extension("tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&temporary)
        .and_then(|mut file| file.write_all(&json))
        .map_err(DbError::other)?;
    fs::rename(&temporary, path).map_err(DbError::other)
}
