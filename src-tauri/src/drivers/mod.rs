//! Contract every database engine implements. Only PostgreSQL exists today.

pub mod postgres;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// A saved connection. The password is never part of it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub user: String,
    pub ssl: SslMode,
    pub environment: Environment,
    pub read_only: bool,
}

impl Profile {
    /// Production and read-only connections open without write access.
    pub fn opens_read_only(&self) -> bool {
        self.read_only || self.environment == Environment::Production
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    Sql,
    Cancelled,
    ReadOnly,
    Connection,
    Busy,
    Other,
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
pub struct DbError {
    pub kind: ErrorKind,
    pub message: String,
    pub detail: Option<String>,
    pub hint: Option<String>,
    /// 1-based line of the script where the server located the problem.
    pub line: Option<u32>,
}

impl DbError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            detail: None,
            hint: None,
            line: None,
        }
    }

    pub fn other(message: impl ToString) -> Self {
        Self::new(ErrorKind::Other, message.to_string())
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
pub enum TableData {
    Columns(Vec<String>),
    Row(Vec<Option<String>>),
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
    pub columns: Vec<String>,
}

pub type EventSink<'a> = &'a mut (dyn FnMut(QueryEvent) + Send);
/// Fails to stop the read, for example when the rows cannot be written.
pub type RowSink<'a> = &'a mut (dyn FnMut(TableData) -> Result<()> + Send);

#[async_trait]
pub trait Session: Send + Sync {
    async fn children(&self, node: &NodeRef) -> Result<Vec<Node>>;
    /// Runs a script, sending at most `limit` rows of each result set.
    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()>;
    async fn cancel(&self) -> Result<()>;
    async fn set_writable(&self, writable: bool) -> Result<()>;
    /// The planner's row estimate for a table, if it has one.
    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>>;
    async fn completion(&self) -> Result<Vec<TableColumns>>;
    /// Reads all of a table or view, whole values included, in a read-only
    /// transaction of its own. Stops when `cancel` becomes true.
    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()>;
}
