//! Backup and restore with the MongoDB Database Tools installed by the user.
//!
//! `mongodump` writes one database as an archive to standard output and
//! `mongorestore` reads it from standard input. The password, or the whole
//! connection string, is given in a configuration file that only this user can
//! read, never in the arguments, and the file is removed once the tool has it.
//!
//! An archive is read to its end before any of it is restored, and only its one
//! database is restored, into the database that was chosen. A restore is not one
//! transaction: if it fails over an existing database, part stays replaced.

use std::io::{BufRead, Read};

use flate2::read::MultiGzDecoder;
use mongodb::bson::Document;

use super::mysql::{Private, SignedIn};
use super::*;
use crate::drivers::mongo::scrub;

/// The first bytes of a `mongodump` archive.
const ARCHIVE_MAGIC: [u8; 4] = [0x6d, 0xe2, 0x99, 0x81];
const GZIP_HEADER: &[u8] = &[0x1f, 0x8b];
/// Ends a list of documents in an archive.
const TERMINATOR: [u8; 4] = [0xff; 4];
/// Read by the tool by the time it has taken this much of an archive.
const SIGNED_IN_AFTER: usize = 1024 * 1024;
const CONFIG: &str = "tool.yaml";
/// The server's own databases, which hold users and replication.
const SYSTEM_DATABASES: [&str; 3] = ["admin", "config", "local"];

/// The folders searched for the tools. `TEIU_MONGO_BIN` replaces all of them.
fn search_dirs(root: &Path, path: Option<&OsStr>, chosen: Option<&OsStr>) -> Vec<PathBuf> {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        return vec![PathBuf::from(chosen)];
    }
    // Folders with one folder for each version or package.
    const VERSIONED: [(&str, &str); 3] = [
        ("opt/homebrew/opt", "mongodb"),
        ("usr/local/opt", "mongodb"),
        ("Program Files/MongoDB/Tools", ""),
    ];
    let mut dirs = Vec::new();
    for (parent, name) in VERSIONED {
        let Ok(entries) = fs::read_dir(root.join(parent)) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .starts_with(name)
            {
                dirs.push(entry.path().join("bin"));
            }
        }
    }
    dirs.sort();
    if let Some(path) = path {
        dirs.extend(std::env::split_paths(path));
    }
    for dir in ["opt/homebrew/bin", "usr/local/bin", "usr/bin"] {
        dirs.push(root.join(dir));
    }
    dirs
}

pub(super) fn system_dirs() -> Vec<PathBuf> {
    let root = if cfg!(windows) { "C:\\" } else { "/" };
    search_dirs(
        Path::new(root),
        std::env::var_os("PATH").as_deref(),
        std::env::var_os("TEIU_MONGO_BIN").as_deref(),
    )
}

/// The newest tool of `name`. Their versions are their own, not the server's.
pub(super) fn tool(name: &str, dirs: &[PathBuf]) -> Result<Tool> {
    if let Some(tool) = find(name, dirs).pop() {
        return Ok(tool);
    }
    let mut error = DbError::other("{0} was not found on this computer").arg(name);
    error.hint = Some("Install the MongoDB Database Tools, then try again.".to_owned());
    Err(error)
}

pub(super) fn check_tools(dirs: &[PathBuf]) -> Result<()> {
    tool("mongodump", dirs)?;
    tool("mongorestore", dirs)?;
    Ok(())
}

/// Refuses a name that the server would not take, or that the tools would read as
/// a pattern.
fn check_database(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 63
        || name.contains(|c: char| c.is_control() || r#"/\. "$*<>:|?"#.contains(c))
    {
        return Err(DbError::other("This is not a valid database name"));
    }
    if SYSTEM_DATABASES.contains(&name) {
        return Err(DbError::other(
            "The server's own databases are not backed up or restored",
        ));
    }
    Ok(())
}

/// The tools refuse a database in the connection string beside the one asked
/// for. It only named where to sign in, which `authSource` keeps.
fn without_database(uri: &str) -> String {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri.to_owned();
    };
    let Some((authority, path)) = rest.split_once('/') else {
        return uri.to_owned();
    };
    let (database, query) = path.split_once('?').unwrap_or((path, ""));
    if database.is_empty() {
        return uri.to_owned();
    }
    let named = query
        .split('&')
        .any(|p| p.to_ascii_lowercase().starts_with("authsource="));
    let query = match (query, named) {
        (query, true) => query.to_owned(),
        ("", false) => format!("authSource={database}"),
        (query, false) => format!("{query}&authSource={database}"),
    };
    format!("{scheme}://{authority}/?{query}")
}

/// `tool` set to connect as `profile` does, with no secret in its arguments.
/// What is returned with it holds the file with the secret, until dropped.
fn connecting(
    tool: &Tool,
    profile: &Profile,
    secret: &str,
    via: Option<SocketAddr>,
) -> Result<(Command, Option<Private>)> {
    let Profile {
        id: _,
        name: _,
        engine,
        host,
        port,
        database,
        user,
        ssl,
        environment: _,
        read_only: _,
        ssh,
        mongo,
        oracle: _,
        redis: _,
    } = profile;
    if *engine != Engine::MongoDb {
        return Err(DbError::other("This is not available for {0} yet").arg(engine.name()));
    }
    if ssh.is_some() != via.is_some() {
        return Err(DbError::new(ErrorKind::Ssh, "The SSH tunnel is not open"));
    }
    let mongo = mongo.clone().unwrap_or_default();
    let mut command = command(&tool.path);
    let setting = if mongo.connection_string {
        Some(("uri", without_database(secret)))
    } else if user.is_empty() {
        None
    } else {
        Some(("password", secret.to_owned()))
    };
    let private = match setting {
        Some((key, value)) => {
            let private = Private::new()?;
            // A JSON string is a YAML one.
            let value = serde_json::Value::from(value);
            let file = private.file(CONFIG, &format!("{key}: {value}\n"))?;
            let mut argument = std::ffi::OsString::from("--config=");
            argument.push(file);
            command.arg(argument);
            Some(private)
        }
        None => None,
    };
    if !mongo.connection_string {
        let (host, port) = match via {
            Some(local) => (local.ip().to_string(), local.port()),
            None => (host.clone(), *port),
        };
        let set = match mongo.replica_set.as_str() {
            "" => String::new(),
            name => format!("{name}/"),
        };
        command.arg(format!("--host={set}{host}:{port}"));
        if !user.is_empty() {
            command.arg(format!("--username={user}"));
            if !database.is_empty() {
                command.arg(format!("--authenticationDatabase={database}"));
            }
        }
        if *ssl != SslMode::Off {
            command.arg("--ssl");
        }
    }
    Ok((command, private))
}

pub(super) fn suffix(compress: bool, encrypted: bool) -> String {
    format!(
        "archive{}{}",
        if compress { ".gz" } else { "" },
        if encrypted { ".age" } else { "" }
    )
}

pub(super) async fn write(
    job: &Job<'_>,
    session: &dyn Session,
    dump: &Tool,
    path: &Path,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    if job.contents != Contents::Full {
        return Err(DbError::other(
            "A MongoDB backup holds the documents and the indexes",
        ));
    }
    check_database(job.database)?;
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let (mut command, private) = connecting(dump, job.profile, job.password, via)?;
    command
        .arg("--archive")
        .arg(format!("--db={}", job.database));
    if job.compress {
        command.arg("--gzip");
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let part = PartFile(path.with_extension("part"));
    let output = Output::create(&part.0, job.encryption)?;
    let file = private.as_ref().map(|p| p.path(CONFIG));
    let (dumped, errors) = run(command, job.password, cancel, "Backup cancelled", |child| {
        let mut from = SignedIn {
            from: child.stdout.take().expect("stdout is piped"),
            options: file,
        };
        Box::new(move |_| output.fill(&mut from))
    })
    .await?;
    if !dumped {
        return Err(tool_failure(
            forward.as_ref(),
            "mongodump could not back up the database",
            scrub(&errors, job.password),
        ));
    }
    fs::rename(&part.0, path).map_err(io_error)
}

/// The archive of a backup file, decrypted as needed, and whether it is gzipped.
fn opened(path: &Path, password: Option<&str>) -> Result<(Box<dyn Read + Send>, bool)> {
    let mut from = BufReader::new(archive(path, password)?);
    let gzipped = from.fill_buf().map_err(io_error)?.starts_with(GZIP_HEADER);
    Ok((Box::new(from), gzipped))
}

fn damaged() -> DbError {
    DbError::other("This file is not a whole backup that mongorestore can read")
}

/// The next document of an archive, `None` at a terminator, or `Err(None)` at the
/// end of the file.
fn next(from: &mut impl Read) -> std::result::Result<Option<Vec<u8>>, Option<DbError>> {
    let mut length = [0; 4];
    let mut read = 0;
    while read < 4 {
        match from.read(&mut length[read..]) {
            Ok(0) if read == 0 => return Err(None),
            Ok(0) | Err(_) => return Err(Some(damaged())),
            Ok(n) => read += n,
        }
    }
    if length == TERMINATOR {
        return Ok(None);
    }
    let size = i32::from_le_bytes(length);
    // The server's largest document, with room for what the archive adds.
    if !(5..=17 * 1024 * 1024).contains(&size) {
        return Err(Some(damaged()));
    }
    let mut document = length.to_vec();
    document.resize(size as usize, 0);
    from.read_exact(&mut document[4..])
        .map_err(|_| Some(damaged()))?;
    Ok(Some(document))
}

fn parsed(document: &[u8]) -> Result<Document> {
    Document::from_reader(document).map_err(|_| damaged())
}

/// Reads an archive to its end and returns the one database it holds. Fails for
/// one that is cut, or that holds more than a database.
fn inspect(from: impl Read, cancelled_now: &dyn Fn() -> bool) -> Result<String> {
    let mut from = BufReader::new(from);
    let mut magic = [0; 4];
    from.read_exact(&mut magic).map_err(|_| damaged())?;
    if magic != ARCHIVE_MAGIC {
        return Err(damaged());
    }
    let ended = |e: Option<DbError>| e.unwrap_or_else(damaged);
    // The header, then one entry for each collection.
    next(&mut from).map_err(ended)?.ok_or_else(damaged)?;
    let mut database = None;
    let mut open = Vec::new();
    let mut only = |name: &str| match &database {
        Some(known) if known != name => {
            Err(DbError::other("This backup holds more than one database"))
        }
        _ => {
            database = Some(name.to_owned());
            Ok(())
        }
    };
    while let Some(document) = next(&mut from).map_err(ended)? {
        let entry = parsed(&document)?;
        only(entry.get_str("db").map_err(|_| damaged())?)?;
        // A view is only its definition; no documents follow.
        if entry.get_str("type").ok() != Some("view") {
            open.push(
                entry
                    .get_str("collection")
                    .map_err(|_| damaged())?
                    .to_owned(),
            );
        }
    }
    loop {
        if cancelled_now() {
            return Err(cancelled("Restore cancelled"));
        }
        let header = match next(&mut from) {
            Ok(header) => parsed(&header.ok_or_else(damaged)?)?,
            Err(None) => break,
            Err(Some(error)) => return Err(error),
        };
        only(header.get_str("db").map_err(|_| damaged())?)?;
        if header.get_bool("EOF").unwrap_or(false) {
            let collection = header.get_str("collection").map_err(|_| damaged())?;
            open.retain(|name| name != collection);
        }
        while next(&mut from).map_err(ended)?.is_some() {}
    }
    if !open.is_empty() {
        return Err(damaged());
    }
    database.ok_or_else(|| DbError::other("This backup holds no collections"))
}

/// As [`inspect`], for a backup file, on a thread of its own.
async fn database_of(
    path: &Path,
    password: Option<&str>,
    cancel: watch::Receiver<bool>,
) -> Result<String> {
    let (from, gzipped) = opened(path, password)?;
    tokio::task::spawn_blocking(move || {
        let stop = || *cancel.borrow();
        if gzipped {
            inspect(MultiGzDecoder::new(from), &stop)
        } else {
            inspect(from, &stop)
        }
    })
    .await
    .map_err(DbError::other)?
}

/// Reads the whole file back. It shows that the file is complete and can be
/// read, not that a server accepts it.
pub(super) async fn verify(
    path: &Path,
    password: Option<&str>,
    cancel: watch::Receiver<bool>,
) -> Result<Check> {
    Ok(match database_of(path, password, cancel).await {
        Ok(_) => Check::Verified,
        Err(error) if error.kind == ErrorKind::Cancelled => return Err(error),
        Err(_) => Check::Failed,
    })
}

/// Removes the file with the secret once the tool has taken enough of the input
/// to have read it.
struct Fed<R> {
    from: R,
    file: Option<PathBuf>,
    taken: usize,
}

impl<R: Read> Read for Fed<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.taken > SIGNED_IN_AFTER
            && let Some(file) = self.file.take()
        {
            let _ = fs::remove_file(file);
        }
        let read = self.from.read(into)?;
        self.taken += read;
        Ok(read)
    }
}

pub(super) async fn restore(
    session: &dyn Session,
    job: Restore<'_>,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    check_restore(job.profile, session.writable(), job.target)?;
    let (database, replace) = match job.target {
        Target::New { database } => (database, false),
        Target::Replace { database, .. } => (database, true),
    };
    check_database(database)?;
    let tool = tool("mongorestore", dirs)?;
    // All of the file is read before anything is changed.
    let source = database_of(job.file, job.encryption, cancel.clone()).await?;
    check_database(&source)?;
    if !replace {
        session.create_database(database).await?;
    }
    let result = load(&job, session, &tool, &source, database, replace, cancel).await;
    // Only the database that did not exist before is ever dropped.
    if result.is_err()
        && !replace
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
    source: &str,
    database: &str,
    replace: bool,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let (mut command, private) = connecting(tool, job.profile, job.password, via)?;
    let (from, gzipped) = opened(job.file, job.encryption)?;
    command
        .arg("--archive")
        .arg("--stopOnError")
        .arg(format!("--nsInclude={source}.*"))
        .arg(format!("--nsFrom={source}.*"))
        .arg(format!("--nsTo={database}.*"));
    if gzipped {
        command.arg("--gzip");
    }
    if replace {
        command.arg("--drop");
    }
    command.stdin(Stdio::piped()).stdout(Stdio::null());
    let from = Box::new(Fed {
        from,
        file: private.as_ref().map(|p| p.path(CONFIG)),
        taken: 0,
    });
    let (restored, errors) = run(
        command,
        job.password,
        cancel,
        "Restore cancelled",
        feed(from),
    )
    .await?;
    if !restored {
        let message = if replace {
            "mongorestore could not restore the backup. The database may be left partly restored."
        } else {
            "mongorestore could not restore the backup. Nothing was changed."
        };
        return Err(tool_failure(
            forward.as_ref(),
            message,
            scrub(&errors, job.password),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
