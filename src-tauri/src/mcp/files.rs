//! The only files an assistant's tools read or write: those of a folder the app
//! owns, one for each assistant and connection, named by bare file names.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::config::hex;

const FOLDER: &str = "mcp_files";
/// The largest file that is imported, held whole in memory.
const MAX_IMPORT: u64 = 20 * 1024 * 1024;

fn failed(error: impl std::fmt::Display) -> String {
    format!("Could not use the file: {error}")
}

/// A folder only the user can enter.
fn private_folder(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(failed)?;
    if !fs::symlink_metadata(path).map_err(failed)?.is_dir() {
        return Err("The folder of the files is not a folder".into());
    }
    #[cfg(unix)]
    fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o700))
        .map_err(failed)?;
    Ok(())
}

/// Where the files of one assistant on one connection are.
pub fn folder(dir: &Path, assistant: &str, connection: &str) -> Result<PathBuf, String> {
    let mut path = dir.join(FOLDER);
    private_folder(&path)?;
    for part in [assistant, connection] {
        check_name(part)?;
        path.push(part);
        private_folder(&path)?;
    }
    Ok(path)
}

/// A file name that leads nowhere else: no separators, no leading dot, nothing
/// a file system reads as another place or device.
pub fn check_name(name: &str) -> Result<(), String> {
    let plain = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with(['.', ' ', '-'])
        && !name.ends_with(['.', ' '])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._- ".contains(c));
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit());
    if plain && !device {
        Ok(())
    } else {
        Err("Name a file of the folder with letters, digits, spaces, `.`, `_` and `-`".into())
    }
}

/// A file read once, so that what the user approves is what is used.
pub struct Source {
    pub name: String,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub sha256: String,
}

/// Reads a file of the folder. A link is refused, wherever it leads.
pub fn read(folder: &Path, name: &str) -> Result<Source, String> {
    check_name(name)?;
    let path = folder.join(name);
    let missing = || {
        format!(
            "There is no file {name}. Put it in the folder {}",
            folder.display()
        )
    };
    let found = fs::symlink_metadata(&path).map_err(|_| missing())?;
    if !found.is_file() {
        return Err(missing());
    }
    let mut bytes = Vec::new();
    File::open(&path)
        .map_err(failed)?
        .take(MAX_IMPORT + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_IMPORT {
        return Err("The file is larger than 20 MB".into());
    }
    Ok(Source {
        name: name.to_owned(),
        path,
        sha256: hex(&Sha256::digest(&bytes)),
        bytes,
    })
}

/// A new file of the folder: nothing is ever written over.
pub fn new_file(folder: &Path, name: &str) -> Result<PathBuf, String> {
    check_name(name)?;
    let path = folder.join(name);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(format!(
            "There is already a file {name}. Choose another name"
        ));
    }
    Ok(path)
}

/// A private copy of a backup, removed when dropped. It is what gets restored,
/// whatever happens to the original meanwhile.
pub struct Pinned {
    pub path: PathBuf,
    pub size: u64,
    pub sha256: String,
}

impl Drop for Pinned {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

struct Hashing<W> {
    out: W,
    hash: Sha256,
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let written = self.out.write(bytes)?;
        self.hash.update(&bytes[..written]);
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Copies `file` into the app's folder, keeping its extension.
pub fn pin(dir: &Path, file: &Path) -> Result<Pinned, String> {
    let folder = dir.join(FOLDER);
    private_folder(&folder)?;
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let extension = name.split_once('.').map_or("", |(_, extension)| extension);
    let path = folder.join(format!(
        ".restore-{}.{extension}",
        uuid::Uuid::new_v4().simple()
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut pinned = Pinned {
        path,
        size: 0,
        sha256: String::new(),
    };
    let mut from = File::open(file).map_err(failed)?;
    let mut to = Hashing {
        out: options.open(&pinned.path).map_err(failed)?,
        hash: Sha256::new(),
    };
    pinned.size = io::copy(&mut from, &mut to).map_err(failed)?;
    pinned.sha256 = hex(&to.hash.finalize());
    Ok(pinned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("teiu-files-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn refuses_every_name_that_could_lead_elsewhere() {
        // Arrange
        let names = [
            "",
            ".",
            "..",
            "../a.csv",
            "a/b.csv",
            "a\\b.csv",
            "/etc/passwd",
            "~/a.csv",
            ".hidden",
            "C:a.csv",
            "a.csv:stream",
            "NUL",
            "com1.csv",
            "a\0.csv",
            "a\n.csv",
        ];

        // Act
        let accepted: Vec<_> = names.iter().filter(|n| check_name(n).is_ok()).collect();

        // Assert
        assert!(accepted.is_empty(), "{accepted:?}");
    }

    #[cfg(unix)]
    #[test]
    fn does_not_read_through_a_link() {
        // Arrange
        let dir = temp();
        fs::write(dir.join("secret"), "s3cret").unwrap();
        let inside = folder(&dir, "a", "c").unwrap();
        std::os::unix::fs::symlink(dir.join("secret"), inside.join("a.csv")).unwrap();

        // Act
        let read = read(&inside, "a.csv");

        // Assert
        assert!(read.is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn writes_over_no_file() {
        // Arrange
        let dir = temp();
        fs::write(dir.join("a.csv"), "x").unwrap();

        // Act
        let path = new_file(&dir, "a.csv");

        // Assert
        assert!(path.is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keeps_what_was_pinned_when_the_original_changes() {
        // Arrange
        let dir = temp();
        let original = dir.join("shop.sql.gz");
        fs::write(&original, "first").unwrap();
        let pinned = pin(&dir, &original).unwrap();

        // Act
        fs::write(&original, "swapped").unwrap();

        // Assert
        assert_eq!(fs::read_to_string(&pinned.path).unwrap(), "first");
        fs::remove_dir_all(dir).unwrap();
    }
}
