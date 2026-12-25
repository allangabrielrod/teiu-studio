//! The Oracle session, on Oracle's own thin driver, which needs no client
//! libraries.
//!
//! A script is split into the statements `;` and `/` separate, sent one at a
//! time, since the protocol takes one. What a transaction changes stays until
//! `COMMIT`, as in Oracle's own tools. A read-only connection checks every
//! statement before any runs (`oraclesql.rs` and `refuse_user_code`), and the
//! server enforces it too: from Oracle 23 with a read-only session, before that
//! with a read-only transaction around each query.
//!
//! The driver blocks, so every call runs on a thread of its own.

use crate::versions::{Release, Version};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use oracledb::{Config, Connection, ErrorKind as DriverKind, ToDbValue};
use tokio::sync::{Mutex, mpsc, watch};

use super::oracle_edit::{self, Shapes};
use super::oracle_relay::{Interrupter, Relay};
use super::oracle_value::{text, type_of};
use super::postgres::{ROWS_PER_EVENT, clip};
use super::roles::RoleStore;
use super::roles_admin;
use super::{
    Change, ColumnDefinition, ColumnType, ConnectBy, DbError, Engine, ErrorKind, EventSink, Node,
    NodeRef, OracleOptions, OracleRole, Profile, QueryEvent, ReadItem, Result, RowSink,
    SchemaDiagram, ScriptSink, Session, SslMode, StatsSnapshot, TableColumns, TableData, TableRef,
    TableStructure,
};
use super::{oracle_diagram, oracle_export, oracle_structure};
use super::{oracle_import, oracle_plan, oracle_profile};
use crate::import::{ImportData, Imported};
use crate::oraclesql::{self, Statement};
use crate::ssh::{Forward, SshAccess, Tunnel};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const APP_NAME: &str = "teiu-studio";

const READ_ONLY_STATEMENTS: &str =
    "This connection is read-only: only queries that call built-in functions run";
const USER_CODE: &str =
    "This connection is read-only, and {0} may run code that writes, so the query did not run";
const CANNOT_CANCEL: &str = "A query cannot be cancelled on a TLS connection or a TNS name with several addresses. Set a query timeout in Settings";

/// The most objects followed to find the code a query could run.
const MOST_OBJECTS: usize = 500;

type DriverResult<T> = std::result::Result<T, oracledb::Error>;
type Rows = Vec<Vec<Option<String>>>;

pub(super) fn code_of(error: &oracledb::Error) -> Option<usize> {
    error.db_error_code()
}

/// Whether the connection can take no more requests.
pub(super) fn is_dead(error: &oracledb::Error) -> bool {
    matches!(
        error.kind(),
        DriverKind::DeadConnection | DriverKind::NotConnected | DriverKind::UnableToRecover
    ) || matches!(code_of(error), Some(28 | 1012 | 2396 | 3113 | 3114 | 3135))
}

/// Turns a driver error into the app's error. None of them carries the password.
pub(super) fn db_error(error: oracledb::Error) -> DbError {
    if let DriverKind::DbError(server) = error.kind() {
        let kind = match server.code() {
            1013 => return DbError::new(ErrorKind::Cancelled, "Query cancelled"),
            1456 | 16000 | 28193 => ErrorKind::ReadOnly,
            _ => ErrorKind::Sql,
        };
        let mut lines = server
            .message()
            .lines()
            .filter(|line| !line.starts_with("Help:"));
        let mut mapped = DbError::new(kind, lines.next().unwrap_or_default());
        let rest: Vec<&str> = lines.collect();
        mapped.detail = (!rest.is_empty()).then(|| rest.join("\n"));
        return mapped;
    }
    let kind = if is_dead(&error) {
        ErrorKind::Connection
    } else {
        ErrorKind::Sql
    };
    DbError::new(kind, error.to_string())
}

/// The number after `marker` in a server message.
fn number_after(message: &str, marker: &str) -> Option<u32> {
    let rest = &message[message.find(marker)? + marker.len()..];
    rest.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// As [`db_error`], with the line of the script where the server found it.
pub(super) fn script_error(error: oracledb::Error, statement: &Statement) -> DbError {
    let position = match error.kind() {
        DriverKind::DbError(server) => Some((server.offset(), server.message().to_owned())),
        _ => None,
    };
    let mut mapped = db_error(error);
    if let Some((offset, message)) = position
        && matches!(mapped.kind, ErrorKind::Sql | ErrorKind::ReadOnly)
    {
        // PL/SQL names its own lines; SQL says how far into the statement.
        let within = number_after(&message, "ORA-06550: line ")
            .or_else(|| number_after(&message, "ORA-06512: at line "))
            .unwrap_or_else(|| {
                let before = statement.sql.chars().take(offset);
                1 + before.filter(|&c| c == '\n').count() as u32
            });
        mapped.line = Some(statement.line + within.saturating_sub(1));
    }
    mapped
}

fn connection_hint(code: Option<usize>) -> &'static str {
    match code {
        Some(1017) => "Check the user and the password.",
        Some(12505 | 12514 | 12521) => "Check the service name or SID.",
        Some(1031 | 28009) => "Check the role: SYS signs in as SYSDBA or SYSOPER.",
        _ => "Check the host, the port and the SSL mode.",
    }
}

/// Runs a call of the driver away from the interface's threads.
async fn blocking<T: Send + 'static>(
    conn: &Arc<Connection>,
    call: impl FnOnce(&Connection) -> DriverResult<T> + Send + 'static,
) -> Result<DriverResult<T>> {
    let conn = conn.clone();
    tokio::task::spawn_blocking(move || call(&conn))
        .await
        .map_err(|_| DbError::other("The Oracle driver stopped unexpectedly"))
}

/// The rows of a query of the app's own, as text.
pub(super) fn fetch(conn: &Connection, sql: &str, binds: &[String]) -> DriverResult<Rows> {
    let params: Vec<&dyn ToDbValue> = binds.iter().map(|v| v as &dyn ToDbValue).collect();
    let cursor = conn.query(sql, &params)?;
    let columns = cursor.columns().to_vec();
    cursor
        .map(|row| {
            let row = row?;
            Ok(columns
                .iter()
                .enumerate()
                .map(|(at, column)| text(&row, at, column))
                .collect())
        })
        .collect()
}

fn first(rows: &Rows) -> Option<&str> {
    rows.first()?.first()?.as_deref()
}

/// A string literal. Oracle reads nothing but a doubled quote as special.
fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// A quoted name. Oracle allows no quote inside one.
pub(super) fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', ""))
}

/// Accepts what a host, a service name or a SID is made of, so that none can
/// add to the connect descriptor. The driver also panics on some others.
fn plain<'a>(value: &'a str, more: &str, what: &str) -> Result<&'a str> {
    let value = value.trim();
    let allowed = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c) || more.contains(c);
    if value.is_empty() || !value.chars().all(allowed) {
        return Err(DbError::other("{0} has characters that are not allowed").arg(what));
    }
    Ok(value)
}

/// Where a connection goes, and how the driver is told to reach it.
struct Destination {
    /// The descriptor, with `{address}` where the single TCP address goes.
    descriptor: String,
    /// The host and port behind `{address}`; `None` for a descriptor the relay
    /// cannot stand in for.
    address: Option<(String, u16)>,
}

impl Destination {
    fn descriptor_at(&self, host: &str, port: u16) -> String {
        self.descriptor
            .replace("{address}", &format!("(HOST={host})(PORT={port})"))
    }
}

/// Reads the single TCP address out of a descriptor the driver wrote.
fn relayable(descriptor: &str) -> Option<(String, (String, u16))> {
    let upper = descriptor.to_ascii_uppercase();
    if upper.matches("(ADDRESS=").count() != 1 || !upper.contains("(PROTOCOL=TCP)") {
        return None;
    }
    let value = |key: &str| {
        let start = upper.find(key)? + key.len();
        let end = start + upper[start..].find(')')?;
        Some((start - key.len(), end + 1))
    };
    let (host_from, host_to) = value("(HOST=")?;
    let (port_from, port_to) = value("(PORT=")?;
    if host_to != port_from {
        return None;
    }
    let host = descriptor[host_from + "(HOST=".len()..host_to - 1].to_owned();
    let port = descriptor[port_from + "(PORT=".len()..port_to - 1]
        .parse()
        .ok()?;
    let template = format!(
        "{}{{address}}{}",
        &descriptor[..host_from],
        &descriptor[port_to..]
    );
    Some((template, (host, port)))
}

fn options(profile: &Profile) -> OracleOptions {
    profile.oracle.clone().unwrap_or_default()
}

/// The folder where `tnsnames.ora` is looked for.
fn config_dir(options: &OracleOptions) -> Option<String> {
    let wallet = options.wallet.trim();
    if wallet.is_empty() {
        std::env::var("TNS_ADMIN").ok()
    } else {
        Some(wallet.to_owned())
    }
}

fn destination(profile: &Profile) -> Result<Destination> {
    let options = options(profile);
    if options.connect_by == ConnectBy::Tns {
        let mut config = Config::default();
        if let Some(dir) = config_dir(&options) {
            config = config.set_config_dir(&dir);
        }
        let name = profile.database.trim();
        if !name.is_ascii() {
            return Err(DbError::other("{0} has characters that are not allowed").arg("TNS"));
        }
        let descriptor = config
            .set_connect_string(name)
            .map_err(db_error)?
            .get_connect_descriptor();
        return Ok(match relayable(&descriptor) {
            Some((descriptor, address)) => Destination {
                descriptor,
                address: Some(address),
            },
            None => Destination {
                descriptor,
                address: None,
            },
        });
    }
    let host = plain(&profile.host, ":[]", "Host")?;
    // An IPv6 address is written without brackets in a descriptor.
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let name = plain(&profile.database, "$#", "Database")?;
    let key = match options.connect_by {
        ConnectBy::Sid => "SID",
        _ => "SERVICE_NAME",
    };
    let tls = profile.ssl != SslMode::Off;
    let protocol = if tls { "tcps" } else { "tcp" };
    let descriptor = format!(
        "(DESCRIPTION=(ADDRESS=(PROTOCOL={protocol}){{address}})(CONNECT_DATA=({key}={name})))"
    );
    Ok(if tls {
        Destination {
            descriptor: descriptor.replace(
                "{address}",
                &format!("(HOST={host})(PORT={})", profile.port),
            ),
            address: None,
        }
    } else {
        Destination {
            descriptor,
            address: Some((host.to_owned(), profile.port)),
        }
    })
}

/// A connection, with the relay it goes through.
pub(super) struct Link {
    /// Taken only when the link is dropped.
    conn: Option<Arc<Connection>>,
    pub(super) relay: Option<Relay>,
    _forward: Option<Forward>,
    /// The server refuses every write of this session.
    pub(super) sealed: bool,
    dead: bool,
}

impl Link {
    pub(super) fn conn(&self) -> &Arc<Connection> {
        self.conn.as_ref().expect("present until dropped")
    }

    /// The server refuses every write of this session.
    pub(super) fn sealed(&self) -> bool {
        self.sealed
    }

    /// Runs a statement and returns how many rows it changed.
    pub(super) async fn execute(&mut self, sql: String) -> Result<u64> {
        self.call(move |conn| conn.execute(&sql, &[]).map(|done| done.rows_affected()))
            .await
    }

    pub(super) async fn commit(&mut self) -> Result<()> {
        self.call(Connection::commit).await
    }

    pub(super) async fn rollback(&mut self) -> Result<()> {
        self.call(Connection::rollback).await
    }

    /// Limits each wait for the server.
    pub(super) async fn limit(&mut self, time: Option<Duration>) -> Result<()> {
        self.call(move |conn| conn.set_call_timeout(time)).await
    }

    pub(super) async fn call<T: Send + 'static>(
        &mut self,
        call: impl FnOnce(&Connection) -> DriverResult<T> + Send + 'static,
    ) -> Result<T> {
        match blocking(self.conn(), call).await? {
            Ok(value) => Ok(value),
            Err(error) => {
                self.dead |= is_dead(&error);
                Err(db_error(error))
            }
        }
    }

    pub(super) async fn rows(
        &mut self,
        sql: impl Into<String>,
        binds: Vec<String>,
    ) -> Result<Rows> {
        let sql = sql.into();
        self.call(move |conn| fetch(conn, &sql, &binds)).await
    }

    async fn in_transaction(&mut self) -> Result<bool> {
        let rows = self
            .rows(
                "SELECT DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM dual",
                Vec::new(),
            )
            .await?;
        Ok(first(&rows).is_some())
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // Signing off waits for the server, through a relay or a tunnel that
        // this thread may have to serve.
        let (conn, relay) = (self.conn.take(), self.relay.take());
        std::thread::spawn(move || {
            if let Some(conn) = &conn {
                let _ = conn.set_call_timeout(Some(Duration::from_secs(3)));
            }
            drop(conn);
            drop(relay);
        });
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
    async fn open(&self, read_only: bool) -> Result<Link> {
        let profile = &self.profile;
        let options = options(profile);
        let destination = destination(profile)?;
        let (forward, relay, descriptor) = match (&destination.address, &self.tunnel) {
            (None, Some(_)) => {
                return Err(DbError::other(
                    "An SSH tunnel needs a connection without TLS, to a single address",
                ));
            }
            (None, None) => (None, None, destination.descriptor.clone()),
            (Some((host, port)), tunnel) => {
                let forward = match tunnel {
                    Some(tunnel) => Some(tunnel.forward_once(host, *port).await?),
                    None => None,
                };
                let (to_host, to_port) = match &forward {
                    Some(forward) => (forward.address().ip().to_string(), forward.address().port()),
                    None => (host.clone(), *port),
                };
                let relay = Relay::open(to_host, to_port).map_err(|error| {
                    DbError::other("Could not open a local port for the connection: {0}").arg(error)
                })?;
                let local = relay.address();
                let descriptor = destination.descriptor_at(&local.ip().to_string(), local.port());
                (forward, Some(relay), descriptor)
            }
        };
        let mut config = Config::default()
            .set_credentials(&profile.user, &self.password)
            .set_program(APP_NAME)
            .map_err(db_error)?
            .set_stmtcachesize(0)
            .set_transport_connect_timeout(Some(CONNECT_TIMEOUT))
            .set_auth_mode(match options.role {
                OracleRole::Default => oracledb::AUTH_MODE_DEFAULT,
                OracleRole::Sysdba => oracledb::AUTH_MODE_SYSDBA,
                OracleRole::Sysoper => oracledb::AUTH_MODE_SYSOPER,
            });
        let wallet = options.wallet.trim();
        if !wallet.is_empty() {
            config = config.set_wallet_location(wallet);
        }
        let config = config.set_connect_string(&descriptor).map_err(db_error)?;
        // The driver waits for ever for a server that accepts and says nothing.
        let connecting = tokio::task::spawn_blocking(move || oracledb::connect(config));
        let connected = tokio::time::timeout(CONNECT_TIMEOUT, connecting)
            .await
            .map_err(|_| {
                let mut error =
                    DbError::new(ErrorKind::Connection, "The server did not answer in time");
                error.hint = Some(connection_hint(None).to_owned());
                error
            })?
            .map_err(|_| DbError::other("The Oracle driver stopped unexpectedly"))?;
        let conn = connected.map_err(|error| {
            if let Some(failure) = forward.as_ref().and_then(Forward::failure) {
                return failure;
            }
            let hint = connection_hint(code_of(&error));
            let mut mapped = match relay.as_ref().and_then(Relay::failure) {
                Some(failure) => DbError::new(ErrorKind::Connection, failure),
                None => db_error(error),
            };
            mapped.kind = ErrorKind::Connection;
            mapped.hint = Some(hint.to_owned());
            mapped
        })?;
        let mut link = Link {
            conn: Some(Arc::new(conn)),
            relay,
            _forward: forward,
            sealed: false,
            dead: false,
        };
        if read_only {
            link.sealed = link
                .call(|conn| {
                    match conn.execute("ALTER SESSION SET READ_ONLY = TRUE", &[]) {
                        Ok(_) => Ok(true),
                        // Servers before Oracle 23 have no such parameter.
                        Err(error) if matches!(code_of(&error), Some(922 | 2095 | 2248)) => {
                            Ok(false)
                        }
                        Err(error) => Err(error),
                    }
                })
                .await?;
        }
        Ok(link)
    }
}

pub(super) fn is_query(sql: &str) -> bool {
    oraclesql::lex(sql)
        .0
        .iter()
        .find(|t| t.text != "(")
        .is_some_and(|t| t.is("SELECT") || t.is("WITH"))
}

fn changes_rows(sql: &str) -> bool {
    oraclesql::lex(sql).0.first().is_some_and(|t| {
        ["INSERT", "UPDATE", "DELETE", "MERGE"]
            .iter()
            .any(|word| t.is(word))
    })
}

/// The PL/SQL object a `CREATE` statement defines: its type, owner, name and
/// the line of the statement its source starts on.
fn defined_object(sql: &str) -> Option<(String, Option<String>, String, u32)> {
    let tokens = oraclesql::lex(sql).0;
    if !tokens.first()?.is("CREATE") {
        return None;
    }
    let at = tokens.iter().position(|t| {
        ["FUNCTION", "PROCEDURE", "PACKAGE", "TRIGGER", "TYPE"]
            .iter()
            .any(|kind| t.is(kind))
    })?;
    let mut kind = tokens[at].text.to_uppercase();
    let mut name_at = at + 1;
    if tokens.get(name_at)?.is("BODY") {
        kind.push_str(" BODY");
        name_at += 1;
    }
    if tokens.get(name_at)?.is("IF") {
        name_at += 3;
    }
    let mut name = tokens.get(name_at)?.name()?;
    let mut owner = None;
    if tokens.get(name_at + 1).is_some_and(|t| t.text == ".") {
        owner = Some(name);
        name = tokens.get(name_at + 2)?.name()?;
    }
    // A trigger's errors are counted from its block, not from its header.
    let start = if kind == "TRIGGER" {
        tokens
            .iter()
            .find(|t| t.is("DECLARE") || t.is("BEGIN"))
            .unwrap_or(&tokens[at])
    } else {
        &tokens[at]
    };
    Some((kind, owner, name, start.line))
}

/// The errors the server recorded for an object it created anyway.
pub(super) fn compile_errors(
    conn: &Connection,
    statement: &Statement,
) -> DriverResult<Option<DbError>> {
    let Some((kind, owner, name, start)) = defined_object(&statement.sql) else {
        return Ok(None);
    };
    let rows = fetch(
        conn,
        "SELECT line, text FROM all_errors \
         WHERE owner = NVL(:1, SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')) \
           AND name = :2 AND type = :3 AND attribute = 'ERROR' ORDER BY sequence",
        &[owner.unwrap_or_default(), name, kind],
    )?;
    let mut messages = rows.iter().map(|row| {
        let line: u32 = row[0].as_deref().and_then(|l| l.parse().ok()).unwrap_or(1);
        (line, row[1].clone().unwrap_or_default())
    });
    let Some((line, message)) = messages.next() else {
        return Ok(None);
    };
    let mut error = DbError::new(ErrorKind::Sql, message);
    let rest: Vec<String> = messages.map(|(_, message)| message).collect();
    error.detail = (!rest.is_empty()).then(|| rest.join("\n"));
    error.line = Some(statement.line + start + line.saturating_sub(1) - 1);
    Ok(Some(error))
}

/// What one statement needs to run.
struct Run {
    statement: Statement,
    limit: usize,
    read_only: bool,
    sealed: bool,
    cancel: Arc<AtomicBool>,
    events: mpsc::Sender<QueryEvent>,
}

/// Why a run stopped.
struct Failure {
    error: DbError,
    dead: bool,
}

impl Run {
    fn failed(&self, error: oracledb::Error) -> Failure {
        Failure {
            dead: is_dead(&error),
            error: script_error(error, &self.statement),
        }
    }

    fn cancelled(&self) -> Failure {
        let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
        error.line = Some(self.statement.line);
        Failure { error, dead: false }
    }

    fn send(&self, event: QueryEvent) {
        // The receiver lives until the run ends.
        let _ = self.events.blocking_send(event);
    }

    fn run(&self, conn: &Connection) -> std::result::Result<(), Failure> {
        if !self.read_only {
            return self.statement(conn);
        }
        if self.sealed {
            // Again each time, since code a query ran could have lifted it.
            conn.execute("ALTER SESSION SET READ_ONLY = TRUE", &[])
                .map_err(|e| self.failed(e))?;
            return self.statement(conn);
        }
        conn.rollback().map_err(|e| self.failed(e))?;
        conn.execute("SET TRANSACTION READ ONLY", &[])
            .map_err(|e| self.failed(e))?;
        let result = self.statement(conn);
        let ended = conn.rollback().map_err(|e| Failure {
            dead: true,
            ..self.failed(e)
        });
        result.and(ended)
    }

    fn statement(&self, conn: &Connection) -> std::result::Result<(), Failure> {
        let sql = self.statement.sql.as_str();
        if !is_query(sql) {
            let done = conn.execute(sql, &[]).map_err(|e| self.failed(e))?;
            if let Some(error) =
                compile_errors(conn, &self.statement).map_err(|e| self.failed(e))?
            {
                return Err(Failure { error, dead: false });
            }
            self.send(QueryEvent::StatementEnd {
                affected: if changes_rows(sql) {
                    done.rows_affected()
                } else {
                    0
                },
                truncated: false,
                clipped: false,
            });
            return Ok(());
        }
        let cursor = conn
            .statement(sql)
            .and_then(|builder| builder.fetch_array_size(ROWS_PER_EVENT as u32).build())
            .and_then(|statement| statement.query(&[]))
            .map_err(|e| self.failed(e))?;
        let columns = cursor.columns().to_vec();
        self.send(QueryEvent::Columns {
            names: columns.iter().map(|c| c.name().to_owned()).collect(),
        });
        self.send(QueryEvent::ColumnTypes {
            types: columns.iter().map(|c| type_of(c).to_owned()).collect(),
        });
        let mut rows = Vec::new();
        let mut count = 0;
        let (mut truncated, mut clipped) = (false, false);
        for row in cursor {
            let row = row.map_err(|e| self.failed(e))?;
            if self.cancel.load(Ordering::SeqCst) {
                return Err(self.cancelled());
            }
            // A query writes nothing, so what is left can stay unread.
            if count >= self.limit {
                truncated = true;
                break;
            }
            let cells = columns
                .iter()
                .enumerate()
                .map(|(at, column)| {
                    text(&row, at, column).map(|value| {
                        let (value, cut) = clip(&value);
                        clipped |= cut;
                        value
                    })
                })
                .collect();
            rows.push(cells);
            count += 1;
            if rows.len() >= ROWS_PER_EVENT {
                self.send(QueryEvent::Rows {
                    rows: std::mem::take(&mut rows),
                });
            }
        }
        if !rows.is_empty() {
            self.send(QueryEvent::Rows { rows });
        }
        self.send(QueryEvent::StatementEnd {
            affected: count as u64,
            truncated,
            clipped,
        });
        Ok(())
    }
}

fn refused(line: u32) -> DbError {
    let mut error = DbError::new(ErrorKind::ReadOnly, READ_ONLY_STATEMENTS);
    error.line = Some(line);
    error
}

fn user_code(name: &str, line: u32) -> DbError {
    let mut error = DbError::new(ErrorKind::ReadOnly, USER_CODE).arg(name);
    error.line = Some(line);
    error
}

/// An object a query reaches.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Object {
    owner: String,
    name: String,
    kind: String,
}

impl Object {
    fn from_row(row: &[Option<String>]) -> Self {
        let field = |at: usize| row.get(at).cloned().flatten().unwrap_or_default();
        Self {
            owner: field(0),
            name: field(1),
            kind: field(2),
        }
    }
}

/// The most names one statement may hold to be looked up, within what `IN` takes.
const MOST_NAMES: usize = 999;

/// The user's objects that `names` can mean: in the current schema, public, or
/// in a schema that is named too.
async fn named_objects(link: &mut Link, names: &[String]) -> Result<Vec<Object>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let list: Vec<String> = names.iter().map(|n| literal(n)).collect();
    let list = list.join(", ");
    let sql = format!(
        "SELECT owner, object_name, object_type FROM all_objects \
         WHERE object_name IN ({list}) AND oracle_maintained = 'N' \
           AND (owner IN (SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA'), 'PUBLIC') \
                OR owner IN ({list}))"
    );
    let rows = link.rows(sql, Vec::new()).await?;
    Ok(rows.iter().map(|row| Object::from_row(row)).collect())
}

/// Refuses a query that could run code of a user: a function without
/// arguments is named like a column, and a view or a virtual column can call
/// one. Code of the server's own, row-level security policies and the order
/// methods of object types are not looked at.
pub(super) async fn refuse_user_code(link: &mut Link, statement: &Statement) -> Result<()> {
    let names = oraclesql::names(&statement.sql);
    // Too large to look up, so refused rather than taken on trust.
    if names.len() > MOST_NAMES {
        return Err(refused(statement.line));
    }
    let mut pending = named_objects(link, &names).await?;
    let mut seen = BTreeSet::new();
    while let Some(object) = pending.pop() {
        if !seen.insert(object.clone()) {
            continue;
        }
        if seen.len() > MOST_OBJECTS {
            return Err(user_code(&object.name, statement.line));
        }
        let owner_and_name = vec![object.owner.clone(), object.name.clone()];
        match object.kind.as_str() {
            "FUNCTION" | "PROCEDURE" | "PACKAGE" | "PACKAGE BODY" | "OPERATOR" | "JAVA CLASS"
            | "JAVA SOURCE" => return Err(user_code(&object.name, statement.line)),
            "SYNONYM" => {
                let sql = "SELECT table_owner, table_name, db_link FROM all_synonyms \
                           WHERE owner = :1 AND synonym_name = :2";
                for row in link.rows(sql, owner_and_name).await? {
                    if row[2].is_some() {
                        return Err(user_code(&object.name, statement.line));
                    }
                    let sql = "SELECT owner, object_name, object_type FROM all_objects \
                               WHERE owner = :1 AND object_name = :2 AND oracle_maintained = 'N'";
                    let target = row[..2].iter().cloned().map(Option::unwrap_or_default);
                    let rows = link.rows(sql, target.collect()).await?;
                    pending.extend(rows.iter().map(|row| Object::from_row(row)));
                }
            }
            "VIEW" => {
                let sql = "SELECT d.referenced_owner, d.referenced_name, d.referenced_type, \
                             d.referenced_link_name \
                           FROM all_dependencies d \
                           LEFT JOIN all_users u ON u.username = d.referenced_owner \
                           WHERE d.owner = :1 AND d.name = :2 AND d.type = 'VIEW' \
                             AND NVL(u.oracle_maintained, 'N') = 'N'";
                for row in link.rows(sql, owner_and_name).await? {
                    if row[3].is_some() {
                        return Err(user_code(&object.name, statement.line));
                    }
                    pending.push(Object::from_row(&row));
                }
            }
            "TABLE" => {
                // Virtual columns are not listed as dependencies.
                let sql = "SELECT data_default FROM all_tab_cols WHERE owner = :1 \
                           AND table_name = :2 AND virtual_column = 'YES' \
                           AND user_generated = 'YES'";
                for row in link.rows(sql, owner_and_name).await? {
                    let expression = row[0].clone().unwrap_or_default();
                    let mut names = oraclesql::names(&expression);
                    names.push(object.owner.clone());
                    pending.extend(
                        named_objects(link, &names)
                            .await?
                            .into_iter()
                            .filter(|o| o.kind != "TABLE"),
                    );
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn busy() -> DbError {
    DbError::new(ErrorKind::Busy, "A query is already running")
}

fn unavailable() -> DbError {
    DbError::other("This is not available for {0} yet").arg(Engine::Oracle.name())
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

/// The type of a column of `all_tab_columns c`, with its size.
pub(super) const COLUMN_TYPE: &str = "c.data_type || CASE \
    WHEN c.data_type IN ('VARCHAR2', 'NVARCHAR2', 'CHAR', 'NCHAR') \
      THEN '(' || c.char_length || ')' \
    WHEN c.data_type = 'RAW' THEN '(' || c.data_length || ')' \
    WHEN c.data_type = 'NUMBER' AND c.data_precision IS NOT NULL \
      THEN '(' || c.data_precision || CASE WHEN c.data_scale > 0 THEN ',' || c.data_scale END || ')' \
    ELSE '' END";

/// Sends the rows of `sql`, as SQL when there is a `plan`, after the column
/// names when there is none.
async fn stream(
    link: &mut Link,
    sql: String,
    plan: Option<oracle_export::Plan>,
    sink: RowSink<'_>,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    let (items, mut received) = mpsc::channel(64);
    let conn = link.conn().clone();
    let with_names = plan.is_none();
    let work = tokio::task::spawn_blocking(move || {
        let cursor = conn.query(&sql, &[])?;
        let columns = cursor.columns().to_vec();
        let names = columns.iter().map(|c| c.name().to_owned()).collect();
        if with_names && items.blocking_send(ReadItem::Columns(names)).is_err() {
            return Ok(());
        }
        for row in cursor {
            let row = row?;
            let cells = columns
                .iter()
                .enumerate()
                .map(|(at, column)| text(&row, at, column))
                .collect();
            // The receiver is gone once the export stops.
            if items.blocking_send(ReadItem::Row(cells)).is_err() {
                break;
            }
        }
        DriverResult::Ok(())
    });
    while let Some(item) = received.recv().await {
        if *cancel.borrow() {
            return Err(DbError::new(ErrorKind::Cancelled, "Export cancelled"));
        }
        match (item, &plan) {
            (ReadItem::Row(cells), Some(plan)) => sink(ReadItem::Written(plan.row(cells)?))?,
            (item, _) => sink(item)?,
        }
    }
    work.await
        .map_err(|_| DbError::other("The Oracle driver stopped unexpectedly"))?
        .map_err(db_error)
}

pub struct OracleSession {
    server: Server,
    /// The editor's connection. It keeps transactions and settings between runs.
    query: Mutex<Link>,
    /// Stops what the editor's connection runs.
    interrupter: StdMutex<Option<Interrupter>>,
    cancel_asked: Arc<AtomicBool>,
    writable: AtomicBool,
    /// Seconds a run of a statement may take.
    timeout: StdMutex<Option<u32>>,
    /// Browsing never waits on the editor. Opened when first needed.
    catalog: Mutex<Option<Link>>,
    /// The tables the editor loaded.
    shapes: Shapes,
    /// The last review of the users screen.
    pub(super) role_plan: roles_admin::Kept,
    /// Cancels the running planner; `false` beside it if nothing can interrupt it.
    planning: StdMutex<Option<(watch::Sender<bool>, bool)>>,
}

fn locked<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl OracleSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`OracleSession::connect_with`].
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
        let link = server.open(server.profile.opens_read_only()).await?;
        Ok(Self {
            interrupter: StdMutex::new(link.relay.as_ref().map(Relay::interrupter)),
            query: Mutex::new(link),
            writable: AtomicBool::new(!server.profile.opens_read_only()),
            server,
            cancel_asked: Default::default(),
            timeout: Default::default(),
            catalog: Default::default(),
            shapes: Default::default(),
            role_plan: Default::default(),
            planning: Default::default(),
        })
    }

    /// Runs a query of the app's own.
    pub(super) async fn catalog(&self, sql: &str, binds: &[&str]) -> Result<Rows> {
        let mut slot = self.catalog.lock().await;
        if slot.as_ref().is_none_or(|link| link.dead) {
            *slot = Some(self.server.open(true).await?);
        }
        let link = slot.as_mut().expect("opened above");
        let binds = binds.iter().map(|&v| v.to_owned()).collect();
        link.rows(sql, binds).await
    }

    fn check_writable(&self) -> Result<()> {
        if self.writable.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ))
        }
    }

    /// A connection of its own for the users screen.
    pub(super) async fn open_admin(&self) -> Result<Link> {
        self.server.open(false).await
    }

    /// A read-only connection of its own to export a table with, in one
    /// transaction.
    async fn reader(&self, schema: &str, table: &str) -> Result<Link> {
        let mut link = self.server.open(true).await?;
        let statement = Statement {
            sql: format!("SELECT * FROM {}.{}", quote(schema), quote(table)),
            line: 1,
        };
        if !self.writable.load(Ordering::SeqCst) {
            refuse_user_code(&mut link, &statement).await?;
        }
        if !link.sealed {
            link.execute("SET TRANSACTION READ ONLY".into()).await?;
        }
        Ok(link)
    }

    /// The first column of a catalog query.
    async fn names(&self, sql: &str, binds: &[&str]) -> Result<Vec<String>> {
        let rows = self.catalog(sql, binds).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect())
    }

    async fn leaves(
        &self,
        sql: &str,
        binds: &[&str],
        icon: &'static str,
        parent: &NodeRef,
    ) -> Result<Vec<Node>> {
        let names = self.names(sql, binds).await?;
        Ok(names
            .into_iter()
            .map(|label| leaf(label, icon, parent))
            .collect())
    }

    /// Runs one statement, stopping it at the query timeout or when asked.
    async fn timed(
        &self,
        link: &mut Link,
        statement: Statement,
        limit: usize,
        sink: EventSink<'_>,
    ) -> Result<()> {
        let seconds = *locked(&self.timeout);
        let interrupter = link.relay.as_ref().map(Relay::interrupter);
        if interrupter.is_none() {
            // The driver's own limit, on each wait for the server.
            let limit = seconds.map(|s| Duration::from_secs(s.into()));
            link.call(move |conn| conn.set_call_timeout(limit)).await?;
        }
        let (events, mut received) = mpsc::channel(4);
        let run = Run {
            statement,
            limit,
            read_only: !self.writable.load(Ordering::SeqCst),
            sealed: link.sealed,
            cancel: self.cancel_asked.clone(),
            events,
        };
        let conn = link.conn().clone();
        let work = tokio::task::spawn_blocking(move || run.run(&conn));
        let limit = Duration::from_secs(seconds.unwrap_or(0).into());
        let deadline = tokio::time::sleep(limit);
        tokio::pin!(deadline);
        let mut armed = seconds.is_some() && interrupter.is_some();
        let mut expired = false;
        loop {
            tokio::select! {
                event = received.recv() => match event {
                    Some(event) => sink(event),
                    None => break,
                },
                () = &mut deadline, if armed => {
                    armed = false;
                    expired = true;
                    self.cancel_asked.store(true, Ordering::SeqCst);
                    if let Some(interrupter) = &interrupter {
                        let _ = interrupter.interrupt();
                    }
                }
            }
        }
        let result = work
            .await
            .map_err(|_| DbError::other("The Oracle driver stopped unexpectedly"))?;
        if result.is_ok() && self.cancel_asked.load(Ordering::SeqCst) {
            // The interrupt arrived after the answer: read it before the next
            // statement takes it for its own.
            if link.call(Connection::ping).await.is_err() {
                let _ = link.call(Connection::ping).await;
            }
        }
        result.map_err(|failure| {
            link.dead |= failure.dead;
            let mut error = failure.error;
            if expired && error.kind == ErrorKind::Cancelled {
                error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
            }
            // The driver's own time limit, on a connection without a relay.
            if seconds.is_some() && interrupter.is_none() && error.message.contains("timeout") {
                error.kind = ErrorKind::Cancelled;
                error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
            }
            error
        })
    }
}

#[async_trait]
impl Session for OracleSession {
    fn engine(&self) -> Engine {
        Engine::Oracle
    }

    fn roles(&self) -> Option<&dyn RoleStore> {
        Some(self)
    }

    async fn children(&self, at: &NodeRef) -> Result<Vec<Node>> {
        let schema = at.schema.as_deref().unwrap_or("");
        let name = at.name.as_deref().unwrap_or("");
        let of_schema = |kind: &str| {
            format!(
                "SELECT object_name FROM all_objects WHERE owner = :1 \
                 AND object_type = '{kind}' ORDER BY object_name"
            )
        };
        Ok(match at.kind.as_str() {
            "server" => vec![
                folder("Schemas", "schema", "schemas", at),
                folder("Users", "role", "users", at),
            ],
            // There is one database to a connection, so none to pick from.
            "databases" => Vec::new(),
            "users" => {
                let sql = "SELECT username FROM all_users \
                           WHERE oracle_maintained = 'N' ORDER BY username";
                self.leaves(sql, &[], "role", at).await?
            }
            "schemas" => {
                let sql = "SELECT username FROM all_users u \
                           WHERE username = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') \
                              OR (oracle_maintained = 'N' AND EXISTS \
                                  (SELECT 1 FROM all_objects o WHERE o.owner = u.username)) \
                           ORDER BY username";
                self.names(sql, &[])
                    .await?
                    .into_iter()
                    .map(|schema| Node {
                        node: NodeRef {
                            kind: "schema".into(),
                            // There is one to a connection, which its tables are of.
                            database: Some(self.server.profile.database.clone()),
                            schema: Some(schema.clone()),
                            ..Default::default()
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
                folder("Materialized views", "matview", "matviews", at),
                folder("Stored procedures", "function", "procedures", at),
                folder("Functions", "function", "functions", at),
                folder("Packages", "function", "packages", at),
                folder("Sequences", "sequence", "sequences", at),
                folder("Synonyms", "table", "synonyms", at),
                folder("Types", "type", "types", at),
                folder("Triggers", "trigger", "triggers-of-schema", at),
            ],
            "tables" | "views" | "matviews" => {
                let (sql, kind, icon) = match at.kind.as_str() {
                    "tables" => (
                        "SELECT table_name FROM all_tables t WHERE owner = :1 \
                         AND nested = 'NO' AND secondary = 'N' AND NOT EXISTS \
                           (SELECT 1 FROM all_mviews m WHERE m.owner = t.owner \
                            AND m.mview_name = t.table_name) ORDER BY table_name",
                        "table",
                        "table",
                    ),
                    "views" => (
                        "SELECT view_name FROM all_views WHERE owner = :1 ORDER BY view_name",
                        "view",
                        "view",
                    ),
                    _ => (
                        "SELECT mview_name FROM all_mviews WHERE owner = :1 ORDER BY mview_name",
                        "matview",
                        "matview",
                    ),
                };
                self.names(sql, &[schema])
                    .await?
                    .into_iter()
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
            "procedures" => {
                self.leaves(&of_schema("PROCEDURE"), &[schema], "function", at)
                    .await?
            }
            "functions" => {
                self.leaves(&of_schema("FUNCTION"), &[schema], "function", at)
                    .await?
            }
            "packages" => {
                self.leaves(&of_schema("PACKAGE"), &[schema], "function", at)
                    .await?
            }
            "sequences" => {
                self.leaves(&of_schema("SEQUENCE"), &[schema], "sequence", at)
                    .await?
            }
            "types" => {
                self.leaves(&of_schema("TYPE"), &[schema], "type", at)
                    .await?
            }
            "triggers-of-schema" => {
                self.leaves(&of_schema("TRIGGER"), &[schema], "trigger", at)
                    .await?
            }
            "synonyms" => {
                let sql = "SELECT synonym_name FROM all_synonyms WHERE owner = :1 \
                           ORDER BY synonym_name";
                self.leaves(sql, &[schema], "table", at).await?
            }
            "table" => vec![
                folder("Columns", "column", "columns", at),
                folder("Constraints", "constraint", "constraints", at),
                folder("Indexes", "index", "indexes", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "view" => vec![
                folder("Columns", "column", "columns", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "matview" => vec![
                folder("Columns", "column", "columns", at),
                folder("Indexes", "index", "indexes", at),
            ],
            "columns" => {
                let sql = format!(
                    "SELECT c.column_name || ' : ' || {COLUMN_TYPE}, \
                       CASE WHEN EXISTS (SELECT 1 FROM all_constraints k \
                         JOIN all_cons_columns p ON p.owner = k.owner \
                           AND p.constraint_name = k.constraint_name \
                         WHERE k.constraint_type = 'P' AND k.owner = c.owner \
                           AND k.table_name = c.table_name AND p.column_name = c.column_name) \
                       THEN 1 ELSE 0 END \
                     FROM all_tab_columns c WHERE c.owner = :1 AND c.table_name = :2 \
                     ORDER BY c.column_id"
                );
                self.catalog(&sql, &[schema, name])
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
                let sql = "SELECT constraint_name FROM all_constraints \
                           WHERE owner = :1 AND table_name = :2 ORDER BY constraint_name";
                self.leaves(sql, &[schema, name], "constraint", at).await?
            }
            "indexes" => {
                let sql = "SELECT index_name FROM all_indexes \
                           WHERE table_owner = :1 AND table_name = :2 ORDER BY index_name";
                self.leaves(sql, &[schema, name], "index", at).await?
            }
            "triggers" => {
                let sql = "SELECT trigger_name FROM all_triggers \
                           WHERE table_owner = :1 AND table_name = :2 ORDER BY trigger_name";
                self.leaves(sql, &[schema, name], "trigger", at).await?
            }
            other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
        })
    }

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let mut link = self.query.try_lock().map_err(|_| busy())?;
        // Reconnecting silently would drop an open transaction, so ask the user to.
        if link.dead {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        let statements = oraclesql::split(sql);
        // From here on a cancel counts, the check of the names included.
        self.cancel_asked.store(false, Ordering::SeqCst);
        if !self.writable.load(Ordering::SeqCst) {
            // Nothing runs unless all of it may.
            for statement in &statements {
                if let Err(line) = oraclesql::reads_only(&statement.sql) {
                    return Err(refused(statement.line + line - 1));
                }
            }
            for statement in &statements {
                refuse_user_code(&mut link, statement).await?;
            }
        }
        for statement in statements {
            if self.cancel_asked.load(Ordering::SeqCst) {
                let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
                error.line = Some(statement.line);
                return Err(error);
            }
            self.timed(&mut link, statement, limit, &mut *sink).await?;
        }
        Ok(())
    }

    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value> {
        let (cancel, cancelled) = watch::channel(false);
        {
            let mut planning = locked(&self.planning);
            if planning.is_some() {
                return Err(busy());
            }
            *planning = Some((cancel, true));
        }
        let timeout = locked(&self.timeout).map(|s| Duration::from_secs(s.into()));
        let result = async {
            // A query is planned and measured on a session that cannot write. The
            // server only explains a write on one that can, and runs nothing.
            let read_only = is_query(sql) || !self.writable();
            let mut link = self.server.open(read_only).await?;
            if let Some(planning) = locked(&self.planning).as_mut() {
                planning.1 = link.relay.is_some();
            }
            oracle_plan::explain(&mut link, sql, timeout, cancelled, sent).await
        }
        .await;
        locked(&self.planning).take();
        result
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        oracle_profile::snapshot(self).await
    }

    async fn cancel(&self) -> Result<()> {
        if let Some((cancel, interruptible)) = locked(&self.planning).as_ref() {
            let _ = cancel.send(true);
            if !interruptible {
                return Err(DbError::other(CANNOT_CANCEL));
            }
        }
        // Nothing to stop when the editor is idle.
        if self.query.try_lock().is_ok() {
            return Ok(());
        }
        let interrupter = locked(&self.interrupter).clone();
        let Some(interrupter) = interrupter else {
            return Err(DbError::other(CANNOT_CANCEL));
        };
        self.cancel_asked.store(true, Ordering::SeqCst);
        interrupter
            .interrupt()
            .map_err(|_| DbError::other(CANNOT_CANCEL))
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.server.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let mut link = self.query.try_lock().map_err(|_| busy())?;
        let current = self.writable.load(Ordering::SeqCst);
        if writable != current {
            if current && !link.dead && link.in_transaction().await? {
                return Err(DbError::new(
                    ErrorKind::Busy,
                    "Commit or roll back the open transaction before disabling writing",
                ));
            }
            // A fresh connection, free of whatever the earlier runs set.
            *link = self.server.open(!writable).await?;
            *locked(&self.interrupter) = link.relay.as_ref().map(Relay::interrupter);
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
            Ok(mut link) => {
                link.dead
                    || !self.writable.load(Ordering::SeqCst)
                    || matches!(link.in_transaction().await, Ok(false))
            }
            Err(_) => false,
        }
    }

    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>> {
        let (schema, table) = oraclesql::name_parts(table);
        let sql = "SELECT num_rows FROM all_tables \
                   WHERE owner = NVL(:1, SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA')) \
                     AND table_name = :2";
        let rows = self
            .catalog(sql, &[schema.as_deref().unwrap_or(""), &table])
            .await?;
        Ok(first(&rows).and_then(|n| n.parse().ok()))
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let sql = format!(
            "SELECT c.owner, c.table_name, c.column_name, {COLUMN_TYPE}, \
               CASE WHEN EXISTS (SELECT 1 FROM all_tables t WHERE t.owner = c.owner \
                 AND t.table_name = c.table_name) THEN 0 ELSE 1 END \
             FROM all_tab_columns c JOIN all_users u ON u.username = c.owner \
             WHERE u.oracle_maintained = 'N' AND c.table_name NOT LIKE 'BIN$%' \
             ORDER BY c.owner, c.table_name, c.column_id \
             FETCH FIRST 50000 ROWS ONLY"
        );
        let mut tables: Vec<TableColumns> = Vec::new();
        for row in self.catalog(&sql, &[]).await? {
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
        let mut link = self.server.open(true).await?;
        let read_only = !self.writable.load(Ordering::SeqCst);
        let (data, shape) = oracle_edit::read(&mut link, table, filter, limit, read_only).await?;
        self.shapes.remember(table, shape);
        Ok(data)
    }

    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
        oracle_edit::statements(&self.shapes.review(table)?, table, changes)
    }

    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let shape = self.shapes.reviewed(table)?;
        let mut link = self.server.open(false).await?;
        oracle_edit::apply(&mut link, table, &shape, changes, sent).await
    }

    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure> {
        oracle_structure::read(self, table).await
    }

    async fn schema_diagram(&self, _: &str, schema: &str) -> Result<SchemaDiagram> {
        oracle_diagram::read(self, schema).await
    }

    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String> {
        oracle_structure::add_column(table, column)
    }

    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let mut link = self.server.open(false).await?;
        oracle_structure::run(&mut link, table, column, sent).await
    }

    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.reader(schema, table).await?;
        let sql = format!("SELECT * FROM {}.{}", quote(schema), quote(table));
        stream(&mut link, sql, None, sink, cancel).await
    }

    async fn read_table_for_inserts(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.reader(schema, table).await?;
        let plan = oracle_export::plan(&mut link, schema, table).await?;
        sink(ReadItem::Columns(plan.names()))?;
        sink(ReadItem::InsertColumns {
            binary: Vec::new(),
            utc: false,
            needs_names: plan.needs_names,
            identity: false,
        })?;
        let sql = plan.select(schema, table);
        stream(&mut link, sql, Some(plan), sink, cancel).await
    }

    async fn irreversible(&self, statements: &[crate::import::Statement]) -> Result<Vec<usize>> {
        Ok(oracle_import::irreversible(statements))
    }

    async fn import(&self, data: &ImportData, cancel: watch::Receiver<bool>) -> Result<Imported> {
        if !self.writable() {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let mut link = self.server.open(false).await?;
        oracle_import::import(&mut link, data, cancel).await
    }

    async fn release(&self) -> Result<Release> {
        let mut slot = self.catalog.lock().await;
        if slot.as_ref().is_none_or(|link| link.dead) {
            *slot = Some(self.server.open(true).await?);
        }
        let link = slot.as_mut().expect("opened above");
        let version = link.call(Connection::version).await?;
        Version::parse(&version.to_string())
            .map(Into::into)
            .ok_or_else(|| DbError::other("The server did not say its version"))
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
    use super::*;

    #[test]
    fn finds_the_single_address_of_a_descriptor() {
        // Arrange
        let descriptor = "(DESCRIPTION=(ADDRESS=(PROTOCOL=tcp)(HOST=db.local)(PORT=1521))\
                          (CONNECT_DATA=(SERVICE_NAME=shop)))";

        // Act
        let (_, address) = relayable(descriptor).unwrap();

        // Assert
        assert_eq!(address, ("db.local".to_owned(), 1521));
    }

    #[test]
    fn leaves_a_tls_descriptor_to_the_driver() {
        // Act
        let found = relayable("(DESCRIPTION=(ADDRESS=(PROTOCOL=tcps)(HOST=db)(PORT=2484)))");

        // Assert
        assert!(found.is_none());
    }

    #[test]
    fn refuses_a_service_name_that_adds_to_the_descriptor() {
        // Act
        let result = plain("shop)(SERVER=x", "$#", "Database");

        // Assert
        assert!(result.is_err());
    }
}
