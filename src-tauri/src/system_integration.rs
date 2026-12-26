//! What a Linux desktop knows about Teiú Studio, which no package asks about during
//! the install: the default app for `.sql` files, "Open with" and the applications
//! menu. Only the user's own XDG folders are written, only what was chosen, and every
//! choice can be taken back.

use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::drivers::{DbError, Result};

const MIME: &str = "application/sql";
/// Ours to write and remove. Named apart from the package's, which it must not hide.
const APPIMAGE_ENTRY: &str = "teiu-studio-appimage.desktop";
/// What the `.deb` and `.rpm` install, with `.sql` already declared in it.
const PACKAGE_ENTRY: &str = "teiu-studio.desktop";
const ICON_NAME: &str = "teiu-studio-appimage";
const ICON: &[u8] = include_bytes!("../icons/128x128.png");

const DEFAULTS: &str = "Default Applications";
const ADDED: &str = "Added Associations";
const REMOVED: &str = "Removed Associations";

#[derive(Debug, PartialEq)]
pub enum Install {
    /// The path of the `.AppImage` file, which nothing else on the system knows.
    AppImage(PathBuf),
    /// A `.deb` or `.rpm`, which added the menu entry and "Open with" itself.
    Package,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    default_app: bool,
    open_with: bool,
    menu: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Integration {
    /// `appImage` or `package`.
    kind: &'static str,
    choices: Choices,
}

struct Folders {
    /// `$XDG_DATA_HOME`
    data: PathBuf,
    /// `$XDG_CONFIG_HOME`
    config: PathBuf,
}

impl Folders {
    fn entry(&self) -> PathBuf {
        self.data.join("applications").join(APPIMAGE_ENTRY)
    }

    fn icon(&self) -> PathBuf {
        self.data
            .join("icons/hicolor/128x128/apps")
            .join(format!("{ICON_NAME}.png"))
    }

    fn mime_apps(&self) -> PathBuf {
        self.config.join("mimeapps.list")
    }
}

/// How this copy was installed; `None` for one that was only unpacked or built.
fn install_of(
    exe: &Path,
    appimage: Option<OsString>,
    appdir: Option<OsString>,
    packaged: bool,
) -> Option<Install> {
    // Both variables are inherited by programs started from another AppImage, so
    // this one must also be running from inside that folder.
    if let (Some(appimage), Some(appdir)) = (appimage, appdir) {
        let appdir = fs::canonicalize(&appdir).unwrap_or_else(|_| appdir.into());
        let appimage = PathBuf::from(appimage);
        if exe.starts_with(appdir) && appimage.is_absolute() {
            return Some(Install::AppImage(appimage));
        }
    }
    (packaged && exe.starts_with("/usr")).then_some(Install::Package)
}

fn could_not_read(path: &Path) -> DbError {
    DbError::other("Could not read {0}").arg(path.display())
}

fn could_not_write(path: &Path) -> DbError {
    DbError::other("Could not write {0}").arg(path.display())
}

/// A file that does not exist is `None`.
fn text_of(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(could_not_read(path)),
    }
}

/// Writes aside and renames. A link, as dotfile managers make, is followed and kept.
fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let failed = |_| could_not_write(path);
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    let mut temporary = target.clone().into_os_string();
    temporary.push(".teiu-tmp");
    let temporary = PathBuf::from(temporary);
    fs::File::create(&temporary)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| match fs::metadata(&target) {
            Ok(old) => fs::set_permissions(&temporary, old.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&temporary, &target))
        .map_err(failed)
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(could_not_write(path)),
        _ => Ok(()),
    }
}

/// The lines of one section of a `mimeapps.list`, without its header.
fn section(lines: &[String], name: &str) -> Option<std::ops::Range<usize>> {
    let header = format!("[{name}]");
    let start = lines.iter().position(|line| line.trim() == header)? + 1;
    let length = lines[start..]
        .iter()
        .position(|line| line.trim_start().starts_with('['));
    Some(start..length.map_or(lines.len(), |n| start + n))
}

fn entries(line: &str) -> Option<Vec<&str>> {
    let (key, value) = line.split_once('=')?;
    (key.trim() == MIME).then(|| {
        value
            .split(';')
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .collect()
    })
}

/// The application listed first for `.sql` in a section.
fn first_entry<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let header = format!("[{name}]");
    text.lines()
        .skip_while(|line| line.trim() != header)
        .skip(1)
        .take_while(|line| !line.trim_start().starts_with('['))
        .find_map(entries)?
        .first()
        .copied()
}

/// Lists `desktop` first for `.sql` in a section, or takes it out of the list. Every
/// other line stays as it was, and a text that needs no change comes back equal.
fn associate(text: &str, name: &str, desktop: &str, on: bool) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let range = section(&lines, name);
    let found = range.clone().and_then(|mut range| {
        range.find_map(|i| entries(&lines[i]).map(|list| (i, list.join(";"))))
    });
    let others: Vec<&str> = found
        .iter()
        .flat_map(|(_, list)| list.split(';'))
        .filter(|entry| !entry.is_empty() && *entry != desktop)
        .collect();
    let listed = found
        .as_ref()
        .is_some_and(|(_, list)| list.split(';').any(|e| e == desktop));
    let line = |list: &[&str]| format!("{MIME}={};", list.join(";"));
    if on {
        if found
            .as_ref()
            .is_some_and(|(_, list)| list.split(';').next() == Some(desktop))
        {
            return text.to_owned();
        }
        let list = [vec![desktop], others].concat();
        match (&found, range) {
            (Some((i, _)), _) => lines[*i] = line(&list),
            (None, Some(range)) => lines.insert(range.start, line(&list)),
            (None, None) => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{name}]"));
                lines.push(line(&list));
            }
        }
    } else {
        let Some((i, _)) = found.as_ref().filter(|_| listed) else {
            return text.to_owned();
        };
        if others.is_empty() {
            lines.remove(*i);
            // A section left empty goes too, with the blank line before it.
            if let Some(range) = section(&lines, name)
                && lines[range.clone()].iter().all(|l| l.trim().is_empty())
            {
                let mut start = range.start - 1;
                if start > 0 && lines[start - 1].trim().is_empty() {
                    start -= 1;
                }
                lines.drain(start..range.end);
            }
        } else {
            lines[*i] = line(&others);
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        lines.join("\n") + "\n"
    }
}

/// Escapes a value of the `string` type of a desktop entry.
fn escaped(value: &str) -> String {
    value.replace('\\', "\\\\")
}

/// The path as the program of an `Exec` line: quoted, with `%` doubled so it is
/// not read as a field code.
fn quoted(path: &str) -> String {
    let mut quoted = String::from("\"");
    for c in path.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    escaped(&quoted.replace('%', "%%"))
}

fn desktop_entry(appimage: &Path, choices: Choices) -> Result<String> {
    let path = appimage
        .to_str()
        .filter(|path| !path.chars().any(char::is_control))
        .ok_or_else(|| could_not_write(Path::new(APPIMAGE_ENTRY)))?;
    let mut entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Teiú Studio\n\
         Exec={exec} %F\n\
         TryExec={try_exec}\n\
         Icon={ICON_NAME}\n\
         Terminal=false\n\
         Categories=Development;\n\
         StartupWMClass=teiu-studio\n",
        exec = quoted(path),
        try_exec = escaped(path),
    );
    if choices.open_with {
        entry.push_str(&format!("MimeType={MIME};\n"));
    }
    if !choices.menu {
        entry.push_str("NoDisplay=true\n");
    }
    Ok(entry)
}

/// What the system has now.
fn read(install: &Install, folders: &Folders) -> Result<Choices> {
    let associations = text_of(&folders.mime_apps())?.unwrap_or_default();
    let is_default = |desktop| first_entry(&associations, DEFAULTS) == Some(desktop);
    Ok(match install {
        Install::Package => Choices {
            default_app: is_default(PACKAGE_ENTRY),
            open_with: true,
            menu: true,
        },
        Install::AppImage(_) => {
            let entry = text_of(&folders.entry())?;
            let has = |line: &str| entry.as_ref().is_some_and(|e| e.lines().any(|l| l == line));
            Choices {
                default_app: is_default(APPIMAGE_ENTRY),
                open_with: has(&format!("MimeType={MIME};")),
                menu: entry.is_some() && !has("NoDisplay=true"),
            }
        }
    })
}

/// Makes the system match the choices. Returns whether the menu entry changed.
fn apply(install: &Install, folders: &Folders, mut choices: Choices) -> Result<bool> {
    // The default app is one of those "Open with" offers.
    choices.open_with |= choices.default_app;
    let desktop = match install {
        Install::Package => PACKAGE_ENTRY,
        Install::AppImage(_) => APPIMAGE_ENTRY,
    };

    // Read first: a list that cannot be read must stop everything before a write.
    let mime_apps = folders.mime_apps();
    let old = text_of(&mime_apps)?;
    let text = old.clone().unwrap_or_default();
    let mut new = associate(&text, DEFAULTS, desktop, choices.default_app);
    if let Install::AppImage(_) = install {
        new = associate(&new, ADDED, desktop, choices.open_with);
        if choices.open_with {
            new = associate(&new, REMOVED, desktop, false);
        }
    }

    let mut entry_changed = false;
    if let Install::AppImage(appimage) = install {
        let path = folders.entry();
        if choices.open_with || choices.menu {
            let entry = desktop_entry(appimage, choices)?;
            if text_of(&path)?.as_deref() != Some(entry.as_str()) {
                save(&folders.icon(), ICON)?;
                save(&path, entry.as_bytes())?;
                entry_changed = true;
            }
        } else if path.exists() {
            remove(&path)?;
            remove(&folders.icon())?;
            entry_changed = true;
        }
    }

    if new != text {
        if new.trim().is_empty() && !mime_apps.is_symlink() {
            remove(&mime_apps)?;
        } else {
            save(&mime_apps, new.as_bytes())?;
        }
    }
    Ok(entry_changed)
}

/// Only Linux has something to set up.
fn current_install() -> Option<Install> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let packaged = Path::new("/usr/share/applications")
        .join(PACKAGE_ENTRY)
        .is_file();
    install_of(
        &std::env::current_exe().ok()?,
        std::env::var_os("APPIMAGE"),
        std::env::var_os("APPDIR"),
        packaged,
    )
}

fn folders(app: &AppHandle) -> Result<Folders> {
    Ok(Folders {
        data: app.path().data_dir().map_err(DbError::other)?,
        config: app.path().config_dir().map_err(DbError::other)?,
    })
}

fn integration(install: &Install, folders: &Folders) -> Result<Integration> {
    Ok(Integration {
        kind: match install {
            Install::AppImage(_) => "appImage",
            Install::Package => "package",
        },
        choices: read(install, folders)?,
    })
}

#[tauri::command]
pub async fn system_integration(app: AppHandle) -> Result<Option<Integration>> {
    match current_install() {
        Some(install) => integration(&install, &folders(&app)?).map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn apply_system_integration(app: AppHandle, choices: Choices) -> Result<Integration> {
    let install = current_install()
        .ok_or_else(|| DbError::other("System integration is only available on Linux"))?;
    let folders = folders(&app)?;
    if apply(&install, &folders, choices)? {
        // Desktops look up "Open with" in a cache of the folder. Not every system
        // has the tool, and the default app works without it. The AppImage's own
        // libraries must not reach it.
        let _ = Command::new("update-desktop-database")
            .arg(folders.data.join("applications"))
            .env_remove("LD_LIBRARY_PATH")
            .status();
    }
    integration(&install, &folders)
}

#[cfg(test)]
mod tests;
