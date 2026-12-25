//! What a tool does for each kind of engine. A tool that reaches a database is a
//! method of [`EngineTools`], so adding one makes every engine say how.

mod mongo;
mod redis;
mod sql;

use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::files::Source;
use super::hidden::{HIDDEN, Hidden};
use super::text::{SHOWN_CHARS, cut, scrub};
use crate::drivers::documents::CollectionRef;
use crate::drivers::keys::StoredKey;
use crate::drivers::{DbError, Engine, Profile, Session, StatsSnapshot};
use crate::export::{ExportOptions, Format};
use crate::import::{self, ImportData};
use crate::redact::redact_for;

/// What of the schema to describe; all of it when empty.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SchemaArgs {
    pub database: Option<String>,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub collection: Option<String>,
    /// A Redis `MATCH` pattern.
    pub pattern: Option<String>,
}

/// A MongoDB find. Filter, sort and projection are extended JSON.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FindArgs {
    pub database: String,
    pub collection: String,
    pub filter: String,
    pub sort: String,
    pub projection: String,
    pub skip: u64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReadArgs {
    /// SQL, CQL or one Redis command.
    pub query: Option<String>,
    /// For MongoDB, instead of `query`.
    pub find: Option<FindArgs>,
}

#[derive(Debug, Clone)]
pub enum Failure {
    /// A rule of the app, in its own words.
    Refused(String),
    /// What the database said.
    Database(DbError),
}

impl From<DbError> for Failure {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Refused(why)
    }
}

pub struct Reading {
    pub content: Value,
    /// Rows or documents in it.
    pub rows: u64,
}

/// One connection as a tool sees it.
pub struct Target<'a> {
    pub session: &'a dyn Session,
    pub profile: &'a Profile,
    pub hidden: &'a Hidden,
}

/// What to take a few rows of.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SampleArgs {
    pub schema: Option<String>,
    pub table: Option<String>,
    pub database: Option<String>,
    pub collection: Option<String>,
    /// A Redis `MATCH` pattern.
    pub pattern: Option<String>,
}

/// One document of a MongoDB write. The documents are extended JSON.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChangeArgs {
    pub database: String,
    pub collection: String,
    /// `insert`, `replace` or `delete`.
    pub operation: String,
    /// The new document of an insert or a replace.
    pub document: String,
    /// The document to replace or delete, exactly as it was read.
    pub original: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WriteArgs {
    /// One SQL or CQL statement, or one Redis command.
    pub query: Option<String>,
    /// For MongoDB, instead of `query`.
    pub change: Option<ChangeArgs>,
}

/// What a write will do, known before anyone is asked.
#[derive(Debug, Clone)]
pub struct Write {
    /// Exactly what will run.
    pub statement: String,
    /// Whether it may remove something.
    pub destructive: bool,
    pub rows: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExportArgs {
    /// The name of a new file.
    pub file: String,
    /// `csv`, `json` or `sql`.
    pub format: String,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub query: Option<String>,
    pub find: Option<FindArgs>,
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ImportArgs {
    /// The name of a file of the folder.
    pub file: String,
    pub schema: Option<String>,
    pub table: Option<String>,
    pub database: Option<String>,
    pub collection: Option<String>,
}

/// What an import will write, read and checked before anyone is asked.
pub enum Load {
    Sql(ImportData),
    Documents {
        collection: CollectionRef,
        format: import::Format,
        text: String,
    },
    Keys {
        keys: Vec<StoredKey>,
        /// Those that existed when the user was asked, and no others.
        replace: HashSet<String>,
    },
}

pub struct Plan {
    pub load: Load,
    /// What the user is told, after the file's name and digest.
    pub summary: String,
    pub destructive: bool,
    pub rows: Option<u64>,
}

pub struct Exported {
    pub rows: u64,
    /// Not all of it: the row limit, or a value too long.
    pub truncated: bool,
}

fn unavailable<T>() -> Result<T, Failure> {
    Err(Failure::Refused(
        "This engine does not have this tool".into(),
    ))
}

fn export_format(args: &ExportArgs, sql: bool) -> Result<Format, String> {
    match args.format.as_str() {
        "csv" => Ok(Format::Csv),
        "json" => Ok(Format::Json),
        "sql" if sql => Ok(Format::Sql),
        _ if sql => Err("Give `format` as csv, json or sql".into()),
        _ => Err("Give `format` as csv or json".into()),
    }
}

fn export_options(format: Format, engine: Engine) -> ExportOptions {
    ExportOptions {
        format,
        column_names: true,
        guard_formulas: true,
        engine,
    }
}

/// The text of a file to import.
fn file_text(file: &Source) -> Result<&str, String> {
    let text = std::str::from_utf8(&file.bytes).map_err(|_| "The file is not UTF-8 text")?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

/// The first word of an operation: what it does, without what it does it to.
pub fn first_word(text: &str, hidden: &Hidden) -> String {
    let word: String = text
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect();
    if word.is_empty() || hidden.mentioned(&word) {
        HIDDEN.to_owned()
    } else {
        format!("{word} {HIDDEN}")
    }
}

/// The statement statistics as an assistant may see them: the costliest first,
/// without passwords, and without any text while columns are hidden, since a
/// statement can hold the values of one without naming it.
fn profiled(snapshot: StatsSnapshot, target: &Target<'_>, rows: usize) -> Result<Value, Failure> {
    let StatsSnapshot::Ready {
        mut statements,
        hidden: unreadable,
        connections,
        max_connections,
    } = snapshot
    else {
        return serde_json::to_value(snapshot).map_err(|e| Failure::Database(DbError::other(e)));
    };
    statements.sort_by(|a, b| b.total_ms.total_cmp(&a.total_ms));
    let truncated = statements.len() > rows;
    statements.truncate(rows);
    for statement in &mut statements {
        statement.query = if target.hidden.is_empty() {
            let redacted = redact_for(target.profile.engine, &statement.query);
            cut(scrub(&redacted, target.profile), SHOWN_CHARS)
        } else {
            first_word(&statement.query, target.hidden)
        };
    }
    Ok(json!({
        "status": "ready",
        "statements": statements,
        "unreadableStatements": unreadable,
        "connections": connections,
        "maxConnections": max_connections,
        "truncated": truncated,
    }))
}

/// The seam between the tools and the engines.
#[async_trait]
pub trait EngineTools: Send + Sync {
    /// Refuses what the request alone shows, before anyone is asked and before
    /// connecting. Returns it as the user and the log will read it.
    fn check_read(&self, args: &ReadArgs, hidden: &Hidden) -> Result<String, String>;

    async fn run_read(
        &self,
        target: Target<'_>,
        args: &ReadArgs,
        rows: usize,
    ) -> Result<Reading, Failure>;

    async fn describe_schema(
        &self,
        target: Target<'_>,
        args: &SchemaArgs,
    ) -> Result<Value, Failure>;

    async fn sample_rows(
        &self,
        target: Target<'_>,
        args: &SampleArgs,
        rows: usize,
    ) -> Result<Reading, Failure>;

    async fn er_diagram(&self, _target: Target<'_>, _args: &SchemaArgs) -> Result<Value, Failure> {
        unavailable()
    }

    /// Explains a read, which [`EngineTools::check_read`] has accepted: a plan
    /// that is measured runs it.
    async fn explain(&self, _target: Target<'_>, _args: &ReadArgs) -> Result<Value, Failure> {
        unavailable()
    }

    async fn profile(
        &self,
        _target: Target<'_>,
        _database: Option<&str>,
        _rows: usize,
    ) -> Result<Value, Failure> {
        unavailable()
    }

    /// Refuses what may never be written, and says whether it can remove
    /// something.
    fn check_write(&self, args: &WriteArgs, hidden: &Hidden) -> Result<Write, String>;

    /// Runs a write the user approved, on a session that can write.
    async fn run_write(&self, target: Target<'_>, args: &WriteArgs) -> Result<Value, Failure>;

    fn check_export(&self, args: &ExportArgs, hidden: &Hidden) -> Result<(), String>;

    /// Writes at most `rows` rows to `path`, as `run_read` would return them.
    async fn export(
        &self,
        target: Target<'_>,
        args: &ExportArgs,
        rows: usize,
        path: &Path,
        cancel: watch::Receiver<bool>,
    ) -> Result<Exported, Failure>;

    /// Reads all of the file and says what it would do. Writes nothing.
    async fn plan_import(
        &self,
        target: Target<'_>,
        args: &ImportArgs,
        file: &Source,
    ) -> Result<Plan, Failure>;

    /// Writes what the user approved, on a session that can write.
    async fn import(
        &self,
        target: Target<'_>,
        load: Load,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value, Failure>;
}

pub fn tools_for(engine: Engine) -> Box<dyn EngineTools> {
    match engine {
        Engine::MongoDb => Box::new(mongo::Mongo),
        Engine::Redis => Box::new(redis::Redis),
        Engine::Postgres
        | Engine::Mysql
        | Engine::SqlServer
        | Engine::Oracle
        | Engine::Cassandra => Box::new(sql::Sql(engine)),
    }
}

/// How much text one answer holds, about.
const MAX_ANSWER: usize = 1 << 20;
