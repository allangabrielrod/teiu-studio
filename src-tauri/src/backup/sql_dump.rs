//! A dump as a plain SQL script, written by `pg_dump`. The app only writes the
//! file: it does not restore it.
//!
//! `pg_dump` cannot take the structure of some tables and only the rows of
//! others in one run. When that is asked, it runs once for each section of the
//! script, all on the same snapshot, so the file is still one moment of the data.

use std::io::BufRead;

use flate2::Compression;
use flate2::write::GzEncoder;

use super::*;
use crate::drivers::DumpTable;

/// The lines of the preview.
const PREVIEW_LINES: usize = 40;
/// How long a preview may take, in case a table is locked.
const PREVIEW_TIME: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DataFormat {
    Insert,
    /// `INSERT` with column names.
    Columns,
    Copy,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DumpOptions {
    pub format: DataFormat,
    pub rows_per_insert: u32,
    /// `DROP … IF EXISTS` before each object is created.
    pub drop: bool,
    pub create_database: bool,
    /// Owners and permissions.
    pub owners: bool,
    pub gzip: bool,
}

/// What of a table is asked for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selected {
    pub schema: String,
    pub name: String,
    pub structure: bool,
    pub data: bool,
}

pub struct DumpJob<'a> {
    pub profile: &'a Profile,
    pub password: &'a str,
    pub database: &'a str,
    pub tables: &'a [Selected],
    pub options: &'a DumpOptions,
}

/// One run of `pg_dump`.
#[derive(Debug, PartialEq, Eq)]
struct Pass {
    arguments: Vec<String>,
    /// Only the `DROP` statements at the start of what it writes are kept.
    drops_only: bool,
}

/// The script: the lines the app writes, then what each pass writes.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    header: String,
    passes: Vec<Pass>,
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `schema.table` as a pattern that matches that table only: quoted, none of
/// its characters is a wildcard.
fn pattern(table: &Selected) -> String {
    format!("{}.{}", quoted(&table.schema), quoted(&table.name))
}

/// The lines that create the database and move to it. `pg_dump --create` is not
/// used: with `--clean` it would drop the whole database.
fn create_database(database: &str) -> Result<String> {
    if database.chars().any(char::is_control) {
        return Err(DbError::other(
            "A database with this name cannot be written to a script",
        ));
    }
    let value = database.replace('\\', "\\\\").replace('\'', "\\'");
    // Inside the double quotes of a psql argument, a double quote is doubled.
    let connection = format!("dbname='{value}'").replace('"', "\"\"");
    Ok(format!(
        "CREATE DATABASE {};\n\\connect -reuse-previous=on \"{connection}\"\n\n",
        quoted(database)
    ))
}

fn plan(
    database: &str,
    existing: &[DumpTable],
    tables: &[Selected],
    options: &DumpOptions,
) -> Result<Plan> {
    let selected: Vec<&Selected> = tables.iter().filter(|t| t.structure || t.data).collect();
    if selected.is_empty() {
        return Err(DbError::other("Select at least one table."));
    }
    if selected.iter().any(|t| {
        !existing
            .iter()
            .any(|e| e.schema == t.schema && e.name == t.name)
    }) {
        return Err(DbError::other("A selected table is no longer there"));
    }
    // With the structure of every table, the whole database is dumped, so that
    // what the tables depend on comes with them.
    let whole = existing.iter().all(|e| {
        selected
            .iter()
            .any(|t| t.structure && t.schema == e.schema && t.name == e.name)
    });
    let of = |wanted: fn(&Selected) -> bool, flag: &str| -> Vec<String> {
        selected
            .iter()
            .filter(|t| wanted(t))
            .map(|t| format!("{flag}={}", pattern(t)))
            .collect()
    };
    let structured = of(|t| t.structure, "--table");
    let data_only = selected.iter().any(|t| !t.structure);

    let mut common = vec!["--format=plain".to_owned(), "--encoding=UTF8".to_owned()];
    if !options.owners {
        common.extend(["--no-owner".to_owned(), "--no-privileges".to_owned()]);
    }
    match options.format {
        DataFormat::Copy => {}
        format => {
            if format == DataFormat::Columns {
                common.push("--column-inserts".to_owned());
            }
            common.push(format!(
                "--rows-per-insert={}",
                options.rows_per_insert.max(1)
            ));
        }
    }
    let clean: &[&str] = if options.drop {
        &["--clean", "--if-exists"]
    } else {
        &[]
    };
    let pass = |extra: &[&str], filters: &[String], drops_only: bool| Pass {
        arguments: common
            .iter()
            .cloned()
            .chain(extra.iter().map(|a| (*a).to_owned()))
            .chain(filters.iter().cloned())
            .collect(),
        drops_only,
    };

    let passes = if !data_only {
        let mut filters = if whole {
            Vec::new()
        } else {
            structured.clone()
        };
        filters.extend(of(|t| !t.data, "--exclude-table-data"));
        vec![pass(clean, &filters, false)]
    } else if structured.is_empty() {
        vec![pass(&["--data-only"], &of(|t| t.data, "--table"), false)]
    } else {
        let mut passes = Vec::new();
        if options.drop {
            // All the drops of one run come first and in an order that works,
            // constraints before the tables they depend on.
            let extra = ["--schema-only", "--clean", "--if-exists"];
            passes.push(pass(&extra, &structured, true));
        }
        passes.push(pass(&["--section=pre-data"], &structured, false));
        let data = of(|t| t.data, "--table");
        passes.push(pass(&["--section=data"], &data, false));
        passes.push(pass(&["--section=post-data"], &structured, false));
        passes
    };

    let title: String = database
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut header = format!("-- Teiú Studio SQL dump\n-- {title} · PostgreSQL\n\n");
    if options.create_database {
        header.push_str(&create_database(database)?);
    }
    // A dump of chosen tables does not create their schemas.
    if !whole {
        let mut schemas: Vec<&str> = selected
            .iter()
            .filter(|t| t.structure && t.schema != "public")
            .map(|t| t.schema.as_str())
            .collect();
        schemas.sort_unstable();
        schemas.dedup();
        for schema in schemas {
            header.push_str(&format!(
                "CREATE SCHEMA IF NOT EXISTS {};\n",
                quoted(schema)
            ));
        }
    }
    Ok(Plan { header, passes })
}

/// Copies what comes before the first object of a `pg_dump --clean` script,
/// which is its `DROP` statements.
fn copy_drops(from: &mut impl BufRead, into: &mut impl Write) -> io::Result<()> {
    let mut line = Vec::new();
    // `psql`'s restricted mode, which the dropped rest of the script would end.
    let mut restricted = None;
    loop {
        line.clear();
        if from.read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.starts_with(b"-- Name: ") {
            break;
        }
        if let Some(key) = line.strip_prefix(br"\restrict ") {
            restricted = Some(key.to_vec());
        }
        if line.starts_with(br"\unrestrict ") {
            restricted = None;
        }
        into.write_all(&line)?;
    }
    if let Some(key) = restricted {
        into.write_all(br"\unrestrict ")?;
        into.write_all(&key)?;
    }
    // Read to the end, or the tool fails on a closed pipe.
    io::copy(from, &mut io::sink())?;
    Ok(())
}

enum Script {
    Plain(io::BufWriter<File>),
    Gzip(Box<GzEncoder<io::BufWriter<File>>>),
}

impl Script {
    /// A file that only this user can read, as the data in it is in the clear.
    fn create(path: &Path, gzip: bool) -> Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = io::BufWriter::new(options.open(path).map_err(io_error)?);
        Ok(if gzip {
            Script::Gzip(Box::new(GzEncoder::new(file, Compression::default())))
        } else {
            Script::Plain(file)
        })
    }

    fn finish(self) -> io::Result<()> {
        let mut file = match self {
            Script::Plain(file) => file,
            Script::Gzip(encoder) => encoder.finish()?,
        };
        file.flush()?;
        file.get_ref().sync_all()
    }
}

impl Write for Script {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Script::Plain(file) => file.write(bytes),
            Script::Gzip(encoder) => encoder.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Script::Plain(file) => file.flush(),
            Script::Gzip(encoder) => encoder.flush(),
        }
    }
}

/// What the passes of one script share.
struct Prepared {
    plan: Plan,
    tool: Tool,
    forward: Option<Forward>,
}

impl Prepared {
    async fn new(session: &dyn Session, job: &DumpJob<'_>, dirs: &[PathBuf]) -> Result<Self> {
        let existing = session.dump_tables(job.database).await?;
        let plan = plan(job.database, &existing, job.tables, job.options)?;
        let server = session.server_version().await?;
        let tool = tool("pg_dump", dirs, server)?;
        let forward = session.forward().await?;
        Ok(Self {
            plan,
            tool,
            forward,
        })
    }

    fn command(&self, job: &DumpJob<'_>, pass: &Pass, snapshot: Option<&str>) -> Result<Command> {
        let via = self.forward.as_ref().map(Forward::address);
        let mut command = connecting(&self.tool, job.profile, job.password, job.database, via)?;
        command
            .args(&pass.arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        if let Some(snapshot) = snapshot {
            command.arg(format!("--snapshot={snapshot}"));
        }
        Ok(command)
    }

    fn failure(&self, errors: String) -> DbError {
        tool_failure(
            self.forward.as_ref(),
            "pg_dump could not export the database",
            errors,
        )
    }
}

/// Writes the script to `path`, which it replaces only when complete.
pub async fn export(
    session: &dyn Session,
    job: DumpJob<'_>,
    path: &Path,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    let prepared = Prepared::new(session, &job, dirs).await?;
    // Held until the last pass has ended.
    let snapshot = match prepared.plan.passes.len() {
        1 => None,
        _ => Some(session.export_snapshot(job.database).await?),
    };
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.part", uuid::Uuid::new_v4().simple()));
    let part = PartFile(path.with_file_name(name));
    let mut script = Script::create(&part.0, job.options.gzip)?;
    script
        .write_all(prepared.plan.header.as_bytes())
        .map_err(io_error)?;
    let script = Arc::new(Mutex::new(script));
    for pass in &prepared.plan.passes {
        let command =
            prepared.command(&job, pass, snapshot.as_ref().map(|held| held.name.as_str()))?;
        let into = script.clone();
        let drops_only = pass.drops_only;
        let (dumped, errors) = run(
            command,
            job.password,
            cancel.clone(),
            "Export cancelled",
            |child| {
                let mut from = BufReader::new(child.stdout.take().expect("stdout is piped"));
                Box::new(move |_| {
                    let mut into = into.lock().unwrap_or_else(PoisonError::into_inner);
                    if drops_only {
                        copy_drops(&mut from, &mut *into)
                    } else {
                        io::copy(&mut from, &mut *into).map(drop)
                    }
                    .map_err(io_error)
                })
            },
        )
        .await?;
        if !dumped {
            return Err(prepared.failure(errors));
        }
    }
    let script = Arc::into_inner(script).expect("every pass has ended");
    script
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .finish()
        .map_err(io_error)?;
    fs::rename(&part.0, path).map_err(io_error)
}

/// Whether a line of `pg_dump` says something about the objects, and not about
/// the session that reads the script.
fn shown(line: &str) -> bool {
    !(line.is_empty()
        || line.starts_with("--")
        || line.starts_with("SET ")
        || line.starts_with("SELECT pg_catalog.set_config")
        || line.starts_with(r"\restrict")
        || line.starts_with(r"\unrestrict"))
}

/// The first lines of the script of the first selected table, read from the
/// server.
pub async fn preview(
    session: &dyn Session,
    mut job: DumpJob<'_>,
    dirs: &[PathBuf],
) -> Result<String> {
    let first = job
        .tables
        .iter()
        .position(|t| t.structure || t.data)
        .ok_or_else(|| DbError::other("Select at least one table."))?;
    let one = &job.tables[first..=first];
    job.tables = one;
    let prepared = Prepared::new(session, &job, dirs).await?;
    let lines = Arc::new(Mutex::new(
        prepared
            .plan
            .header
            .trim_end()
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    ));
    lines
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(String::new());
    let (stop, stopped) = watch::channel(false);
    let timer = tokio::spawn(async move {
        tokio::time::sleep(PREVIEW_TIME).await;
        let _ = stop.send(true);
    });
    for pass in prepared.plan.passes.iter().filter(|p| !p.drops_only) {
        let command = prepared.command(&job, pass, None)?;
        let into = lines.clone();
        let cut = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let was_cut = cut.clone();
        let (dumped, errors) = run(
            command,
            job.password,
            stopped.clone(),
            "Preview cancelled",
            |child| {
                let from = BufReader::new(child.stdout.take().expect("stdout is piped"));
                Box::new(move |_| {
                    for line in from.split(b'\n') {
                        let line = line.map_err(io_error)?;
                        let line = String::from_utf8_lossy(&line);
                        let mut into = into.lock().unwrap_or_else(PoisonError::into_inner);
                        if !shown(&line) {
                            continue;
                        }
                        if into.len() >= PREVIEW_LINES {
                            cut.store(true, std::sync::atomic::Ordering::SeqCst);
                            break;
                        }
                        into.push(line.chars().take(200).collect());
                    }
                    // Closing the pipe here ends the tool.
                    Ok(())
                })
            },
        )
        .await?;
        if was_cut.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
        if !dumped {
            timer.abort();
            return Err(prepared.failure(errors));
        }
    }
    timer.abort();
    let mut lines = lines.lock().unwrap_or_else(PoisonError::into_inner).clone();
    lines.push("…".to_owned());
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests;
