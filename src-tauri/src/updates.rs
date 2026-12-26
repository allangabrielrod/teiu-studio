//! Updating the app in place. Nothing here runs unless the interface asks: a check reads
//! one file from GitHub, and only the user installs or restarts.
use std::{
    io::Write,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::Serialize;
use tauri::{AppHandle, Manager, State, ipc::Channel, utils::config::BundleType};
use tauri_plugin_updater::{Error, Update, UpdaterExt};
use tokio::sync::Notify;

use crate::drivers::{DbError, ErrorKind, Result};

pub mod session;
#[cfg(test)]
mod tests;

const CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
pub struct Updates {
    found: Mutex<Option<Update>>,
    /// The downloaded and verified package of `found`.
    package: Mutex<Option<Vec<u8>>>,
    cancel: Notify,
    on_quit: AtomicBool,
}

impl Updates {
    /// After trying to install. Only closing the password prompt leaves things as
    /// they were: what failed is not tried again behind the user's back.
    fn tried(&self, outcome: &Result<()>) {
        if !matches!(outcome, Err(error) if error.kind == ErrorKind::Cancelled) {
            self.on_quit.store(false, Ordering::SeqCst);
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    version: String,
    current_version: String,
    notes: Option<String>,
    /// In bytes, when the release says it.
    size: Option<u64>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    received: u64,
    total: Option<u64>,
}

/// How this copy was installed decides what an update replaces.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Install {
    /// The plugin's own installer.
    Plugin,
    /// A Linux package, installed as root with the program given.
    Package(&'static str, &'static str),
}

/// `None` when updating in place would damage this copy: a development build, one built
/// from source or one a distribution packaged.
fn install_kind(os: &str, bundle: Option<BundleType>, executable: &Path) -> Option<Install> {
    match os {
        // Tauri calls every macOS binary an app bundle, whether or not it is inside one.
        "macos" => executable
            .to_string_lossy()
            .contains(".app/Contents/MacOS/")
            .then_some(Install::Plugin),
        "windows" => {
            matches!(bundle?, BundleType::Nsis | BundleType::Msi).then_some(Install::Plugin)
        }
        "linux" => match bundle? {
            BundleType::AppImage => Some(Install::Plugin),
            BundleType::Deb => Some(Install::Package("dpkg", "-i")),
            BundleType::Rpm => Some(Install::Package("rpm", "-U")),
            _ => None,
        },
        _ => None,
    }
}

fn this_install() -> Result<Install> {
    std::env::current_exe()
        .ok()
        .filter(|_| !tauri::is_dev())
        .and_then(|exe| {
            install_kind(
                std::env::consts::OS,
                tauri::utils::platform::bundle_type(),
                &exe,
            )
        })
        .ok_or_else(|| {
            DbError::new(
                ErrorKind::Other,
                "This copy of Teiú Studio cannot update itself. Download the new version from the releases page.",
            )
        })
}

/// The size `latest.json` gives for the file that will be downloaded.
fn size_of(manifest: &serde_json::Value, url: &str) -> Option<u64> {
    manifest
        .get("platforms")?
        .as_object()?
        .values()
        .find(|platform| platform.get("url").and_then(|u| u.as_str()) == Some(url))?
        .get("size")?
        .as_u64()
}

/// Says what failed in plain words, keeping the updater's own text as the detail.
fn failure(error: Error) -> DbError {
    let message = match &error {
        Error::ReleaseNotFound => "No update information was found on GitHub.",
        Error::Reqwest(_) | Error::Network(_) => {
            "GitHub could not be reached. Check your connection."
        }
        Error::TargetNotFound(_) | Error::TargetsNotFound(_) => {
            "This version has no update for your system."
        }
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) => {
            "The signature does not match, so nothing was installed."
        }
        Error::PreviousAppNotRestored(_) => {
            "The update failed and the previous app was not put back. The details say where it is."
        }
        _ => "The update could not be installed. Nothing was changed.",
    };
    let mut failed = DbError::new(ErrorKind::Other, message);
    failed.detail = Some(error.to_string());
    failed
}

/// The user closed the password prompt, which is not a failure.
fn cancelled() -> DbError {
    DbError::new(
        ErrorKind::Cancelled,
        "The installation was cancelled. Nothing was installed.",
    )
}

#[tauri::command]
pub async fn check_update(app: AppHandle, state: State<'_, Updates>) -> Result<Option<UpdateInfo>> {
    let update = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .build()
        .map_err(failure)?
        .check()
        .await
        .map_err(failure)?;
    // The time limit of the check is not one for the download.
    let update = update.map(|mut update| {
        update.timeout = None;
        update
    });
    let info = update.as_ref().map(|update| UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone(),
        size: size_of(&update.raw_json, update.download_url.as_str()),
    });
    let mut found = state.found.lock().unwrap();
    if found.as_ref().map(|u| &u.version) != update.as_ref().map(|u| &u.version) {
        *state.package.lock().unwrap() = None;
        state.on_quit.store(false, Ordering::SeqCst);
    }
    *found = update;
    Ok(info)
}

fn found(state: &Updates) -> Result<Update> {
    state
        .found
        .lock()
        .unwrap()
        .clone()
        .ok_or_else(|| DbError::new(ErrorKind::Other, "There is no update to install."))
}

/// `false` when the download was cancelled. A downloaded package is verified before it
/// is kept, and stays in memory until it is installed or the app ends.
#[tauri::command]
pub async fn download_update(
    state: State<'_, Updates>,
    progress: Channel<Progress>,
) -> Result<bool> {
    this_install()?;
    let update = found(&state)?;
    let mut received = 0;
    let download = update.download(
        |chunk, total| {
            received += chunk as u64;
            let _ = progress.send(Progress { received, total });
        },
        || {},
    );
    tokio::select! {
        package = download => {
            *state.package.lock().unwrap() = Some(package.map_err(failure)?);
            Ok(true)
        }
        _ = state.cancel.notified() => Ok(false),
    }
}

#[tauri::command]
pub fn cancel_update_download(state: State<'_, Updates>) {
    state.cancel.notify_waiters();
}

#[tauri::command]
pub fn install_update_on_quit(state: State<'_, Updates>) -> Result<()> {
    this_install()?;
    if state.package.lock().unwrap().is_none() {
        return Err(DbError::new(
            ErrorKind::Other,
            "There is no update to install.",
        ));
    }
    state.on_quit.store(true, Ordering::SeqCst);
    Ok(())
}

/// Takes back [`install_update_on_quit`].
#[tauri::command]
pub fn forget_update_on_quit(state: State<'_, Updates>) {
    state.on_quit.store(false, Ordering::SeqCst);
}

/// Installs and starts the new version. On Windows the installer closes the app and
/// opens it again by itself.
#[tauri::command]
pub async fn install_update_and_restart(app: AppHandle) -> Result<()> {
    let handle = app.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || install(&handle, true))
        .await
        .map_err(DbError::other)
        .flatten();
    app.state::<Updates>().tried(&outcome);
    outcome?;
    app.request_restart();
    Ok(())
}

/// Run as the app ends. A failure is left to the next check, which offers it again.
pub fn install_on_quit(app: &AppHandle) {
    if app.state::<Updates>().on_quit.swap(false, Ordering::SeqCst)
        && let Err(error) = install(app, false)
    {
        eprintln!("the update was not installed: {error}");
    }
}

fn install(app: &AppHandle, restart: bool) -> Result<()> {
    let kind = this_install()?;
    let state = app.state::<Updates>();
    let update = found(&state)?;
    let package = state.package.lock().unwrap().clone();
    let package =
        package.ok_or_else(|| DbError::new(ErrorKind::Other, "There is no update to install."))?;
    match kind {
        Install::Plugin => update
            .restart_after_install(restart)
            .install(package)
            .map_err(|error| match &error {
                // Declining the administrator prompt of Windows.
                Error::Io(io)
                    if io.kind() == std::io::ErrorKind::PermissionDenied && cfg!(windows) =>
                {
                    cancelled()
                }
                _ => failure(error),
            }),
        Install::Package(program, flag) => install_package(&update, &package, program, flag),
    }
}

/// `pkexec` ends with 126 when its prompt is dismissed and with 127 when the password
/// is not accepted. The plugin would ask again in other ways, so it is not used here.
fn prompt_refused(code: Option<i32>) -> bool {
    matches!(code, Some(126 | 127))
}

/// Run as root. It keeps the package in a folder only root can open, so nothing of
/// the user can change it between its verification and its installation. A failure is
/// always 1, since 126 and 127 are how `pkexec` says that it was refused.
const INSTALL_AS_ROOT: &str = r#"umask 077
folder=$(mktemp -d) || exit 1
trap 'rm -rf "$folder"' EXIT
cat > "$folder/update.$3" && "$1" "$2" "$folder/update.$3" || exit 1"#;

/// Gives `package` to [`INSTALL_AS_ROOT`], started by `root`, on its standard input.
fn hand_over(
    mut root: std::process::Command,
    package: &[u8],
    program: &str,
    flag: &str,
) -> std::io::Result<std::process::ExitStatus> {
    let extension = if program == "dpkg" { "deb" } else { "rpm" };
    let mut child = root
        .args(["/bin/sh", "-c", INSTALL_AS_ROOT, "sh", program, flag])
        .arg(extension)
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    // Fails when the prompt is dismissed. A package cut short is not installed by
    // either program, and the status says what happened.
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(package);
    }
    child.wait()
}

fn install_package(update: &Update, package: &[u8], program: &str, flag: &str) -> Result<()> {
    update.verify(package).map_err(failure)?;
    let pkexec = std::process::Command::new("pkexec");
    match hand_over(pkexec, package, program, flag) {
        Ok(status) if status.success() => Ok(()),
        Ok(status) if prompt_refused(status.code()) => Err(cancelled()),
        other => {
            let mut failed = DbError::new(
                ErrorKind::Other,
                "The package could not be installed. Download it from the releases page.",
            );
            failed.detail = Some(match other {
                Ok(status) => status.to_string(),
                Err(error) => error.to_string(),
            });
            Err(failed)
        }
    }
}
