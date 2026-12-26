//! Contract every database engine implements, and where an engine's driver is chosen.

pub mod cassandra;
mod cassandra_tls;
mod cassandra_value;
pub mod documents;
pub mod keys;
pub mod mongo;
mod mongo_insight;
mod mongo_profile;
mod mongo_transfer;
pub mod mysql;
mod mysql_diagram;
mod mysql_edit;
pub mod mysql_import;
mod mysql_plan;
mod mysql_profile;
mod mysql_roles;
mod mysql_structure;
pub mod oracle;
mod oracle_diagram;
mod oracle_edit;
pub(crate) mod oracle_export;
pub mod oracle_import;
mod oracle_literal;
mod oracle_plan;
mod oracle_profile;
mod oracle_relay;
mod oracle_roles;
mod oracle_stop;
mod oracle_structure;
mod oracle_value;
pub mod postgres;
mod postgres_diagram;
mod postgres_edit;
mod postgres_objects;
mod postgres_profile;
mod postgres_roles;
mod postgres_structure;
pub(crate) mod redis_gate;
pub mod redis_store;
pub mod roles;
mod roles_admin;
pub mod sqlserver;
pub mod sqlserver_backup;
mod sqlserver_diagram;
mod sqlserver_edit;
mod sqlserver_export;
pub mod sqlserver_import;
mod sqlserver_plan;
mod sqlserver_profile;
mod sqlserver_roles;
mod sqlserver_structure;
mod sqlserver_value;

use std::sync::Arc;

use crate::ssh::{Forward, SshAccess};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::import::{ImportData, Imported, Statement};
use crate::versions::{self, Feature, Release};

/// The database product a connection talks to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    /// Profiles saved without an engine are PostgreSQL ones.
    #[default]
    Postgres,
    Mysql,
    SqlServer,
    Oracle,
    MongoDb,
    Redis,
    Cassandra,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Self::Postgres => "PostgreSQL",
            Self::Mysql => "MySQL",
            Self::SqlServer => "SQL Server",
            Self::Oracle => "Oracle",
            Self::MongoDb => "MongoDB",
            Self::Redis => "Redis",
            Self::Cassandra => "Cassandra",
        }
    }
}

/// Opens a session with the driver of the profile's engine.
pub async fn connect(
    profile: Profile,
    password: String,
    ssh: &SshAccess,
) -> Result<Arc<dyn Session>> {
    match profile.engine {
        Engine::Postgres => Ok(Arc::new(
            postgres::PgSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::Mysql => Ok(Arc::new(
            mysql::MySqlSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::SqlServer => Ok(Arc::new(
            sqlserver::SqlServerSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::Cassandra => Ok(Arc::new(
            cassandra::CassandraSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::MongoDb => Ok(Arc::new(
            mongo::MongoSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::Redis => Ok(Arc::new(
            redis_store::RedisSession::connect_with(profile, password, ssh).await?,
        )),
        Engine::Oracle => Ok(Arc::new(
            oracle::OracleSession::connect_with(profile, password, ssh).await?,
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SslMode {
    Off,
    Prefer,
    Require,
    VerifyFull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Environment {
    Development,
    Staging,
    Production,
}

/// How to sign in to the SSH server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshMethod {
    /// A private key file. Profiles saved without a method use it.
    #[default]
    Key,
    /// The keys held by `ssh-agent`.
    Agent,
    /// A password, kept only in the system password store.
    Password,
}

/// The SSH server a connection goes through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ssh {
    pub host: String,
    pub port: u16,
    pub user: String,
    #[serde(default)]
    pub method: SshMethod,
    /// Path of the private key file, used by [`SshMethod::Key`]. Its passphrase
    /// is never part of the profile.
    #[serde(default)]
    pub key_file: String,
}

/// What only a MongoDB connection has.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mongo {
    /// Empty to connect to the one host alone.
    pub replica_set: String,
    /// The secret in the password store is a whole connection string, which
    /// then says where and how to connect instead of the other fields.
    pub connection_string: bool,
}

/// How an Oracle connection names what it connects to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectBy {
    #[default]
    Service,
    Sid,
    /// A name from `tnsnames.ora`, or a whole connect descriptor.
    Tns,
}

/// The privilege an Oracle connection signs in with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OracleRole {
    #[default]
    Default,
    Sysdba,
    Sysoper,
}

/// What only Oracle connections have. The profile's `database` holds the
/// service name, the SID or the TNS name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OracleOptions {
    pub connect_by: ConnectBy,
    pub role: OracleRole,
    /// The folder of a wallet (`ewallet.pem`) and of `tnsnames.ora`.
    pub wallet: String,
}

/// How the servers of a Redis connection are arranged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RedisMode {
    #[default]
    Standalone,
    /// The host and port are those of a Sentinel, which says where the master is.
    Sentinel,
    /// The host and port are those of any node of the cluster.
    Cluster,
}

/// What only Redis connections have.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RedisOptions {
    pub mode: RedisMode,
    /// The name Sentinel knows the master by.
    pub master: String,
}

/// A saved connection. The password is never part of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub engine: Engine,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub ssl: SslMode,
    pub environment: Environment,
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<Ssh>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mongo: Option<Mongo>,
    /// `None` for other engines, and then Oracle's defaults apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oracle: Option<OracleOptions>,
    /// `None` for other engines, and then the server is a standalone one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redis: Option<RedisOptions>,
}

impl Profile {
    /// Production and read-only connections open without write access.
    pub fn opens_read_only(&self) -> bool {
        self.read_only || self.environment == Environment::Production
    }

    /// Whether the stored password is a whole connection string.
    pub fn uses_connection_string(&self) -> bool {
        self.mongo.as_ref().is_some_and(|m| m.connection_string)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    Sql,
    Cancelled,
    ReadOnly,
    Connection,
    /// The tunnel failed, before the database was involved.
    Ssh,
    Busy,
    Other,
}

/// An SSH server key the user has not trusted yet. All of it is public.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostKey {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    /// The key in OpenSSH format.
    pub key: String,
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct DbError {
    pub kind: ErrorKind,
    /// The app's own messages are written in English with `{0}`… where `args` go,
    /// so that the interface can translate them.
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    /// 1-based line of the script where the server located the problem.
    pub line: Option<u32>,
    pub host_key: Option<Box<HostKey>>,
    /// Boxed to keep the error small.
    #[serde(flatten)]
    pub values: Box<Values>,
}

/// What goes in the placeholders of an error's texts.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Values {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// For a `detail` written by the app; empty for the server's own.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub detail_args: Vec<String>,
    /// A failed import left some of its changes in the database.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

impl DbError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
            hint: None,
            line: None,
            host_key: None,
            values: Box::default(),
        }
    }

    pub fn other(message: impl ToString) -> Self {
        Self::new(ErrorKind::Other, message.to_string())
    }

    /// Fills the next placeholder of `message`.
    pub fn arg(mut self, value: impl ToString) -> Self {
        self.values.args.push(value.to_string());
        self
    }
}

pub type Result<T> = std::result::Result<T, DbError>;

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum QueryEvent {
    Columns {
        names: Vec<String>,
    },
    /// The type of each of those columns, which Oracle sends so that SQL inserts
    /// of a result can write its values.
    ColumnTypes {
        types: Vec<String>,
    },
    /// Which of those columns hold binary data, shown in hexadecimal. MySQL and
    /// SQL Server send it, for results that have such columns.
    BinaryColumns {
        columns: Vec<usize>,
    },
    Rows {
        rows: Vec<Vec<Option<String>>>,
    },
    StatementEnd {
        affected: u64,
        truncated: bool,
        /// Some value was too long to send whole.
        clipped: bool,
    },
}

/// What reading a whole table produces: its column names, then every row.
pub enum ReadItem {
    Columns(Vec<String>),
    Row(Vec<Option<String>>),
    /// What the SQL inserts of MySQL and SQL Server need to know, sent after the column names.
    InsertColumns {
        /// Positions of the columns whose values are binary.
        binary: Vec<usize>,
        /// Some column is a `TIMESTAMP`, and was read in UTC.
        utc: bool,
        /// The table has generated or invisible columns, so the inserts
        /// cannot do without column names.
        needs_names: bool,
        /// Values go into a SQL Server identity column.
        identity: bool,
    },
    /// A row whose values the driver already wrote as SQL, as Oracle's does.
    Written(WrittenRow),
}

#[derive(Debug, Default)]
pub struct WrittenRow {
    pub values: Vec<String>,
    /// The declarations and statements of a PL/SQL block, for values too long
    /// for a literal, whose variables `values` then names.
    pub setup: Option<(String, String)>,
}

/// Where a node sits in the object tree.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NodeRef {
    pub kind: String,
    pub database: Option<String>,
    pub schema: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub label: String,
    pub icon: &'static str,
    /// Folders are drawn muted and use the icon of their contents.
    pub dir: bool,
    pub expandable: bool,
    pub node: NodeRef,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableColumns {
    pub schema: String,
    pub table: String,
    /// A view or materialized view, not a table.
    pub view: bool,
    pub columns: Vec<ColumnType>,
}

/// A column offered as a suggestion.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnType {
    pub name: String,
    pub data_type: String,
}

/// A table of an SQL dump.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DumpTable {
    pub schema: String,
    pub name: String,
    /// The planner's estimate, if the table was ever analyzed.
    pub rows: Option<i64>,
}

/// A snapshot the server keeps for as long as this value lives.
pub struct Snapshot {
    pub name: String,
    pub held: Box<dyn std::any::Any + Send + Sync>,
}

fn no_dumps(engine: Engine) -> DbError {
    DbError::other("This is not available for {0} yet").arg(engine.name())
}

/// A table of the database the session is on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableRef {
    pub database: String,
    pub schema: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    /// The server computes it, so it cannot be written.
    pub generated: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableData {
    pub columns: Vec<Column>,
    /// Empty when the table has none; its rows then cannot be edited.
    pub primary_key: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// Row and column of the values that were too long to send whole.
    pub clipped: Vec<(usize, usize)>,
}

/// The interface asks for every row. This is past what any result holds, and still a
/// number each engine accepts in a `LIMIT`, `TOP` or page size.
pub const ALL_ROWS: usize = i32::MAX as usize - 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColumnValue {
    pub column: String,
    pub value: Option<String>,
}

/// One pending edit of a row. `key` holds the primary key as it was read.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Change {
    Insert {
        values: Vec<ColumnValue>,
    },
    Update {
        key: Vec<ColumnValue>,
        values: Vec<ColumnValue>,
        /// What the changed columns held when they were loaded.
        #[serde(default)]
        old: Vec<ColumnValue>,
    },
    Delete {
        key: Vec<ColumnValue>,
        /// What the row held when it was loaded.
        #[serde(default)]
        old: Vec<ColumnValue>,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructureColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    /// The default expression as the server writes it, or `identity`.
    pub default: Option<String>,
    pub primary: bool,
    /// Unique by itself, through a constraint or index on this column alone.
    pub unique: bool,
    /// The `table.column` each foreign key of this column points at.
    pub references: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Index {
    pub name: String,
    /// Column names, or the expressions indexed.
    pub columns: Vec<String>,
    pub unique: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableStructure {
    pub columns: Vec<StructureColumn>,
    pub indexes: Vec<Index>,
}

/// A column to add to a table.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDefinition {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    /// A value, not an expression.
    pub default: Option<String>,
}

/// What one statement has cost since the server's statistics were reset.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementStats {
    /// The server's query id. A number too large for the interface, so text.
    pub id: String,
    pub calls: i64,
    pub total_ms: f64,
    pub max_ms: f64,
    pub rows: i64,
    pub query: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "status",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StatsSnapshot {
    /// The database does not have the statistics extension.
    NotInstalled,
    /// It has, but the server did not load the library.
    NotLoaded,
    /// MySQL was started without `performance_schema`.
    PerformanceSchemaOff,
    /// MySQL has it, but does not collect statement digests.
    DigestsOff,
    /// The user may not read the statement digests.
    NoPrivilege,
    /// MongoDB's profiler is off and holds nothing.
    ProfilerOff,
    Ready {
        statements: Vec<StatementStats>,
        /// Statements this role is not allowed to read.
        hidden: i64,
        /// In use on the whole server.
        connections: i64,
        max_connections: i64,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagramColumn {
    pub name: String,
    pub data_type: String,
    pub primary: bool,
    /// Part of a foreign key, even one pointing at another schema.
    pub foreign: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramTable {
    pub name: String,
    pub columns: Vec<DiagramColumn>,
}

/// A foreign key from `table` to `target`, both in the diagram's schema.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagramRelation {
    pub table: String,
    pub columns: Vec<String>,
    pub target: String,
    pub target_columns: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SchemaDiagram {
    pub tables: Vec<DiagramTable>,
    pub relations: Vec<DiagramRelation>,
}

/// The primary key of a wide-column table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableKeys {
    pub partition: Vec<String>,
    pub clustering: Vec<ClusteringKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClusteringKey {
    pub name: String,
    pub descending: bool,
}

pub type EventSink<'a> = &'a mut (dyn FnMut(QueryEvent) + Send);

/// Told the script just before it is sent to the server, never for one refused
/// before that. The history records what it receives.
pub type ScriptSink<'a> = &'a mut (dyn FnMut(&str) + Send);
/// Fails to stop the read, for example when the rows cannot be written.
pub type RowSink<'a> = &'a mut (dyn FnMut(ReadItem) -> Result<()> + Send);

fn no_objects(engine: Engine) -> DbError {
    DbError::new(ErrorKind::Other, "This is not available for {0} yet").arg(engine.name())
}

#[async_trait]
pub trait Session: Send + Sync {
    /// The engine it talks to, which decides how scripts are read.
    fn engine(&self) -> Engine;
    /// The document operations of an engine that stores documents, not tables.
    fn documents(&self) -> Option<&dyn documents::DocumentStore> {
        None
    }
    /// The key operations of an engine that stores keys rather than tables.
    fn keys(&self) -> Option<&dyn keys::KeyStore> {
        None
    }
    /// The users and permissions of an engine that manages them here.
    fn roles(&self) -> Option<&dyn roles::RoleStore> {
        None
    }
    /// The backups of an engine whose server writes and reads them itself.
    fn server_backups(&self) -> Option<&dyn sqlserver_backup::ServerBackups> {
        None
    }
    async fn children(&self, node: &NodeRef) -> Result<Vec<Node>>;
    /// The tables an SQL dump of `database` can hold.
    async fn dump_tables(&self, _database: &str) -> Result<Vec<DumpTable>> {
        Err(no_dumps(self.engine()))
    }
    /// A view of `database` at one moment, for the passes of an SQL dump.
    async fn export_snapshot(&self, _database: &str) -> Result<Snapshot> {
        Err(no_dumps(self.engine()))
    }
    /// The statements that would create an object of the tree again.
    async fn object_definition(&self, _object: &NodeRef) -> Result<String> {
        Err(no_objects(self.engine()))
    }
    /// The statement `drop_object` runs for the same object, every name quoted.
    async fn drop_statement(&self, _object: &NodeRef) -> Result<String> {
        Err(no_objects(self.engine()))
    }
    /// Runs that statement in a transaction of a session of its own.
    async fn drop_object(
        &self,
        _object: &NodeRef,
        _statement: &str,
        _sent: ScriptSink<'_>,
    ) -> Result<()> {
        Err(no_objects(self.engine()))
    }
    /// Runs a script, sending at most `limit` rows of each result set.
    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()>;
    /// Runs one statement under `EXPLAIN ANALYZE` and returns the plan as JSON.
    /// It executes the statement, and must refuse a script with more than one.
    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value>;
    /// The statement statistics of the database the session is on.
    async fn statement_stats(&self) -> Result<StatsSnapshot>;
    async fn cancel(&self) -> Result<()>;
    async fn set_writable(&self, writable: bool) -> Result<()>;
    /// Limits how long the statements of `execute` and `explain` may take;
    /// `None` leaves the server's own limit. It waits until no transaction is open.
    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()>;
    /// Whether dropping the session loses no work: nothing runs in the editor and
    /// no transaction is open.
    async fn can_close(&self) -> bool;
    /// The planner's row estimate for a table, if it has one.
    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>>;
    async fn completion(&self) -> Result<Vec<TableColumns>>;
    /// The keys of the first table a script names, for engines whose queries
    /// depend on them.
    async fn table_keys(&self, _script: &str) -> Result<Option<TableKeys>> {
        Ok(None)
    }
    /// Reads at most `limit` rows matching `filter`, a `WHERE` condition.
    async fn table_rows(&self, table: &TableRef, filter: &str, limit: usize) -> Result<TableData>;
    /// The statements `apply_changes` runs for the same changes.
    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>>;
    /// Applies every change in one transaction, or none of them.
    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()>;
    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure>;
    /// The tables of a schema and the foreign keys between them.
    async fn schema_diagram(&self, database: &str, schema: &str) -> Result<SchemaDiagram>;
    /// The statement `add_column` runs for the same column.
    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String>;
    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()>;
    /// Reads all of a table or view, whole values included, in a read-only
    /// transaction of its own. Stops when `cancel` becomes true.
    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()>;
    /// As `read_table`, with the columns and values that SQL inserts can give
    /// back to the server.
    async fn read_table_for_inserts(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        self.read_table(schema, table, sink, cancel).await
    }
    /// The statements of a script whose effects would stay if the import failed
    /// after them, by their index. They are confirmed before anything runs.
    async fn irreversible(&self, _: &[Statement]) -> Result<Vec<usize>> {
        Ok(Vec::new())
    }
    /// Imports rows or runs a script in one transaction of a session of its
    /// own. Nothing is kept if it fails or `cancel` becomes true first, unless
    /// the error says it is partial.
    async fn import(&self, data: &ImportData, cancel: watch::Receiver<bool>) -> Result<Imported>;
    /// The server's version and product.
    async fn release(&self) -> Result<Release>;
    /// The server's major version, such as 17.
    async fn server_version(&self) -> Result<u32> {
        Ok(self.release().await?.version.0)
    }
    /// Refuses what the server is too old to do. A server that does not say its
    /// version is left to answer for itself.
    async fn require(&self, feature: Feature) -> Result<()> {
        match self.release().await {
            Ok(release) => versions::require(self.engine(), release, feature),
            Err(_) => Ok(()),
        }
    }
    /// Whether writing is enabled.
    fn writable(&self) -> bool;
    /// A local port that leads to this session's server through its tunnel, for a
    /// client tool that opens connections of its own. `None` without a tunnel.
    async fn forward(&self) -> Result<Option<Forward>>;
    /// Creates an empty database on the same server. Needs a writable session.
    async fn create_database(&self, name: &str) -> Result<()>;
    /// Drops a database, closing its sessions. Needs a writable session.
    async fn drop_database(&self, name: &str) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_profile_saved_without_an_engine_as_postgres() {
        // Arrange
        let saved = r#"{"name":"shop","host":"localhost","port":5432,"database":"shop",
            "user":"teiu","ssl":"off","environment":"development","readOnly":false}"#;

        // Act
        let profile: Profile = serde_json::from_str(saved).unwrap();

        // Assert
        assert_eq!(profile.engine, Engine::Postgres);
    }
}
