//! The editor's tabs, kept on disk only across the restart of an update. The interface
//! writes them before it, and the next start reads the file once and removes it. They may
//! hold anything typed into them, passwords included, so the file is encrypted with a key
//! kept in the system's password store and made for that one restart.
use std::{io::Write, path::Path, str::FromStr};

use age::{secrecy::ExposeSecret, x25519::Identity};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::drivers::{DbError, Result};
use crate::store;

pub const FILE: &str = "update-session.age";
/// What 0.6.0 writes, as plain text. Read so that an update from it keeps the tabs.
const PLAIN_FILE: &str = "update-session.json";
/// The key's account in the password store.
pub const ACCOUNT: &str = "update-session";

fn write(folder: &Path, key: &Identity, session: &Value) -> Result<()> {
    let sealed =
        age::encrypt(&key.to_public(), session.to_string().as_bytes()).map_err(DbError::other)?;
    std::fs::create_dir_all(folder).map_err(DbError::other)?;
    // Written aside and renamed, so a cut short write leaves the earlier one whole.
    let aside = folder.join(format!("{FILE}.part"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&aside)
        .and_then(|mut file| file.write_all(&sealed))
        .and_then(|()| std::fs::rename(aside, folder.join(FILE)))
        .map_err(DbError::other)
}

/// Removes what was kept, and says whether anything was.
fn remove(folder: &Path) -> bool {
    [FILE, PLAIN_FILE]
        .map(|name| std::fs::remove_file(folder.join(name)).is_ok())
        .contains(&true)
}

/// Reads and removes what was kept. The key is asked for only if there is something to
/// open with it; when it cannot be had, the file stays for the next start.
fn take(folder: &Path, key: impl FnOnce() -> Result<Identity>) -> Result<Option<Value>> {
    let text = match std::fs::read(folder.join(FILE)) {
        Ok(sealed) => {
            let key = key()?;
            age::decrypt(&key, &sealed).ok()
        }
        Err(_) => std::fs::read(folder.join(PLAIN_FILE)).ok(),
    };
    remove(folder);
    Ok(text.and_then(|text| serde_json::from_slice(&text).ok()))
}

/// The stored key. Fails when there is none.
fn stored_key() -> Result<Identity> {
    Identity::from_str(&store::password(ACCOUNT)?).map_err(DbError::other)
}

/// The stored key, or a new one.
fn key() -> Result<Identity> {
    let stored = store::password(ACCOUNT)?;
    if let Ok(key) = Identity::from_str(&stored) {
        return Ok(key);
    }
    let key = Identity::generate();
    store::set_password(ACCOUNT, key.to_string().expose_secret())?;
    Ok(key)
}

fn folder(app: &AppHandle) -> Result<std::path::PathBuf> {
    app.path().app_config_dir().map_err(DbError::other)
}

/// Off the main thread, which the interface needs while it is typed in.
async fn aside<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(DbError::other)?
}

// The interface waits for each of these before the next, so the last write wins.
#[tauri::command]
pub async fn save_session(app: AppHandle, session: Value) -> Result<()> {
    let folder = folder(&app)?;
    aside(move || write(&folder, &key()?, &session)).await
}

#[tauri::command]
pub async fn take_session(app: AppHandle) -> Result<Option<Value>> {
    let folder = folder(&app)?;
    aside(move || {
        let sealed = folder.join(FILE).exists();
        let session = take(&folder, stored_key)?;
        if sealed {
            // The file it opened is gone. One left behind opens nothing.
            let _ = store::set_password(ACCOUNT, "");
        }
        Ok(session)
    })
    .await
}

#[tauri::command]
pub async fn clear_session(app: AppHandle) -> Result<()> {
    let folder = folder(&app)?;
    aside(move || {
        if remove(&folder) {
            let _ = store::set_password(ACCOUNT, "");
        }
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests;
