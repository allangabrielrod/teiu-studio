//! The Cassandra session.
//!
//! A script is split into statements, since the protocol takes one at a time.
//! Cassandra has no read-only session and no transaction, so a read-only
//! connection runs only the statements of a short list, checked before any runs.
//!
//! The profile has no field of its own for the datacenter: its host holds the
//! contact points, separated by commas, then `/` and the local datacenter.
//!
//! Through an SSH tunnel every node the driver knows is reached through the
//! first contact point, since no other address can be.

use crate::versions::{Release, Version};
use std::collections::BTreeMap;
use std::future::Future;
use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use async_trait::async_trait;
use scylla::client::PoolSize;
use scylla::client::execution_profile::ExecutionProfile;
use scylla::client::session::Session as Driver;
use scylla::client::session_builder::SessionBuilder;
use scylla::cluster::metadata::Peer;
use scylla::errors::{ExecutionError, RequestAttemptError, TranslationError};
use scylla::policies::address_translator::{AddressTranslator, UntranslatedPeer};
use scylla::policies::host_filter::HostFilter;
use scylla::response::{PagingState, PagingStateResponse};
use scylla::statement::Consistency;
use scylla::statement::unprepared::Statement;
use scylla::value::{CqlValue, Row};
use tokio::sync::{Mutex, watch};
use uuid::Uuid;

mod edit;
pub mod import;
mod schema;
mod trace;

use super::cassandra_value::{cell, literal};
use super::postgres::{ROWS_PER_EVENT, clip};
use super::{
    Change, ClusteringKey, ColumnDefinition, ColumnType, DbError, Engine, ErrorKind, EventSink,
    Node, NodeRef, Profile, QueryEvent, ReadItem, Result, RowSink, SchemaDiagram, ScriptSink,
    Session, SslMode, StatsSnapshot, TableColumns, TableData, TableKeys, TableRef, TableStructure,
};
use crate::cql;
use crate::import::{ImportData, Imported};
use crate::ssh::{Forward, SshAccess, Tunnel};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// For the app's own queries, which have no setting.
const CATALOG_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PAGE: usize = 5_000;

const READ_ONLY_STATEMENTS: &str =
    "This connection is read-only: only SELECT, USE, LIST and DESCRIBE run";
const STILL_RUNNING: &str = "Cassandra cannot stop a statement: a change may still be applied.";
const TIMED_OUT: &str = "It ran longer than the query timeout in Settings. Cassandra cannot stop a statement: a change may still be applied.";

/// Keyspaces the server keeps for itself.
const SYSTEM_KEYSPACES: [&str; 7] = [
    "system",
    "system_auth",
    "system_distributed",
    "system_schema",
    "system_traces",
    "system_views",
    "system_virtual_schema",
];

/// The contact points and the local datacenter of a profile's host.
fn destination(host: &str) -> (Vec<String>, Option<String>) {
    let (contacts, datacenter) = host.split_once('/').unwrap_or((host, ""));
    let contacts = contacts
        .split(',')
        .map(|c| c.trim().trim_matches(['[', ']']).to_owned())
        .filter(|c| !c.is_empty())
        .collect();
    let datacenter = Some(datacenter.trim().to_owned()).filter(|d| !d.is_empty());
    (contacts, datacenter)
}

fn address(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Sends every node's address to the tunnel.
struct Tunneled(SocketAddr);

#[async_trait]
impl AddressTranslator for Tunneled {
    async fn translate_address(
        &self,
        _: &UntranslatedPeer,
    ) -> std::result::Result<SocketAddr, TranslationError> {
        Ok(self.0)
    }
}

/// Opens connections to one node only, as through a tunnel they all end at the
/// same one.
struct OneNode {
    datacenter: Option<String>,
    chosen: StdMutex<Option<Uuid>>,
}

impl HostFilter for OneNode {
    fn accept(&self, peer: &Peer) -> bool {
        if self.datacenter.is_some() && peer.datacenter != self.datacenter {
            return false;
        }
        *locked(&self.chosen).get_or_insert(peer.host_id) == peer.host_id
    }
}

fn locked<T>(mutex: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The line of a syntax error, which the server writes as `line 2:7 …`.
fn line_of(message: &str) -> Option<u32> {
    let (_, rest) = message.split_once("line ")?;
    rest.split_once(':')?.0.parse().ok()
}

fn request_error(error: ExecutionError) -> DbError {
    match error {
        ExecutionError::LastAttemptError(RequestAttemptError::DbError(_, message)) => {
            let line = line_of(&message);
            let mut error = DbError::new(ErrorKind::Sql, message);
            error.line = line;
            error
        }
        ExecutionError::BadQuery(error) => DbError::other(error),
        other => DbError::new(ErrorKind::Connection, other.to_string()),
    }
}

/// What to check after a failed connection. The texts are fixed.
fn connection_hint(message: &str) -> &'static str {
    let message = message.to_ascii_lowercase();
    if ["authenticat", "credentials", "password"]
        .iter()
        .any(|word| message.contains(word))
    {
        "Check the user and the password."
    } else if message.contains("certificate") || message.contains("tls") {
        "Check the TLS option and the server certificate."
    } else {
        "Check the contact points, the port and the local datacenter."
    }
}

fn connection_error(message: String) -> DbError {
    let hint = connection_hint(&message);
    let mut error = DbError::new(ErrorKind::Connection, message);
    error.hint = Some(hint.to_owned());
    error
}

fn busy() -> DbError {
    DbError::new(ErrorKind::Busy, "A query is already running")
}

fn unavailable() -> DbError {
    DbError::other("This is not available for {0} yet").arg(Engine::Cassandra.name())
}

fn stopped() -> DbError {
    let mut error = DbError::new(ErrorKind::Cancelled, "Query cancelled");
    error.hint = Some(STILL_RUNNING.to_owned());
    error
}

fn quote(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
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

/// A column of `system_schema.columns`.
struct SchemaColumn {
    name: String,
    data_type: String,
    kind: String,
    position: i32,
    order: String,
}

impl SchemaColumn {
    /// Partition key first, then clustering key, each in its own order.
    fn rank(&self) -> (u8, i32) {
        match self.kind.as_str() {
            "partition_key" => (0, self.position),
            "clustering" => (1, self.position),
            _ => (2, 0),
        }
    }
}

pub struct CassandraSession {
    driver: Driver,
    profile: Profile,
    /// The keyspace unqualified names are in, empty when none.
    keyspace: StdMutex<String>,
    /// Held while the editor runs.
    editor: Mutex<()>,
    cancel: watch::Sender<bool>,
    writable: AtomicBool,
    timeout: StdMutex<Option<u32>>,
    version: Version,
    /// The columns of the tables the table editor loaded, by keyspace and name.
    loaded: StdMutex<edit::Loaded>,
    /// The tunnel and its local port last as long as the session.
    _tunnel: Option<(Tunnel, Forward)>,
}

impl CassandraSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`CassandraSession::connect_with`].
    pub async fn connect(profile: Profile, password: String) -> Result<Self> {
        Self::connect_with(profile, password, &SshAccess::default()).await
    }

    pub async fn connect_with(profile: Profile, password: String, ssh: &SshAccess) -> Result<Self> {
        let (contacts, datacenter) = destination(&profile.host);
        let Some(first) = contacts.first() else {
            return Err(DbError::other("Enter at least one contact point"));
        };
        let tunnel = match &profile.ssh {
            Some(settings) => {
                let tunnel = Tunnel::open(settings, ssh).await?;
                let forward = tunnel.forward(first, profile.port).await?;
                Some((tunnel, forward))
            }
            None => None,
        };
        let execution = ExecutionProfile::builder()
            .consistency(Consistency::LocalOne)
            // Each request is timed here, where the setting can change.
            .request_timeout(None)
            .build()
            .into_handle();
        let mut builder = SessionBuilder::new()
            .default_execution_profile_handle(execution)
            .connection_timeout(CONNECT_TIMEOUT)
            .pool_size(PoolSize::PerHost(NonZeroUsize::MIN))
            // A trace is written after the answer it belongs to.
            .tracing_info_fetch_attempts(trace::FETCH_ATTEMPTS)
            .tracing_info_fetch_interval(trace::FETCH_INTERVAL)
            // The tree reads the schema itself.
            .fetch_schema_metadata(false);
        builder = match &tunnel {
            Some((_, forward)) => builder
                .known_node_addr(forward.address())
                .address_translator(Arc::new(Tunneled(forward.address())))
                .host_filter(Arc::new(OneNode {
                    datacenter: datacenter.clone(),
                    chosen: Default::default(),
                })),
            None => builder.known_nodes(contacts.iter().map(|c| address(c, profile.port))),
        };
        if let Some(datacenter) = &datacenter {
            builder = builder.prefer_datacenter(datacenter.clone());
        }
        if !profile.user.is_empty() {
            builder = builder.user(profile.user.clone(), password);
        }
        if !profile.database.is_empty() {
            builder = builder.use_keyspace(profile.database.clone(), true);
        }
        if profile.ssl != SslMode::Off {
            let config = super::cassandra_tls::config(&contacts, tunnel.is_some())?;
            builder = builder.tls_context(Some(config));
        }
        let failed = |message: String| {
            tunnel
                .as_ref()
                .and_then(|(_, forward)| forward.failure())
                .unwrap_or_else(|| connection_error(message))
        };
        let driver = Box::pin(builder.build())
            .await
            .map_err(|e| failed(e.to_string()))?;

        if let Some(datacenter) = &datacenter {
            let state = driver.get_cluster_state();
            let known: Vec<&str> = state
                .get_nodes_info()
                .iter()
                .filter_map(|node| node.datacenter.as_deref())
                .collect();
            if !known.is_empty() && !known.contains(&datacenter.as_str()) {
                let mut error = DbError::new(
                    ErrorKind::Connection,
                    "No node of the cluster is in the datacenter {0}",
                );
                error.hint = Some(connection_hint("").to_owned());
                return Err(error.arg(datacenter));
            }
        }
        let writable = AtomicBool::new(!profile.opens_read_only());
        let mut session = Self {
            keyspace: StdMutex::new(profile.database.clone()),
            driver,
            profile,
            editor: Default::default(),
            cancel: watch::channel(false).0,
            writable,
            timeout: Default::default(),
            version: Version::default(),
            loaded: Default::default(),
            _tunnel: None,
        };
        // Also tells that the pool can serve queries.
        let rows = session
            .rows("SELECT release_version FROM system.local", ())
            .await
            .map_err(|mut error| {
                error.kind = ErrorKind::Connection;
                error
            })?;
        session.version = rows
            .first()
            .and_then(|row| row.first().cloned().flatten())
            .and_then(|v| Version::parse(&v))
            .unwrap_or_default();
        session._tunnel = tunnel;
        Ok(session)
    }

    /// The rows of one of the app's own queries, all of them, as text.
    async fn rows(
        &self,
        sql: &str,
        values: impl scylla::serialize::row::SerializeRow,
    ) -> Result<Vec<Vec<Option<String>>>> {
        let query = self.driver.query_unpaged(sql, values);
        let result = tokio::time::timeout(CATALOG_TIMEOUT, query)
            .await
            .map_err(|_| connection_error("The server did not answer in time".into()))?
            .map_err(request_error)?;
        let result = result.into_rows_result().map_err(DbError::other)?;
        let mut rows = Vec::new();
        for row in result.rows::<Row>().map_err(DbError::other)? {
            let row = row.map_err(DbError::other)?;
            rows.push(row.columns.iter().map(|v| v.as_ref().map(cell)).collect());
        }
        Ok(rows)
    }

    /// The first column of a query of the app's own.
    async fn names(
        &self,
        sql: &str,
        values: impl scylla::serialize::row::SerializeRow,
    ) -> Result<Vec<String>> {
        let rows = self.rows(sql, values).await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.into_iter().next().flatten())
            .collect())
    }

    /// The columns of the tables of a keyspace, or of one of them.
    async fn columns(
        &self,
        keyspace: &str,
        table: Option<&str>,
    ) -> Result<BTreeMap<String, Vec<SchemaColumn>>> {
        let select = "SELECT table_name, column_name, type, kind, position, clustering_order \
                      FROM system_schema.columns WHERE keyspace_name = ?";
        let rows = match table {
            Some(table) => {
                let sql = format!("{select} AND table_name = ?");
                self.rows(&sql, (keyspace, table)).await?
            }
            None => self.rows(select, (keyspace,)).await?,
        };
        let mut tables: BTreeMap<String, Vec<SchemaColumn>> = BTreeMap::new();
        for row in rows {
            let mut fields = row.into_iter().map(Option::unwrap_or_default);
            let mut field = || fields.next().unwrap_or_default();
            let table = field();
            tables.entry(table).or_default().push(SchemaColumn {
                name: field(),
                data_type: field(),
                kind: field(),
                position: field().parse().unwrap_or_default(),
                order: field(),
            });
        }
        for columns in tables.values_mut() {
            columns.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.name.cmp(&b.name)));
        }
        Ok(tables)
    }

    async fn keyspaces(&self) -> Result<Vec<String>> {
        let mut names = self
            .names("SELECT keyspace_name FROM system_schema.keyspaces", ())
            .await?;
        // The server's own are left out, but not the one connected to.
        names.retain(|name| {
            !SYSTEM_KEYSPACES.contains(&name.as_str()) || *name == self.profile.database
        });
        names.sort();
        Ok(names)
    }

    /// Waits for a request of the editor, unless it is cancelled or times out.
    async fn bounded<T>(&self, request: impl Future<Output = Result<T>>) -> Result<T> {
        let mut cancelled = self.cancel.subscribe();
        let seconds = *locked(&self.timeout);
        let limit = async {
            match seconds {
                Some(seconds) => tokio::time::sleep(Duration::from_secs(seconds.into())).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            biased;
            _ = cancelled.wait_for(|asked| *asked) => Err(stopped()),
            result = request => result,
            () = limit => {
                let mut error = stopped();
                error.hint = Some(TIMED_OUT.to_owned());
                Err(error)
            }
        }
    }

    /// Runs one statement, passing what it returns to `sink`. Rows past the
    /// limit are not asked for, since only reads return pages.
    async fn run(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        if let Some(keyspace) = cql::used_keyspace(sql) {
            let used = async {
                self.driver
                    .use_keyspace(keyspace.clone(), true)
                    .await
                    .map_err(|e| DbError::new(ErrorKind::Sql, e.to_string()))
            };
            self.bounded(used).await?;
            *locked(&self.keyspace) = keyspace;
            sink(QueryEvent::StatementEnd {
                affected: 0,
                truncated: false,
                clipped: false,
            });
            return Ok(());
        }
        let mut statement = Statement::new(sql);
        statement.set_page_size(limit.saturating_add(1).min(MAX_PAGE) as i32);
        let mut state = PagingState::start();
        let (mut count, mut truncated, mut clipped) = (0usize, false, false);
        let mut first = true;
        loop {
            let request = async {
                self.driver
                    .query_single_page(statement.clone(), (), state.clone())
                    .await
                    .map_err(request_error)
            };
            let (result, next) = self.bounded(request).await?;
            if !result.is_rows() {
                break;
            }
            let result = result.into_rows_result().map_err(DbError::other)?;
            if first {
                first = false;
                sink(QueryEvent::Columns {
                    names: result
                        .column_specs()
                        .iter()
                        .map(|c| c.name().to_owned())
                        .collect(),
                });
            }
            let mut rows = Vec::new();
            for row in result.rows::<Row>().map_err(DbError::other)? {
                let row = row.map_err(DbError::other)?;
                if count == limit {
                    truncated = true;
                    break;
                }
                count += 1;
                let cells = row.columns.iter().map(|value| {
                    value.as_ref().map(|value| {
                        let (text, cut) = clip(&cell(value));
                        clipped |= cut;
                        text
                    })
                });
                rows.push(cells.collect());
                if rows.len() == ROWS_PER_EVENT {
                    sink(QueryEvent::Rows {
                        rows: std::mem::take(&mut rows),
                    });
                }
            }
            if !rows.is_empty() {
                sink(QueryEvent::Rows { rows });
            }
            match next {
                PagingStateResponse::HasMorePages { state: more } if !truncated => state = more,
                _ => break,
            }
        }
        sink(QueryEvent::StatementEnd {
            affected: count as u64,
            truncated,
            clipped,
        });
        Ok(())
    }
}

impl CassandraSession {
    /// Every row of a table or view, each value written by `text`, which is told
    /// the position of its column.
    async fn read_all(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
        text: impl Fn(usize, &CqlValue) -> String + Send,
    ) -> Result<()> {
        let mut statement =
            Statement::new(format!("SELECT * FROM {}.{}", quote(schema), quote(table)));
        statement.set_page_size(1_000);
        let mut state = PagingState::start();
        let mut first = true;
        loop {
            if *cancel.borrow() {
                return Err(DbError::new(ErrorKind::Cancelled, "Export cancelled"));
            }
            let request = self
                .driver
                .query_single_page(statement.clone(), (), state.clone());
            let (result, next) = tokio::time::timeout(CATALOG_TIMEOUT, request)
                .await
                .map_err(|_| connection_error("The server did not answer in time".into()))?
                .map_err(request_error)?;
            let result = result.into_rows_result().map_err(DbError::other)?;
            if first {
                first = false;
                sink(ReadItem::Columns(
                    result
                        .column_specs()
                        .iter()
                        .map(|c| c.name().to_owned())
                        .collect(),
                ))?;
            }
            for row in result.rows::<Row>().map_err(DbError::other)? {
                let row = row.map_err(DbError::other)?;
                sink(ReadItem::Row(
                    row.columns
                        .iter()
                        .enumerate()
                        .map(|(at, v)| v.as_ref().map(|v| text(at, v)))
                        .collect(),
                ))?;
            }
            match next {
                PagingStateResponse::HasMorePages { state: more } => state = more,
                PagingStateResponse::NoMorePages => return Ok(()),
            }
        }
    }

    /// The rows of a table as the literals of its `INSERT`s. A view takes none,
    /// and a counter can only be added to, so neither is exported.
    async fn read_literals(
        &self,
        keyspace: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut tables = self.columns(keyspace, Some(table)).await?;
        let columns = tables.remove(table).unwrap_or_default();
        if columns.iter().any(|c| c.data_type == "counter") {
            return Err(DbError::other(
                "A counter table cannot be exported as inserts: a counter can only be added to",
            ));
        }
        let views = self
            .names(
                "SELECT view_name FROM system_schema.views WHERE keyspace_name = ?",
                (keyspace,),
            )
            .await?;
        if views.iter().any(|view| view == table) {
            return Err(DbError::other(
                "A materialized view takes no inserts: export its table",
            ));
        }
        // `SELECT *` puts the keys first, then the other columns by name, static
        // ones before the rest.
        let mut ordered: Vec<&SchemaColumn> = columns.iter().collect();
        ordered.sort_by_key(|c| (c.rank(), c.kind != "static", c.name.clone()));
        let types: Vec<String> = ordered.iter().map(|c| c.data_type.clone()).collect();
        self.read_all(keyspace, table, sink, cancel, move |at, value| {
            match (value, types.get(at)) {
                // A value of no bytes has no literal of its own.
                (CqlValue::Empty, Some(kind)) => format!("blobAs{kind}(0x)"),
                _ => literal(value),
            }
        })
        .await
    }
}

#[async_trait]
impl Session for CassandraSession {
    fn engine(&self) -> Engine {
        Engine::Cassandra
    }

    async fn children(&self, at: &NodeRef) -> Result<Vec<Node>> {
        let keyspace = at.database.as_deref().unwrap_or("");
        let name = at.name.as_deref().unwrap_or("");
        let leaves = |names: Vec<String>, icon| -> Vec<Node> {
            names.into_iter().map(|n| leaf(n, icon, at)).collect()
        };
        Ok(match at.kind.as_str() {
            "server" => vec![
                folder("Keyspaces", "schema", "databases", at),
                folder("Roles", "role", "roles", at),
            ],
            "databases" => self
                .keyspaces()
                .await?
                .into_iter()
                .map(|keyspace| Node {
                    node: NodeRef {
                        kind: "keyspace".into(),
                        database: Some(keyspace.clone()),
                        ..Default::default()
                    },
                    label: keyspace,
                    icon: "schema",
                    dir: false,
                    expandable: true,
                })
                .collect(),
            "roles" => {
                let rows = self.names("LIST ROLES", ()).await?;
                leaves(rows, "role")
            }
            "keyspace" => vec![
                folder("Tables", "table", "tables", at),
                folder("Materialized views", "matview", "matviews", at),
                folder("User types", "type", "types", at),
                folder("Functions", "function", "functions", at),
            ],
            "tables" | "matviews" => {
                let (sql, kind, icon) = match at.kind.as_str() {
                    "tables" => (
                        "SELECT table_name FROM system_schema.tables WHERE keyspace_name = ?",
                        "table",
                        "table",
                    ),
                    _ => (
                        "SELECT view_name FROM system_schema.views WHERE keyspace_name = ?",
                        "matview",
                        "matview",
                    ),
                };
                self.names(sql, (keyspace,))
                    .await?
                    .into_iter()
                    .map(|table| Node {
                        node: NodeRef {
                            kind: kind.into(),
                            // The table screens take the keyspace from here.
                            schema: at.database.clone(),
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
            "types" => {
                let sql = "SELECT type_name FROM system_schema.types WHERE keyspace_name = ?";
                leaves(self.names(sql, (keyspace,)).await?, "type")
            }
            "functions" => {
                let mut names = Vec::new();
                for (table, column) in [
                    ("functions", "function_name"),
                    ("aggregates", "aggregate_name"),
                ] {
                    let sql = format!(
                        "SELECT {column}, argument_types FROM system_schema.{table} \
                         WHERE keyspace_name = ?"
                    );
                    for row in self.rows(&sql, (keyspace,)).await? {
                        let mut fields = row.into_iter().map(Option::unwrap_or_default);
                        let name = fields.next().unwrap_or_default();
                        // A list of the type names, written `['int', 'text']`.
                        let arguments = fields.next().unwrap_or_default();
                        let arguments = arguments.trim_matches(['[', ']']).replace('\'', "");
                        names.push(format!("{name}({arguments})"));
                    }
                }
                names.sort();
                leaves(names, "function")
            }
            "table" => vec![
                folder("Columns", "column", "columns", at),
                folder("Indexes", "index", "indexes", at),
            ],
            "matview" => vec![folder("Columns", "column", "columns", at)],
            "columns" => self
                .columns(keyspace, Some(name))
                .await?
                .into_values()
                .flatten()
                .map(|column| {
                    let icon = if column.rank().0 < 2 { "key" } else { "column" };
                    leaf(format!("{} : {}", column.name, column.data_type), icon, at)
                })
                .collect(),
            "indexes" => {
                let sql = "SELECT index_name FROM system_schema.indexes \
                           WHERE keyspace_name = ? AND table_name = ?";
                leaves(self.names(sql, (keyspace, name)).await?, "index")
            }
            other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
        })
    }

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let _editor = self.editor.try_lock().map_err(|_| busy())?;
        let statements = cql::split(sql);
        if !self.writable.load(Ordering::SeqCst) {
            // Nothing runs unless all of it may.
            if let Some(refused) = statements.iter().find(|s| !cql::reads_only(&s.sql)) {
                let mut error = DbError::new(ErrorKind::ReadOnly, READ_ONLY_STATEMENTS);
                error.line = Some(refused.line);
                return Err(error);
            }
        }
        self.cancel.send_replace(false);
        for statement in &statements {
            self.run(&statement.sql, limit, &mut *sink)
                .await
                .map_err(|mut error| {
                    // Counted from the start of the script.
                    error.line = Some(statement.line + error.line.unwrap_or(1) - 1);
                    error
                })?;
        }
        Ok(())
    }

    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value> {
        self.trace(sql, sent).await
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        Err(unavailable())
    }

    async fn cancel(&self) -> Result<()> {
        self.cancel.send_replace(true);
        Ok(())
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let _editor = self.editor.try_lock().map_err(|_| busy())?;
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()> {
        *locked(&self.timeout) = seconds;
        Ok(())
    }

    async fn can_close(&self) -> bool {
        self.editor.try_lock().is_ok()
    }

    async fn estimate_rows(&self, _: &str) -> Result<Option<i64>> {
        Ok(None)
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let keyspaces = match self.profile.database.as_str() {
            "" => self.keyspaces().await?,
            keyspace => vec![keyspace.to_owned()],
        };
        let mut found = Vec::new();
        for keyspace in keyspaces {
            let views = self
                .names(
                    "SELECT view_name FROM system_schema.views WHERE keyspace_name = ?",
                    (keyspace.as_str(),),
                )
                .await?;
            for (table, columns) in self.columns(&keyspace, None).await? {
                found.push(TableColumns {
                    schema: keyspace.clone(),
                    view: views.contains(&table),
                    table,
                    columns: columns
                        .into_iter()
                        .map(|c| ColumnType {
                            name: c.name,
                            data_type: c.data_type,
                        })
                        .collect(),
                });
            }
        }
        Ok(found)
    }

    async fn table_keys(&self, script: &str) -> Result<Option<TableKeys>> {
        let Some((keyspace, table)) = cql::table_named(script) else {
            return Ok(None);
        };
        let keyspace = keyspace.unwrap_or_else(|| locked(&self.keyspace).clone());
        if keyspace.is_empty() {
            return Ok(None);
        }
        let mut tables = self.columns(&keyspace, Some(&table)).await?;
        let Some(columns) = tables.remove(&table) else {
            return Ok(None);
        };
        let mut keys = TableKeys {
            partition: Vec::new(),
            clustering: Vec::new(),
        };
        for column in columns {
            match column.rank().0 {
                0 => keys.partition.push(column.name),
                1 => keys.clustering.push(ClusteringKey {
                    descending: column.order == "desc",
                    name: column.name,
                }),
                _ => {}
            }
        }
        Ok(Some(keys))
    }

    async fn table_rows(&self, table: &TableRef, filter: &str, limit: usize) -> Result<TableData> {
        self.load_rows(table, filter, limit).await
    }

    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
        Ok(self
            .planned(table, changes)?
            .into_iter()
            .map(|change| format!("{};", change.sql))
            .collect())
    }

    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.apply(table, changes, sent).await
    }

    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure> {
        self.structure(table).await
    }

    async fn schema_diagram(&self, _: &str, keyspace: &str) -> Result<SchemaDiagram> {
        self.diagram(keyspace).await
    }

    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String> {
        schema::add_column_statement(table, column)
    }

    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.alter_add(table, column, sent).await
    }

    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        self.read_all(schema, table, sink, cancel, |_, value| cell(value))
            .await
    }

    /// The values are written as CQL literals.
    async fn read_table_for_inserts(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        self.read_literals(schema, table, sink, cancel).await
    }

    /// No statement that writes can be undone, so each one is confirmed.
    async fn irreversible(&self, statements: &[crate::import::Statement]) -> Result<Vec<usize>> {
        Ok(statements
            .iter()
            .enumerate()
            .filter(|(_, s)| !cql::reads_only(&s.sql))
            .map(|(at, _)| at)
            .collect())
    }

    async fn import(&self, data: &ImportData, cancel: watch::Receiver<bool>) -> Result<Imported> {
        self.import_data(data, cancel).await
    }

    async fn release(&self) -> Result<Release> {
        // Zero when the server did not say.
        if self.version == Version::default() {
            return Err(DbError::other("The server did not say its version"));
        }
        Ok(self.version.into())
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    /// Only for PostgreSQL's and MySQL's client tools.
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
    fn separates_the_datacenter_from_the_contact_points() {
        // Act
        let parts = destination("a.local, b.local/dc2");

        // Assert
        assert_eq!(
            parts,
            (vec!["a.local".into(), "b.local".into()], Some("dc2".into()))
        );
    }

    #[test]
    fn brackets_an_ipv6_contact_point() {
        // Act
        let text = address("::1", 9042);

        // Assert
        assert_eq!(text, "[::1]:9042");
    }

    #[test]
    fn reads_the_line_of_a_syntax_error() {
        // Act
        let line = line_of("line 2:7 no viable alternative at input 'FRM'");

        // Assert
        assert_eq!(line, Some(2));
    }
}
