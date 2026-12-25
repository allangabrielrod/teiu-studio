//! Backup and restore with the client tools installed by the user. What follows is
//! PostgreSQL's; MySQL's tools are in [`mysql`], and SQL Server's own statements
//! are run by [`mssql`].
//!
//! `pg_dump` writes its custom format to standard output and `pg_restore` reads it
//! from standard input, so neither needs a path, and an encrypted backup is never
//! on disk in the clear. No shell is involved.
//!
//! On a tunneled connection the tools connect to a local port that leads through
//! the session's SSH tunnel, open only while the tool runs. They still name the
//! database's own host, so the certificate is checked as for a direct connection.
//!
//! The database password goes to the tools in `PGPASSWORD`. A process's
//! environment can be read only by the same user and by root, unlike its
//! arguments, and a password file would put the password on disk. The encryption
//! password never leaves this process.

use crate::versions::Feature;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use age::secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::drivers::{DbError, Engine, Environment, ErrorKind, Profile, Result, Session, SslMode};
use crate::json_file;
use crate::ssh::Forward;

mod download;
mod mongo;
mod mssql;
mod mysql;
mod schedule;
mod sql_dump;
pub use download::{Downloads, Installed, Offer, offer};
pub use schedule::{Repeat, Schedule, ScheduleSettings, run_scheduled};
pub use sql_dump::{DataFormat, DumpJob, DumpOptions, Selected, export, preview};

/// The first line of a file encrypted with `age`.
const AGE_HEADER: &[u8] = b"age-encryption.org/";
/// The first bytes of an archive in `pg_dump`'s custom format.
const ARCHIVE_HEADER: &[u8] = b"PGDMP";
/// How much of what a tool wrote to standard error is shown.
const ERROR_LINES: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Contents {
    Full,
    Schema,
    Data,
}

/// Whether the file of a backup could be read back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Check {
    Verified,
    NotVerified,
    Failed,
}

/// One row of the list of backups.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub id: String,
    pub connection_id: String,
    pub database: String,
    pub contents: Contents,
    /// Milliseconds since the Unix epoch.
    pub created_at: u64,
    /// Empty when the backup failed and left no file.
    pub path: String,
    pub size: Option<u64>,
    pub encrypted: bool,
    pub check: Check,
    /// Made by a schedule. Retention removes these and no others.
    #[serde(default)]
    pub scheduled: bool,
}

/// The list of backups and the folder they are saved in.
pub struct Backups {
    list: PathBuf,
    folder: PathBuf,
    default_folder: PathBuf,
    schedules: PathBuf,
    lock: Mutex<()>,
}

impl Backups {
    pub fn new(config: PathBuf, default_folder: PathBuf) -> Self {
        Self {
            list: config.join("backups.json"),
            folder: config.join("backup_folder.json"),
            default_folder,
            schedules: config.join("backup_schedules.json"),
            lock: Mutex::new(()),
        }
    }

    fn locked(&self) -> MutexGuard<'_, ()> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn folder(&self) -> Result<PathBuf> {
        let chosen: Vec<PathBuf> = json_file::read(&self.folder)?;
        Ok(chosen
            .into_iter()
            .next()
            .unwrap_or_else(|| self.default_folder.clone()))
    }

    pub fn set_folder(&self, folder: &Path) -> Result<()> {
        json_file::write(&self.folder, &[folder])
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<Backup>> {
        let _guard = self.locked();
        json_file::read(&self.list)
    }

    pub fn get(&self, id: &str) -> Result<Backup> {
        self.list()?
            .into_iter()
            .find(|b| b.id == id)
            .ok_or_else(|| DbError::other("Unknown backup"))
    }

    fn add(&self, backup: &Backup) -> Result<()> {
        let _guard = self.locked();
        let mut backups: Vec<Backup> = json_file::read(&self.list)?;
        backups.insert(0, backup.clone());
        json_file::write(&self.list, &backups)
    }
}

/// Removes the files with a password that a run cut short may have left.
pub fn sweep_private_files() {
    // Far longer than any tool takes to sign in and drop its file.
    mysql::sweep(&std::env::temp_dir(), Duration::from_secs(60 * 60));
}

/// A client tool found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    pub path: PathBuf,
    pub major: u32,
}

/// Where the client tools may be. An app opened from the Finder or a desktop menu
/// gets a minimal `PATH`, so the usual install folders are searched too. `root` is
/// the root of the file system, and `TEIU_PG_BIN` replaces all of them.
pub fn search_dirs(root: &Path, path: Option<&OsStr>, chosen: Option<&OsStr>) -> Vec<PathBuf> {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        return vec![PathBuf::from(chosen)];
    }
    // Folders that hold one folder for each installed version or package, and
    // the names to look into, or any name when empty.
    const VERSIONED: [(&str, &[&str], &str); 9] = [
        ("opt/homebrew/opt", &["postgres", "libpq"], "bin"),
        ("usr/local/opt", &["postgres", "libpq"], "bin"),
        ("opt/local/lib", &["postgres", "libpq"], "bin"),
        ("Applications/Postgres.app/Contents/Versions", &[], "bin"),
        ("Library/PostgreSQL", &[], "bin"),
        ("usr/lib/postgresql", &[], "bin"),
        ("usr", &["pgsql"], "bin"),
        ("Program Files/PostgreSQL", &[], "bin"),
        ("Program Files/pgAdmin 4", &[], "runtime"),
    ];
    let mut dirs = Vec::new();
    for (parent, names, bin) in VERSIONED {
        let Ok(entries) = fs::read_dir(root.join(parent)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if names.is_empty() || names.iter().any(|n| name.starts_with(n)) {
                dirs.push(entry.path().join(bin));
            }
        }
    }
    dirs.sort();
    if let Some(path) = path {
        dirs.extend(std::env::split_paths(path));
    }
    for dir in [
        "opt/homebrew/bin",
        "usr/local/bin",
        "usr/local/pgsql/bin",
        "usr/bin",
    ] {
        dirs.push(root.join(dir));
    }
    dirs
}

/// The folders searched on this computer for the tools of `engine`.
pub fn system_dirs(engine: Engine) -> Vec<PathBuf> {
    match engine {
        Engine::Mysql => return mysql::system_dirs(),
        Engine::MongoDb => return mongo::system_dirs(),
        _ => {}
    }
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    search_dirs(
        Path::new(root),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("TEIU_PG_BIN").as_deref(),
    )
}

fn command(path: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(path);
    // No console window.
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut command, 0x0800_0000);
    command
}

/// `pg_dump (PostgreSQL) 17.2 (Homebrew)` is version 17.
fn major_version(output: &str) -> Option<u32> {
    let version = output
        .split_whitespace()
        .find(|word| word.starts_with(|c: char| c.is_ascii_digit()))?;
    version
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// The order tools are tried in: what the user installed before what the app
/// downloaded, and the oldest version first.
fn preference(tool: &Tool) -> (bool, u32) {
    (download::is_downloaded(&tool.path), tool.major)
}

/// Every `name` in `dirs`, installed ones first, each group oldest first.
pub fn find(name: &str, dirs: &[PathBuf]) -> Vec<Tool> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let mut tools: Vec<Tool> = Vec::new();
    for dir in dirs {
        let path = dir.join(&file);
        if !path.is_file() || tools.iter().any(|t| t.path == path) {
            continue;
        }
        let Ok(output) = command(&path).arg("--version").output() else {
            continue;
        };
        if let Some(major) = major_version(&String::from_utf8_lossy(&output.stdout)) {
            tools.push(Tool { path, major });
        }
    }
    tools.sort_by_key(preference);
    tools
}

/// The tools that can work with a server of version `server`, the closest first:
/// a newer client may write settings an older server does not know.
pub fn usable(name: &str, found: Vec<Tool>, server: u32) -> Result<Vec<Tool>> {
    let newest = found.last().cloned();
    let usable: Vec<Tool> = found.into_iter().filter(|t| t.major >= server).collect();
    if !usable.is_empty() {
        return Ok(usable);
    }
    let (message, detail) = match newest {
        None => (
            "{0} was not found on this computer",
            format!("PostgreSQL {server}"),
        ),
        Some(tool) => (
            "{0} is older than the server",
            format!(
                "PostgreSQL {server}, {name} {} ({})",
                tool.major,
                tool.path.display()
            ),
        ),
    };
    let mut error = DbError::other(message).arg(name);
    error.detail = Some(detail);
    error.hint = Some(
        "Install the PostgreSQL client tools of the server's version or newer, then try again."
            .to_owned(),
    );
    Err(error)
}

/// The tool to run for a server of version `server`.
pub fn tool(name: &str, dirs: &[PathBuf], server: u32) -> Result<Tool> {
    Ok(usable(name, find(name, dirs), server)?.swap_remove(0))
}

/// Fails when this computer cannot back up a server of version `server`.
pub fn check_tools(engine: Engine, server: u32, dirs: &[PathBuf]) -> Result<()> {
    match engine {
        Engine::Mysql => return mysql::check_tools(server, dirs),
        Engine::MongoDb => return mongo::check_tools(dirs),
        _ => {}
    }
    tool("pg_dump", dirs, server)?;
    tool("pg_restore", dirs, server)?;
    Ok(())
}

/// A connection string that only names the database, whatever its name holds.
fn dbname(database: &str) -> String {
    let escaped = database.replace('\\', "\\\\").replace('\'', "\\'");
    format!("--dbname=dbname='{escaped}'")
}

/// `tool` set to connect as `profile` does, without the password in its
/// arguments. `via` is the local end of the tunnel of a tunneled profile.
fn connecting(
    tool: &Tool,
    profile: &Profile,
    password: &str,
    database: &str,
    via: Option<SocketAddr>,
) -> Result<Command> {
    // Every field is named, so that a new way of reaching a server does not
    // compile until it is handled here.
    let Profile {
        id: _,
        name: _,
        engine,
        host,
        port,
        database: _,
        user,
        ssl,
        environment: _,
        read_only: _,
        ssh,
        mongo: _,
        oracle: _,
        redis: _,
    } = profile;
    // PostgreSQL's tools must not send the password to another kind of server.
    if *engine != Engine::Postgres {
        return Err(DbError::other("Backups work with PostgreSQL only"));
    }
    // Connecting directly to a tunneled profile would send the password past the
    // tunnel, possibly to another server.
    if ssh.is_some() != via.is_some() {
        return Err(DbError::new(ErrorKind::Ssh, "The SSH tunnel is not open"));
    }
    let mut command = command(&tool.path);
    // Inherited libpq settings could send the tool to another server.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("PG") {
            command.env_remove(name);
        }
    }
    let mode = match ssl {
        SslMode::Off => "disable",
        SslMode::Prefer => "prefer",
        SslMode::Require => "require",
        SslMode::VerifyFull => "verify-full",
    };
    command
        .env("PGSSLMODE", mode)
        .env("PGAPPNAME", "Teiu Studio")
        .env("PGCONNECT_TIMEOUT", "10");
    // The system's trust store, as the app's own sessions use. libpq 16 and newer.
    if *ssl == SslMode::VerifyFull && tool.major >= 16 {
        command.env("PGSSLROOTCERT", "system");
    }
    if !password.is_empty() {
        command.env("PGPASSWORD", password);
    }
    // libpq connects to `hostaddr` but still checks the certificate against
    // `host`.
    let port = match via {
        Some(local) => {
            command.env("PGHOSTADDR", local.ip().to_string());
            local.port()
        }
        None => *port,
    };
    command
        .arg("--no-password")
        .arg(format!("--host={host}"))
        .arg(format!("--port={port}"))
        .arg(format!("--username={user}"))
        .arg(dbname(database));
    Ok(command)
}

fn cancelled(message: &str) -> DbError {
    DbError::new(ErrorKind::Cancelled, message)
}

fn io_error(error: io::Error) -> DbError {
    DbError::other("Could not read or write the backup file: {0}").arg(error)
}

/// A running tool that can be stopped from another task.
#[derive(Clone)]
struct Running(Arc<Mutex<Child>>);

impl Running {
    fn child(&self) -> MutexGuard<'_, Child> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kill(&self) {
        // Fails only if it has already exited.
        let _ = self.child().kill();
    }

    fn wait(&self) -> io::Result<ExitStatus> {
        loop {
            if let Some(status) = self.child().try_wait()? {
                return Ok(status);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// What moves a tool's data. It must stop the tool before closing its input if
/// the input turns out to be bad.
type Pump = Box<dyn FnOnce(&Running) -> Result<()> + Send>;

/// Runs `command`, handing its pipes to `pump`, until it ends or `cancel` becomes
/// true. Returns whether the tool succeeded and the end of what it wrote to
/// standard error, with the password removed.
async fn run(
    mut command: Command,
    password: &str,
    mut cancel: watch::Receiver<bool>,
    on_cancel: &str,
    pump: impl FnOnce(&mut Child) -> Pump,
) -> Result<(bool, String)> {
    if *cancel.borrow() {
        return Err(cancelled(on_cancel));
    }
    let mut child = command
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| DbError::other("Could not start the tool: {0}").arg(e))?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let work = pump(&mut child);
    let running = Running(Arc::new(Mutex::new(child)));
    let errors = thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let process = running.clone();
    let mut task = tokio::task::spawn_blocking(move || {
        let output = work(&process);
        if output.is_err() {
            process.kill();
        }
        let status = process.wait().map_err(io_error);
        (output, status)
    });
    let stopped = async {
        // Nobody left to ask is not a request to stop.
        if cancel.wait_for(|stop| *stop).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    let (output, status) = tokio::select! {
        biased;
        done = &mut task => done.map_err(DbError::other)?,
        () = stopped => {
            running.kill();
            let done = task.await.map_err(DbError::other)?;
            // It may have finished before it could be stopped.
            if !matches!(&done.1, Ok(status) if status.success()) {
                return Err(cancelled(on_cancel));
            }
            done
        }
    };
    let status = status?;
    output?;
    let mut errors = errors.join().unwrap_or_default();
    if !password.is_empty() {
        errors = errors.replace(password, "***");
    }
    let mut lines: Vec<&str> = errors.lines().rev().take(ERROR_LINES).collect();
    lines.reverse();
    Ok((status.success(), lines.join("\n")))
}

fn failure(message: &str, errors: String) -> DbError {
    let mut error = DbError::other(message);
    error.detail = (!errors.is_empty()).then_some(errors);
    error
}

/// Why a tool that connects to the server failed. The tunnel is named when it is
/// what failed, since the tool only sees its connection close.
fn tool_failure(forward: Option<&Forward>, message: &str, errors: String) -> DbError {
    forward
        .and_then(Forward::failure)
        .unwrap_or_else(|| failure(message, errors))
}

enum Output {
    Plain(io::BufWriter<File>),
    Encrypted(Box<age::stream::StreamWriter<io::BufWriter<File>>>),
}

impl Output {
    fn create(path: &Path, password: Option<&str>) -> Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = io::BufWriter::new(options.open(path).map_err(io_error)?);
        Ok(match password {
            None => Output::Plain(file),
            Some(password) => Output::Encrypted(Box::new(
                age::Encryptor::with_user_passphrase(SecretString::from(password.to_owned()))
                    .wrap_output(file)
                    .map_err(io_error)?,
            )),
        })
    }

    fn fill(mut self, from: &mut impl Read) -> Result<()> {
        match &mut self {
            Output::Plain(file) => io::copy(from, file),
            Output::Encrypted(stream) => io::copy(from, stream),
        }
        .map_err(io_error)?;
        let mut file = match self {
            Output::Plain(file) => file,
            Output::Encrypted(stream) => stream.finish().map_err(io_error)?,
        };
        file.flush().map_err(io_error)?;
        file.get_ref().sync_all().map_err(io_error)
    }
}

pub fn is_encrypted(path: &Path) -> Result<bool> {
    let mut start = Vec::new();
    File::open(path)
        .and_then(|file| file.take(AGE_HEADER.len() as u64).read_to_end(&mut start))
        .map_err(|e| DbError::other("Could not open the backup file: {0}").arg(e))?;
    Ok(start == AGE_HEADER)
}

/// The archive inside a backup file, decrypted if it is encrypted. Fails for a
/// wrong password before anything else is done.
fn archive(path: &Path, password: Option<&str>) -> Result<Box<dyn Read + Send>> {
    let encrypted = is_encrypted(path)?;
    let file = BufReader::new(File::open(path).map_err(io_error)?);
    if !encrypted {
        return Ok(Box::new(file));
    }
    let password = password
        .filter(|p| !p.is_empty())
        .ok_or_else(|| DbError::other("This backup needs its password"))?;
    let wrong = || DbError::other("Wrong password, or the backup file is damaged");
    let identity = age::scrypt::Identity::new(SecretString::from(password.to_owned()));
    let stream = age::Decryptor::new_buffered(file)
        .map_err(|_| wrong())?
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| wrong())?;
    Ok(Box::new(stream))
}

/// Writes all of `from` to a tool. A tool that stops reading early is judged by
/// how it exits. The input is closed on return.
fn copy_until_closed(mut from: impl Read, mut input: ChildStdin, running: &Running) -> Result<()> {
    let mut block = vec![0; 64 * 1024];
    loop {
        let read = match from.read(&mut block) {
            Ok(0) => return Ok(()),
            Ok(read) => read,
            Err(e) => {
                // Before the input closes, so a part is never committed.
                running.kill();
                return Err(io_error(e));
            }
        };
        if input.write_all(&block[..read]).is_err() {
            return Ok(());
        }
    }
}

/// Feeds a backup file to a tool.
fn feed(from: Box<dyn Read + Send>) -> impl FnOnce(&mut Child) -> Pump {
    move |child| {
        let input = child.stdin.take().expect("stdin is piped");
        Box::new(move |running| copy_until_closed(from, input, running))
    }
}

/// Reads the whole archive back through `pg_restore`, without a database.
async fn verify(
    restore: &Tool,
    path: &Path,
    password: Option<&str>,
    cancel: watch::Receiver<bool>,
) -> Result<Check> {
    let mut read = command(&restore.path);
    read.arg("--file=-")
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    let from = archive(path, password)?;
    let (read_back, _) = run(read, "", cancel, "Backup cancelled", feed(from)).await?;
    Ok(if read_back {
        Check::Verified
    } else {
        Check::Failed
    })
}

/// What to back up.
pub struct Job<'a> {
    pub profile: &'a Profile,
    pub password: &'a str,
    pub database: &'a str,
    pub contents: Contents,
    pub compress: bool,
    /// Encrypts the file when set.
    pub encryption: Option<&'a str>,
    pub scheduled: bool,
}

/// Milliseconds since the Unix epoch.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// The row of a backup that has no file yet: it stays so if the backup fails.
fn entry(
    connection_id: &str,
    database: &str,
    contents: Contents,
    encrypted: bool,
    scheduled: bool,
) -> Backup {
    Backup {
        id: uuid::Uuid::new_v4().simple().to_string(),
        connection_id: connection_id.to_owned(),
        database: database.to_owned(),
        contents,
        created_at: now(),
        path: String::new(),
        size: None,
        encrypted,
        check: Check::Failed,
        scheduled,
    }
}

/// What a backup needs before it can start.
async fn prepare(
    backups: &Backups,
    session: &dyn Session,
    dirs: &[PathBuf],
) -> Result<(Tool, PathBuf)> {
    session.require(Feature::Backup).await?;
    let server = session.server_version().await?;
    let dump = match session.engine() {
        Engine::Mysql => mysql::tool("mysqldump", dirs, server)?,
        Engine::MongoDb => mongo::tool("mongodump", dirs)?,
        _ => tool("pg_dump", dirs, server)?,
    };
    let folder = backups.folder()?;
    fs::create_dir_all(&folder).map_err(io_error)?;
    Ok((dump, folder))
}

/// `name` as part of a file name.
fn file_stem(name: &str) -> String {
    name.replace(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c), "_")
}

/// `20261223-140501` in UTC.
fn stamp(milliseconds: u64) -> String {
    let seconds = milliseconds / 1000;
    // Howard Hinnant's `civil_from_days`, for days after 1970.
    let days = seconds / 86_400 + 719_468;
    let (era, day_of_era) = (days / 146_097, days % 146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year}{month:02}{day:02}-{:02}{:02}{:02}",
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// The file being written. It takes its name only when complete.
struct PartFile(PathBuf);

impl Drop for PartFile {
    fn drop(&mut self) {
        // Gone already when the backup succeeded.
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes the backup, checks that it can be read, and adds it to the list. A
/// failed backup is listed as such; a cancelled one leaves nothing.
pub async fn back_up(
    backups: &Backups,
    session: &dyn Session,
    job: Job<'_>,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<Backup> {
    // SQL Server writes its own backups: no tool and no folder of this computer.
    if job.profile.engine == Engine::SqlServer {
        return mssql::back_up(backups, session, job, cancel).await;
    }
    let mut backup = entry(
        &job.profile.id,
        job.database,
        job.contents,
        job.encryption.is_some(),
        job.scheduled,
    );
    let (dump, folder) = match prepare(backups, session, dirs).await {
        Ok(prepared) => prepared,
        Err(error) => {
            // Nobody may be watching a scheduled backup, so its failure is listed.
            if job.scheduled {
                backups.add(&backup)?;
            }
            return Err(error);
        }
    };
    let engine = job.profile.engine;
    let suffix = match (engine, job.encryption.is_some()) {
        (Engine::Mysql, encrypted) => mysql::suffix(job.compress, encrypted),
        (Engine::MongoDb, encrypted) => mongo::suffix(job.compress, encrypted),
        (_, true) => "dump.age".to_owned(),
        (_, false) => "dump".to_owned(),
    };
    let path = folder.join(format!(
        "{}-{}-{}.{suffix}",
        file_stem(job.database),
        stamp(backup.created_at),
        &backup.id[..6]
    ));

    let written = match engine {
        Engine::Mysql => mysql::write(&job, session, &dump, &path, cancel.clone()).await,
        Engine::MongoDb => mongo::write(&job, session, &dump, &path, cancel.clone()).await,
        _ => write(&job, session, &dump, &path, cancel.clone()).await,
    };
    if let Err(error) = written {
        if error.kind != ErrorKind::Cancelled {
            backups.add(&backup)?;
        }
        return Err(error);
    }
    backup.path = path.display().to_string();
    backup.size = fs::metadata(&path).ok().map(|m| m.len());
    // The file is complete, so whatever happens to the check, it is kept.
    backup.check = match engine {
        Engine::Mysql => mysql::verify(&path, job.encryption, cancel)
            .await
            .unwrap_or(Check::NotVerified),
        Engine::MongoDb => mongo::verify(&path, job.encryption, cancel)
            .await
            .unwrap_or(Check::NotVerified),
        _ => match tool("pg_restore", dirs, dump.major) {
            Ok(restore) => verify(&restore, &path, job.encryption, cancel)
                .await
                .unwrap_or(Check::NotVerified),
            Err(_) => Check::NotVerified,
        },
    };
    backups.add(&backup)?;
    Ok(backup)
}

async fn write(
    job: &Job<'_>,
    session: &dyn Session,
    dump: &Tool,
    path: &Path,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let mut command = connecting(dump, job.profile, job.password, job.database, via)?;
    command
        .arg("--format=custom")
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    match job.contents {
        Contents::Full => {}
        Contents::Schema => {
            command.arg("--schema-only");
        }
        Contents::Data => {
            command.arg("--data-only");
        }
    }
    if !job.compress {
        command.arg("--compress=0");
    }
    let part = PartFile(path.with_extension("part"));
    let output = Output::create(&part.0, job.encryption)?;
    let (dumped, errors) = run(command, job.password, cancel, "Backup cancelled", |child| {
        let mut from = child.stdout.take().expect("stdout is piped");
        Box::new(move |_| output.fill(&mut from))
    })
    .await?;
    if !dumped {
        return Err(tool_failure(
            forward.as_ref(),
            "pg_dump could not back up the database",
            errors,
        ));
    }
    fs::rename(&part.0, path).map_err(io_error)
}

/// Where a backup is restored.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Target {
    /// A database that does not exist yet.
    New { database: String },
    /// Over what an existing database holds. `confirmation` is the connection name
    /// the user typed, which production needs.
    Replace {
        database: String,
        confirmation: Option<String>,
    },
}

/// Refuses a restore that the session cannot write, or a replacement that was not
/// confirmed.
pub fn check_restore(profile: &Profile, writable: bool, target: &Target) -> Result<()> {
    if profile.read_only || !writable {
        return Err(DbError::new(
            ErrorKind::ReadOnly,
            "This connection is read-only",
        ));
    }
    if let Target::Replace { confirmation, .. } = target {
        let confirmed = match confirmation {
            None => false,
            Some(typed) if profile.environment == Environment::Production => *typed == profile.name,
            Some(_) => true,
        };
        if !confirmed {
            return Err(DbError::other("Confirm before replacing a database"));
        }
    }
    Ok(())
}

pub struct Restore<'a> {
    pub profile: &'a Profile,
    pub password: &'a str,
    pub file: &'a Path,
    /// The password of an encrypted file.
    pub encryption: Option<&'a str>,
    pub target: &'a Target,
}

/// Restores in one transaction. A new database is dropped again if it fails, and a
/// replaced one is left as it was.
pub async fn restore(
    session: &dyn Session,
    job: Restore<'_>,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    session.require(Feature::Backup).await?;
    match session.engine() {
        Engine::SqlServer => return mssql::restore(session, job, cancel).await,
        Engine::Mysql => return mysql::restore(session, job, dirs, cancel).await,
        Engine::MongoDb => return mongo::restore(session, job, dirs, cancel).await,
        _ => {}
    }
    check_restore(job.profile, session.writable(), job.target)?;
    let mut start = [0; ARCHIVE_HEADER.len()];
    if archive(job.file, job.encryption)?
        .read_exact(&mut start)
        .is_err()
        || start != *ARCHIVE_HEADER
    {
        return Err(DbError::other(
            "This file is not a backup that pg_restore can read",
        ));
    }
    let server = session.server_version().await?;

    // A newer pg_dump may have written a format that the closest tool cannot read.
    let mut chosen = None;
    let mut unreadable = String::new();
    for candidate in usable("pg_restore", find("pg_restore", dirs), server)? {
        let mut list = command(&candidate.path);
        list.arg("--list")
            .stdin(Stdio::piped())
            .stdout(Stdio::null());
        let from = archive(job.file, job.encryption)?;
        let (read, errors) = run(list, "", cancel.clone(), "Restore cancelled", feed(from)).await?;
        if read {
            chosen = Some(candidate);
            break;
        }
        unreadable = errors;
    }
    let Some(tool) = chosen else {
        return Err(failure("pg_restore could not read the backup", unreadable));
    };

    let database = match job.target {
        Target::New { database } => {
            session.create_database(database).await?;
            database
        }
        Target::Replace { database, .. } => database,
    };
    let result = load(&job, session, &tool, database, cancel).await;
    // Only the database created above is ever dropped.
    if result.is_err()
        && matches!(job.target, Target::New { .. })
        && let Err(left) = session.drop_database(database).await
    {
        let mut error = DbError::other("The new database could not be removed");
        error.detail = Some(left.message);
        return Err(error);
    }
    result
}

async fn load(
    job: &Restore<'_>,
    session: &dyn Session,
    tool: &Tool,
    database: &str,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let mut command = connecting(tool, job.profile, job.password, database, via)?;
    command
        .arg("--single-transaction")
        .stdin(Stdio::piped())
        .stdout(Stdio::null());
    match job.target {
        // A copy must not fail on roles that this server does not have.
        Target::New { .. } => command.args(["--no-owner", "--no-privileges"]),
        // Drops what the backup holds before restoring it.
        Target::Replace { .. } => command.args(["--clean", "--if-exists"]),
    };
    let from = archive(job.file, job.encryption)?;
    let (restored, errors) = run(
        command,
        job.password,
        cancel,
        "Restore cancelled",
        feed(from),
    )
    .await?;
    if !restored {
        return Err(tool_failure(
            forward.as_ref(),
            "pg_restore could not restore the backup. Nothing was changed.",
            errors,
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
