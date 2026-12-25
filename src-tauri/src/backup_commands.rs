//! The commands of the backup and restore screen. The interface never names a
//! path: folders and files are picked in dialogs opened here.

use crate::versions::Feature;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{oneshot, watch};

use crate::backup::{
    self, Backup, Backups, Contents, Downloads, DumpJob, DumpOptions, Installed, Job, Offer,
    Restore, Schedule, ScheduleSettings, Selected, Target,
};
use crate::commands::{AppState, stored_tunnel_secrets};
use crate::drivers::{DbError, DumpTable, Engine, ErrorKind, Result};
use crate::store;

pub struct BackupState {
    backups: Backups,
    /// Stops the backup or restore that is running, if there is one.
    running: tokio::sync::Mutex<Option<watch::Sender<bool>>>,
    /// The client tools the app downloaded.
    downloads: Downloads,
    /// Stops the download that is running, if there is one.
    downloading: tokio::sync::Mutex<Option<watch::Sender<bool>>>,
    /// The files chosen in a dialog, by the token the interface has.
    files: Mutex<HashMap<String, PathBuf>>,
}

impl BackupState {
    /// Turns off the schedule of a connection that is being deleted.
    pub fn forget(&self, connection_id: &str) -> Result<()> {
        self.backups.set_schedule(connection_id, None)
    }

    pub fn new(backups: Backups, downloads: Downloads) -> Self {
        backup::sweep_private_files();
        downloads.sweep();
        Self {
            backups,
            downloads,
            downloading: Default::default(),
            running: Default::default(),
            files: Default::default(),
        }
    }

    /// The folders searched for the tools of `engine`: the computer's, then
    /// those of what the app downloaded.
    fn dirs(&self, engine: Engine) -> Vec<PathBuf> {
        let mut dirs = backup::system_dirs(engine);
        dirs.extend(self.downloads.bins(engine));
        dirs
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
        &state.dirs(profile.engine),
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
pub async fn check_backup_tools(
    state: State<'_, AppState>,
    backup_state: State<'_, BackupState>,
    id: String,
) -> Result<()> {
    let session = state.session(&id).await?;
    session.require(Feature::Backup).await?;
    if let Some(server) = session.server_backups() {
        return server.check().await;
    }
    let server = session.server_version().await?;
    let engine = session.engine();
    backup::check_tools(engine, server, &backup_state.dirs(engine))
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
    let dirs = state.dirs(profile.engine);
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
    let result = backup::restore(session.as_ref(), job, &state.dirs(profile.engine), cancel).await;
    state.finish().await;
    result
}

/// The tables an SQL dump of the database can hold.
#[tauri::command]
pub async fn list_dump_tables(
    state: State<'_, AppState>,
    id: String,
    database: String,
) -> Result<Vec<DumpTable>> {
    state.session(&id).await?.dump_tables(&database).await
}

/// The start of the script those choices would write.
#[tauri::command]
pub async fn preview_sql_dump(
    state: State<'_, AppState>,
    backup_state: State<'_, BackupState>,
    id: String,
    database: String,
    tables: Vec<Selected>,
    options: DumpOptions,
) -> Result<String> {
    let session = state.session(&id).await?;
    let profile = state.store.get(&id)?;
    let password = store::password(&id)?;
    let job = DumpJob {
        profile: &profile,
        password: &password,
        database: &database,
        tables: &tables,
        options: &options,
    };
    let dirs = backup_state.dirs(profile.engine);
    backup::preview(session.as_ref(), job, &dirs).await
}

/// Asks where to save a script; `None` if the dialog was dismissed.
#[tauri::command]
pub async fn choose_dump_file(
    app: AppHandle,
    state: State<'_, BackupState>,
    name: String,
) -> Result<Option<String>> {
    // A name, never a path: the folder is chosen in the dialog.
    let name = name.replace(['/', '\\'], "_");
    let mut dialog = app.dialog().file().set_file_name(name);
    let folder = state.backups.folder()?;
    if folder.is_dir() {
        dialog = dialog.set_directory(folder);
    }
    let (chosen, choice) = oneshot::channel();
    dialog.save_file(move |path| {
        let _ = chosen.send(path);
    });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    let token = uuid::Uuid::new_v4().to_string();
    let mut files = state.files.lock().unwrap_or_else(|e| e.into_inner());
    files.insert(token.clone(), path);
    Ok(Some(token))
}

/// Writes the script to the file chosen with `choose_dump_file`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn export_sql_dump(
    app_state: State<'_, AppState>,
    state: State<'_, BackupState>,
    id: String,
    database: String,
    tables: Vec<Selected>,
    options: DumpOptions,
    file: String,
) -> Result<()> {
    let session = app_state.session(&id).await?;
    let profile = app_state.store.get(&id)?;
    let password = store::password(&id)?;
    let path = state
        .files
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&file)
        .ok_or_else(|| DbError::other("Choose the file again"))?;
    let job = DumpJob {
        profile: &profile,
        password: &password,
        database: &database,
        tables: &tables,
        options: &options,
    };
    let cancel = state.start().await?;
    let dirs = state.dirs(profile.engine);
    let result = backup::export(session.as_ref(), job, &path, &dirs, cancel).await;
    state.finish().await;
    result
}

/// What the app can download for the connection's server, if anything.
#[tauri::command]
pub async fn backup_tool_offer(state: State<'_, AppState>, id: String) -> Result<Option<Offer>> {
    let session = state.session(&id).await?;
    if session.require(Feature::Backup).await.is_err() {
        return Ok(None);
    }
    let server = session.server_version().await?;
    Ok(backup::offer(session.engine(), server))
}

#[tauri::command]
pub fn list_downloaded_tools(state: State<'_, BackupState>) -> Vec<Installed> {
    state.downloads.list()
}

/// Downloads an offered package, sending the bytes received as they arrive.
#[tauri::command]
pub async fn download_backup_tools(
    state: State<'_, BackupState>,
    package: String,
    received: Channel<u64>,
) -> Result<()> {
    let cancel = {
        let mut downloading = state.downloading.lock().await;
        if downloading.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "A download is already running",
            ));
        }
        let (cancel, cancelled) = watch::channel(false);
        *downloading = Some(cancel);
        cancelled
    };
    // Telling the interface of every block would flood it.
    let sent = AtomicU64::new(0);
    let report = |bytes: u64| {
        if bytes >= sent.load(Ordering::Relaxed) + 512 * 1024 {
            sent.store(bytes, Ordering::Relaxed);
            let _ = received.send(bytes);
        }
    };
    let result = state.downloads.install(&package, report, cancel).await;
    state.downloading.lock().await.take();
    result
}

#[tauri::command]
pub async fn cancel_download(state: State<'_, BackupState>) -> Result<()> {
    if let Some(cancel) = state.downloading.lock().await.as_ref() {
        let _ = cancel.send(true);
    }
    Ok(())
}

#[tauri::command]
pub async fn remove_downloaded_tools(state: State<'_, BackupState>, package: String) -> Result<()> {
    // Not while a backup may be running them.
    let _cancel = state.start().await?;
    let result = state.downloads.remove(&package);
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
