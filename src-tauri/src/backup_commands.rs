//! The commands of the backup and restore screen. The interface never names a
//! path: folders and files are picked in dialogs opened here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{oneshot, watch};

use crate::backup::{
    self, Backup, Backups, Contents, Job, Restore, Schedule, ScheduleSettings, Target,
};
use crate::commands::{AppState, stored_tunnel_secrets};
use crate::drivers::{DbError, Engine, ErrorKind, Result};
use crate::store;

pub struct BackupState {
    backups: Backups,
    /// Stops the backup or restore that is running, if there is one.
    running: tokio::sync::Mutex<Option<watch::Sender<bool>>>,
    /// The files chosen to be restored, by the token the interface has.
    files: Mutex<HashMap<String, PathBuf>>,
}

impl BackupState {
    /// Turns off the schedule of a connection that is being deleted.
    pub fn forget(&self, connection_id: &str) -> Result<()> {
        self.backups.set_schedule(connection_id, None)
    }

    pub fn new(backups: Backups) -> Self {
        backup::sweep_private_files();
        Self {
            backups,
            running: Default::default(),
            files: Default::default(),
        }
    }

    async fn start(&self) -> Result<watch::Receiver<bool>> {
        let mut running = self.running.lock().await;
        if running.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "A backup or restore is already running",
            ));
        }
        let (cancel, cancelled) = watch::channel(false);
        *running = Some(cancel);
        Ok(cancelled)
    }

    async fn finish(&self) {
        self.running.lock().await.take();
    }
}

#[derive(Serialize)]
pub struct BackupList {
    folder: String,
    /// Newest first.
    backups: Vec<Backup>,
    schedules: Vec<Schedule>,
}

#[tauri::command]
pub fn list_backups(state: State<'_, BackupState>) -> Result<BackupList> {
    Ok(BackupList {
        folder: state.backups.folder()?.display().to_string(),
        backups: state.backups.list()?,
        schedules: state.backups.schedules()?,
    })
}

/// `None` turns the schedule of the connection off.
#[tauri::command]
pub fn set_backup_schedule(
    state: State<'_, BackupState>,
    id: String,
    schedule: Option<ScheduleSettings>,
) -> Result<()> {
    state.backups.set_schedule(&id, schedule)
}

/// Makes the scheduled backup of a connection, which the interface asks for when
/// it is due. The passwords come from the system password store only.
#[tauri::command]
pub async fn run_scheduled_backup(
    app_state: State<'_, AppState>,
    state: State<'_, BackupState>,
    id: String,
) -> Result<Backup> {
    let profile = app_state.store.get(&id)?;
    let login = store::password(&id).and_then(|password| {
        let (passphrase, ssh_password) = stored_tunnel_secrets(&profile)?;
        Ok((password, app_state.access(passphrase, ssh_password)))
    });
    let cancel = state.start().await?;
    let result = backup::run_scheduled(
        &state.backups,
        &profile,
        login,
        &backup::system_dirs(profile.engine),
        cancel,
    )
    .await;
    state.finish().await;
    result
}

/// Asks for the folder backups are saved in; `None` if the dialog was dismissed.
#[tauri::command]
pub async fn choose_backup_folder(
    app: AppHandle,
    state: State<'_, BackupState>,
) -> Result<Option<String>> {
    let (chosen, choice) = oneshot::channel();
    app.dialog().file().pick_folder(move |path| {
        let _ = chosen.send(path);
    });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    state.backups.set_folder(&path)?;
    Ok(Some(path.display().to_string()))
}

/// Fails when this computer lacks tools that work with the connection's server.
#[tauri::command]
pub async fn check_backup_tools(state: State<'_, AppState>, id: String) -> Result<()> {
    let session = state.session(&id).await?;
    if let Some(server) = session.server_backups() {
        return server.check().await;
    }
    let server = session.server_version().await?;
    let engine = session.engine();
    backup::check_tools(engine, server, &backup::system_dirs(engine))
}

#[tauri::command]
pub async fn back_up(
    app_state: State<'_, AppState>,
    state: State<'_, BackupState>,
    id: String,
    database: String,
    contents: Contents,
    compress: bool,
    encryption: Option<String>,
) -> Result<Backup> {
    let session = app_state.session(&id).await?;
    let profile = app_state.store.get(&id)?;
    let password = store::password(&id)?;
    let job = Job {
        profile: &profile,
        password: &password,
        database: &database,
        contents,
        compress,
        encryption: encryption.as_deref().filter(|p| !p.is_empty()),
        scheduled: false,
    };
    let cancel = state.start().await?;
    let dirs = backup::system_dirs(profile.engine);
    let result = backup::back_up(&state.backups, session.as_ref(), job, &dirs, cancel).await;
    state.finish().await;
    result
}

/// What the interface learns about a file to restore: never its path.
#[derive(Serialize)]
pub struct RestoreFile {
    token: String,
    name: String,
    encrypted: bool,
}

/// Asks for a backup file; `None` if the dialog was dismissed.
#[tauri::command]
pub async fn choose_restore_file(
    app: AppHandle,
    state: State<'_, BackupState>,
) -> Result<Option<RestoreFile>> {
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Backup", &["dump", "age", "backup", "sql", "gz", "archive"])
        .pick_file(move |path| {
            let _ = chosen.send(path);
        });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    let encrypted = backup::is_encrypted(&path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let token = uuid::Uuid::new_v4().to_string();
    let mut files = state.files.lock().unwrap_or_else(|e| e.into_inner());
    files.insert(token.clone(), path);
    Ok(Some(RestoreFile {
        token,
        name,
        encrypted,
    }))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RestoreSource {
    /// A backup of the list.
    Backup { id: String },
    /// A file picked with `choose_restore_file`.
    File { token: String },
    /// A file on the disk of a SQL Server, which only that server reads.
    Server { path: String },
}

#[tauri::command]
pub async fn restore_backup(
    app_state: State<'_, AppState>,
    state: State<'_, BackupState>,
    id: String,
    source: RestoreSource,
    target: Target,
    encryption: Option<String>,
) -> Result<()> {
    let session = app_state.session(&id).await?;
    let profile = app_state.store.get(&id)?;
    let password = store::password(&id)?;
    let file = match source {
        RestoreSource::Backup { id: backup } => {
            let backup = state.backups.get(&backup)?;
            // A path on a server means nothing to another one.
            if profile.engine == Engine::SqlServer && backup.connection_id != id {
                return Err(DbError::other(
                    "This backup is on another connection's server",
                ));
            }
            PathBuf::from(backup.path)
        }
        // A path typed in the interface must never name a file of this computer.
        RestoreSource::Server { path } if profile.engine == Engine::SqlServer => {
            PathBuf::from(path)
        }
        RestoreSource::Server { .. } => {
            return Err(DbError::other("Choose the file again"));
        }
        RestoreSource::File { token } => state
            .files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&token)
            .cloned()
            .ok_or_else(|| DbError::other("Choose the file again"))?,
    };
    let job = Restore {
        profile: &profile,
        password: &password,
        file: &file,
        encryption: encryption.as_deref(),
        target: &target,
    };
    let cancel = state.start().await?;
    let result = backup::restore(
        session.as_ref(),
        job,
        &backup::system_dirs(profile.engine),
        cancel,
    )
    .await;
    state.finish().await;
    result
}

#[tauri::command]
pub async fn cancel_backup(state: State<'_, BackupState>) -> Result<()> {
    if let Some(cancel) = state.running.lock().await.as_ref() {
        let _ = cancel.send(true);
    }
    Ok(())
}
