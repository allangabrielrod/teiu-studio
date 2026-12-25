//! What the interface asks of a key-value engine besides the keys screen: its
//! slow log, and keys written to a file and read back. Paths never come from the
//! interface.

use std::collections::HashSet;

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{oneshot, watch};

use crate::commands::{AppState, keys_of};
use crate::drivers::keys::SlowLog;
use crate::drivers::{DbError, ErrorKind, Result};
use crate::import;
use crate::key_transfer::{self, Exported};

/// How many of the keys an import would replace are named.
const NAMED: usize = 20;

#[tauri::command]
pub async fn slow_log(state: State<'_, AppState>, id: String) -> Result<SlowLog> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?.slowlog().await
}

#[derive(Serialize)]
pub struct ExportedKeys {
    path: String,
    #[serde(flatten)]
    done: Exported,
}

/// Asks where to save the keys that match `pattern`; `None` if the dialog was
/// dismissed. `cancel_export` stops it.
#[tauri::command]
pub async fn export_keys(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    pattern: String,
    started: Channel<bool>,
) -> Result<Option<ExportedKeys>> {
    let session = state.session(&id).await?;
    let store = keys_of(session.as_ref())?;
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .set_file_name("keys.json")
        .add_filter("JSON", &["json"])
        .save_file(move |path| {
            let _ = chosen.send(path);
        });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    let (cancel, cancelled) = watch::channel(false);
    {
        let mut running = state.export.lock().await;
        if running.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "An export is already running",
            ));
        }
        *running = Some(cancel);
    }
    // Fails only if the window is gone.
    let _ = started.send(true);
    let result = key_transfer::export(store, &pattern, &path, cancelled).await;
    state.export.lock().await.take();
    Ok(Some(ExportedKeys {
        done: result?,
        path: path.display().to_string(),
    }))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum KeyImportOutcome {
    Done {
        keys: u64,
    },
    /// Keys of the file exist already, and nothing was written.
    NeedsConfirmation {
        existing: usize,
        /// The first of them.
        names: Vec<String>,
    },
}

/// Imports a picked file of keys. Those that exist are replaced only when
/// `confirmed` follows the confirmation this asked for, and only those it named
/// as existing then. `cancel_import` stops it.
#[tauri::command]
pub async fn import_keys(
    state: State<'_, AppState>,
    id: String,
    token: String,
    confirmed: bool,
) -> Result<KeyImportOutcome> {
    let session = state.session(&id).await?;
    let store = keys_of(session.as_ref())?;
    if !session.writable() {
        return Err(DbError::new(
            ErrorKind::ReadOnly,
            "This connection is read-only",
        ));
    }
    let (path, review) = state.picked(&token)?;
    let review = review.filter(|review| confirmed && review.is_for(&session));
    let (text, replace) = match review {
        Some(review) => (review.text, Some(review.replace)),
        None => (import::read_text(&path)?, None),
    };
    let keys = key_transfer::parse(&text)?;
    let replace: HashSet<String> = match replace {
        Some(replace) => replace.into_iter().collect(),
        None => {
            let names: Vec<_> = keys.iter().map(|k| k.key.clone()).collect();
            let found = store.existing(&names).await?;
            if !found.is_empty() {
                let existing = found.len();
                let names = found.iter().take(NAMED).cloned().collect();
                state.keep_review(&token, &session, text, found);
                return Ok(KeyImportOutcome::NeedsConfirmation { existing, names });
            }
            HashSet::new()
        }
    };
    let (cancel, cancelled) = watch::channel(false);
    {
        let mut running = state.import.lock().await;
        if running.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "An import is already running",
            ));
        }
        *running = Some(cancel);
    }
    let result = key_transfer::import(store, &keys, &replace, cancelled).await;
    state.import.lock().await.take();
    Ok(KeyImportOutcome::Done { keys: result? })
}
