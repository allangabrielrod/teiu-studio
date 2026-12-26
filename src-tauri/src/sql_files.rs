//! The `.sql` files opened in editor tabs. Only this side reads them, and only
//! those the user picked in the dialog, dropped on the window, opened through
//! the system or had opened before: the interface names no other path.
//! Reading a file is all that happens here; nothing in it is run.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, DragDropEvent, Emitter, Manager, State, Url, Window};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::oneshot;

use crate::drivers::{DbError, Result};
use crate::json_file;

/// An editor tab is for scripts that are read; larger ones are imported.
const MAX_BYTES: u64 = 5 * 1024 * 1024;
/// Files opened by one drop or one launch.
const MAX_FILES: usize = 20;
const RECENT: usize = 10;

/// Files are waiting for the interface to take them.
const SYSTEM: &str = "files://system";
const DROPPED: &str = "files://dropped";
/// The names of the `.sql` files being dragged over the window; none once they are gone.
const DRAGGED: &str = "files://dragged";

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Opened {
    Opened {
        path: String,
        name: String,
        text: String,
    },
    Refused {
        error: DbError,
    },
}

#[derive(Debug, Serialize)]
pub struct RecentFile {
    path: PathBuf,
    name: String,
}

/// What arrived before the interface asked for it.
#[derive(Default)]
pub struct Waiting {
    system: Mutex<Vec<PathBuf>>,
    /// Only the last drop: one taken by another screen must not open later.
    dropped: Mutex<Vec<PathBuf>>,
}

/// The paths of the files opened last, newest first. Their contents are not kept.
pub struct Recent {
    file: PathBuf,
    writing: Mutex<()>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Recent {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            file: dir.join("recent_files.json"),
            writing: Mutex::new(()),
        }
    }

    fn paths(&self) -> Result<Vec<PathBuf>> {
        json_file::read(&self.file)
    }

    /// The list is a convenience: a file opens even when it cannot be kept.
    fn change(&self, change: impl FnOnce(&mut Vec<PathBuf>)) {
        let _writing = lock(&self.writing);
        let mut paths = self.paths().unwrap_or_default();
        change(&mut paths);
        paths.truncate(RECENT);
        if let Err(error) = json_file::write(&self.file, &paths) {
            eprintln!("teiu-studio: the recent files were not kept: {error}");
        }
    }

    fn add(&self, path: &Path) {
        // The list is JSON, which holds only Unicode.
        if path.to_str().is_some() {
            self.change(|paths| {
                paths.retain(|p| p != path);
                paths.insert(0, path.to_owned());
            });
        }
    }

    fn forget(&self, path: &Path) {
        self.change(|paths| paths.retain(|p| p != path));
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn is_sql(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("sql"))
}

fn refusal(message: &str, path: &Path) -> DbError {
    DbError::other(message).arg(name_of(path))
}

/// The text of a `.sql` file, without the byte order mark that some editors add.
fn read(path: &Path) -> Result<String> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => refusal("{0} was moved or deleted", path),
        _ => refusal("Could not read {0}", path),
    };
    if !is_sql(path) {
        return Err(refusal("{0} is not a .sql file", path));
    }
    // A link may give any file a `.sql` name. Opening a pipe or a device would
    // never return.
    let target = fs::canonicalize(path).map_err(failed)?;
    if !is_sql(&target) {
        return Err(refusal("{0} is not a .sql file", path));
    }
    if !fs::metadata(&target).map_err(failed)?.is_file() {
        return Err(refusal("Could not read {0}", path));
    }
    let mut bytes = Vec::new();
    File::open(&target)
        .map_err(failed)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(refusal(
            "{0} is larger than 5 MB. Run large scripts from Import and export.",
            path,
        ));
    }
    match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => Ok(text
            .strip_prefix('\u{feff}')
            .map(str::to_owned)
            .unwrap_or(text)),
        _ => Err(refusal("{0} is not UTF-8 text", path)),
    }
}

fn open(recent: &Recent, path: &Path) -> Opened {
    match read(path) {
        Ok(text) => {
            recent.add(path);
            Opened::Opened {
                path: path.to_string_lossy().into_owned(),
                name: name_of(path),
                text,
            }
        }
        Err(error) => Opened::Refused { error },
    }
}

fn open_all(recent: &Recent, paths: &[PathBuf]) -> Vec<Opened> {
    let mut opened: Vec<_> = paths
        .iter()
        .take(MAX_FILES)
        .map(|path| open(recent, path))
        .collect();
    if paths.len() > MAX_FILES {
        let error = DbError::other("Open at most {0} files at a time").arg(MAX_FILES);
        opened.push(Opened::Refused { error });
    }
    opened
}

/// Only a path already in the list is read. One that is gone leaves it.
fn open_again(recent: &Recent, path: &Path) -> Result<Opened> {
    if !recent.paths()?.iter().any(|p| p == path) {
        return Err(DbError::other("Choose the file again"));
    }
    if matches!(path.try_exists(), Ok(false)) {
        recent.forget(path);
    }
    Ok(open(recent, path))
}

/// The files named on a command line, which is how Windows and Linux open them.
/// The first argument is the program; options are skipped.
pub fn from_args(args: impl IntoIterator<Item = OsString>, cwd: &Path) -> Vec<PathBuf> {
    args.into_iter()
        .skip(1)
        .filter(|arg| !arg.to_string_lossy().starts_with('-'))
        .filter_map(|arg| match arg.to_str() {
            Some(url) if url.starts_with("file://") => Url::parse(url).ok()?.to_file_path().ok(),
            _ => Some(cwd.join(arg)),
        })
        .collect()
}

/// Keeps the files the system asked for until the interface takes them, which on
/// a cold start is after it loads.
pub fn opened_by_system(app: &AppHandle, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    lock(&app.state::<Waiting>().system).extend(paths);
    // The interface asks once when it starts, so nothing is lost if it is not listening yet.
    let _ = app.emit(SYSTEM, ());
}

/// Follows files dragged over the window. The paths stay here.
pub fn drag(window: &Window, event: &DragDropEvent) {
    let names = |paths: &[PathBuf]| -> Vec<String> {
        paths
            .iter()
            .filter(|p| is_sql(p))
            .map(|p| name_of(p))
            .collect()
    };
    // Emitting fails only if the window is gone.
    let _ = match event {
        DragDropEvent::Enter { paths, .. } => window.emit(DRAGGED, names(paths)),
        DragDropEvent::Leave => window.emit(DRAGGED, Vec::<String>::new()),
        DragDropEvent::Drop { paths, .. } => {
            *lock(&window.state::<Waiting>().dropped) = paths.clone();
            window
                .emit(DRAGGED, Vec::<String>::new())
                .and_then(|()| window.emit(DROPPED, ()))
        }
        _ => Ok(()),
    };
}

#[tauri::command]
pub async fn take_system_files(
    waiting: State<'_, Waiting>,
    recent: State<'_, Recent>,
) -> Result<Vec<Opened>> {
    let paths = std::mem::take(&mut *lock(&waiting.system));
    Ok(open_all(&recent, &paths))
}

#[tauri::command]
pub async fn take_dropped_files(
    waiting: State<'_, Waiting>,
    recent: State<'_, Recent>,
) -> Result<Vec<Opened>> {
    let paths = std::mem::take(&mut *lock(&waiting.dropped));
    Ok(open_all(&recent, &paths))
}

/// Asks for `.sql` files; none if the dialog was dismissed.
#[tauri::command]
pub async fn choose_sql_files(app: AppHandle, recent: State<'_, Recent>) -> Result<Vec<Opened>> {
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .add_filter("SQL", &["sql"])
        .pick_files(move |paths| {
            let _ = chosen.send(paths);
        });
    let paths = choice
        .await
        .map_err(DbError::other)?
        .unwrap_or_default()
        .into_iter()
        .map(|path| path.into_path().map_err(DbError::other))
        .collect::<Result<Vec<_>>>()?;
    Ok(open_all(&recent, &paths))
}

#[tauri::command]
pub fn recent_files(recent: State<'_, Recent>) -> Result<Vec<RecentFile>> {
    let files = recent.paths()?.into_iter().map(|path| RecentFile {
        name: name_of(&path),
        path,
    });
    Ok(files.collect())
}

#[tauri::command]
pub async fn open_recent_file(path: PathBuf, recent: State<'_, Recent>) -> Result<Opened> {
    open_again(&recent, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("sf-{}", uuid::Uuid::new_v4().simple()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn refused(path: &Path) -> String {
        read(path).unwrap_err().message
    }

    #[test]
    fn reads_a_sql_file_whatever_the_case_of_its_extension() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.SQL", b"SELECT 1;\n");

        // Act
        let text = read(&path);

        // Assert
        assert_eq!(text.unwrap(), "SELECT 1;\n");
    }

    #[test]
    fn drops_the_byte_order_mark() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.sql", "\u{feff}SELECT 1".as_bytes());

        // Act
        let text = read(&path);

        // Assert
        assert_eq!(text.unwrap(), "SELECT 1");
    }

    #[test]
    fn refuses_a_file_of_another_type() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.txt", b"SELECT 1");

        // Act
        let message = refused(&path);

        // Assert
        assert_eq!(message, "{0} is not a .sql file");
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_link_named_sql_to_a_file_of_another_type() {
        // Arrange
        let folder = Folder::new();
        let target = folder.file("id_ed25519", b"key");
        let link = folder.0.join("a.sql");
        std::os::unix::fs::symlink(target, &link).unwrap();

        // Act
        let message = refused(&link);

        // Assert
        assert_eq!(message, "{0} is not a .sql file");
    }

    #[test]
    fn refuses_a_folder() {
        // Arrange
        let folder = Folder::new();
        let path = folder.0.join("a.sql");
        fs::create_dir(&path).unwrap();

        // Act
        let message = refused(&path);

        // Assert
        assert_eq!(message, "Could not read {0}");
    }

    #[test]
    fn refuses_a_file_over_the_limit() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.sql", &vec![b' '; MAX_BYTES as usize + 1]);

        // Act
        let message = refused(&path);

        // Assert
        assert!(message.starts_with("{0} is larger than 5 MB"));
    }

    #[test]
    fn refuses_bytes_that_are_not_utf_8() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.sql", &[0xff, 0xfe, b'S']);

        // Act
        let message = refused(&path);

        // Assert
        assert_eq!(message, "{0} is not UTF-8 text");
    }

    #[test]
    fn refuses_a_binary_file() {
        // Arrange
        let folder = Folder::new();
        let path = folder.file("a.sql", b"PGDMP\0\x01");

        // Act
        let message = refused(&path);

        // Assert
        assert_eq!(message, "{0} is not UTF-8 text");
    }

    #[test]
    fn opens_no_more_files_at_once_than_the_limit() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let paths = vec![folder.file("a.sql", b"SELECT 1"); MAX_FILES + 5];

        // Act
        let opened = open_all(&recent, &paths);

        // Assert
        assert_eq!(opened.len(), MAX_FILES + 1);
        assert!(matches!(opened.last(), Some(Opened::Refused { .. })));
    }

    #[test]
    fn keeps_the_last_opened_files_newest_first() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let paths: Vec<_> = (0..=RECENT)
            .map(|i| folder.file(&format!("{i}.sql"), b"SELECT 1"))
            .collect();

        // Act
        open_all(&recent, &paths);

        // Assert
        let expected: Vec<_> = paths.into_iter().rev().take(RECENT).collect();
        assert_eq!(recent.paths().unwrap(), expected);
    }

    #[test]
    fn keeps_the_path_of_a_recent_file_and_not_its_contents() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let path = folder.file("a.sql", b"SELECT secret");

        // Act
        open(&recent, &path);

        // Assert
        let kept = fs::read_to_string(folder.0.join("recent_files.json")).unwrap();
        assert!(!kept.contains("secret"));
    }

    #[test]
    fn does_not_keep_a_refused_file() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let path = folder.file("a.txt", b"SELECT 1");

        // Act
        open(&recent, &path);

        // Assert
        assert!(recent.paths().unwrap().is_empty());
    }

    #[test]
    fn reads_no_path_that_is_not_in_the_recent_list() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let path = folder.file("a.sql", b"SELECT 1");

        // Act
        let opened = open_again(&recent, &path);

        // Assert
        assert_eq!(opened.unwrap_err().message, "Choose the file again");
    }

    #[test]
    fn forgets_a_recent_file_that_was_deleted() {
        // Arrange
        let folder = Folder::new();
        let recent = Recent::new(folder.0.clone());
        let path = folder.file("a.sql", b"SELECT 1");
        recent.add(&path);
        fs::remove_file(&path).unwrap();

        // Act
        let opened = open_again(&recent, &path);

        // Assert
        assert!(matches!(opened, Ok(Opened::Refused { .. })));
        assert!(recent.paths().unwrap().is_empty());
    }

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn takes_relative_arguments_from_the_folder_of_the_launch() {
        // Arrange
        let cwd = Path::new("work");

        // Act
        let paths = from_args(args(&["teiu-studio", "a.sql"]), cwd);

        // Assert
        assert_eq!(paths, [cwd.join("a.sql")]);
    }

    #[test]
    fn skips_the_program_and_the_options() {
        // Act
        let paths = from_args(args(&["teiu-studio", "--flag"]), Path::new("work"));

        // Assert
        assert!(paths.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn reads_a_file_url_as_its_path() {
        // Act
        let paths = from_args(
            args(&["teiu-studio", "file:///tmp/a%20b.sql"]),
            Path::new("work"),
        );

        // Assert
        assert_eq!(paths, [PathBuf::from("/tmp/a b.sql")]);
    }
}
