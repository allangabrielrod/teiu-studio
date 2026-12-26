//! Backup and restore with the MySQL client tools installed by the user.
//!
//! `mysqldump` writes SQL to standard output and `mysql` reads it from standard
//! input. The database password is given in an option file that only this user can
//! read, as MySQL's documentation advises over arguments and `MYSQL_PWD`. It is
//! removed as soon as the tool has signed in, and on every way out.
//!
//! The `mysql` client has commands of its own, such as `\!`, that run programs on
//! this computer. It is run with them off, and a file is read before any of it is
//! sent (see [`check`]).

use std::fs::DirBuilder;
use std::io::{BufRead, Chain, Cursor};

use flate2::Compression;
use flate2::read::{GzEncoder, MultiGzDecoder};

use super::*;
use crate::drivers::NodeRef;

mod check;

/// The first bytes of a gzip file.
const GZIP_HEADER: &[u8] = &[0x1f, 0x8b];
/// The names of the folders that hold an option file.
const PRIVATE_PREFIX: &str = "teiu-mysql-";
const OPTIONS: &str = "options.cnf";

/// The folders searched for `mysql` and `mysqldump`. `TEIU_MYSQL_BIN` replaces
/// all of them.
pub(super) fn search_dirs(
    root: &Path,
    path: Option<&OsStr>,
    chosen: Option<&OsStr>,
) -> Vec<PathBuf> {
    if let Some(chosen) = chosen.filter(|c| !c.is_empty()) {
        return vec![PathBuf::from(chosen)];
    }
    // As in the PostgreSQL search: folders with one folder for each version.
    const VERSIONED: [(&str, &str); 6] = [
        ("opt/homebrew/opt", "mysql"),
        ("usr/local/opt", "mysql"),
        ("opt/local/lib", "mysql"),
        ("usr/local", "mysql"),
        ("Program Files/MySQL", "mysql"),
        ("usr", "mysql"),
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
        std::env::var_os("TEIU_MYSQL_BIN").as_deref(),
    )
}

/// The MySQL tools of `name` in `dirs`. MariaDB installs tools of these names,
/// whose options differ, so they are left out.
fn find(name: &str, dirs: &[PathBuf]) -> Vec<Tool> {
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
        let version = String::from_utf8_lossy(&output.stdout);
        if version.contains("MariaDB") {
            continue;
        }
        if let Some(major) = major_version(&version) {
            tools.push(Tool { path, major });
        }
    }
    tools.sort_by_key(preference);
    tools
}

/// The closest tool that is not older than a server of version `server`.
pub(super) fn tool(name: &str, dirs: &[PathBuf], server: u32) -> Result<Tool> {
    let found = find(name, dirs);
    let newest = found.last().cloned();
    if let Some(tool) = found.into_iter().find(|t| t.major >= server) {
        return Ok(tool);
    }
    let (message, detail) = match newest {
        None => (
            "{0} was not found on this computer",
            format!("MySQL {server}"),
        ),
        Some(tool) => (
            "{0} is older than the server",
            format!(
                "MySQL {server}, {name} {} ({})",
                tool.major,
                tool.path.display()
            ),
        ),
    };
    let mut error = DbError::other(message).arg(name);
    error.detail = Some(detail);
    error.hint = Some(
        "Install the MySQL client tools of the server's version or newer, then try again."
            .to_owned(),
    );
    Err(error)
}

/// The first `mysql`, in the order tools are tried, that can run a file safely,
/// with the options that do so.
fn client(dirs: &[PathBuf], server: u32) -> Result<(Tool, Vec<&'static str>)> {
    let first = tool("mysql", dirs, server)?;
    let refused = match sandbox(&first) {
        Ok(safe) => return Ok((first, safe)),
        Err(error) => error,
    };
    find("mysql", dirs)
        .into_iter()
        .filter(|t| t.major >= server && *t != first)
        .find_map(|t| sandbox(&t).ok().map(|safe| (t, safe)))
        .ok_or(refused)
}

/// The options of the `mysql` client that keep a file from running anything on
/// this computer. A client that cannot turn `system` off is refused.
fn sandbox(client: &Tool) -> Result<Vec<&'static str>> {
    let help = command(&client.path)
        .arg("--help")
        .output()
        .map_err(|e| DbError::other("Could not start the tool: {0}").arg(e))?;
    let help = String::from_utf8_lossy(&help.stdout);
    if !help.contains("--binary-mode") || !help.contains("--system-command") {
        let mut error = DbError::other("{0} cannot restore safely: update it").arg("mysql");
        error.detail = Some(client.path.display().to_string());
        error.hint = Some(
            "Install the MySQL client tools of the server's version or newer, then try again."
                .to_owned(),
        );
        return Err(error);
    }
    // In binary mode the client reads no command of its own but `delimiter` and
    // the character set; the others are a second lock on the same door.
    let mut options = vec![
        "--binary-mode",
        "--skip-system-command",
        "--skip-named-commands",
        "--local-infile=0",
    ];
    if help.contains("--commands ") {
        options.push("--skip-commands");
    }
    Ok(options)
}

pub(super) fn check_tools(server: u32, dirs: &[PathBuf]) -> Result<()> {
    tool("mysqldump", dirs, server)?;
    client(dirs, server)?;
    Ok(())
}

/// A folder only this user can enter, removed with what it holds when dropped.
pub(super) struct Private(PathBuf);

impl Private {
    pub(super) fn new() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("{PRIVATE_PREFIX}{}", uuid::Uuid::new_v4()));
        let mut builder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&path).map_err(option_error)?;
        Ok(Self(path))
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub(super) fn file(&self, name: &str, contents: &str) -> Result<PathBuf> {
        let path = self.0.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options
            .open(&path)
            .and_then(|mut file| file.write_all(contents.as_bytes()))
            .map_err(option_error)?;
        Ok(path)
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn option_error(error: io::Error) -> DbError {
    DbError::other("Could not prepare the settings of the tool: {0}").arg(error)
}

/// Removes what a run that was killed, with no chance to clean up, left in
/// `temp`. Only folders older than `age`, so that another copy of the app keeps
/// those it is using.
pub(super) fn sweep(temp: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with(PRIVATE_PREFIX)
        {
            continue;
        }
        // `DirEntry::metadata` does not follow a link.
        let old = entry.metadata().ok().is_some_and(|found| {
            found.is_dir()
                && found
                    .modified()
                    .ok()
                    .and_then(|at| at.elapsed().ok())
                    .is_some_and(|since| since >= age)
        });
        if old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// An option file that gives `password` to a client tool.
fn option_file(password: &str) -> String {
    if password.is_empty() {
        return "[client]\n".to_owned();
    }
    let escaped = password
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!("[client]\npassword=\"{escaped}\"\n")
}

/// The certificates this computer trusts, as the app's own sessions use them.
/// The client tools ask for a file of them to verify a server.
fn system_roots() -> String {
    use base64::Engine as _;
    let mut pem = String::new();
    for certificate in rustls_native_certs::load_native_certs().certs {
        let text = base64::engine::general_purpose::STANDARD.encode(&certificate);
        pem.push_str("-----BEGIN CERTIFICATE-----\n");
        for line in text.as_bytes().chunks(64) {
            pem.push_str(&String::from_utf8_lossy(line));
            pem.push('\n');
        }
        pem.push_str("-----END CERTIFICATE-----\n");
    }
    pem
}

/// A tool ready to run, with the folder of its option file.
pub(super) struct Client {
    pub(super) command: Command,
    private: Private,
}

/// `tool` set to connect as `profile` does, without the password in its arguments
/// or its environment. `via` is the local end of the tunnel of a tunneled profile.
pub(super) fn connecting(
    tool: &Tool,
    profile: &Profile,
    password: &str,
    via: Option<SocketAddr>,
) -> Result<Client> {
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
    if *engine != Engine::Mysql {
        return Err(DbError::other("This is not available for {0} yet").arg(engine.name()));
    }
    if ssh.is_some() != via.is_some() {
        return Err(DbError::new(ErrorKind::Ssh, "The SSH tunnel is not open"));
    }
    // The tools check the certificate against the name they connect to, which
    // through a tunnel is this computer's.
    if ssh.is_some() && *ssl == SslMode::VerifyFull {
        return Err(DbError::other(
            "The MySQL tools cannot verify the server's identity through an SSH tunnel",
        ));
    }
    let private = Private::new()?;
    let options = private.file(OPTIONS, &option_file(password))?;
    let mut command = command(&tool.path);
    // It must come first. No other option file is read, so none can send the
    // tool elsewhere or make it run something.
    let mut first = std::ffi::OsString::from("--defaults-file=");
    first.push(&options);
    command.arg(first);
    // Inherited settings could do the same.
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("MYSQL") || upper.starts_with("LIBMYSQL") {
            command.env_remove(name);
        }
    }
    // The login file is read even with `--defaults-file`.
    command.env("MYSQL_TEST_LOGIN_FILE", private.0.join("no-login-file"));
    let mode = match ssl {
        SslMode::Off => "DISABLED",
        SslMode::Prefer => "PREFERRED",
        SslMode::Require => "REQUIRED",
        SslMode::VerifyFull => "VERIFY_IDENTITY",
    };
    let (host, port) = match via {
        Some(local) => (local.ip().to_string(), local.port()),
        None => (host.clone(), *port),
    };
    command
        // `localhost` would otherwise mean the server's local socket.
        .arg("--protocol=TCP")
        .arg(format!("--host={host}"))
        .arg(format!("--port={port}"))
        .arg(format!("--user={user}"))
        .arg(format!("--ssl-mode={mode}"))
        .arg("--default-character-set=utf8mb4");
    if *ssl == SslMode::VerifyFull {
        let roots = private.file("roots.pem", &system_roots())?;
        let mut ca = std::ffi::OsString::from("--ssl-ca=");
        ca.push(roots);
        command.arg(ca);
    }
    // Without TLS the password is encrypted with the server's key, which the
    // app's own sessions ask the server for too.
    if matches!(ssl, SslMode::Off | SslMode::Prefer) {
        command.arg("--get-server-public-key");
    }
    Ok(Client { command, private })
}

/// What the tool writes, removing the password's file once it starts to: the
/// tool has read it by then.
pub(super) struct SignedIn<R> {
    pub(super) from: R,
    pub(super) options: Option<PathBuf>,
}

impl<R: Read> Read for SignedIn<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(into)?;
        if read > 0
            && let Some(options) = self.options.take()
        {
            let _ = fs::remove_file(options);
        }
        Ok(read)
    }
}

pub(super) fn suffix(compress: bool, encrypted: bool) -> String {
    format!(
        "sql{}{}",
        if compress { ".gz" } else { "" },
        if encrypted { ".age" } else { "" }
    )
}

fn dump_arguments(command: &mut Command, contents: Contents, database: &str) {
    command.args([
        // One consistent view of the InnoDB tables, without locking them.
        "--single-transaction",
        "--quick",
        "--hex-blob",
        "--set-gtid-purged=OFF",
        "--no-tablespaces",
    ]);
    match contents {
        Contents::Full => command.args(["--routines", "--events", "--triggers"]),
        Contents::Schema => command.args(["--routines", "--events", "--triggers", "--no-data"]),
        // Statements that commit on their own would break up the one transaction
        // the rows are restored in.
        Contents::Data => command.args([
            "--no-create-info",
            "--skip-triggers",
            "--skip-add-locks",
            "--skip-disable-keys",
        ]),
    };
    // Without `--databases` the file names no database, so it can be restored
    // into any.
    command.arg("--").arg(database);
}

pub(super) async fn write(
    job: &Job<'_>,
    session: &dyn Session,
    dump: &Tool,
    path: &Path,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let Client {
        mut command,
        private,
    } = connecting(dump, job.profile, job.password, via)?;
    dump_arguments(&mut command, job.contents, job.database);
    command.stdin(Stdio::null()).stdout(Stdio::piped());
    let part = PartFile(path.with_extension("part"));
    let output = Output::create(&part.0, job.encryption)?;
    let compress = job.compress;
    let options = private.0.join(OPTIONS);
    let (dumped, errors) = run(command, job.password, cancel, "Backup cancelled", |child| {
        let from = SignedIn {
            from: child.stdout.take().expect("stdout is piped"),
            options: Some(options),
        };
        Box::new(move |_| {
            if compress {
                output.fill(&mut GzEncoder::new(from, Compression::default()))
            } else {
                let mut from = from;
                output.fill(&mut from)
            }
        })
    })
    .await?;
    if !dumped {
        return Err(tool_failure(
            forward.as_ref(),
            "mysqldump could not back up the database",
            errors,
        ));
    }
    fs::rename(&part.0, path).map_err(io_error)
}

/// The SQL of a backup file, decrypted and decompressed as needed.
fn sql(path: &Path, password: Option<&str>) -> Result<Box<dyn Read + Send>> {
    let mut from = BufReader::new(archive(path, password)?);
    let start = from.fill_buf().map_err(io_error)?;
    Ok(if start.starts_with(GZIP_HEADER) {
        Box::new(MultiGzDecoder::new(from))
    } else {
        Box::new(from)
    })
}

/// Reads the whole file back and looks for the lines `mysqldump` begins and ends
/// with. It shows that the file is complete and can be read, not that a server
/// accepts it.
pub(super) async fn verify(
    path: &Path,
    password: Option<&str>,
    cancel: watch::Receiver<bool>,
) -> Result<Check> {
    let from = sql(path, password)?;
    let complete =
        tokio::task::spawn_blocking(move || check::is_complete_dump(from, &|| *cancel.borrow()))
            .await
            .map_err(DbError::other)?;
    Ok(match complete {
        Ok(true) => Check::Verified,
        Err(error) if error.kind == ErrorKind::Cancelled => return Err(error),
        _ => Check::Failed,
    })
}

/// The statements sent before and after a file of rows alone, so that all of
/// them or none are kept. A client stops at the first error, short of `COMMIT`.
type Wrapped = Chain<Chain<Cursor<&'static [u8]>, Box<dyn Read + Send>>, Cursor<&'static [u8]>>;

fn in_one_transaction(from: Box<dyn Read + Send>) -> Wrapped {
    Cursor::new(&b"SET autocommit=0;\n"[..])
        .chain(from)
        .chain(Cursor::new(&b"\n;COMMIT;\n"[..]))
}

/// Feeds the file to the client once it has signed in, removing the password's
/// file before any of the file is sent.
fn feed_signed_in(from: Box<dyn Read + Send>, options: PathBuf) -> impl FnOnce(&mut Child) -> Pump {
    move |child| {
        let mut input = child.stdin.take().expect("stdin is piped");
        let output = child.stdout.take().expect("stdout is piped");
        Box::new(move |running| {
            // A client that could not sign in closes both pipes; its exit says why.
            let _ = input.write_all(b"SELECT 1;\n");
            let mut output = BufReader::new(output);
            let mut line = Vec::new();
            let _ = output.read_until(b'\n', &mut line);
            let _ = fs::remove_file(options);
            // Nothing else is printed, but a full pipe would stop the client.
            let drain = thread::spawn(move || io::copy(&mut output, &mut io::sink()));
            copy_until_closed(from, input, running)?;
            let _ = drain.join();
            Ok(())
        })
    }
}

pub(super) async fn restore(
    session: &dyn Session,
    job: Restore<'_>,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    check_restore(job.profile, session.writable(), job.target)?;
    let server = session.server_version().await?;
    let (client, safe) = self::client(dirs, server)?;
    let database = match job.target {
        Target::New { database } | Target::Replace { database, .. } => database,
    };
    let databases = session
        .children(&NodeRef {
            kind: "databases".into(),
            ..NodeRef::default()
        })
        .await?
        .into_iter()
        .map(|node| node.label)
        .collect();
    let rules = check::Rules {
        server,
        databases,
        target: database.clone(),
    };
    // All of the file is read before anything is changed.
    let from = sql(job.file, job.encryption)?;
    let stop = cancel.clone();
    let found =
        tokio::task::spawn_blocking(move || check::restorable(from, &rules, &|| *stop.borrow()))
            .await
            .map_err(DbError::other)??;

    if let Target::New { database } = job.target {
        session.create_database(database).await?;
    }
    let result = load(
        &job,
        session,
        &client,
        &safe,
        database,
        found.rows_only,
        cancel,
    )
    .await;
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
    safe: &[&str],
    database: &str,
    rows_only: bool,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    // Held until the tool has ended.
    let forward = session.forward().await?;
    let via = forward.as_ref().map(Forward::address);
    let Client {
        mut command,
        private,
    } = connecting(tool, job.profile, job.password, via)?;
    command
        .args(safe)
        // A new connection would have lost the session's settings and transaction.
        .args([
            "--skip-reconnect",
            "--batch",
            "--unbuffered",
            "--skip-column-names",
        ])
        .arg(format!("--database={database}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    let from = sql(job.file, job.encryption)?;
    let from: Box<dyn Read + Send> = if rows_only {
        Box::new(in_one_transaction(from))
    } else {
        from
    };
    let (restored, errors) = run(
        command,
        job.password,
        cancel,
        "Restore cancelled",
        feed_signed_in(from, private.0.join(OPTIONS)),
    )
    .await?;
    if !restored {
        let message = match (job.target, rows_only) {
            (Target::Replace { .. }, false) => {
                "mysql could not restore the backup. The database may be left partly restored."
            }
            _ => "mysql could not restore the backup. Nothing was changed.",
        };
        return Err(tool_failure(forward.as_ref(), message, errors));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
