//! The editor's tabs, kept on disk only across the restart of an update. The interface
//! writes them before it, and the next start reads the file once and removes it.
use std::{io::Write, path::Path};

use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::drivers::{DbError, Result};

const FILE: &str = "update-session.json";

fn write(folder: &Path, session: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    // Written aside and renamed, so a cut short write leaves the earlier one whole.
    let aside = folder.join(format!("{FILE}.part"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    // The tabs may hold anything typed into them.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&aside)?
        .write_all(session.to_string().as_bytes())?;
    std::fs::rename(aside, folder.join(FILE))
}

fn take(folder: &Path) -> Option<Value> {
    let file = folder.join(FILE);
    let text = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(&file);
    serde_json::from_str(&text).ok()
}

fn folder(app: &AppHandle) -> Result<std::path::PathBuf> {
    app.path().app_config_dir().map_err(DbError::other)
}

// Not `async`: they run one after another, so the last write wins.
#[tauri::command]
pub fn save_session(app: AppHandle, session: Value) -> Result<()> {
    write(&folder(&app)?, &session).map_err(DbError::other)
}

#[tauri::command]
pub fn take_session(app: AppHandle) -> Result<Option<Value>> {
    Ok(take(&folder(&app)?))
}

#[tauri::command]
pub fn clear_session(app: AppHandle) -> Result<()> {
    take(&folder(&app)?);
    Ok(())
}

#[cfg(test)]
mod tests;
