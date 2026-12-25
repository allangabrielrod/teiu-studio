//! The MySQL session.
//!
//! A script is split here and sent one statement at a time, so `DELIMITER` works
//! and a read-only connection can look at each statement before the server does.

use crate::versions::{Feature, Product, Release, Version};
use std::io::ErrorKind as IoErrorKind;
use std::pin::pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use mysql_async::consts::{ColumnType as MyType, StatusFlags};
use mysql_async::prelude::Queryable;
use mysql_async::{Column, Conn, DriverError, OptsBuilder, Row, SslOpts, Value};
use rustls::RootCertStore;
use tokio::sync::{Mutex, watch};

use super::mysql_edit;
use super::mysql_import;
use super::mysql_plan;
use super::mysql_structure;
use super::postgres::{MAX_CELL_CHARS, ROWS_PER_EVENT, clip};
use super::roles::RoleStore;
use super::roles_admin;
use super::{
    Change, ColumnDefinition, ColumnType, DbError, Engine, ErrorKind, EventSink, Node, NodeRef,
    Profile, QueryEvent, ReadItem, Result, RowSink, SchemaDiagram, ScriptSink, Session, SslMode,
    StatsSnapshot, TableColumns, TableData, TableRef, TableStructure, mysql_diagram, mysql_profile,
};
use crate::import::{ImportData, Imported, Statement};
use crate::mysql_script;
use crate::ssh::{Forward, SshAccess, Tunnel};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The character set number of binary data.
const BINARY: u16 = 63;

const READ_ONLY_STATEMENTS: &str =
    "This connection is read-only: only SELECT, SHOW, DESCRIBE, EXPLAIN and USE statements run";

/// Schemas the server keeps for itself.
pub(super) const SYSTEM: &str = "('information_schema', 'mysql', 'performance_schema', 'sys')";

pub(super) mod code {
    pub const TOO_MANY_CONNECTIONS: u16 = 1040;
    pub const DATABASE_DENIED: u16 = 1044;
    pub const ACCESS_DENIED: u16 = 1045;
    pub const UNKNOWN_DATABASE: u16 = 1049;
    pub const SYNTAX: u16 = 1064;
    pub const HOST_NOT_ALLOWED: u16 = 1130;
    pub const SERVER_READ_ONLY: u16 = 1290;
    pub const NOT_PREPARABLE: u16 = 1295;
    pub const INTERRUPTED: u16 = 1317;
    pub const READ_ONLY_TRANSACTION: u16 = 1792;
    pub const EXECUTION_TIME: u16 = 3024;
    pub const SECURE_TRANSPORT: u16 = 3159;
}

/// Turns a driver error into the app's error. None of them carries the password.
pub(super) fn db_error(error: mysql_async::Error) -> DbError {
    let mysql_async::Error::Server(server) = &error else {
        let mut message = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            let cause_text = cause.to_string();
            if !message.contains(&cause_text) {
                message = format!("{message}: {cause_text}");
            }
            source = cause.source();
        }
        return DbError::new(ErrorKind::Connection, message);
    };
    let kind = match server.code {
        code::INTERRUPTED | code::EXECUTION_TIME => ErrorKind::Cancelled,
        code::READ_ONLY_TRANSACTION | code::SERVER_READ_ONLY => ErrorKind::ReadOnly,
        _ => ErrorKind::Sql,
    };
    DbError::new(
        kind,
        format!(
            "ERROR {} ({}): {}",
            server.code, server.state, server.message
        ),
    )
}

/// As [`db_error`], locating the statement in its script. Only a syntax error
/// says where in the statement it is.
pub(super) fn script_error(error: mysql_async::Error, statement: &Statement) -> DbError {
    let within = match &error {
        mysql_async::Error::Server(e) if e.code == code::SYNTAX => e
            .message
            .rsplit_once(" at line ")
            .and_then(|(_, line)| line.trim().parse::<u32>().ok()),
        _ => None,
    };
    let mut error = db_error(error);
    error.line = Some(statement.line + within.unwrap_or(1) - 1);
    error
}

/// What to check after a failed connection. The texts are fixed.
fn connection_hint(error: &mysql_async::Error) -> &'static str {
    let server = match error {
        mysql_async::Error::Server(e) => Some(e.code),
        _ => None,
    };
    let mut io = None;
    let mut message = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if let Some(cause) = cause.downcast_ref::<std::io::Error>() {
            io = Some(cause.kind());
        }
        message = format!("{message}: {cause}");
        source = cause.source();
    }
    match server {
        Some(code::ACCESS_DENIED) => "Check the user and the password.",
        Some(code::HOST_NOT_ALLOWED | code::SECURE_TRANSPORT) => {
            "Check the user, the SSL mode, and that the server accepts connections from this computer."
        }
        Some(code::UNKNOWN_DATABASE | code::DATABASE_DENIED) => "Check the database name.",
        Some(code::TOO_MANY_CONNECTIONS) => {
            "The server has too many connections. Close some and try again."
        }
        _ if message.contains("certificate")
            || message.contains("TLS")
            || message.contains("SSL") =>
        {
            "Check the SSL mode, and the server certificate if you use Verify identity."
        }
        _ if message.contains("failed to lookup address") => "Check the host name.",
        _ if io == Some(IoErrorKind::ConnectionRefused) => {
            "Check that the server is running and listening on this host and port."
        }
        _ if io == Some(IoErrorKind::TimedOut) => {
            "Check the host, the port, and that no firewall is blocking the connection."
        }
        _ => "Check the host, the port and the SSL mode.",
    }
}

/// `None` for no encryption. Verify identity trusts what the system trusts.
fn ssl_options(profile: &Profile) -> Option<SslOpts> {
    let unchecked = || {
        SslOpts::default()
            .with_danger_accept_invalid_certs(true)
            .with_danger_skip_domain_validation(true)
    };
    match profile.ssl {
        SslMode::Off => None,
        SslMode::Prefer | SslMode::Require => Some(unchecked()),
        SslMode::VerifyFull => {
            let mut usable = RootCertStore::empty();
            let roots = rustls_native_certs::load_native_certs()
                .certs
                .into_iter()
                // One certificate the library cannot read would refuse them all.
                .filter(|cert| usable.add(cert.clone()).is_ok())
                .map(|cert| cert.to_vec().into())
                .collect();
            Some(
                SslOpts::default()
                    .with_disable_built_in_roots(true)
                    .with_root_certs(roots)
                    // Through a tunnel the driver connects to 127.0.0.1.
                    .with_danger_tls_hostname_override(Some(profile.host.clone())),
            )
        }
    }
}

/// A connection, with the local port that carries it through the tunnel.
pub(super) struct Link {
    pub(super) conn: Conn,
    _forward: Option<Forward>,
}

/// Everything needed to open one more connection.
struct Server {
    profile: Profile,
    password: String,
    /// Carries every connection to the server, and closes with the session.
    tunnel: Option<Tunnel>,
}

impl Server {
    async fn attempt(&self, database: &str, ssl: Option<SslOpts>) -> Result<Link> {
        let profile = &self.profile;
        let forward = match &self.tunnel {
            Some(tunnel) => Some(tunnel.forward_once(&profile.host, profile.port).await?),
            None => None,
        };
        let (host, port) = match &forward {
            Some(forward) => (forward.address().ip().to_string(), forward.address().port()),
            None => (profile.host.clone(), profile.port),
        };
        let mut options = OptsBuilder::default()
            .ip_or_hostname(host)
            .tcp_port(port)
            .user(Some(profile.user.clone()))
            .db_name(Some(database.to_owned()).filter(|d| !d.is_empty()))
            // The driver would otherwise move to the server's local socket,
            // leaving TLS and the tunnel behind.
            .prefer_socket(false)
            .ssl_opts(ssl);
        if !self.password.is_empty() {
            options = options.pass(Some(self.password.clone()));
        }
        let failed = |error: mysql_async::Error| {
            let hint = connection_hint(&error);
            let mut error = db_error(error);
            error.kind = ErrorKind::Connection;
            error.hint = Some(hint.to_owned());
            error
        };
        let tunneled = |otherwise: DbError| {
            let tunnel = forward.as_ref().and_then(Forward::failure);
            tunnel.unwrap_or(otherwise)
        };
        let conn = match tokio::time::timeout(CONNECT_TIMEOUT, Conn::new(options)).await {
            Ok(Ok(conn)) => conn,
            Ok(Err(error)) => {
                // Told apart, so that Prefer can try again without encryption.
                let no_tls = matches!(
                    error,
                    mysql_async::Error::Driver(DriverError::NoClientSslFlagFromServer)
                );
                let mut error = tunneled(failed(error));
                if no_tls {
                    error.values.detail_args = vec![NO_TLS.to_owned()];
                }
                return Err(error);
            }
            Err(_) => {
                return Err(tunneled(DbError::new(
                    ErrorKind::Connection,
                    "The database did not answer in time",
                )));
            }
        };
        Ok(Link {
            conn,
            _forward: forward,
        })
    }

    /// A new connection, set up to read scripts as the app does.
    async fn open(&self, database: &str) -> Result<Link> {
        let ssl = ssl_options(&self.profile);
        let mut link = match self.attempt(database, ssl).await {
            Err(error)
                if self.profile.ssl == SslMode::Prefer
                    && error
                        .values
                        .detail_args
                        .first()
                        .is_some_and(|a| a == NO_TLS) =>
            {
                self.attempt(database, None).await?
            }
            other => other.map_err(|mut error| {
                error.values.detail_args.clear();
                error
            })?,
        };
        plain_strings(&mut link.conn, RAW_BACKSLASH).await?;
        Ok(link)
    }

    /// Asks the server to stop what the connection numbered `id` is running.
    async fn kill(&self, id: u32) -> Result<()> {
        let mut link = self.open("").await?;
        link.conn
            .query_drop(format!("KILL QUERY {id}"))
            .await
            .map_err(db_error)
    }
}

const NO_TLS: &str = "no-tls";

/// What makes a backslash an ordinary character.
const RAW_BACKSLASH: &[&str] = &["NO_BACKSLASH_ESCAPES"];
/// And what makes one so inside `"…"`, which would hide code from the read-only check.
pub(super) const QUOTED_NAMES: &[&str] = &["NO_BACKSLASH_ESCAPES", "ANSI_QUOTES", "ANSI"];

/// The splitter and the checks take a backslash in a string to escape, so the
/// server is told to read it so.
pub(super) async fn plain_strings(conn: &mut Conn, drop: &[&str]) -> Result<()> {
    let mode: Option<String> = conn
        .query_first("SELECT @@SESSION.sql_mode")
        .await
        .map_err(db_error)?;
    let mode = mode.unwrap_or_default();
    let kept: Vec<&str> = mode
        .split(',')
        .filter(|m| !m.is_empty() && !drop.contains(m))
        .collect();
    conn.exec_drop("SET SESSION sql_mode = ?", (kept.join(","),))
        .await
        .map_err(db_error)
}

async fn set_read_only(conn: &mut Conn, on: bool) -> Result<()> {
    let sql = if on {
        "SET SESSION TRANSACTION READ ONLY"
    } else {
        "SET SESSION TRANSACTION READ WRITE"
    };
    conn.query_drop(sql).await.map_err(db_error)
}

/// Whether a transaction is open, as the server's last answer says.
pub(super) async fn in_transaction(conn: &mut Conn) -> Result<bool> {
    conn.ping().await.map_err(db_error)?;
    Ok(conn.last_ok_packet().is_some_and(|ok| {
        ok.status_flags()
            .contains(StatusFlags::SERVER_STATUS_IN_TRANS)
    }))
}

/// Has the server read the statement without running it. It takes one statement
/// only, whatever this side made of the script.
pub(super) async fn check_single(conn: &mut Conn, statement: &Statement) -> Result<()> {
    conn.exec_drop("SET @teiu_sql = ?", (statement.sql.as_str(),))
        .await
        .map_err(|e| script_error(e, statement))?;
    if let Err(error) = conn.query_drop("PREPARE teiu_check FROM @teiu_sql").await {
        if matches!(&error, mysql_async::Error::Server(e) if e.code == code::NOT_PREPARABLE) {
            return Err(refused(statement));
        }
        return Err(script_error(error, statement));
    }
    conn.query_drop("DEALLOCATE PREPARE teiu_check")
        .await
        .map_err(|e| script_error(e, statement))
}

fn refused(statement: &Statement) -> DbError {
    let mut error = DbError::new(ErrorKind::ReadOnly, READ_ONLY_STATEMENTS);
    error.line = Some(statement.line);
    error
}

/// A value as text, or `None` for NULL. Binary data is shown in hexadecimal, at
/// most `bytes` of it.
fn text(value: &Value, column: &Column, bytes: usize) -> Option<String> {
    let raw = match value {
        Value::NULL => return None,
        Value::Bytes(raw) => raw,
        other => return Some(other.as_sql(true)),
    };
    match std::str::from_utf8(raw) {
        Ok(text) if !is_binary(column) => Some(text.to_owned()),
        _ => {
            let mut hex = String::from("0x");
            for byte in raw.iter().take(bytes) {
                hex.push_str(&format!("{byte:02X}"));
            }
            Some(hex)
        }
    }
}

fn is_binary(column: &Column) -> bool {
    column.character_set() == BINARY
        && matches!(
            column.column_type(),
            MyType::MYSQL_TYPE_STRING
                | MyType::MYSQL_TYPE_VAR_STRING
                | MyType::MYSQL_TYPE_VARCHAR
                | MyType::MYSQL_TYPE_TINY_BLOB
                | MyType::MYSQL_TYPE_BLOB
                | MyType::MYSQL_TYPE_MEDIUM_BLOB
                | MyType::MYSQL_TYPE_LONG_BLOB
                | MyType::MYSQL_TYPE_BIT
                | MyType::MYSQL_TYPE_GEOMETRY
                | MyType::MYSQL_TYPE_VECTOR
        )
}

fn binary_columns(columns: &[Column]) -> Vec<usize> {
    (0..columns.len())
        .filter(|&at| is_binary(&columns[at]))
        .collect()
}

/// Runs one statement, passing what it returns to `sink`. Rows past the limit are
/// read and discarded, as cancelling instead would undo a write.
async fn stream(
    conn: &mut Conn,
    statement: &Statement,
    limit: usize,
    sink: EventSink<'_>,
) -> Result<()> {
    let failed = |e| script_error(e, statement);
    let mut result = conn
        .query_iter(statement.sql.as_str())
        .await
        .map_err(failed)?;
    // A procedure can return several result sets.
    loop {
        let columns = result.columns_ref().to_vec();
        let mut affected = result.affected_rows();
        let (mut truncated, mut clipped) = (false, false);
        if columns.is_empty() {
            result.next().await.map_err(failed)?;
        } else {
            sink(QueryEvent::Columns {
                names: columns.iter().map(|c| c.name_str().into_owned()).collect(),
            });
            let binary = binary_columns(&columns);
            if !binary.is_empty() {
                sink(QueryEvent::BinaryColumns { columns: binary });
            }
            let mut rows = Vec::new();
            let mut count = 0;
            let outcome = loop {
                let row: Row = match result.next().await {
                    Ok(Some(row)) => row,
                    Ok(None) => break Ok(()),
                    Err(error) => break Err(failed(error)),
                };
                if count >= limit {
                    truncated = true;
                    continue;
                }
                let cells = columns
                    .iter()
                    .enumerate()
                    .map(|(at, column)| {
                        let value = row.as_ref(at)?;
                        text(value, column, MAX_CELL_CHARS).map(|value| {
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
            affected = count as u64;
        }
        sink(QueryEvent::StatementEnd {
            affected,
            truncated,
            clipped,
        });
        if result.is_empty() {
            break;
        }
    }
    result.drop_result().await.map_err(failed)
}

/// One statement of a read-only run, in a transaction that cannot write. The
/// session is made read-only again each time, whatever ran before.
async fn guarded(
    conn: &mut Conn,
    statement: &Statement,
    limit: usize,
    sink: EventSink<'_>,
) -> Result<()> {
    set_read_only(conn, true).await?;
    conn.query_drop("START TRANSACTION READ ONLY")
        .await
        .map_err(db_error)?;
    let result = async {
        // `USE` cannot be prepared; it was read as one name and nothing else.
        if !mysql_script::is_use(&statement.sql) {
            check_single(conn, statement).await?;
        }
        stream(conn, statement, limit, sink).await
    }
    .await;
    let end = if result.is_ok() { "COMMIT" } else { "ROLLBACK" };
    let ended = conn.query_drop(end).await.map_err(db_error);
    result.and(ended)
}

pub(super) fn quote(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// The database and table of a name as written in a script.
fn name_parts(table: &str) -> (Option<String>, String) {
    let unquoted = |part: &str| match part.strip_prefix('`').and_then(|p| p.strip_suffix('`')) {
        Some(inner) => inner.replace("``", "`"),
        None => part.to_owned(),
    };
    // A dot inside backquotes is part of the name.
    let mut quoted = false;
    for (at, c) in table.char_indices() {
        match c {
            '`' => quoted = !quoted,
            '.' if !quoted => {
                return (Some(unquoted(&table[..at])), unquoted(&table[at + 1..]));
            }
            _ => {}
        }
    }
    (None, unquoted(table))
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

/// The text of a catalog value; the server calls some of these binary.
pub(super) fn field(row: &Row, at: usize) -> String {
    match row.as_ref(at) {
        Some(Value::Bytes(raw)) => String::from_utf8_lossy(raw).into_owned(),
        Some(Value::NULL) | None => String::new(),
        Some(other) => other.as_sql(true),
    }
}

pub struct MySqlSession {
    server: Server,
    /// The editor's connection. It keeps transactions and settings between runs.
    query: Mutex<Link>,
    /// The server's number for that connection, to cancel what it runs.
    query_id: u32,
    writable: AtomicBool,
    /// Seconds a statement of the editor may run.
    timeout: std::sync::Mutex<Option<u32>>,
    cancel_asked: AtomicBool,
    /// The number of the connection the planner is using, or 0.
    planning: AtomicU32,
    /// Browsing never waits on the editor. Opened when first needed.
    catalog: Mutex<Option<Link>>,
    /// The columns of the tables opened in the table editor.
    shapes: mysql_edit::Shapes,
    /// The last review of the users screen.
    pub(super) role_plan: roles_admin::Kept,
    /// Read on connect. `None` if the server's answer held no version.
    release: Option<Release>,
}

impl MySqlSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`MySqlSession::connect_with`].
    pub async fn connect(profile: Profile, password: String) -> Result<Self> {
        Self::connect_with(profile, password, &SshAccess::default()).await
    }

    /// Sends every row of `sql` to `sink`, in a read-only transaction. With
    /// `inserts`, says after the column names what SQL inserts need to know.
    async fn read_rows(
        &self,
        mut link: Link,
        sql: String,
        inserts: Option<(bool, bool)>,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let cancelled = || DbError::new(ErrorKind::Cancelled, "Export cancelled");
        link.conn
            .query_drop("START TRANSACTION READ ONLY")
            .await
            .map_err(db_error)?;
        let id = link.conn.id();
        let mut result = link.conn.query_iter(sql).await.map_err(db_error)?;
        let columns = result.columns_ref().to_vec();
        sink(ReadItem::Columns(
            columns.iter().map(|c| c.name_str().into_owned()).collect(),
        ))?;
        if let Some((utc, needs_names)) = inserts {
            sink(ReadItem::InsertColumns {
                binary: binary_columns(&columns),
                utc,
                needs_names,
                identity: false,
            })?;
        }
        while let Some(row) = result.next().await.map_err(db_error)? {
            if *cancel.borrow() {
                // Otherwise the rest would still be sent.
                self.server.kill(id).await?;
                return Err(cancelled());
            }
            let cells = columns
                .iter()
                .enumerate()
                .map(|(at, column)| text(row.as_ref(at)?, column, usize::MAX))
                .collect();
            sink(ReadItem::Row(cells))?;
        }
        Ok(())
    }

    /// Runs a statement about a whole database, on a connection of its own.
    async fn on_server(&self, sql: &str) -> Result<()> {
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let mut link = self.server.open("").await?;
        link.conn.query_drop(sql).await.map_err(db_error)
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
        let mut link = server.open(&server.profile.database).await?;
        if server.profile.opens_read_only() {
            set_read_only(&mut link.conn, true).await?;
        }
        let version: Option<String> = link
            .conn
            .query_first("SELECT VERSION()")
            .await
            .map_err(db_error)?;
        Ok(Self {
            release: version.as_deref().and_then(release_of),
            query_id: link.conn.id(),
            query: Mutex::new(link),
            writable: AtomicBool::new(!server.profile.opens_read_only()),
            server,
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

    /// Runs a query of the app's own, on a connection that cannot write.
    pub(super) async fn catalog(&self, sql: &str, args: &[&str]) -> Result<Vec<Row>> {
        let mut slot = self.catalog.lock().await;
        if slot.as_ref().is_none_or(|l| l.conn.is_disconnected()) {
            let mut link = self.server.open(&self.server.profile.database).await?;
            set_read_only(&mut link.conn, true).await?;
            // Row estimates are otherwise cached for a day. MariaDB and MySQL before 8 cache
            // none, and do not know the setting.
            if self.release.is_none_or(caches_statistics) {
                link.conn
                    .query_drop("SET SESSION information_schema_stats_expiry = 0")
                    .await
                    .map_err(db_error)?;
            }
            *slot = Some(link);
        }
        let conn = &mut slot.as_mut().expect("opened above").conn;
        let params: Vec<Value> = args.iter().map(|&a| a.into()).collect();
        let rows = if params.is_empty() {
            conn.query(sql).await
        } else {
            conn.exec(sql, params).await
        };
        rows.map_err(db_error)
    }

    async fn leaves(
        &self,
        sql: &str,
        args: &[&str],
        icon: &'static str,
        parent: &NodeRef,
    ) -> Result<Vec<Node>> {
        let rows = self.catalog(sql, args).await?;
        Ok(rows
            .iter()
            .map(|row| leaf(field(row, 0), icon, parent))
            .collect())
    }

    /// A connection of its own for the table editor, so it never joins a
    /// transaction left open in the editor.
    async fn open_for(&self, table: &TableRef) -> Result<Link> {
        let database = &self.server.profile.database;
        if table.database != *database || table.schema != *database {
            return Err(DbError::other("This table belongs to another database"));
        }
        self.server.open(database).await
    }

    fn applied_timeout(&self) -> Option<u32> {
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs one statement of the editor, stopping it at the query timeout.
    async fn timed(
        &self,
        conn: &mut Conn,
        statement: &Statement,
        read_only: bool,
        limit: usize,
        sink: EventSink<'_>,
    ) -> Result<()> {
        let work = async {
            if read_only {
                guarded(conn, statement, limit, sink).await
            } else {
                stream(conn, statement, limit, sink).await
            }
        };
        let mut work = pin!(work);
        let mut expired = false;
        let result = match self.applied_timeout() {
            None => work.await,
            Some(seconds) => tokio::select! {
                result = &mut work => result,
                () = tokio::time::sleep(Duration::from_secs(seconds.into())) => {
                    expired = true;
                    // Both are awaited, so the request cannot reach a later run.
                    tokio::join!(&mut work, self.server.kill(self.query_id)).0
                }
            },
        };
        let stopped = expired || self.cancel_asked.load(Ordering::SeqCst);
        let mut error = match result {
            // A stopped `SLEEP` succeeds. A write that succeeded is not called
            // cancelled, since it was kept.
            Ok(()) if stopped && mysql_script::reads_only(&statement.sql) => {
                DbError::new(ErrorKind::Cancelled, "Query cancelled")
            }
            Ok(()) => return Ok(()),
            Err(error) => error,
        };
        if expired && error.kind == ErrorKind::Cancelled {
            error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
        }
        Err(error)
    }
}

fn unknown_version() -> DbError {
    DbError::other("The server did not say its version")
}

fn caches_statistics(release: Release) -> bool {
    release.product == Product::Own && release.version >= Version(8, 0, 0)
}

/// What `VERSION()` answers, which MariaDB signs with its name.
pub(super) fn release_of(text: &str) -> Option<Release> {
    Some(Release {
        version: Version::parse(text)?,
        product: if text.contains("MariaDB") {
            Product::MariaDb
        } else {
            Product::Own
        },
    })
}

#[async_trait]
impl Session for MySqlSession {
    fn engine(&self) -> Engine {
        Engine::Mysql
    }

    fn roles(&self) -> Option<&dyn RoleStore> {
        Some(self)
    }

    async fn children(&self, at: &NodeRef) -> Result<Vec<Node>> {
        let database = at.database.as_deref().unwrap_or("");
        let name = at.name.as_deref().unwrap_or("");
        Ok(match at.kind.as_str() {
            "server" => vec![
                folder("Databases", "database", "databases", at),
                folder("Users", "role", "users", at),
            ],
            "databases" => {
                let sql = format!(
                    "SELECT schema_name FROM information_schema.schemata \
                     WHERE schema_name NOT IN {SYSTEM} ORDER BY 1"
                );
                self.catalog(&sql, &[])
                    .await?
                    .iter()
                    .map(|row| {
                        let database = field(row, 0);
                        Node {
                            node: NodeRef {
                                kind: "database".into(),
                                database: Some(database.clone()),
                                ..Default::default()
                            },
                            label: database,
                            icon: "database",
                            dir: false,
                            expandable: true,
                        }
                    })
                    .collect()
            }
            // Only the accounts this user is allowed to see.
            "users" => {
                let sql =
                    "SELECT DISTINCT grantee FROM information_schema.user_privileges ORDER BY 1";
                self.leaves(sql, &[], "role", at).await?
            }
            "database" => vec![
                folder("Tables", "table", "tables", at),
                folder("Views", "view", "views", at),
                folder("Stored procedures", "function", "procedures", at),
                folder("Functions", "function", "functions", at),
                folder("Events", "trigger", "events", at),
            ],
            "tables" | "views" => {
                let (types, kind, icon) = match at.kind.as_str() {
                    "tables" => ("BASE TABLE", "table", "table"),
                    _ => ("VIEW", "view", "view"),
                };
                let sql = "SELECT table_name FROM information_schema.tables \
                           WHERE table_schema = ? AND table_type = ? ORDER BY 1";
                self.catalog(sql, &[database, types])
                    .await?
                    .iter()
                    .map(|row| {
                        let table = field(row, 0);
                        Node {
                            node: NodeRef {
                                kind: kind.into(),
                                schema: at.database.clone(),
                                name: Some(table.clone()),
                                ..at.clone()
                            },
                            label: table,
                            icon,
                            dir: false,
                            expandable: true,
                        }
                    })
                    .collect()
            }
            "procedures" | "functions" => {
                let routine = match at.kind.as_str() {
                    "procedures" => "PROCEDURE",
                    _ => "FUNCTION",
                };
                let sql = "SELECT CONCAT(r.routine_name, '(', COALESCE((\
                               SELECT GROUP_CONCAT(p.dtd_identifier ORDER BY p.ordinal_position SEPARATOR ', ') \
                               FROM information_schema.parameters p \
                               WHERE p.specific_schema = r.routine_schema AND p.specific_name = r.specific_name \
                               AND p.routine_type = r.routine_type AND p.ordinal_position > 0), ''), ')') \
                           FROM information_schema.routines r \
                           WHERE r.routine_schema = ? AND r.routine_type = ? ORDER BY r.routine_name";
                self.leaves(sql, &[database, routine], "function", at)
                    .await?
            }
            "events" => {
                let sql = "SELECT event_name FROM information_schema.events \
                           WHERE event_schema = ? ORDER BY 1";
                self.leaves(sql, &[database], "trigger", at).await?
            }
            "table" => vec![
                folder("Columns", "column", "columns", at),
                folder("Constraints", "constraint", "constraints", at),
                folder("Indexes", "index", "indexes", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "view" => vec![folder("Columns", "column", "columns", at)],
            "columns" => {
                let sql = "SELECT CONCAT(column_name, ' : ', column_type), column_key = 'PRI' \
                           FROM information_schema.columns \
                           WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position";
                self.catalog(sql, &[database, name])
                    .await?
                    .iter()
                    .map(|row| {
                        let icon = if field(row, 1) == "1" {
                            "key"
                        } else {
                            "column"
                        };
                        leaf(field(row, 0), icon, at)
                    })
                    .collect()
            }
            "constraints" => {
                let sql = "SELECT constraint_name FROM information_schema.table_constraints \
                           WHERE table_schema = ? AND table_name = ? ORDER BY 1";
                self.leaves(sql, &[database, name], "constraint", at)
                    .await?
            }
            "indexes" => {
                let sql = "SELECT DISTINCT index_name FROM information_schema.statistics \
                           WHERE table_schema = ? AND table_name = ? ORDER BY 1";
                self.leaves(sql, &[database, name], "index", at).await?
            }
            "triggers" => {
                let sql = "SELECT trigger_name FROM information_schema.triggers \
                           WHERE event_object_schema = ? AND event_object_table = ? ORDER BY 1";
                self.leaves(sql, &[database, name], "trigger", at).await?
            }
            other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
        })
    }

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let mut link = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        // Reconnecting silently would drop an open transaction, so ask the user to.
        if link.conn.is_disconnected() {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        let statements = mysql_script::split(sql);
        if let Some(statement) = statements
            .iter()
            .find(|s| mysql_script::loads_local_file(&s.sql))
        {
            let mut error = DbError::other("LOAD DATA LOCAL is not supported");
            error.line = Some(statement.line);
            return Err(error);
        }
        let read_only = !self.writable.load(Ordering::SeqCst);
        if read_only {
            // Nothing runs unless all of it may.
            if let Some(statement) = statements
                .iter()
                .find(|s| !mysql_script::reads_only(&s.sql))
            {
                return Err(refused(statement));
            }
            // A writable run may have changed how statements are read.
            link.conn
                .query_drop("SET NAMES utf8mb4")
                .await
                .map_err(db_error)?;
            plain_strings(&mut link.conn, QUOTED_NAMES).await?;
        }
        self.cancel_asked.store(false, Ordering::SeqCst);
        for statement in &statements {
            if self.cancel_asked.load(Ordering::SeqCst) {
                let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
                error.line = Some(statement.line);
                return Err(error);
            }
            self.timed(&mut link.conn, statement, read_only, limit, &mut *sink)
                .await?;
        }
        Ok(())
    }

    /// Explains on a connection of its own, so the editor's transaction is left
    /// alone. The editor is held meanwhile, as one thing runs at a time.
    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value> {
        let mut editor = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        if editor.conn.is_disconnected() {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        self.cancel_asked.store(false, Ordering::SeqCst);
        self.require(Feature::Plan).await?;
        // `USE` in the editor may have moved it to another database.
        let database: Option<Option<String>> = editor
            .conn
            .query_first("SELECT DATABASE()")
            .await
            .map_err(db_error)?;
        let mut link = self
            .server
            .open(&database.flatten().unwrap_or_default())
            .await?;
        let id = link.conn.id();
        self.planning.store(id, Ordering::SeqCst);
        let mut expired = false;
        let result = {
            let mut work = pin!(async {
                if self.cancel_asked.load(Ordering::SeqCst) {
                    return Err(DbError::new(ErrorKind::Cancelled, "Query cancelled"));
                }
                mysql_plan::explain(&mut link.conn, sql, self.writable(), sent).await
            });
            match self.applied_timeout() {
                None => work.await,
                Some(seconds) => tokio::select! {
                    result = &mut work => result,
                    () = tokio::time::sleep(Duration::from_secs(seconds.into())) => {
                        expired = true;
                        tokio::join!(&mut work, self.server.kill(id)).0
                    }
                },
            }
        };
        self.planning.store(0, Ordering::SeqCst);
        // A stopped `SLEEP` succeeds, and nothing was kept either way.
        if !expired && !self.cancel_asked.load(Ordering::SeqCst) {
            return result;
        }
        let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
        if expired {
            error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
        }
        Err(error)
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        self.require(Feature::Profiler).await?;
        mysql_profile::snapshot(self).await
    }

    async fn cancel(&self) -> Result<()> {
        self.cancel_asked.store(true, Ordering::SeqCst);
        // Nothing to stop when the editor is idle.
        if self.query.try_lock().is_ok() {
            return Ok(());
        }
        match self.planning.load(Ordering::SeqCst) {
            0 => self.server.kill(self.query_id).await,
            id => self.server.kill(id).await,
        }
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.server.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let mut link = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        // A read-only run would otherwise commit the transaction that is open.
        if !writable && in_transaction(&mut link.conn).await? {
            return Err(DbError::new(
                ErrorKind::Busy,
                "Commit or roll back the open transaction before disabling writing",
            ));
        }
        set_read_only(&mut link.conn, !writable).await?;
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()> {
        // Kept on this side: the server's own limit covers only some statements.
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner()) = seconds;
        Ok(())
    }

    async fn can_close(&self) -> bool {
        match self.query.try_lock() {
            Ok(mut link) => {
                link.conn.is_disconnected()
                    || matches!(in_transaction(&mut link.conn).await, Ok(false))
            }
            Err(_) => false,
        }
    }

    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>> {
        let (database, table) = name_parts(table);
        let sql = "SELECT table_rows FROM information_schema.tables \
                   WHERE table_schema = ? AND table_name = ? AND table_type = 'BASE TABLE'";
        let database = database.unwrap_or_else(|| self.server.profile.database.clone());
        let rows = self.catalog(sql, &[&database, &table]).await?;
        Ok(rows.first().and_then(|row| field(row, 0).parse().ok()))
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let sql = format!(
            "SELECT c.table_schema, c.table_name, c.column_name, c.column_type, t.table_type = 'VIEW' \
             FROM information_schema.columns c \
             JOIN information_schema.tables t USING (table_schema, table_name) \
             WHERE c.table_schema NOT IN {SYSTEM} \
             ORDER BY c.table_schema, c.table_name, c.ordinal_position"
        );
        let mut tables: Vec<TableColumns> = Vec::new();
        for row in self.catalog(&sql, &[]).await? {
            let (schema, table) = (field(&row, 0), field(&row, 1));
            if tables
                .last()
                .is_none_or(|t| t.schema != schema || t.table != table)
            {
                tables.push(TableColumns {
                    schema,
                    table,
                    view: field(&row, 4) == "1",
                    columns: Vec::new(),
                });
            }
            if let Some(last) = tables.last_mut() {
                last.columns.push(ColumnType {
                    name: field(&row, 2),
                    data_type: field(&row, 3),
                });
            }
        }
        Ok(tables)
    }

    async fn table_rows(&self, table: &TableRef, filter: &str, limit: usize) -> Result<TableData> {
        let mut link = self.open_for(table).await?;
        let (data, shape) = mysql_edit::read(&mut link.conn, table, filter, limit).await?;
        self.shapes.remember(table, shape);
        Ok(data)
    }

    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
        mysql_edit::statements(&self.shapes.review(table)?, table, changes)
    }

    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let shape = self.shapes.reviewed(table)?;
        let mut link = self.open_for(table).await?;
        mysql_edit::apply(&mut link.conn, table, &shape, changes, sent).await
    }

    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure> {
        mysql_structure::read(self, table).await
    }

    async fn schema_diagram(&self, _: &str, schema: &str) -> Result<SchemaDiagram> {
        mysql_diagram::read(self, schema).await
    }

    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String> {
        mysql_structure::add_column(table, column)
    }

    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        if !self.writable() {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        if column
            .data_type
            .trim()
            .to_ascii_lowercase()
            .starts_with("vector")
        {
            self.require(Feature::VectorColumn).await?;
        }
        let sql = mysql_structure::add_column(table, column)?;
        let mut link = self.server.open(&self.server.profile.database).await?;
        mysql_structure::run(&mut link.conn, &sql, sent).await
    }

    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let link = self.server.open(&self.server.profile.database).await?;
        let sql = format!("SELECT * FROM {}.{}", quote(schema), quote(table));
        self.read_rows(link, sql, None, sink, cancel).await
    }

    async fn read_table_for_inserts(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.server.open(&self.server.profile.database).await?;
        // `TIMESTAMP` values are written in UTC, so they mean the same anywhere.
        link.conn
            .query_drop("SET SESSION time_zone = '+00:00'")
            .await
            .map_err(db_error)?;
        let columns: Vec<Row> = link
            .conn
            .exec(
                "SELECT column_name, data_type, extra, generation_expression \
                 FROM information_schema.columns \
                 WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
                (schema, table),
            )
            .await
            .map_err(db_error)?;
        let (mut selected, mut utc, mut needs_names) = (Vec::new(), false, false);
        for row in &columns {
            let (name, data_type) = (quote(&field(row, 0)), field(row, 1));
            // The server computes these, and refuses a value for them.
            if !field(row, 3).is_empty() {
                needs_names = true;
                continue;
            }
            // `SELECT *` would leave an invisible column out.
            needs_names |= field(row, 2).contains("INVISIBLE");
            utc |= data_type == "timestamp";
            // A `FLOAT` as text is rounded; as a double it reads back the same.
            selected.push(if data_type == "float" {
                format!("{name} + 0E0 AS {name}")
            } else {
                name
            });
        }
        // Without columns to name, the server says what is wrong with the table.
        let selected = if selected.is_empty() {
            "*".to_owned()
        } else {
            selected.join(", ")
        };
        let sql = format!("SELECT {selected} FROM {}.{}", quote(schema), quote(table));
        self.read_rows(link, sql, Some((utc, needs_names)), sink, cancel)
            .await
    }

    async fn irreversible(&self, statements: &[Statement]) -> Result<Vec<usize>> {
        mysql_import::find_irreversible(self, statements).await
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
        let stop = self.server.kill(link.conn.id());
        mysql_import::import(&mut link.conn, data, cancel, stop).await
    }

    async fn release(&self) -> Result<Release> {
        self.release.ok_or_else(unknown_version)
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    async fn forward(&self) -> Result<Option<Forward>> {
        match &self.server.tunnel {
            Some(tunnel) => tunnel
                .forward(&self.server.profile.host, self.server.profile.port)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    async fn create_database(&self, name: &str) -> Result<()> {
        self.on_server(&format!("CREATE DATABASE {}", quote(name)))
            .await
    }

    async fn drop_database(&self, name: &str) -> Result<()> {
        self.on_server(&format!("DROP DATABASE {}", quote(name)))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_qualified_name_outside_backquotes() {
        // Act
        let parts = name_parts("`my.db`.`order items`");

        // Assert
        assert_eq!(parts, (Some("my.db".into()), "order items".into()));
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn tells_mariadb_by_its_name_in_the_version() {
        // Act
        let release = release_of("11.8.2-MariaDB-ubu2404");

        // Assert
        assert_eq!(release.map(|r| r.product), Some(Product::MariaDb));
    }

    #[test]
    fn reads_a_mysql_version_as_its_own_product() {
        // Act
        let release = release_of("8.4.3");

        // Assert
        assert_eq!(release.map(|r| r.product), Some(Product::Own));
    }
}
