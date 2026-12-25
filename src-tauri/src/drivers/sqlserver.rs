//! The SQL Server session.
//!
//! A script is split into the batches `GO` separates, and each is sent as typed.
//! SQL Server has no read-only session, so a read-only connection checks every
//! batch before any runs, and runs each inside a transaction that is rolled back.

use crate::versions::{Product, Release, Version};
use std::pin::pin;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use mssql_tds::connection::client_context::ClientContext;
use mssql_tds::connection::tds_client::{ExecuteOptions, ResultSet, StatementResult, TdsClient};
use mssql_tds::connection_provider::tds_connection_provider::TdsConnectionProvider;
use mssql_tds::core::{CancelHandle, EncryptionSetting};
use mssql_tds::datatypes::column_values::ColumnValues;
use mssql_tds::datatypes::sqldatatypes::TdsDataType;
use mssql_tds::error::Error;
use tokio::sync::{Mutex, watch};

use super::postgres::{MAX_CELL_CHARS, ROWS_PER_EVENT, clip};
use super::roles::RoleStore;
use super::roles_admin;
use super::sqlserver_backup::ServerBackups;
use super::sqlserver_edit::{self, Shapes};
use super::sqlserver_structure;
use super::sqlserver_value::text;
use super::{
    Change, ColumnDefinition, ColumnType, DbError, Engine, ErrorKind, EventSink, Node, NodeRef,
    Profile, QueryEvent, ReadItem, Result, RowSink, SchemaDiagram, ScriptSink, Session, SslMode,
    StatsSnapshot, TableColumns, TableData, TableRef, TableStructure,
};
use super::{
    sqlserver_diagram, sqlserver_export, sqlserver_import, sqlserver_plan, sqlserver_profile,
};
use crate::import::{ImportData, Imported, Statement};
use crate::ssh::{Forward, SshAccess, Tunnel};
use crate::tsql::{self, Batch};

const CONNECT_TIMEOUT_SECS: u32 = 15;
const APP_NAME: &str = "Teiu Studio";

const READ_ONLY_STATEMENTS: &str =
    "This connection is read-only: only queries and USE statements run";

mod code {
    pub const DEADLOCK_VICTIM: u32 = 1205;
    pub const DATABASE_READ_ONLY: u32 = 3906;
    pub const CANNOT_OPEN_DATABASE: u32 = 4060;
    pub const LOGIN_FAILED: u32 = 18456;
}

/// Turns a driver error into the app's error. None of them carries the password.
pub(super) fn db_error(error: Error) -> DbError {
    match error {
        Error::SqlServerError { diagnostics } => {
            let mut lines = diagnostics.errors.iter().map(|e| {
                format!(
                    "ERROR {} (level {}, state {}): {}",
                    e.number, e.class, e.state, e.message
                )
            });
            let kind = if diagnostics
                .errors
                .iter()
                .any(|e| e.number == code::DATABASE_READ_ONLY)
            {
                ErrorKind::ReadOnly
            } else {
                ErrorKind::Sql
            };
            let mut error = DbError::new(kind, lines.next().unwrap_or_default());
            let rest: Vec<String> = lines.collect();
            error.detail = (!rest.is_empty()).then(|| rest.join("\n"));
            error.line = diagnostics
                .errors
                .first()
                .and_then(|e| e.line_number)
                .and_then(|line| u32::try_from(line).ok())
                .filter(|&line| line > 0);
            error
        }
        Error::OperationCancelledError(_) => DbError::new(ErrorKind::Cancelled, "Query cancelled"),
        other => DbError::new(ErrorKind::Connection, other.to_string()),
    }
}

/// As [`db_error`], with the line counted from the start of the script.
pub(super) fn script_error(error: Error, batch: &Batch) -> DbError {
    let mut error = db_error(error);
    if matches!(error.kind, ErrorKind::Sql | ErrorKind::ReadOnly) {
        error.line = Some(batch.line + error.line.unwrap_or(1) - 1);
    }
    error
}

/// Times a catalog read is sent before its deadlock is reported.
const CATALOG_ATTEMPTS: u32 = 3;

/// How long to wait before sending a catalog read again, after `attempt` of them.
/// Only a deadlock is worth it: the server picked this read to end one.
fn retry_after(error: &Error, attempt: u32) -> Option<Duration> {
    let Error::SqlServerError { diagnostics } = error else {
        return None;
    };
    let deadlock = diagnostics
        .errors
        .iter()
        .any(|e| e.number == code::DEADLOCK_VICTIM);
    (deadlock && attempt < CATALOG_ATTEMPTS).then(|| Duration::from_millis(50 * u64::from(attempt)))
}

/// What to check after a failed connection. The texts are fixed.
fn connection_hint(error: &Error) -> &'static str {
    if let Error::SqlServerError { diagnostics } = error {
        let has = |number| diagnostics.errors.iter().any(|e| e.number == number);
        if has(code::CANNOT_OPEN_DATABASE) {
            return "Check the database name.";
        }
        if has(code::LOGIN_FAILED) {
            return "Check the user and the password.";
        }
    }
    let message = format!("{error:?}").to_ascii_lowercase();
    if message.contains("certificate") || message.contains("tls") || message.contains("ssl") {
        "Check the encryption option, and the server certificate or Trust server certificate."
    } else {
        "Check the server, the port and the encryption option."
    }
}

/// A connection, with the local port that carries it through the tunnel.
pub(super) struct Link {
    pub(super) client: TdsClient,
    _forward: Option<Forward>,
}

impl Link {
    /// Runs one request and reads all it returns, as text.
    pub(super) async fn rows(
        &mut self,
        sql: &str,
    ) -> std::result::Result<Vec<Vec<Option<String>>>, Error> {
        let mut rows = Vec::new();
        let result = async {
            let mut result = self.client.execute(sql.to_owned(), ()).await?;
            loop {
                match result {
                    StatementResult::Rows => {
                        while let Some(row) = self.client.next_row().await? {
                            rows.push(row.iter().map(|v| text(v, usize::MAX)).collect());
                        }
                    }
                    StatementResult::NoRows { .. } => {}
                    StatementResult::End => return Ok(()),
                }
                result = self.client.advance().await?;
            }
        }
        .await;
        let closed = self.client.close_query().await;
        result.and(closed)?;
        Ok(rows)
    }

    /// As [`Link::rows`], for the app's own reads of the catalog, which DDL
    /// running meanwhile can deadlock with: they are sent again. Never for what
    /// the user typed, nor inside a transaction, which a deadlock ends.
    pub(super) async fn catalog_rows(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        let mut attempt = 1;
        loop {
            let error = match self.rows(sql).await {
                Ok(rows) => return Ok(rows),
                Err(error) => error,
            };
            let Some(wait) = retry_after(&error, attempt) else {
                return Err(db_error(error));
            };
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    pub(super) async fn run(&mut self, sql: &str) -> Result<()> {
        self.rows(sql).await.map(drop).map_err(db_error)
    }

    async fn in_transaction(&mut self) -> Result<bool> {
        let rows = self.rows("SELECT @@TRANCOUNT").await.map_err(db_error)?;
        Ok(first(&rows) != "0")
    }

    fn is_dead(&self) -> bool {
        self.client.is_connection_dead()
    }
}

fn first(rows: &[Vec<Option<String>>]) -> &str {
    rows.first()
        .and_then(|row| row.first())
        .and_then(Option::as_deref)
        .unwrap_or_default()
}

/// A string literal. T-SQL reads nothing but a doubled quote as special.
pub(super) fn literal(value: &str) -> String {
    format!("N'{}'", value.replace('\'', "''"))
}

pub(super) fn quote(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// The server and the instance of a host written as `server\instance`.
fn instance_of(host: &str) -> (&str, Option<&str>) {
    match host.split_once('\\') {
        Some((server, instance)) => (server, Some(instance).filter(|i| !i.is_empty())),
        None => (host, None),
    }
}

/// How each of the app's SSL modes is read for SQL Server: the encryption, and
/// whether the server's certificate is taken without checking it. The modes
/// keep their order of strength.
fn encryption(ssl: SslMode) -> (EncryptionSetting, bool) {
    match ssl {
        // Optional: the sign-in is encrypted, the data only if the server insists.
        SslMode::Off => (EncryptionSetting::PreferOff, false),
        // Mandatory, trusting the server's certificate.
        SslMode::Prefer => (EncryptionSetting::On, true),
        // Mandatory.
        SslMode::Require => (EncryptionSetting::On, false),
        SslMode::VerifyFull => (EncryptionSetting::Strict, false),
    }
}

/// Everything needed to open one more connection.
struct Server {
    profile: Profile,
    password: String,
    /// Carries every connection to the server, and closes with the session.
    tunnel: Option<Tunnel>,
}

impl Server {
    pub(super) async fn open(&self, database: &str) -> Result<Link> {
        let profile = &self.profile;
        let (host, instance) = instance_of(&profile.host);
        let forward = match &self.tunnel {
            // The port of an instance is asked for by UDP, which no tunnel carries.
            Some(_) if instance.is_some() => {
                return Err(DbError::other(
                    "A named instance cannot be reached through an SSH tunnel. Leave the instance name empty and give its port",
                ));
            }
            Some(tunnel) => Some(tunnel.forward_once(host, profile.port).await?),
            None => None,
        };
        let source = match (&forward, instance) {
            (Some(forward), _) => format!(
                "tcp:{},{}",
                forward.address().ip(),
                forward.address().port()
            ),
            (None, Some(instance)) => format!("tcp:{host}\\{instance}"),
            (None, None) => format!("tcp:{host},{}", profile.port),
        };
        let mut context = ClientContext::default();
        context.user_name = profile.user.clone();
        context.password = self.password.clone();
        context.database = database.to_owned();
        context.application_name = APP_NAME.to_owned();
        context.connect_timeout = CONNECT_TIMEOUT_SECS;
        // Reconnecting on its own would drop an open transaction unnoticed.
        context.connect_retry_count = 0;
        // The tunnel's port takes a single connection.
        context.multi_subnet_failover = Some(false);
        let (mode, trust) = encryption(profile.ssl);
        context.encryption_options.mode = mode;
        context.encryption_options.trust_server_certificate = trust;
        if forward.is_some() {
            // The certificate names the server, not this computer.
            context.encryption_options.host_name_in_cert = Some(host.to_owned());
            context.login_server_name = Some(host.to_owned());
        }
        let client = TdsConnectionProvider {}
            .create_client(context, &source, None)
            .await
            .map_err(|error| {
                if let Some(failure) = forward.as_ref().and_then(Forward::failure) {
                    return failure;
                }
                let hint = connection_hint(&error);
                let mut error = db_error(error);
                error.kind = ErrorKind::Connection;
                error.line = None;
                error.hint = Some(hint.to_owned());
                error
            })?;
        Ok(Link {
            client,
            _forward: forward,
        })
    }
}

/// Runs a batch, passing what it returns to `sink`. Rows past the limit are read
/// and discarded, as cancelling instead could undo a write.
pub(super) async fn stream(
    link: &mut Link,
    sql: &str,
    limit: usize,
    cancel: &CancelHandle,
    sink: EventSink<'_>,
) -> std::result::Result<(), Error> {
    let client = &mut link.client;
    let result = async {
        let options = ExecuteOptions::new().cancel(cancel);
        let mut result = client.execute(sql.to_owned(), options).await?;
        loop {
            match result {
                StatementResult::Rows => emit_rows(client, limit, sink).await?,
                StatementResult::NoRows { rows_affected, .. } => {
                    if let Some(affected) = rows_affected {
                        sink(QueryEvent::StatementEnd {
                            affected,
                            truncated: false,
                            clipped: false,
                        });
                    }
                }
                StatementResult::End => return Ok(()),
            }
            result = client.advance().await?;
        }
    }
    .await;
    // Reads what is left, so the connection takes the next request.
    let closed = client.close_query().await;
    result.and(closed)
}

async fn emit_rows(
    client: &mut TdsClient,
    limit: usize,
    sink: EventSink<'_>,
) -> std::result::Result<(), Error> {
    sink(QueryEvent::Columns {
        names: client
            .get_metadata()
            .iter()
            .map(|c| c.column_name.clone())
            .collect(),
    });
    // Which columns SQL inserts write as `0x…` and not as text.
    let binary: Vec<usize> = client
        .get_metadata()
        .iter()
        .enumerate()
        .filter(|(_, column)| {
            matches!(
                column.data_type,
                TdsDataType::Binary
                    | TdsDataType::VarBinary
                    | TdsDataType::BigBinary
                    | TdsDataType::BigVarBinary
                    | TdsDataType::Image
                    | TdsDataType::Udt
            )
        })
        .map(|(at, _)| at)
        .collect();
    if !binary.is_empty() {
        sink(QueryEvent::BinaryColumns { columns: binary });
    }
    let mut rows = Vec::new();
    let mut count = 0;
    let (mut truncated, mut clipped) = (false, false);
    let outcome = loop {
        let row: Vec<ColumnValues> = match client.next_row().await {
            Ok(Some(row)) => row,
            Ok(None) => break Ok(()),
            Err(error) => break Err(error),
        };
        if count >= limit {
            truncated = true;
            continue;
        }
        let cells = row
            .iter()
            .map(|value| {
                text(value, MAX_CELL_CHARS).map(|value| {
                    let (value, cut) = clip(&value);
                    clipped |= cut;
                    value
                })
            })
            .collect();
        rows.push(cells);
        count += 1;
        if rows.len() >= ROWS_PER_EVENT {
            sink(QueryEvent::Rows {
                rows: std::mem::take(&mut rows),
            });
        }
    };
    if !rows.is_empty() {
        sink(QueryEvent::Rows { rows });
    }
    outcome?;
    sink(QueryEvent::StatementEnd {
        affected: count as u64,
        truncated,
        clipped,
    });
    Ok(())
}

fn refused(line: u32) -> DbError {
    let mut error = DbError::new(ErrorKind::ReadOnly, READ_ONLY_STATEMENTS);
    error.line = Some(line);
    error
}

fn busy() -> DbError {
    DbError::new(ErrorKind::Busy, "A query is already running")
}

fn unavailable() -> DbError {
    DbError::other("This is not available for {0} yet").arg(Engine::SqlServer.name())
}

/// Why the jobs cannot be listed, from the server's engine edition and whether
/// the user may read them in `msdb`.
fn no_jobs(edition: Option<&str>, may_read: Option<&str>) -> Option<&'static str> {
    // Express, Azure SQL Database, Synapse, Azure SQL Edge and Fabric.
    if matches!(edition, Some("4" | "5" | "6" | "9" | "11" | "12")) {
        return Some("This server has no SQL Server Agent");
    }
    (may_read != Some("1")).then_some("No permission to see the jobs in msdb")
}

fn folder(label: &str, icon: &'static str, kind: &str, parent: &NodeRef) -> Node {
    Node {
        label: label.to_owned(),
        icon,
        dir: true,
        expandable: true,
        node: NodeRef {
            kind: kind.to_owned(),
            ..parent.clone()
        },
    }
}

fn leaf(label: String, icon: &'static str, parent: &NodeRef) -> Node {
    Node {
        node: NodeRef {
            kind: "leaf".into(),
            name: Some(label.clone()),
            ..parent.clone()
        },
        label,
        icon,
        dir: false,
        expandable: false,
    }
}

/// The type of `c`, a row of `sys.columns` or `sys.parameters`, with its size.
pub(super) fn type_of(database: &str) -> String {
    format!(
        "(SELECT t.name + CASE \
           WHEN t.name IN ('varchar', 'char', 'varbinary', 'binary') \
             THEN '(' + IIF(c.max_length = -1, 'max', CONVERT(varchar(11), c.max_length)) + ')' \
           WHEN t.name IN ('nvarchar', 'nchar') \
             THEN '(' + IIF(c.max_length = -1, 'max', CONVERT(varchar(11), c.max_length / 2)) + ')' \
           WHEN t.name IN ('decimal', 'numeric') \
             THEN '(' + CONVERT(varchar(11), c.precision) + ',' + CONVERT(varchar(11), c.scale) + ')' \
           ELSE '' END \
         FROM {database}.sys.types t WHERE t.user_type_id = c.user_type_id)"
    )
}

pub struct SqlServerSession {
    server: Server,
    /// The editor's connection. It keeps transactions and settings between runs.
    query: Mutex<Link>,
    /// Stops what the editor runs.
    running: StdMutex<Option<CancelHandle>>,
    writable: AtomicBool,
    /// Seconds a run of a batch may take.
    timeout: StdMutex<Option<u32>>,
    cancel_asked: AtomicBool,
    /// Stops what the planner runs, on a connection of its own.
    planning: StdMutex<Option<CancelHandle>>,
    /// Browsing never waits on the editor. Opened when first needed.
    catalog: Mutex<Option<Link>>,
    /// The tables the editor loaded.
    shapes: Shapes,
    /// The last review of the users screen.
    pub(super) role_plan: roles_admin::Kept,
}

fn locked<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl SqlServerSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`SqlServerSession::connect_with`].
    pub async fn connect(profile: Profile, password: String) -> Result<Self> {
        Self::connect_with(profile, password, &SshAccess::default()).await
    }

    pub async fn connect_with(profile: Profile, password: String, ssh: &SshAccess) -> Result<Self> {
        let tunnel = match &profile.ssh {
            Some(settings) => Some(Tunnel::open(settings, ssh).await?),
            None => None,
        };
        let server = Server {
            profile,
            password,
            tunnel,
        };
        let link = server.open(&server.profile.database).await?;
        Ok(Self {
            query: Mutex::new(link),
            writable: AtomicBool::new(!server.profile.opens_read_only()),
            server,
            running: Default::default(),
            timeout: Default::default(),
            cancel_asked: Default::default(),
            planning: Default::default(),
            catalog: Default::default(),
            shapes: Default::default(),
            role_plan: Default::default(),
        })
    }

    /// A connection of its own for the users screen.
    pub(super) async fn open_admin(&self) -> Result<Link> {
        self.server.open(&self.server.profile.database).await
    }

    /// A connection of its own on `master`, to work on whole databases.
    pub(super) async fn open_master(&self) -> Result<Link> {
        self.server.open("master").await
    }

    /// Drops the connections that were on `database`, whose sessions were closed.
    pub(super) async fn renew(&self, database: &str) {
        self.catalog.lock().await.take();
        let Ok(mut link) = self.query.try_lock() else {
            return;
        };
        if link.client.database().eq_ignore_ascii_case(database)
            && let Ok(fresh) = self.server.open(database).await
        {
            *link = fresh;
        }
    }

    /// Runs a read of the app's own.
    pub(super) async fn catalog(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
        let mut slot = self.catalog.lock().await;
        if slot.as_ref().is_none_or(Link::is_dead) {
            *slot = Some(self.server.open(&self.server.profile.database).await?);
        }
        let link = slot.as_mut().expect("opened above");
        link.catalog_rows(sql).await
    }

    /// The database the editor is on, which `USE` may have changed.
    fn current_database(&self) -> String {
        self.query
            .try_lock()
            .map(|link| link.client.database().to_owned())
            .ok()
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.server.profile.database.clone())
    }

    /// The first column of a catalog query as leaves of the tree.
    async fn leaves(&self, sql: &str, icon: &'static str, parent: &NodeRef) -> Result<Vec<Node>> {
        let rows = self.catalog(sql).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .map(|label| leaf(label, icon, parent))
            .collect())
    }

    /// The names of the Agent's jobs, or why they cannot be listed.
    async fn jobs(&self, parent: &NodeRef) -> Result<Vec<Node>> {
        let rows = self
            .catalog(
                "SELECT CONVERT(int, SERVERPROPERTY('EngineEdition')), \
                 HAS_PERMS_BY_NAME('msdb.dbo.sysjobs_view', 'OBJECT', 'SELECT')",
            )
            .await?;
        let column = |at: usize| rows.first().and_then(|row| row.get(at)?.as_deref());
        if let Some(reason) = no_jobs(column(0), column(1)) {
            return Err(DbError::other(reason));
        }
        // The view shows each user the jobs their role in msdb lets them see.
        let sql = "SELECT name FROM msdb.dbo.sysjobs_view ORDER BY name";
        self.leaves(sql, "clock", parent).await
    }

    fn check_writable(&self) -> Result<()> {
        if self.writable.load(Ordering::SeqCst) {
            return Ok(());
        }
        Err(DbError::new(
            ErrorKind::ReadOnly,
            "This connection is read-only",
        ))
    }

    /// Reads the `select` columns of every row, on a connection of its own.
    /// `then` is passed on after the column names.
    async fn read_columns(
        &self,
        select: &str,
        schema: &str,
        table: &str,
        then: Option<ReadItem>,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.server.open(&self.server.profile.database).await?;
        let sql = format!("SELECT {select} FROM {}.{}", quote(schema), quote(table));
        let client = &mut link.client;
        if client.execute(sql, ()).await.map_err(db_error)? != StatementResult::Rows {
            return Err(DbError::other("The table returned no columns"));
        }
        sink(ReadItem::Columns(
            client
                .get_metadata()
                .iter()
                .map(|c| c.column_name.clone())
                .collect(),
        ))?;
        if let Some(then) = then {
            sink(then)?;
        }
        while let Some(row) = client.next_row().await.map_err(db_error)? {
            // Dropping the connection stops the server from sending the rest.
            if *cancel.borrow() {
                return Err(DbError::new(ErrorKind::Cancelled, "Export cancelled"));
            }
            let cells = row.iter().map(|v| text(v, usize::MAX)).collect();
            sink(ReadItem::Row(cells))?;
        }
        client.close_query().await.map_err(db_error)
    }

    /// Runs one batch once, stopping it at the query timeout.
    async fn timed(
        &self,
        link: &mut Link,
        batch: &Batch,
        limit: usize,
        sink: EventSink<'_>,
    ) -> Result<()> {
        let read_only = !self.writable.load(Ordering::SeqCst);
        let handle = CancelHandle::new();
        let running = handle.child_handle();
        *locked(&self.running) = Some(handle);
        // Asked before the handle was there to hear it.
        if self.cancel_asked.load(Ordering::SeqCst) {
            running.cancel();
        }
        if read_only {
            link.run("BEGIN TRANSACTION").await?;
        }
        let seconds = *locked(&self.timeout);
        let mut expired = false;
        let result = {
            let mut work = pin!(stream(link, &batch.sql, limit, &running, sink));
            match seconds {
                None => work.await,
                Some(seconds) => tokio::select! {
                    result = &mut work => result,
                    () = tokio::time::sleep(Duration::from_secs(seconds.into())) => {
                        expired = true;
                        if let Some(handle) = locked(&self.running).as_ref() {
                            handle.cancel();
                        }
                        work.await
                    }
                },
            }
        };
        locked(&self.running).take();
        let mut result = result.map_err(|e| script_error(e, batch));
        // Some cancelled batches end as if complete.
        let stopped = expired || self.cancel_asked.load(Ordering::SeqCst);
        if stopped && result.is_ok() && read_only {
            result = Err(DbError::new(ErrorKind::Cancelled, "Query cancelled"));
        }
        if read_only {
            // Whatever the batch did is undone. A connection that cannot say so
            // is dropped, which undoes it too.
            let undone = link.run("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
            if undone.is_err() {
                link.client.mark_connection_dead();
            }
            result = result.and(undone);
        }
        result.map_err(|mut error| {
            if expired && error.kind == ErrorKind::Cancelled {
                error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
            }
            error
        })
    }
}

#[async_trait]
impl Session for SqlServerSession {
    fn engine(&self) -> Engine {
        Engine::SqlServer
    }

    fn server_backups(&self) -> Option<&dyn ServerBackups> {
        Some(self)
    }

    fn roles(&self) -> Option<&dyn RoleStore> {
        Some(self)
    }

    async fn children(&self, at: &NodeRef) -> Result<Vec<Node>> {
        let database = at.database.as_deref().unwrap_or("");
        let db = quote(database);
        let schema = literal(at.schema.as_deref().unwrap_or(""));
        let name = literal(at.name.as_deref().unwrap_or(""));
        // The objects of one kind in the node's schema.
        let of_schema = |view: &str, filter: &str| {
            format!(
                "SELECT o.name FROM {db}.sys.{view} o \
                 JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = {schema}{filter} ORDER BY o.name"
            )
        };
        // The parts of one table or view.
        let of_table = |view: &str, key: &str, filter: &str| {
            format!(
                "SELECT x.name FROM {db}.sys.{view} x \
                 JOIN {db}.sys.objects o ON o.object_id = x.{key} \
                 JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                 WHERE s.name = {schema} AND o.name = {name}{filter} ORDER BY x.name"
            )
        };
        Ok(match at.kind.as_str() {
            "server" => vec![
                folder("Databases", "database", "databases", at),
                folder("Security", "lock", "security", at),
                folder("SQL Server Agent jobs", "clock", "jobs", at),
            ],
            "security" => vec![folder("Logins", "role", "logins", at)],
            "jobs" => self.jobs(at).await?,
            "databases" => {
                // The system databases are left out, but not the one connected to.
                let sql = format!(
                    "SELECT name FROM sys.databases \
                     WHERE state = 0 AND (database_id > 4 OR name = {}) ORDER BY name",
                    literal(&self.server.profile.database)
                );
                self.catalog(&sql)
                    .await?
                    .into_iter()
                    .filter_map(|row| row.into_iter().next().flatten())
                    .map(|database| Node {
                        node: NodeRef {
                            kind: "database".into(),
                            database: Some(database.clone()),
                            ..Default::default()
                        },
                        label: database,
                        icon: "database",
                        dir: false,
                        expandable: true,
                    })
                    .collect()
            }
            "logins" => {
                let sql = "SELECT name FROM sys.server_principals \
                           WHERE type IN ('S', 'U', 'G') AND name NOT LIKE '##%' ORDER BY name";
                self.leaves(sql, "role", at).await?
            }
            "database" => vec![
                folder("Schemas", "schema", "schemas", at),
                folder("Users", "role", "users", at),
            ],
            "users" => {
                let sql = format!(
                    "SELECT name FROM {db}.sys.database_principals \
                     WHERE type IN ('S', 'U', 'G') \
                     AND name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest') ORDER BY name"
                );
                self.leaves(&sql, "role", at).await?
            }
            "schemas" => {
                // Those from 16384 on belong to the fixed database roles.
                let sql = format!(
                    "SELECT name FROM {db}.sys.schemas WHERE schema_id < 16384 \
                     AND name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest') ORDER BY name"
                );
                self.catalog(&sql)
                    .await?
                    .into_iter()
                    .filter_map(|row| row.into_iter().next().flatten())
                    .map(|schema| Node {
                        node: NodeRef {
                            kind: "schema".into(),
                            schema: Some(schema.clone()),
                            ..at.clone()
                        },
                        label: schema,
                        icon: "schema",
                        dir: false,
                        expandable: true,
                    })
                    .collect()
            }
            "schema" => vec![
                folder("Tables", "table", "tables", at),
                folder("Views", "view", "views", at),
                folder("Stored procedures", "function", "procedures", at),
                folder("Functions", "function", "functions", at),
                folder("Sequences", "sequence", "sequences", at),
                folder("Synonyms", "table", "synonyms", at),
                folder("Types", "type", "types", at),
            ],
            "tables" | "views" => {
                let (view, kind, icon) = match at.kind.as_str() {
                    "tables" => ("tables", "table", "table"),
                    _ => ("views", "view", "view"),
                };
                self.catalog(&of_schema(view, " AND o.is_ms_shipped = 0"))
                    .await?
                    .into_iter()
                    .filter_map(|row| row.into_iter().next().flatten())
                    .map(|table| Node {
                        node: NodeRef {
                            kind: kind.into(),
                            name: Some(table.clone()),
                            ..at.clone()
                        },
                        label: table,
                        icon,
                        dir: false,
                        expandable: true,
                    })
                    .collect()
            }
            "procedures" | "functions" => {
                let types = match at.kind.as_str() {
                    "procedures" => "'P', 'PC', 'X'",
                    _ => "'FN', 'IF', 'TF', 'FS', 'FT'",
                };
                let parameter_type = type_of(&db);
                let sql = format!(
                    "SELECT o.name + '(' + ISNULL(STUFF((\
                       SELECT ', ' + {parameter_type} FROM {db}.sys.parameters c \
                       WHERE c.object_id = o.object_id AND c.parameter_id > 0 \
                       ORDER BY c.parameter_id FOR XML PATH(''), TYPE).value('.', 'nvarchar(max)'), \
                       1, 2, ''), '') + ')' \
                     FROM {db}.sys.objects o \
                     JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                     WHERE s.name = {schema} AND o.type IN ({types}) AND o.is_ms_shipped = 0 \
                     ORDER BY o.name"
                );
                self.leaves(&sql, "function", at).await?
            }
            "sequences" => {
                self.leaves(&of_schema("sequences", ""), "sequence", at)
                    .await?
            }
            "synonyms" => self.leaves(&of_schema("synonyms", ""), "table", at).await?,
            "types" => {
                let sql = of_schema("types", " AND o.is_user_defined = 1");
                self.leaves(&sql, "type", at).await?
            }
            "table" => vec![
                folder("Columns", "column", "columns", at),
                folder("Constraints", "constraint", "constraints", at),
                folder("Indexes", "index", "indexes", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "view" => vec![
                folder("Columns", "column", "columns", at),
                folder("Indexes", "index", "indexes", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "columns" => {
                let data_type = type_of(&db);
                let sql = format!(
                    "SELECT c.name + ' : ' + {data_type}, \
                       CASE WHEN EXISTS (SELECT 1 FROM {db}.sys.indexes i \
                         JOIN {db}.sys.index_columns k \
                           ON k.object_id = i.object_id AND k.index_id = i.index_id \
                         WHERE i.is_primary_key = 1 AND k.object_id = c.object_id \
                           AND k.column_id = c.column_id) THEN 1 ELSE 0 END \
                     FROM {db}.sys.columns c \
                     JOIN {db}.sys.objects o ON o.object_id = c.object_id \
                     JOIN {db}.sys.schemas s ON s.schema_id = o.schema_id \
                     WHERE s.name = {schema} AND o.name = {name} ORDER BY c.column_id"
                );
                self.catalog(&sql)
                    .await?
                    .into_iter()
                    .map(|row| {
                        let icon = if row[1].as_deref() == Some("1") {
                            "key"
                        } else {
                            "column"
                        };
                        leaf(row[0].clone().unwrap_or_default(), icon, at)
                    })
                    .collect()
            }
            "constraints" => {
                let sql = of_table(
                    "objects",
                    "parent_object_id",
                    " AND x.type IN ('PK', 'UQ', 'F', 'C', 'D')",
                );
                self.leaves(&sql, "constraint", at).await?
            }
            "indexes" => {
                let sql = of_table("indexes", "object_id", " AND x.name IS NOT NULL");
                self.leaves(&sql, "index", at).await?
            }
            "triggers" => {
                let sql = of_table("triggers", "parent_id", "");
                self.leaves(&sql, "trigger", at).await?
            }
            other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
        })
    }

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let mut link = self.query.try_lock().map_err(|_| busy())?;
        // Reconnecting silently would drop an open transaction, so ask the user to.
        if link.is_dead() {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        let batches = tsql::batches(sql);
        if !self.writable.load(Ordering::SeqCst) {
            // Nothing runs unless all of it may.
            for batch in &batches {
                if let Err(line) = tsql::reads_only(&batch.sql) {
                    return Err(refused(batch.line + line - 1));
                }
            }
        }
        self.cancel_asked.store(false, Ordering::SeqCst);
        for batch in &batches {
            for _ in 0..batch.repeat {
                if self.cancel_asked.load(Ordering::SeqCst) {
                    let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
                    error.line = Some(batch.line);
                    return Err(error);
                }
                self.timed(&mut link, batch, limit, &mut *sink).await?;
            }
        }
        Ok(())
    }

    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value> {
        let handle = CancelHandle::new();
        let running = handle.child_handle();
        {
            let mut planning = locked(&self.planning);
            if planning.is_some() {
                return Err(busy());
            }
            *planning = Some(handle);
        }
        let seconds = *locked(&self.timeout);
        let mut expired = false;
        let result = async {
            let mut link = self.server.open(&self.current_database()).await?;
            let mut work = pin!(sqlserver_plan::explain(&mut link, sql, &running, sent));
            match seconds {
                None => work.await,
                Some(seconds) => tokio::select! {
                    result = &mut work => result,
                    () = tokio::time::sleep(Duration::from_secs(seconds.into())) => {
                        expired = true;
                        if let Some(handle) = locked(&self.planning).as_ref() {
                            handle.cancel();
                        }
                        work.await
                    }
                },
            }
        }
        .await;
        locked(&self.planning).take();
        result.map_err(|mut error| {
            if expired && error.kind == ErrorKind::Cancelled {
                error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
            }
            error
        })
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        sqlserver_profile::snapshot(self).await
    }

    async fn cancel(&self) -> Result<()> {
        if let Some(handle) = locked(&self.planning).as_ref() {
            handle.cancel();
        }
        // Nothing to stop when the editor is idle.
        if self.query.try_lock().is_ok() {
            return Ok(());
        }
        self.cancel_asked.store(true, Ordering::SeqCst);
        if let Some(handle) = locked(&self.running).as_ref() {
            handle.cancel();
        }
        Ok(())
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.server.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let mut link = self.query.try_lock().map_err(|_| busy())?;
        if !writable && self.writable.load(Ordering::SeqCst) {
            if !link.is_dead() && link.in_transaction().await? {
                return Err(DbError::new(
                    ErrorKind::Busy,
                    "Commit or roll back the open transaction before disabling writing",
                ));
            }
            // A fresh connection, free of whatever the writable runs set.
            *link = self.server.open(&self.server.profile.database).await?;
        }
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()> {
        // Kept on this side: the server has no limit for a session.
        *locked(&self.timeout) = seconds;
        Ok(())
    }

    async fn can_close(&self) -> bool {
        match self.query.try_lock() {
            Ok(mut link) => link.is_dead() || matches!(link.in_transaction().await, Ok(false)),
            Err(_) => false,
        }
    }

    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>> {
        let (database, schema, table) = tsql::name_parts(table);
        let database = quote(&database.unwrap_or_else(|| self.current_database()));
        let schema = schema.map(|s| quote(&s)).unwrap_or_default();
        let name = literal(&format!("{database}.{schema}.{}", quote(&table)));
        let sql = format!(
            "SELECT SUM(rows) FROM {database}.sys.partitions \
             WHERE object_id = OBJECT_ID({name}, 'U') AND index_id IN (0, 1)"
        );
        Ok(first(&self.catalog(&sql).await?).parse().ok())
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let database = quote(&self.server.profile.database);
        let data_type = type_of(&database);
        let sql = format!(
            "SELECT s.name, o.name, c.name, {data_type}, IIF(o.type = 'V', 1, 0) \
             FROM {database}.sys.columns c \
             JOIN {database}.sys.objects o ON o.object_id = c.object_id \
             JOIN {database}.sys.schemas s ON s.schema_id = o.schema_id \
             WHERE o.type IN ('U', 'V') AND o.is_ms_shipped = 0 \
             ORDER BY s.name, o.name, c.column_id"
        );
        let mut tables: Vec<TableColumns> = Vec::new();
        for row in self.catalog(&sql).await? {
            let mut fields = row.into_iter().map(Option::unwrap_or_default);
            let mut field = || fields.next().unwrap_or_default();
            let (schema, table, name, data_type, view) =
                (field(), field(), field(), field(), field());
            if tables
                .last()
                .is_none_or(|t| t.schema != schema || t.table != table)
            {
                tables.push(TableColumns {
                    schema,
                    table,
                    view: view == "1",
                    columns: Vec::new(),
                });
            }
            if let Some(last) = tables.last_mut() {
                last.columns.push(ColumnType { name, data_type });
            }
        }
        Ok(tables)
    }

    async fn table_rows(&self, table: &TableRef, filter: &str, limit: usize) -> Result<TableData> {
        let mut link = self.server.open(&table.database).await?;
        let (data, shape) = sqlserver_edit::read(&mut link, table, filter, limit).await?;
        self.shapes.remember(table, shape);
        Ok(data)
    }

    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
        sqlserver_edit::statements(&self.shapes.review(table)?, table, changes)
    }

    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let shape = self.shapes.reviewed(table)?;
        let mut link = self.server.open(&table.database).await?;
        sqlserver_edit::apply(&mut link, table, &shape, changes, sent).await
    }

    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure> {
        sqlserver_structure::read(self, table).await
    }

    async fn schema_diagram(&self, database: &str, schema: &str) -> Result<SchemaDiagram> {
        sqlserver_diagram::read(self, database, schema).await
    }

    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String> {
        sqlserver_structure::add_column(table, column)
    }

    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let mut link = self.server.open(&table.database).await?;
        sqlserver_structure::run(&mut link, table, column, sent).await
    }

    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        self.read_columns("*", schema, table, None, sink, cancel)
            .await
    }

    async fn read_table_for_inserts(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let plan = sqlserver_export::insert_plan(self, schema, table).await?;
        let columns = ReadItem::InsertColumns {
            binary: plan.binary,
            utc: false,
            needs_names: plan.needs_names,
            identity: plan.identity,
        };
        self.read_columns(&plan.select, schema, table, Some(columns), sink, cancel)
            .await
    }

    async fn irreversible(&self, statements: &[Statement]) -> Result<Vec<usize>> {
        Ok(sqlserver_import::irreversible(statements))
    }

    async fn import(&self, data: &ImportData, cancel: watch::Receiver<bool>) -> Result<Imported> {
        if !self.writable() {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        // A connection of its own, so a script cannot reach the editor's, and
        // closing it rolls back whatever was not committed.
        let mut link = self.server.open(&self.server.profile.database).await?;
        sqlserver_import::import(&mut link, data, cancel).await
    }

    async fn release(&self) -> Result<Release> {
        let rows = self
            .catalog(
                "SELECT CONVERT(varchar(32), SERVERPROPERTY('ProductVersion')), \
                        CONVERT(int, SERVERPROPERTY('EngineEdition'))",
            )
            .await?;
        let row = rows.first().map(Vec::as_slice).unwrap_or_default();
        let version = row
            .first()
            .and_then(|v| Version::parse(v.as_deref()?))
            .ok_or_else(|| DbError::other("The server did not say its version"))?;
        // Azure SQL Database, Synapse, Managed Instance and Fabric say 12 and are current.
        let hosted = matches!(
            row.get(1).and_then(|v| v.as_deref()),
            Some("5" | "6" | "8" | "11" | "12")
        );
        Ok(Release {
            version,
            product: if hosted {
                Product::AzureSql
            } else {
                Product::Own
            },
        })
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    /// Only for PostgreSQL's client tools.
    async fn forward(&self) -> Result<Option<Forward>> {
        Err(unavailable())
    }

    async fn create_database(&self, _: &str) -> Result<()> {
        Err(unavailable())
    }

    async fn drop_database(&self, _: &str) -> Result<()> {
        Err(unavailable())
    }
}

#[cfg(test)]
mod tests {
    use mssql_tds::error::SqlErrorInfo;

    use super::*;

    fn server_error(number: u32) -> Error {
        Error::from_sql_errors(vec![SqlErrorInfo {
            number,
            ..Default::default()
        }])
    }

    #[test]
    fn sends_a_deadlocked_catalog_read_again() {
        // Act
        let wait = retry_after(&server_error(code::DEADLOCK_VICTIM), 1);

        // Assert
        assert!(wait.is_some());
    }

    #[test]
    fn gives_up_a_catalog_read_that_keeps_deadlocking() {
        // Act
        let wait = retry_after(&server_error(code::DEADLOCK_VICTIM), CATALOG_ATTEMPTS);

        // Assert
        assert_eq!(wait, None);
    }

    #[test]
    fn reports_any_other_error_of_a_catalog_read_at_once() {
        // Act
        let wait = retry_after(&server_error(code::LOGIN_FAILED), 1);

        // Assert
        assert_eq!(wait, None);
    }

    #[test]
    fn says_an_express_server_has_no_agent() {
        // Act
        let reason = no_jobs(Some("4"), Some("1"));

        // Assert
        assert_eq!(reason, Some("This server has no SQL Server Agent"));
    }

    #[test]
    fn says_an_azure_sql_database_has_no_agent() {
        // Act
        let reason = no_jobs(Some("5"), None);

        // Assert
        assert_eq!(reason, Some("This server has no SQL Server Agent"));
    }

    #[test]
    fn says_the_user_may_not_see_the_jobs() {
        // Act
        let reason = no_jobs(Some("3"), Some("0"));

        // Assert
        assert_eq!(reason, Some("No permission to see the jobs in msdb"));
    }

    #[test]
    fn says_a_user_without_access_to_msdb_may_not_see_the_jobs() {
        // Act
        let reason = no_jobs(Some("2"), None);

        // Assert
        assert_eq!(reason, Some("No permission to see the jobs in msdb"));
    }

    #[test]
    fn lists_the_jobs_of_a_managed_instance() {
        // Act
        let reason = no_jobs(Some("8"), Some("1"));

        // Assert
        assert_eq!(reason, None);
    }

    #[test]
    fn separates_the_instance_from_the_server() {
        // Act
        let parts = instance_of(r"db.local\SQLEXPRESS");

        // Assert
        assert_eq!(parts, ("db.local", Some("SQLEXPRESS")));
    }

    #[test]
    fn checks_the_certificate_of_a_mandatory_connection() {
        // Act
        let (_, trust) = encryption(SslMode::Require);

        // Assert
        assert!(!trust);
    }
}
