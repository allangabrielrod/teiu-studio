//! The client tools the app can download when the computer has none that work.
//!
//! What may be downloaded is fixed here: a version, an HTTPS address on one of
//! two origins, a size and a SHA-256. The archive is hashed while it is saved,
//! and nothing of it is unpacked, let alone run, unless the hash matches. Only
//! the tools, their libraries and their licences are unpacked, into the app's
//! own folder. Nothing is downloaded until the user asks.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use flate2::read::GzDecoder;
use lzma_rust2::XzReader;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::drivers::{DbError, Engine, ErrorKind, Result};

mod packages;

/// Written in an installed folder once all of it is in place.
const MARKER: &str = ".teiu-download";
/// The only hosts an archive is read from, the two origins and where GitHub
/// sends the download of a release.
const HOSTS: [&str; 4] = [
    "github.com",
    "release-assets.githubusercontent.com",
    "objects.githubusercontent.com",
    "cdn.mysql.com",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Postgres,
    Mysql,
}

impl Kind {
    fn of(engine: Engine) -> Option<Self> {
        match engine {
            Engine::Postgres => Some(Kind::Postgres),
            Engine::Mysql => Some(Kind::Mysql),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Kind::Postgres => "postgres",
            Kind::Mysql => "mysql",
        }
    }

    fn tools(self) -> [&'static str; 2] {
        match self {
            Kind::Postgres => ["pg_dump", "pg_restore"],
            Kind::Mysql => ["mysqldump", "mysql"],
        }
    }
}

/// One archive that may be downloaded.
#[derive(Debug, Clone, Copy)]
pub struct Package {
    kind: Kind,
    /// The Rust target it runs on.
    platform: &'static str,
    major: u32,
    version: &'static str,
    /// What MySQL calls the platform and format; empty for PostgreSQL.
    archive: &'static str,
    /// Bytes of the download.
    size: u64,
    sha256: &'static str,
}

impl Package {
    fn id(&self) -> String {
        format!("{}-{}", self.kind.name(), self.version)
    }

    fn url(&self) -> String {
        let Package {
            platform,
            version,
            archive,
            ..
        } = self;
        match self.kind {
            Kind::Postgres => format!(
                "https://github.com/theseus-rs/postgresql-binaries/releases/download/{version}/postgresql-{version}-{platform}.tar.gz"
            ),
            Kind::Mysql => {
                let series: Vec<&str> = version.split('.').take(2).collect();
                format!(
                    "https://cdn.mysql.com/Downloads/MySQL-{}/mysql-{version}-{archive}",
                    series.join(".")
                )
            }
        }
    }

    /// Where it comes from, as shown before it is downloaded.
    fn origin(&self) -> &'static str {
        match self.kind {
            Kind::Postgres => "github.com/theseus-rs/postgresql-binaries",
            Kind::Mysql => "cdn.mysql.com (Oracle)",
        }
    }

    fn offer(&self) -> Offer {
        Offer {
            id: self.id(),
            version: self.version,
            tools: self.kind.tools(),
            size: self.size,
            origin: self.origin(),
        }
    }
}

/// The Rust target this app was built for, if archives are pinned for any like it.
fn platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-gnu",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("windows", "aarch64") => "aarch64-pc-windows-msvc",
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        _ => return None,
    })
}

/// The oldest pinned version that is not older than the server.
fn closest(kind: Kind, platform: &str, server: u32) -> Option<&'static Package> {
    packages::PACKAGES
        .iter()
        .filter(|p| p.kind == kind && p.platform == platform && p.major >= server)
        .min_by_key(|p| p.major)
}

/// What can be downloaded for a server, as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Offer {
    pub id: String,
    pub version: &'static str,
    pub tools: [&'static str; 2],
    pub size: u64,
    pub origin: &'static str,
}

pub fn offer(engine: Engine, server: u32) -> Option<Offer> {
    closest(Kind::of(engine)?, platform()?, server).map(Package::offer)
}

/// A download that is on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub id: String,
    /// Bytes on disk.
    pub size: u64,
}

/// Whether the tool at `path` was downloaded by the app.
pub(super) fn is_downloaded(path: &Path) -> bool {
    path.parent()
        .and_then(Path::parent)
        .is_some_and(|folder| folder.join(MARKER).is_file())
}

/// The folder of the app that holds the downloads.
pub struct Downloads {
    root: PathBuf,
}

impl Downloads {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Removes what a download that was cut short left.
    pub fn sweep(&self) {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return;
        };
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with('.') {
                let _ = fs::remove_dir_all(entry.path());
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    pub fn list(&self) -> Vec<Installed> {
        let Ok(entries) = fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut found: Vec<Installed> = entries
            .flatten()
            .filter(|e| e.path().join(MARKER).is_file())
            .map(|e| Installed {
                id: e.file_name().to_string_lossy().into_owned(),
                size: folder_size(&e.path()),
            })
            .collect();
        found.sort_by(|a, b| a.id.cmp(&b.id));
        found
    }

    /// The folders of the downloaded tools of `engine`.
    pub fn bins(&self, engine: Engine) -> Vec<PathBuf> {
        let Some(kind) = Kind::of(engine) else {
            return Vec::new();
        };
        let prefix = format!("{}-", kind.name());
        self.list()
            .into_iter()
            .filter(|d| d.id.starts_with(&prefix))
            .map(|d| self.root.join(d.id).join("bin"))
            .collect()
    }

    pub fn remove(&self, id: &str) -> Result<()> {
        // Only a folder that is listed, so no other path can be named.
        if !self.list().iter().any(|d| d.id == id) {
            return Err(DbError::other("These tools are not downloaded"));
        }
        fs::remove_dir_all(self.root.join(id)).map_err(disk)
    }

    /// Downloads the package offered as `id` for this computer, checks it and
    /// unpacks it. `progress` is told the bytes received.
    pub async fn install(
        &self,
        id: &str,
        progress: impl Fn(u64) + Send,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let package = packages::PACKAGES
            .iter()
            .find(|p| Some(p.platform) == platform() && p.id() == id)
            .ok_or_else(|| DbError::other("These tools are not available for this computer"))?;
        let client = client()?;
        self.install_from(&client, &package.url(), package, progress, cancel)
            .await
    }

    async fn install_from(
        &self,
        client: &reqwest::Client,
        url: &str,
        package: &Package,
        progress: impl Fn(u64) + Send,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        create_private(&self.root)?;
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let archive = Removed(self.root.join(format!(".download-{unique}")));
        let staging = Removed(self.root.join(format!(".unpack-{unique}")));
        let mut stopped = cancel.clone();
        let fetched = fetch(client, url, &archive.0, package, progress);
        tokio::select! {
            done = fetched => done?,
            Ok(_) = stopped.wait_for(|stop| *stop) => return Err(cancelled()),
        }
        let format = Format::of(url);
        let (from, into, kind) = (archive.0.clone(), staging.0.clone(), package.kind);
        let stop = cancel.clone();
        tokio::task::spawn_blocking(move || {
            create_private(&into)?;
            unpack(&from, format, &into, kind, &|| *stop.borrow())
        })
        .await
        .map_err(DbError::other)??;
        File::create(staging.0.join(MARKER)).map_err(disk)?;
        let installed = self.root.join(package.id());
        if installed.exists() {
            fs::remove_dir_all(&installed).map_err(disk)?;
        }
        fs::rename(&staging.0, installed).map_err(disk)
    }
}

/// A file or folder of a download in progress, removed however it ends.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn folder_size(folder: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(found) if found.is_dir() => folder_size(&entry.path()),
            // Links are not followed.
            Ok(found) => found.len(),
            Err(_) => 0,
        })
        .sum()
}

fn create_private(folder: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(folder).map_err(disk)
}

fn disk(error: io::Error) -> DbError {
    DbError::other("Could not save the tools: {0}").arg(error)
}

fn failed(error: impl std::fmt::Display) -> DbError {
    DbError::other("The download failed: {0}").arg(error)
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Download cancelled")
}

fn unsafe_archive() -> DbError {
    DbError::other("The archive is not safe to unpack")
}

fn allowed(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(|host| HOSTS.contains(&host))
}

/// A client that only speaks HTTPS and follows redirects only to [`HOSTS`].
fn client() -> Result<reqwest::Client> {
    let redirects = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() < 5 && allowed(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("redirected away from the origin")
        }
    });
    reqwest::Client::builder()
        .https_only(true)
        .redirect(redirects)
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .user_agent("TeiuStudio")
        .build()
        .map_err(failed)
}

/// Saves `url` to `into`, which must end up with the pinned size and SHA-256.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    into: &Path,
    package: &Package,
    progress: impl Fn(u64),
) -> Result<()> {
    let mut response = client
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(into)
        .map_err(disk)?;
    let mismatch =
        || DbError::other("The downloaded file does not match its checksum, so it was not opened");
    let mut hash = Sha256::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        received += chunk.len() as u64;
        // A server that sends more than was pinned must not fill the disk.
        if received > package.size {
            return Err(mismatch());
        }
        hash.update(&chunk);
        file.write_all(&chunk).map_err(disk)?;
        progress(received);
    }
    let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if received != package.size || found != package.sha256 {
        return Err(mismatch());
    }
    file.sync_all().map_err(disk)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    TarGz,
    TarXz,
    Zip,
}

impl Format {
    fn of(url: &str) -> Self {
        if url.ends_with(".zip") {
            Format::Zip
        } else if url.ends_with(".tar.xz") {
            Format::TarXz
        } else {
            Format::TarGz
        }
    }
}

fn is_library(name: &str) -> bool {
    name.ends_with(".dll")
        || name.ends_with(".dylib")
        || name.ends_with(".so")
        || name.contains(".so.")
}

/// Whether a file of the archive, without the archive's top folder, is unpacked:
/// the tools, the libraries beside them and the licences.
fn wanted(path: &[&str], kind: Kind) -> bool {
    match path {
        ["LICENSE" | "COPYRIGHT" | "README"] => true,
        ["bin", name] => {
            let tool = name.strip_suffix(".exe").unwrap_or(name);
            kind.tools().contains(&tool) || is_library(name)
        }
        ["lib", name] | ["lib", "private", name] => is_library(name),
        _ => false,
    }
}

/// The parts of an entry's path below the archive's top folder. `None` for the
/// top folder itself. Fails for a path that could lead anywhere else.
fn below_top(path: &Path) -> Result<Option<Vec<String>>> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(unsafe_archive)?;
                // On Windows these would name a drive, a stream or a folder.
                if part.contains(['\\', ':']) {
                    return Err(unsafe_archive());
                }
                parts.push(part.to_owned());
            }
            Component::CurDir => {}
            _ => return Err(unsafe_archive()),
        }
    }
    Ok((parts.len() > 1).then(|| parts.split_off(1)))
}

fn as_strs(parts: &[String]) -> Vec<&str> {
    parts.iter().map(String::as_str).collect()
}

/// Writes one file of the archive. It never writes over another, so no entry can
/// write through a link.
fn write_file(into: &Path, parts: &[String], from: &mut impl Read, mode: u32) -> Result<()> {
    let path = into.join(parts.iter().collect::<PathBuf>());
    fs::create_dir_all(path.parent().expect("below the folder")).map_err(disk)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode & 0o755 | 0o600);
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options.open(path).map_err(disk)?;
    io::copy(from, &mut file).map_err(disk)?;
    Ok(())
}

/// Refuses a link unless it leads to another of the files that are unpacked.
fn link_target(link: &[String], target: &Path, kind: Kind) -> Result<()> {
    let mut reached: Vec<&str> = as_strs(&link[..link.len() - 1]);
    let mut down = false;
    for component in target.components() {
        match component {
            // `..` after a name could leave through another link.
            Component::ParentDir if !down => {
                reached.pop().ok_or_else(unsafe_archive)?;
            }
            Component::Normal(part) => {
                down = true;
                reached.push(part.to_str().ok_or_else(unsafe_archive)?);
            }
            Component::CurDir => {}
            _ => return Err(unsafe_archive()),
        }
    }
    // Never a folder, only another file of those unpacked.
    if wanted(&reached, kind) {
        Ok(())
    } else {
        Err(unsafe_archive())
    }
}

#[cfg(unix)]
fn make_links(into: &Path, links: &[(Vec<String>, PathBuf)]) -> Result<()> {
    for (link, target) in links {
        let path = into.join(link.iter().collect::<PathBuf>());
        fs::create_dir_all(path.parent().expect("below the folder")).map_err(disk)?;
        std::os::unix::fs::symlink(target, path).map_err(disk)?;
    }
    // What the file system makes of them, not only their text.
    let root = into.canonicalize().map_err(disk)?;
    for (link, _) in links {
        let path = into.join(link.iter().collect::<PathBuf>());
        let inside = path.canonicalize().is_ok_and(|end| end.starts_with(&root));
        if !inside {
            return Err(unsafe_archive());
        }
    }
    Ok(())
}

/// The archives for Windows have no links.
#[cfg(not(unix))]
fn make_links(_: &Path, links: &[(Vec<String>, PathBuf)]) -> Result<()> {
    if links.is_empty() {
        Ok(())
    } else {
        Err(unsafe_archive())
    }
}

fn unpack(
    archive: &Path,
    format: Format,
    into: &Path,
    kind: Kind,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    let file = BufReader::new(File::open(archive).map_err(disk)?);
    match format {
        Format::TarGz => unpack_tar(GzDecoder::new(file), into, kind, stop)?,
        Format::TarXz => unpack_tar(XzReader::new(file, true), into, kind, stop)?,
        Format::Zip => unpack_zip(file, into, kind, stop)?,
    }
    let complete = kind.tools().iter().all(|tool| {
        let name: OsString = format!("{tool}{}", std::env::consts::EXE_SUFFIX).into();
        into.join("bin").join(name).is_file()
    });
    if complete {
        Ok(())
    } else {
        Err(DbError::other("The archive does not hold the tools"))
    }
}

fn unpack_tar(from: impl Read, into: &Path, kind: Kind, stop: &dyn Fn() -> bool) -> Result<()> {
    let damaged = |e| DbError::other("Could not unpack the archive: {0}").arg(e);
    let mut archive = tar::Archive::new(from);
    let mut links = Vec::new();
    let mut seen = HashSet::new();
    for entry in archive.entries().map_err(damaged)? {
        if stop() {
            return Err(cancelled());
        }
        let mut entry = entry.map_err(damaged)?;
        let path = entry.path().map_err(damaged)?.into_owned();
        let Some(parts) = below_top(&path)? else {
            continue;
        };
        let entry_type = entry.header().entry_type();
        if entry_type.is_dir() || !wanted(&as_strs(&parts), kind) {
            continue;
        }
        if !seen.insert(parts.clone()) {
            return Err(unsafe_archive());
        }
        if entry_type.is_symlink() {
            let target = entry.link_name().map_err(damaged)?;
            let target = target.ok_or_else(unsafe_archive)?.into_owned();
            link_target(&parts, &target, kind)?;
            links.push((parts, target));
        } else if entry_type.is_file() {
            let mode = entry.header().mode().map_err(damaged)?;
            write_file(into, &parts, &mut entry, mode)?;
        } else {
            return Err(unsafe_archive());
        }
    }
    // Made last, so that nothing is written through one.
    make_links(into, &links)
}

fn unpack_zip(
    from: impl Read + io::Seek,
    into: &Path,
    kind: Kind,
    stop: &dyn Fn() -> bool,
) -> Result<()> {
    let damaged =
        |e: zip::result::ZipError| DbError::other("Could not unpack the archive: {0}").arg(e);
    let mut archive = zip::ZipArchive::new(from).map_err(damaged)?;
    for index in 0..archive.len() {
        if stop() {
            return Err(cancelled());
        }
        let mut entry = archive.by_index(index).map_err(damaged)?;
        let name = entry.name().map_err(damaged)?.into_owned();
        let Some(parts) = below_top(Path::new(&name))? else {
            continue;
        };
        if entry.is_dir() || !wanted(&as_strs(&parts), kind) {
            continue;
        }
        if entry.is_symlink() {
            return Err(unsafe_archive());
        }
        write_file(into, &parts, &mut entry, 0o755)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
