use crate::versions::{Release, Version};
use std::collections::HashMap;
use std::io::ErrorKind as IoErrorKind;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;

use crate::drivers::Engine;
use futures_util::TryStreamExt;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{aws_lc_rs, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::sync::{Mutex, watch};
use tokio_postgres::config::SslMode as PgSslMode;
use tokio_postgres::error::{ErrorPosition, SqlState};
use tokio_postgres::tls::MakeTlsConnect;
use tokio_postgres::{CancelToken, Client, Config, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::roles::RoleStore;
use super::{
    Change, Column, ColumnDefinition, ColumnType, ColumnValue, DbError, DumpTable, ErrorKind,
    EventSink, Index, Node, NodeRef, Profile, QueryEvent, ReadItem, Result, RowSink, SchemaDiagram,
    ScriptSink, Session, Snapshot, SslMode, StatsSnapshot, StructureColumn, TableColumns,
    TableData, TableRef, TableStructure,
};
use super::{
    postgres_diagram, postgres_edit, postgres_objects, postgres_profile, postgres_roles,
    postgres_structure,
};
use crate::import::{self, ImportData, Imported};
use crate::ssh::{Forward, SshAccess, Tunnel};

pub(super) const ROWS_PER_EVENT: usize = 2000;
pub(super) const MAX_CELL_CHARS: usize = 10_000;
const ROWS_PER_INSERT: usize = 500;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Encrypts without checking the server certificate. This is what libpq does for
/// `sslmode=prefer` and `require`; `verify-full` uses the platform verifier.
#[derive(Debug)]
struct EncryptOnly(rustls::crypto::CryptoProvider);

impl ServerCertVerifier for EncryptOnly {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn tls_connector(mode: SslMode) -> Result<MakeRustlsConnect> {
    let provider = aws_lc_rs::default_provider();
    let builder = ClientConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_safe_default_protocol_versions()
        .map_err(DbError::other)?;
    let config = if mode == SslMode::VerifyFull {
        builder
            .with_platform_verifier()
            .map_err(DbError::other)?
            .with_no_client_auth()
    } else {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(EncryptOnly(provider)))
            .with_no_client_auth()
    };
    Ok(MakeRustlsConnect::new(config))
}

/// Turns a driver error into the app's error, locating the line in `sql`.
pub(super) fn db_error(error: tokio_postgres::Error, sql: &str) -> DbError {
    let Some(db) = error.as_db_error() else {
        let mut message = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            message = format!("{message}: {cause}");
            source = cause.source();
        }
        return DbError::new(ErrorKind::Connection, message);
    };
    let kind = match *db.code() {
        SqlState::QUERY_CANCELED => ErrorKind::Cancelled,
        SqlState::READ_ONLY_SQL_TRANSACTION => ErrorKind::ReadOnly,
        _ => ErrorKind::Sql,
    };
    let line = match db.position() {
        Some(ErrorPosition::Original(position)) => {
            let before = sql.chars().take(position.saturating_sub(1) as usize);
            Some(before.filter(|c| *c == '\n').count() as u32 + 1)
        }
        _ => None,
    };
    DbError {
        kind,
        message: format!("{}: {}", db.severity(), db.message()),
        detail: db.detail().map(str::to_owned),
        hint: db.hint().map(str::to_owned),
        line,
        host_key: None,
        values: Box::default(),
    }
}

/// What to check after a failed connection. The texts are fixed, so nothing the user typed,
/// a password or a connection string, can end up in them.
fn connection_hint(error: &tokio_postgres::Error) -> &'static str {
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
    hint_for(error.code(), io, &message)
}

fn hint_for(code: Option<&SqlState>, io: Option<IoErrorKind>, message: &str) -> &'static str {
    match code {
        Some(&SqlState::INVALID_PASSWORD) => "Check the user and the password.",
        Some(&SqlState::INVALID_AUTHORIZATION_SPECIFICATION) => {
            "Check the user, the SSL mode, and that the server accepts connections from this computer."
        }
        Some(&SqlState::INVALID_CATALOG_NAME) => "Check the database name.",
        Some(&SqlState::TOO_MANY_CONNECTIONS) => {
            "The server has too many connections. Close some and try again."
        }
        Some(&SqlState::CANNOT_CONNECT_NOW) => {
            "The server is starting up or shutting down. Try again in a moment."
        }
        _ if message.contains("password missing") => "Enter the password in the connection.",
        _ if message.contains("TLS") => {
            "Check the SSL mode, and the server certificate if you use Verify full."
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

/// The value to send to the interface, and whether it was cut.
pub(super) fn clip(value: &str) -> (String, bool) {
    match value.char_indices().nth(MAX_CELL_CHARS) {
        Some((end, _)) => (format!("{}…", &value[..end]), true),
        None => (value.to_owned(), false),
    }
}

fn quote_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `"schema"."table"`, safe to put in a statement.
pub fn qualified_name(schema: &str, table: &str) -> String {
    format!("{}.{}", quote_identifier(schema), quote_identifier(table))
}

pub struct PgSession {
    profile: Profile,
    password: String,
    tls: MakeRustlsConnect,
    /// Carries every connection to the server, and closes with the session.
    tunnel: Option<Tunnel>,
    /// The editor's session. It keeps transactions and settings between runs.
    query: Mutex<Client>,
    cancel: CancelToken,
    /// Whether writing is enabled, for the sessions the table editor opens.
    writable: AtomicBool,
    /// The server process of the editor's session.
    pid: i32,
    /// The query timeout last set on the editor's session, in seconds.
    timeout: std::sync::Mutex<Option<u32>>,
    /// Whether the user asked to cancel what is running.
    cancel_asked: AtomicBool,
    /// One catalog session per database, so browsing never waits on the editor.
    meta: Mutex<HashMap<String, Arc<Client>>>,
    /// The reviewed changes to users and groups, waiting to be applied.
    pub(super) role_plan: std::sync::Mutex<Option<postgres_roles::Plan>>,
}

impl PgSession {
    /// Connects without any trusted SSH host, so a tunneled profile is refused
    /// unless opened with [`PgSession::connect_with`].
    pub async fn connect(profile: Profile, password: String) -> Result<Self> {
        Self::connect_with(profile, password, &SshAccess::default()).await
    }

    pub async fn connect_with(profile: Profile, password: String, ssh: &SshAccess) -> Result<Self> {
        let tls = tls_connector(profile.ssl)?;
        let tunnel = match &profile.ssh {
            Some(settings) => Some(Tunnel::open(settings, ssh).await?),
            None => None,
        };
        let client = open(
            &profile,
            &password,
            &profile.database,
            &tls,
            tunnel.as_ref(),
        )
        .await?;
        if profile.opens_read_only() {
            set_read_only(&client, true).await?;
        }
        let pid_sql = "SELECT pg_backend_pid()";
        let pid = client
            .query_one(pid_sql, &[])
            .await
            .map_err(|e| db_error(e, pid_sql))?
            .get(0);
        let cancel = client.cancel_token();
        let writable = AtomicBool::new(!profile.opens_read_only());
        Ok(Self {
            profile,
            password,
            tls,
            tunnel,
            query: Mutex::new(client),
            cancel,
            writable,
            pid,
            timeout: Default::default(),
            cancel_asked: Default::default(),
            meta: Default::default(),
            role_plan: Default::default(),
        })
    }

    pub(super) async fn meta(&self, database: Option<&str>) -> Result<Arc<Client>> {
        let database = database.unwrap_or(&self.profile.database);
        let mut clients = self.meta.lock().await;
        if let Some(client) = clients.get(database).filter(|c| !c.is_closed()) {
            return Ok(client.clone());
        }
        let client = Arc::new(self.open_session(database).await?);
        clients.insert(database.to_owned(), client.clone());
        Ok(client)
    }

    /// Another session of the same connection, through its tunnel if it has one.
    async fn open_session(&self, database: &str) -> Result<Client> {
        let tunnel = self.tunnel.as_ref();
        open(&self.profile, &self.password, database, &self.tls, tunnel).await
    }

    /// Another session on the database this one is on.
    pub(super) async fn open_current(&self) -> Result<Client> {
        self.open_session(&self.profile.database).await
    }

    /// Asks the server to stop what the session behind `token` is running. The
    /// request takes the same road as the session, tunnel included.
    async fn cancel_session(&self, token: &CancelToken) -> Result<()> {
        let Some(tunnel) = &self.tunnel else {
            return token
                .cancel_query(self.tls.clone())
                .await
                .map_err(|e| db_error(e, ""));
        };
        let stream = tunnel.stream(&self.profile.host, self.profile.port).await?;
        let tls = tls_for(&self.tls, &self.profile.host)?;
        token
            .cancel_query_raw(stream, tls)
            .await
            .map_err(|e| db_error(e, ""))
    }

    /// Runs a catalog query that returns one text column.
    async fn names(&self, database: Option<&str>, sql: &str, args: &[&str]) -> Result<Vec<String>> {
        let client = self.meta(database).await?;
        let params: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> = args
            .iter()
            .map(|a| a as &(dyn tokio_postgres::types::ToSql + Sync))
            .collect();
        let rows = client
            .query(sql, &params)
            .await
            .map_err(|e| db_error(e, sql))?;
        Ok(rows.iter().map(|row| row.get(0)).collect())
    }

    /// Refuses to write unless the profile allows it and writing was enabled.
    pub(super) fn check_writable(&self) -> Result<()> {
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        Ok(())
    }

    /// Runs a command on a session of its own, outside any transaction.
    async fn on_server(&self, sql: &str) -> Result<()> {
        self.check_writable()?;
        let client = self.open_session(&self.profile.database).await?;
        client
            .batch_execute(sql)
            .await
            .map_err(|e| db_error(e, sql))
    }

    /// Whether the editor's session is outside any transaction, as the server
    /// sees it. Asked on another session, so it cannot disturb that one. `false`
    /// when it cannot be told.
    async fn outside_transaction(&self) -> bool {
        let Ok(client) = self.meta(None).await else {
            return false;
        };
        let sql = "SELECT state = 'idle' FROM pg_stat_activity WHERE pid = $1";
        match client.query_opt(sql, &[&self.pid]).await {
            Ok(Some(row)) => row.get::<_, Option<bool>>(0) == Some(true),
            _ => false,
        }
    }

    fn applied_timeout(&self) -> Option<u32> {
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Says when it was the query timeout that stopped a statement.
    fn explain_timeout(&self, mut error: DbError, started: Instant) -> DbError {
        let expired = self
            .applied_timeout()
            .is_some_and(|s| started.elapsed() >= Duration::from_secs(s.into()));
        if error.kind == ErrorKind::Cancelled
            && expired
            && !self.cancel_asked.load(Ordering::SeqCst)
        {
            error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
        }
        error
    }

    /// Runs a script on `client`, passing what it returns to `sink`.
    async fn stream(
        &self,
        client: &Client,
        sql: &str,
        limit: usize,
        sink: EventSink<'_>,
    ) -> Result<()> {
        self.cancel_asked.store(false, Ordering::SeqCst);
        let started = Instant::now();
        let mut stream = pin!(
            client
                .simple_query_raw(sql)
                .await
                .map_err(|e| db_error(e, sql))?
        );
        let mut rows = Vec::new();
        let (mut count, mut truncated, mut clipped) = (0, false, false);
        let flush = |rows: &mut Vec<_>, sink: &mut dyn FnMut(QueryEvent)| {
            if !rows.is_empty() {
                sink(QueryEvent::Rows {
                    rows: std::mem::take(rows),
                });
            }
        };
        loop {
            let message = match stream.try_next().await {
                Ok(Some(message)) => message,
                Ok(None) => return Ok(()),
                Err(error) => {
                    flush(&mut rows, sink);
                    return Err(self.explain_timeout(db_error(error, sql), started));
                }
            };
            match message {
                SimpleQueryMessage::RowDescription(columns) => {
                    (count, truncated, clipped) = (0, false, false);
                    sink(QueryEvent::Columns {
                        names: columns.iter().map(|c| c.name().to_owned()).collect(),
                    });
                }
                // Rows past the limit are read and discarded. Cancelling instead
                // would roll back any write the statement made.
                SimpleQueryMessage::Row(_) if count >= limit => truncated = true,
                SimpleQueryMessage::Row(row) => {
                    let mut cells = Vec::with_capacity(row.len());
                    for index in 0..row.len() {
                        let value = row.try_get(index).map_err(|e| db_error(e, sql))?;
                        cells.push(value.map(|v| {
                            let (value, cut) = clip(v);
                            clipped |= cut;
                            value
                        }));
                    }
                    rows.push(cells);
                    count += 1;
                    if rows.len() >= ROWS_PER_EVENT {
                        flush(&mut rows, sink);
                    }
                }
                SimpleQueryMessage::CommandComplete(affected) => {
                    flush(&mut rows, sink);
                    sink(QueryEvent::StatementEnd {
                        affected,
                        truncated,
                        clipped,
                    });
                }
                _ => {}
            }
        }
    }

    /// A new session for one table editor operation, so it never joins a
    /// transaction the editor has open. Dropping it rolls back what it left.
    async fn open_for(&self, table: &TableRef) -> Result<Client> {
        if table.database != self.profile.database {
            return Err(DbError::other("This table belongs to another database"));
        }
        self.open_session(&table.database).await
    }
}

/// The table's columns, and the names of its primary key in key order.
async fn describe(client: &Client, table: &TableRef) -> Result<(Vec<Column>, Vec<String>)> {
    let sql = format!(
        "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, \
                a.attgenerated <> '' OR a.attidentity = 'a', \
                (SELECT k.ord FROM pg_index i, \
                        unnest(i.indkey::int2[]) WITH ORDINALITY AS k(attnum, ord) \
                 WHERE i.indrelid = a.attrelid AND i.indisprimary AND k.attnum = a.attnum \
                 AND k.ord <= i.indnkeyatts) \
         FROM pg_attribute a WHERE a.attrelid = {IN_TABLE} AND a.attnum > 0 \
         AND NOT a.attisdropped ORDER BY a.attnum"
    );
    let rows = client
        .query(&sql, &[&table.schema, &table.name])
        .await
        .map_err(|e| db_error(e, &sql))?;
    if rows.is_empty() {
        return Err(DbError::other("Table not found"));
    }
    let mut key = Vec::new();
    let columns = rows
        .iter()
        .map(|row| {
            let name: String = row.get(0);
            if let Some(position) = row.get::<_, Option<i64>>(4) {
                key.push((position, name.clone()));
            }
            Column {
                name,
                data_type: row.get(1),
                nullable: row.get(2),
                generated: row.get(3),
            }
        })
        .collect();
    key.sort();
    Ok((columns, key.into_iter().map(|(_, name)| name).collect()))
}

/// Refuses changes unless each row is identified by exactly the primary key.
fn check_keys(primary_key: &[String], changes: &[Change]) -> Result<()> {
    if primary_key.is_empty() {
        return Err(DbError::other("This table has no primary key"));
    }
    let mut expected: Vec<&str> = primary_key.iter().map(String::as_str).collect();
    expected.sort_unstable();
    let whole = |key: &[ColumnValue]| {
        let mut columns: Vec<&str> = key.iter().map(|v| v.column.as_str()).collect();
        columns.sort_unstable();
        columns == expected
    };
    let ok = changes.iter().all(|change| match change {
        Change::Insert { .. } => true,
        Change::Update { key, .. } | Change::Delete { key, .. } => whole(key),
    });
    if !ok {
        return Err(DbError::other(
            "The primary key of this table changed. Reload it and try again.",
        ));
    }
    Ok(())
}

async fn run_in_transaction(client: &Client, statements: &[String]) -> Result<()> {
    for sql in statements {
        // The extended protocol runs a single statement and counts its rows.
        let affected = client
            .execute(sql.as_str(), &[])
            .await
            .map_err(|e| db_error(e, sql))?;
        if affected != 1 {
            let mut error = DbError::other(
                "A row was changed or removed by someone else, so nothing was applied. Reload the table.",
            );
            error.detail = Some(sql.clone());
            return Err(error);
        }
    }
    Ok(())
}

/// One command of an import. The extended protocol refuses a second one.
async fn run_one(client: &Client, sql: &str) -> Result<u64> {
    client
        .execute_typed(sql, &[])
        .await
        .map_err(|e| db_error(e, sql))
}

async fn import_in(client: &Client, data: &ImportData) -> Result<Imported> {
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    match data {
        ImportData::Rows {
            schema,
            table,
            rows,
        } => {
            for (number, chunk) in rows.rows.chunks(ROWS_PER_INSERT).enumerate() {
                let sql = postgres_edit::insert(schema, table, &rows.columns, chunk)?;
                done.rows += run_one(client, &sql).await.map_err(|mut error| {
                    let first = number * ROWS_PER_INSERT + 1;
                    let range = [first, first + chunk.len() - 1].map(|row| row.to_string());
                    error.line = None;
                    error.values.detail_args = range.to_vec();
                    error.detail = Some(match error.detail.take() {
                        // The server's own words are passed on as an argument.
                        Some(server) => {
                            error.values.detail_args.push(server);
                            "Rows {0} to {1} of the file. {2}".to_owned()
                        }
                        None => "Rows {0} to {1} of the file".to_owned(),
                    });
                    error
                })?;
                done.statements += 1;
            }
        }
        ImportData::Script(statements) => {
            for statement in statements {
                let affected = run_one(client, &statement.sql).await.map_err(|mut error| {
                    error.line = Some(statement.line + error.line.unwrap_or(1) - 1);
                    error
                })?;
                if import::inserts(statement) {
                    done.rows += affected;
                }
                done.statements += 1;
            }
        }
    }
    Ok(done)
}

/// Returns once `cancel` becomes true.
pub(super) async fn asked_to_stop(cancel: &mut watch::Receiver<bool>) {
    // Nobody left to ask is not a request to stop.
    if cancel.wait_for(|cancelled| *cancelled).await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn commit(client: &Client) -> Result<()> {
    client.batch_execute("COMMIT").await.map_err(|e| {
        let mut error = db_error(e, "COMMIT");
        if error.kind == ErrorKind::Connection {
            error.hint =
                Some("Reload the table to check whether the changes were applied.".to_owned());
        }
        error
    })
}

/// The columns and indexes of a table, from the catalog.
async fn structure(client: &Client, table: &TableRef) -> Result<TableStructure> {
    let args: [&(dyn tokio_postgres::types::ToSql + Sync); 2] = [&table.schema, &table.name];

    let exists = format!("SELECT {IN_TABLE} IS NOT NULL");
    let found = client
        .query_one(&exists, &args)
        .await
        .map_err(|e| db_error(e, &exists))?;
    if !found.get::<_, bool>(0) {
        return Err(DbError::other("Table not found"));
    }

    // A constraint cloned for a partition of the referenced table is left out.
    let columns = format!(
        "SELECT a.attname::text, format_type(a.atttypid, a.atttypmod), NOT a.attnotnull, \
                CASE WHEN a.attidentity <> '' THEN 'identity' \
                     ELSE pg_get_expr(d.adbin, d.adrelid) END, \
                EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary \
                        AND a.attnum = ANY((i.indkey::int2[])[0:i.indnkeyatts - 1])), \
                EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisunique \
                        AND NOT i.indisprimary AND i.indisvalid AND i.indpred IS NULL \
                        AND i.indnkeyatts = 1 AND i.indkey[0] = a.attnum), \
                ARRAY(SELECT CASE WHEN n.nspname = $1 THEN '' ELSE n.nspname || '.' END \
                             || c.relname || '.' || f.attname \
                      FROM pg_constraint k \
                      CROSS JOIN LATERAL unnest(k.conkey, k.confkey) AS p(own, other) \
                      JOIN pg_class c ON c.oid = k.confrelid \
                      JOIN pg_namespace n ON n.oid = c.relnamespace \
                      JOIN pg_attribute f ON f.attrelid = k.confrelid AND f.attnum = p.other \
                      WHERE k.conrelid = a.attrelid AND k.contype = 'f' AND p.own = a.attnum \
                      AND NOT EXISTS (SELECT 1 FROM pg_constraint up \
                                      WHERE up.oid = k.conparentid AND up.conrelid = k.conrelid) \
                      ORDER BY 1) \
         FROM pg_attribute a \
         LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE a.attrelid = {IN_TABLE} AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum"
    );
    let columns = client
        .query(&columns, &args)
        .await
        .map_err(|e| db_error(e, &columns))?
        .iter()
        .map(|row| StructureColumn {
            name: row.get(0),
            data_type: row.get(1),
            nullable: row.get(2),
            default: row.get(3),
            primary: row.get(4),
            unique: row.get(5),
            references: row.get(6),
        })
        .collect();

    let indexes = format!(
        "SELECT c.relname::text, \
                ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true) \
                      FROM generate_series(1, i.indnkeyatts::int) AS k ORDER BY k), \
                i.indisunique \
         FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
         WHERE i.indrelid = {IN_TABLE} ORDER BY NOT i.indisprimary, 1"
    );
    let indexes = client
        .query(&indexes, &args)
        .await
        .map_err(|e| db_error(e, &indexes))?
        .iter()
        .map(|row| Index {
            name: row.get(0),
            columns: row.get(1),
            unique: row.get(2),
        })
        .collect();

    Ok(TableStructure { columns, indexes })
}

async fn open(
    profile: &Profile,
    password: &str,
    database: &str,
    tls: &MakeRustlsConnect,
    tunnel: Option<&Tunnel>,
) -> Result<Client> {
    let mut config = Config::new();
    config
        .host(&profile.host)
        .port(profile.port)
        .user(&profile.user)
        .dbname(database)
        .application_name("Teiu Studio")
        .connect_timeout(CONNECT_TIMEOUT)
        .ssl_mode(match profile.ssl {
            SslMode::Off => PgSslMode::Disable,
            SslMode::Prefer => PgSslMode::Prefer,
            SslMode::Require | SslMode::VerifyFull => PgSslMode::Require,
        });
    if !password.is_empty() {
        config.password(password);
    }
    let failed = |e| {
        let hint = connection_hint(&e);
        let mut error = db_error(e, "");
        error.kind = ErrorKind::Connection;
        error.hint.get_or_insert_with(|| hint.to_owned());
        error
    };
    // The connection tasks end when their client is dropped.
    let Some(tunnel) = tunnel else {
        let (client, connection) = config.connect(tls.clone()).await.map_err(failed)?;
        tokio::spawn(connection);
        return Ok(client);
    };
    let stream = tunnel.stream(&profile.host, profile.port).await?;
    // The certificate is checked against the database's name, not the tunnel's.
    let tls = tls_for(tls, &profile.host)?;
    let (client, connection) =
        tokio::time::timeout(CONNECT_TIMEOUT, config.connect_raw(stream, tls))
            .await
            .map_err(|_| {
                DbError::new(ErrorKind::Connection, "The database did not answer in time")
            })?
            .map_err(failed)?;
    tokio::spawn(connection);
    Ok(client)
}

type Stream = russh::ChannelStream<russh::client::Msg>;

fn tls_for(
    tls: &MakeRustlsConnect,
    host: &str,
) -> Result<<MakeRustlsConnect as MakeTlsConnect<Stream>>::TlsConnect> {
    <MakeRustlsConnect as MakeTlsConnect<Stream>>::make_tls_connect(&mut tls.clone(), host)
        .map_err(DbError::other)
}

async fn batch(client: &Client, sql: &str) -> Result<()> {
    client
        .batch_execute(sql)
        .await
        .map_err(|e| db_error(e, sql))
}

/// Opens the transaction a read-only run happens in. The query takes a snapshot,
/// after which the server refuses to make the transaction writable. Scripts are
/// split assuming standard strings, so that is set too.
const BEGIN_READ_ONLY: &str =
    "BEGIN READ ONLY; SET LOCAL standard_conforming_strings = on; SELECT 1";

/// Covers what runs outside a guarded transaction. A script can turn it off.
async fn set_read_only(client: &Client, on: bool) -> Result<()> {
    let sql = if on {
        "SET default_transaction_read_only = on"
    } else {
        "SET default_transaction_read_only = off"
    };
    client
        .batch_execute(sql)
        .await
        .map_err(|e| db_error(e, sql))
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

/// Leaves that open in a tab of their own.
fn objects(names: Vec<String>, kind: &str, icon: &'static str, parent: &NodeRef) -> Vec<Node> {
    let mut nodes = leaves(names, icon, parent);
    for node in &mut nodes {
        node.node.kind = kind.to_owned();
    }
    nodes
}

fn leaves(names: Vec<String>, icon: &'static str, parent: &NodeRef) -> Vec<Node> {
    names
        .into_iter()
        .map(|label| Node {
            node: NodeRef {
                kind: "leaf".into(),
                name: Some(label.clone()),
                ..parent.clone()
            },
            label,
            icon,
            dir: false,
            expandable: false,
        })
        .collect()
}

const RELATIONS: &str = "SELECT c.relname::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND strpos($2, c.relkind::text) > 0 ORDER BY 1";

/// Restricts a catalog query to the table named by `$1` (schema) and `$2`.
const IN_TABLE: &str = "(SELECT c.oid FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2)";

#[async_trait]
impl Session for PgSession {
    fn engine(&self) -> Engine {
        Engine::Postgres
    }

    fn roles(&self) -> Option<&dyn RoleStore> {
        Some(self)
    }

    async fn children(&self, at: &NodeRef) -> Result<Vec<Node>> {
        let database = at.database.as_deref();
        let schema = at.schema.as_deref().unwrap_or("");
        let name = at.name.as_deref().unwrap_or("");
        Ok(match at.kind.as_str() {
            "server" => vec![
                folder("Databases", "database", "databases", at),
                folder("Login/Group roles", "role", "roles", at),
                folder("Tablespaces", "tablespace", "tablespaces", at),
            ],
            "databases" => self
                .names(None, "SELECT datname::text FROM pg_database WHERE NOT datistemplate AND datallowconn ORDER BY 1", &[])
                .await?
                .into_iter()
                .map(|db| Node {
                    node: NodeRef { kind: "database".into(), database: Some(db.clone()), ..Default::default() },
                    label: db,
                    icon: "database",
                    dir: false,
                    expandable: true,
                })
                .collect(),
            "roles" => leaves(
                self.names(None, "SELECT rolname::text FROM pg_roles WHERE rolname !~ '^pg_' ORDER BY 1", &[]).await?,
                "role",
                at,
            ),
            "tablespaces" => leaves(
                self.names(None, "SELECT spcname::text FROM pg_tablespace ORDER BY 1", &[]).await?,
                "tablespace",
                at,
            ),
            "database" => vec![
                folder("Schemas", "schema", "schemas", at),
                folder("Extensions", "extension", "extensions", at),
            ],
            "extensions" => leaves(
                self.names(database, "SELECT extname::text FROM pg_extension ORDER BY 1", &[]).await?,
                "extension",
                at,
            ),
            "schemas" => self
                .names(
                    database,
                    "SELECT nspname::text FROM pg_namespace WHERE nspname !~ '^pg_' AND nspname <> 'information_schema' ORDER BY 1",
                    &[],
                )
                .await?
                .into_iter()
                .map(|s| Node {
                    node: NodeRef { kind: "schema".into(), schema: Some(s.clone()), ..at.clone() },
                    label: s,
                    icon: "schema",
                    dir: false,
                    expandable: true,
                })
                .collect(),
            "schema" => vec![
                folder("Tables", "table", "tables", at),
                folder("Views", "view", "views", at),
                folder("Materialized views", "matview", "matviews", at),
                folder("Functions", "function", "functions", at),
                folder("Sequences", "sequence", "sequences", at),
                folder("Types", "type", "types", at),
            ],
            "tables" | "views" | "matviews" => {
                let (kinds, kind, icon) = match at.kind.as_str() {
                    "tables" => ("rpf", "table", "table"),
                    "views" => ("v", "view", "view"),
                    _ => ("m", "matview", "matview"),
                };
                self.names(database, RELATIONS, &[schema, kinds])
                    .await?
                    .into_iter()
                    .map(|table| Node {
                        node: NodeRef { kind: kind.into(), name: Some(table.clone()), ..at.clone() },
                        label: table,
                        icon,
                        dir: false,
                        expandable: true,
                    })
                    .collect()
            }
            "sequences" => objects(self.names(database, RELATIONS, &[schema, "S"]).await?, "sequence", "sequence", at),
            "functions" => objects(
                self.names(
                    database,
                    "SELECT p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')' \
                     FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
                     WHERE n.nspname = $1 AND p.prokind IN ('f', 'p') ORDER BY 1",
                    &[schema],
                )
                .await?,
                "function",
                "function",
                at,
            ),
            "types" => objects(
                self.names(
                    database,
                    "SELECT t.typname::text FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
                     LEFT JOIN pg_class c ON c.oid = t.typrelid \
                     WHERE n.nspname = $1 AND (t.typtype IN ('e', 'd') OR c.relkind = 'c') ORDER BY 1",
                    &[schema],
                )
                .await?,
                "type",
                "type",
                at,
            ),
            "table" => vec![
                folder("Columns", "column", "columns", at),
                folder("Constraints", "constraint", "constraints", at),
                folder("Indexes", "index", "indexes", at),
                folder("Triggers", "trigger", "triggers", at),
            ],
            "view" | "matview" => vec![folder("Columns", "column", "columns", at)],
            "columns" => {
                let sql = format!(
                    "SELECT a.attname || ' : ' || format_type(a.atttypid, a.atttypmod), \
                            EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid \
                                    AND i.indisprimary AND a.attnum = ANY(i.indkey)) \
                     FROM pg_attribute a WHERE a.attrelid = {IN_TABLE} AND a.attnum > 0 \
                     AND NOT a.attisdropped ORDER BY a.attnum"
                );
                let client = self.meta(database).await?;
                let rows = client.query(&sql, &[&schema, &name]).await.map_err(|e| db_error(e, &sql))?;
                rows.iter()
                    .flat_map(|row| {
                        leaves(vec![row.get(0)], if row.get(1) { "key" } else { "column" }, at)
                    })
                    .collect()
            }
            "constraints" => {
                let sql = format!("SELECT conname::text FROM pg_constraint WHERE conrelid = {IN_TABLE} ORDER BY 1");
                leaves(self.names(database, &sql, &[schema, name]).await?, "constraint", at)
            }
            "indexes" => {
                let sql = format!(
                    "SELECT c.relname::text FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                     WHERE i.indrelid = {IN_TABLE} ORDER BY 1"
                );
                leaves(self.names(database, &sql, &[schema, name]).await?, "index", at)
            }
            "triggers" => {
                let sql = format!(
                    "SELECT tgname::text FROM pg_trigger WHERE tgrelid = {IN_TABLE} AND NOT tgisinternal ORDER BY 1"
                );
                leaves(self.names(database, &sql, &[schema, name]).await?, "trigger", at)
            }
            other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
        })
    }

    async fn object_definition(&self, object: &NodeRef) -> Result<String> {
        let client = self.meta(object.database.as_deref()).await?;
        postgres_objects::definition(&client, object).await
    }

    async fn drop_statement(&self, object: &NodeRef) -> Result<String> {
        let client = self.meta(object.database.as_deref()).await?;
        postgres_objects::drop_statement(&client, object).await
    }

    async fn dump_tables(&self, database: &str) -> Result<Vec<DumpTable>> {
        let client = self.meta(Some(database)).await?;
        // Tables of extensions are created with their extension, not dumped.
        let sql = "SELECT n.nspname::text, c.relname::text, \
                   CASE WHEN c.reltuples < 0 THEN NULL ELSE c.reltuples::bigint END \
                   FROM pg_catalog.pg_class c \
                   JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace \
                   WHERE c.relkind IN ('r', 'p') AND c.relpersistence <> 't' \
                   AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
                   AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_depend d \
                   WHERE d.classid = 'pg_catalog.pg_class'::regclass AND d.objid = c.oid \
                   AND d.deptype = 'e') \
                   ORDER BY 1, 2";
        let rows = client.query(sql, &[]).await.map_err(|e| db_error(e, sql))?;
        Ok(rows
            .into_iter()
            .map(|row| DumpTable {
                schema: row.get(0),
                name: row.get(1),
                rows: row.get(2),
            })
            .collect())
    }

    async fn export_snapshot(&self, database: &str) -> Result<Snapshot> {
        // Its own session: the snapshot lasts as long as this transaction.
        let client = self.open_session(database).await?;
        batch(&client, "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY").await?;
        let sql = "SELECT pg_catalog.pg_export_snapshot()";
        let row = client.query_one(sql, &[]).await;
        let name = row.map_err(|e| db_error(e, sql))?.get(0);
        Ok(Snapshot {
            name,
            held: Box::new(client),
        })
    }

    async fn drop_object(
        &self,
        object: &NodeRef,
        statement: &str,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        if object.database.as_deref() != Some(self.profile.database.as_str()) {
            return Err(DbError::other("This object belongs to another database"));
        }
        let client = self.open_session(&self.profile.database).await?;
        // Fail instead of queueing every other query behind the lock.
        let begin = "SET lock_timeout = '10s'; BEGIN";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        sent(statement);
        // The extended protocol runs a single statement.
        client
            .execute(statement, &[])
            .await
            .map_err(|e| db_error(e, statement))?;
        commit(&client).await
    }

    async fn execute(&self, sql: &str, limit: usize, sink: EventSink<'_>) -> Result<()> {
        let client = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        // Reconnecting silently would drop an open transaction, so ask the user to.
        if client.is_closed() {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        let guarded = !self.writable.load(Ordering::SeqCst);
        if guarded {
            import::refuse_transaction_control(sql)?;
            batch(&client, BEGIN_READ_ONLY).await?;
        }
        let result = self.stream(&client, sql, limit, sink).await;
        if !guarded {
            return result;
        }
        // Committing keeps what a script set for the session; nothing was written.
        let end = batch(&client, if result.is_ok() { "COMMIT" } else { "ROLLBACK" }).await;
        result.and(end)
    }

    async fn explain(&self, sql: &str, sent: ScriptSink<'_>) -> Result<serde_json::Value> {
        let client = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        if client.is_closed() {
            return Err(DbError::new(
                ErrorKind::Connection,
                "The connection was lost",
            ));
        }
        // Kept on one line, so error positions still point into the script.
        let explain = format!("EXPLAIN (ANALYZE, VERBOSE, FORMAT JSON) {sql}");
        sent(&explain);
        // Never the simple protocol here: it would run a second statement after
        // the explained one. A prepared statement holds one command only.
        let statement = client
            .prepare(&explain)
            .await
            .map_err(|e| db_error(e, &explain))?;
        if !statement.params().is_empty() {
            return Err(DbError::new(
                ErrorKind::Sql,
                "Replace the $1 placeholders with values to explain the query.",
            ));
        }
        self.cancel_asked.store(false, Ordering::SeqCst);
        let started = Instant::now();
        // ANALYZE runs the statement, so what it did is undone. Inside a
        // transaction of the user's, only back to a savepoint.
        let (open, undo) = if !self.writable.load(Ordering::SeqCst) {
            (BEGIN_READ_ONLY, "ROLLBACK")
        } else if self.outside_transaction().await {
            ("BEGIN", "ROLLBACK")
        } else {
            (
                "SAVEPOINT teiu_explain",
                "ROLLBACK TO SAVEPOINT teiu_explain; RELEASE SAVEPOINT teiu_explain",
            )
        };
        batch(&client, open).await?;
        let row = client
            .query_one(&statement, &[])
            .await
            .map_err(|e| self.explain_timeout(db_error(e, &explain), started));
        let undone = batch(&client, undo).await;
        let row = row?;
        undone?;
        row.try_get(0).map_err(|e| db_error(e, &explain))
    }

    async fn statement_stats(&self) -> Result<StatsSnapshot> {
        postgres_profile::snapshot(&*self.meta(None).await?).await
    }

    async fn cancel(&self) -> Result<()> {
        self.cancel_asked.store(true, Ordering::SeqCst);
        self.cancel_session(&self.cancel).await
    }

    async fn set_writable(&self, writable: bool) -> Result<()> {
        if writable && self.profile.read_only {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let client = self
            .query
            .try_lock()
            .map_err(|_| DbError::new(ErrorKind::Busy, "A query is already running"))?;
        // A read-only run would otherwise commit the transaction that is open.
        if !writable && !self.outside_transaction().await {
            return Err(DbError::new(
                ErrorKind::Busy,
                "Commit or roll back the open transaction before disabling writing",
            ));
        }
        set_read_only(&client, !writable).await?;
        self.writable.store(writable, Ordering::SeqCst);
        Ok(())
    }

    async fn set_query_timeout(&self, seconds: Option<u32>) -> Result<()> {
        // Setting it only on change leaves alone what a script set for itself.
        if self.applied_timeout() == seconds {
            return Ok(());
        }
        // Busy or inside a transaction: the next run tries again. A `SET` there
        // would be undone by a rollback, or refused after an error.
        let Ok(client) = self.query.try_lock() else {
            return Ok(());
        };
        if client.is_closed() || !self.outside_transaction().await {
            return Ok(());
        }
        let sql = match seconds {
            Some(seconds) => format!("SET statement_timeout = '{seconds}s'"),
            None => "RESET statement_timeout".to_owned(),
        };
        client
            .batch_execute(&sql)
            .await
            .map_err(|e| db_error(e, &sql))?;
        *self.timeout.lock().unwrap_or_else(|e| e.into_inner()) = seconds;
        Ok(())
    }

    async fn can_close(&self) -> bool {
        match self.query.try_lock() {
            Ok(client) => client.is_closed() || self.outside_transaction().await,
            Err(_) => false,
        }
    }

    async fn estimate_rows(&self, table: &str) -> Result<Option<i64>> {
        let client = self.meta(None).await?;
        let sql = "SELECT reltuples::bigint FROM pg_class WHERE oid = to_regclass($1::text)";
        let row = client
            .query_opt(sql, &[&table])
            .await
            .map_err(|e| db_error(e, sql))?;
        // -1 means the table was never analyzed.
        Ok(row.map(|r| r.get::<_, i64>(0)).filter(|n| *n >= 0))
    }

    async fn completion(&self) -> Result<Vec<TableColumns>> {
        let client = self.meta(None).await?;
        let sql = "SELECT n.nspname::text, c.relname::text, array_agg(a.attname::text ORDER BY a.attnum), \
                   array_agg(format_type(a.atttypid, a.atttypmod) ORDER BY a.attnum), c.relkind IN ('v', 'm') \
                   FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                   JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
                   WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') \
                   AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
                   GROUP BY 1, 2, c.relkind ORDER BY 1, 2";
        let rows = client.query(sql, &[]).await.map_err(|e| db_error(e, sql))?;
        Ok(rows
            .iter()
            .map(|r| TableColumns {
                schema: r.get(0),
                table: r.get(1),
                view: r.get(4),
                columns: r
                    .get::<_, Vec<String>>(2)
                    .into_iter()
                    .zip(r.get::<_, Vec<String>>(3))
                    .map(|(name, data_type)| ColumnType { name, data_type })
                    .collect(),
            })
            .collect())
    }

    async fn table_rows(&self, table: &TableRef, filter: &str, limit: usize) -> Result<TableData> {
        let client = self.open_for(table).await?;
        // The filter is typed SQL: it is read as one statement that cannot write.
        let begin = "SET statement_timeout = '30s'; BEGIN READ ONLY";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        let (columns, primary_key) = describe(&client, table).await?;
        let from = postgres_edit::qualified(table)?;
        let selected = columns
            .iter()
            .map(|c| Ok(format!("{}::text", postgres_edit::identifier(&c.name)?)))
            .collect::<Result<Vec<_>>>()?;
        let mut sql = format!("SELECT {} FROM {from}", selected.join(", "));
        if !filter.trim().is_empty() {
            // On its own lines, so a trailing comment cannot swallow the rest.
            sql = format!("{sql} WHERE (\n{filter}\n)");
        }
        if !primary_key.is_empty() {
            // Qualified, to sort by the column and not by its text.
            let order = primary_key
                .iter()
                .map(|c| Ok(format!("{from}.{}", postgres_edit::identifier(c)?)))
                .collect::<Result<Vec<_>>>()?;
            sql = format!("{sql} ORDER BY {}", order.join(", "));
        }
        sql = format!("{sql} LIMIT {}", limit + 1);
        let found = client
            .query(&sql, &[])
            .await
            .map_err(|e| db_error(e, &sql))?;

        let mut clipped = Vec::new();
        let rows = found
            .iter()
            .take(limit)
            .enumerate()
            .map(|(r, row)| {
                (0..columns.len())
                    .map(|c| {
                        row.get::<_, Option<&str>>(c).map(|value| {
                            let (value, cut) = clip(value);
                            if cut {
                                clipped.push((r, c));
                            }
                            value
                        })
                    })
                    .collect()
            })
            .collect();
        Ok(TableData {
            columns,
            primary_key,
            rows,
            clipped,
            truncated: found.len() > limit,
        })
    }

    fn change_statements(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
        postgres_edit::statements(table, changes)
    }

    async fn apply_changes(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let statements = postgres_edit::statements(table, changes)?;
        let client = self.open_for(table).await?;
        // Fail instead of waiting forever on a row another transaction holds.
        let begin = "SET lock_timeout = '10s'; BEGIN";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        let (_, primary_key) = describe(&client, table).await?;
        check_keys(&primary_key, changes)?;
        sent(&statements.join("\n"));
        run_in_transaction(&client, &statements).await?;
        commit(&client).await
    }

    async fn table_structure(&self, table: &TableRef) -> Result<TableStructure> {
        structure(&*self.meta(Some(&table.database)).await?, table).await
    }

    async fn schema_diagram(&self, database: &str, schema: &str) -> Result<SchemaDiagram> {
        let client = self.meta(Some(database)).await?;
        postgres_diagram::read(&client, schema)
            .await
            .map_err(|(error, sql)| db_error(error, sql))
    }

    fn add_column_statement(&self, table: &TableRef, column: &ColumnDefinition) -> Result<String> {
        postgres_structure::add_column(table, column)
    }

    async fn add_column(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        self.check_writable()?;
        let sql = postgres_structure::add_column(table, column)?;
        let client = self.open_for(table).await?;
        // Fail instead of queueing every other query behind the table lock.
        let begin = "SET lock_timeout = '10s'; BEGIN";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        sent(&sql);
        // The extended protocol runs a single statement.
        client
            .execute(sql.as_str(), &[])
            .await
            .map_err(|e| db_error(e, &sql))?;
        commit(&client).await
    }

    async fn read_table(
        &self,
        schema: &str,
        table: &str,
        sink: RowSink<'_>,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        // A session of its own: the editor's one may be busy or in a transaction.
        let client = self.open_session(&self.profile.database).await?;
        let token = client.cancel_token();
        let sql = format!("SELECT * FROM {}", qualified_name(schema, table));
        let read = async {
            // A view may call functions: the server must refuse any write.
            client
                .batch_execute("BEGIN READ ONLY")
                .await
                .map_err(|e| db_error(e, &sql))?;
            let mut stream = pin!(
                client
                    .simple_query_raw(&sql)
                    .await
                    .map_err(|e| db_error(e, &sql))?
            );
            while let Some(message) = stream.try_next().await.map_err(|e| db_error(e, &sql))? {
                match message {
                    SimpleQueryMessage::RowDescription(columns) => sink(ReadItem::Columns(
                        columns.iter().map(|c| c.name().to_owned()).collect(),
                    ))?,
                    SimpleQueryMessage::Row(row) => {
                        let mut cells = Vec::with_capacity(row.len());
                        for index in 0..row.len() {
                            let value = row.try_get(index).map_err(|e| db_error(e, &sql))?;
                            cells.push(value.map(str::to_owned));
                        }
                        sink(ReadItem::Row(cells))?;
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        tokio::select! {
            biased;
            _ = asked_to_stop(&mut cancel) => {
                // Without this the server would go on with the query.
                let _ = self.cancel_session(&token).await;
                Err(DbError::new(ErrorKind::Cancelled, "Export cancelled"))
            }
            result = read => result,
        }
    }

    async fn import(
        &self,
        data: &ImportData,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        if let ImportData::Script(statements) = data {
            import::refuse(statements)?;
        }
        // A session of its own, so a script cannot reach the editor's, and
        // dropping it rolls back whatever was not committed.
        let client = self.open_session(&self.profile.database).await?;
        let token = client.cancel_token();
        let cancelled = || DbError::new(ErrorKind::Cancelled, "Import cancelled");
        let begin = "SET lock_timeout = '10s'; BEGIN";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        let done = tokio::select! {
            biased;
            _ = asked_to_stop(&mut cancel) => {
                let _ = self.cancel_session(&token).await;
                return Err(cancelled());
            }
            result = import_in(&client, data) => result?,
        };
        // Past this point a cancel comes too late, and is not reported as done.
        if *cancel.borrow() {
            return Err(cancelled());
        }
        client.batch_execute("COMMIT").await.map_err(|e| {
            let mut error = db_error(e, "COMMIT");
            error.line = None;
            if error.kind == ErrorKind::Connection {
                error.hint =
                    Some("Check the table to see whether the file was imported.".to_owned());
            }
            error
        })?;
        Ok(done)
    }

    async fn release(&self) -> Result<Release> {
        let sql = "SELECT current_setting('server_version_num')::int";
        let row = self.meta(None).await?.query_one(sql, &[]).await;
        let number: i32 = row.map_err(|e| db_error(e, sql))?.get(0);
        let number = u32::try_from(number).map_err(DbError::other)?;
        Ok(Version(number / 10_000, number % 10_000, 0).into())
    }

    fn writable(&self) -> bool {
        self.writable.load(Ordering::SeqCst)
    }

    async fn forward(&self) -> Result<Option<Forward>> {
        match &self.tunnel {
            Some(tunnel) => tunnel
                .forward(&self.profile.host, self.profile.port)
                .await
                .map(Some),
            None => Ok(None),
        }
    }

    async fn create_database(&self, name: &str) -> Result<()> {
        // `template0` has nothing that a backup could collide with.
        let sql = format!(
            "CREATE DATABASE {} TEMPLATE template0",
            quote_identifier(name)
        );
        self.on_server(&sql).await
    }

    async fn drop_database(&self, name: &str) -> Result<()> {
        self.meta.lock().await.remove(name);
        let sql = format!("DROP DATABASE {} WITH (FORCE)", quote_identifier(name));
        self.on_server(&sql).await
    }
}

/// Needs the database from dev/docker-compose.yml.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::Environment;

    fn sample() -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: "127.0.0.1".into(),
            port: 55432,
            engine: Default::default(),
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    async fn failure(profile: Profile, password: &str) -> DbError {
        PgSession::connect(profile, password.into())
            .await
            .err()
            .expect("the connection should fail")
    }

    #[tokio::test]
    async fn a_wrong_password_hints_at_the_credentials() {
        // Act
        let error = failure(sample(), "not-the-password").await;

        // Assert
        assert_eq!(
            error.hint.as_deref(),
            Some("Check the user and the password.")
        );
    }

    #[tokio::test]
    async fn an_unknown_database_hints_at_its_name() {
        // Arrange
        let profile = Profile {
            database: "no_such_database".into(),
            ..sample()
        };

        // Act
        let error = failure(profile, "teiu").await;

        // Assert
        assert_eq!(error.hint.as_deref(), Some("Check the database name."));
    }

    #[tokio::test]
    async fn a_closed_port_hints_at_the_server_and_port() {
        // Arrange
        let profile = Profile {
            port: 1,
            ..sample()
        };

        // Act
        let error = failure(profile, "teiu").await;

        // Assert
        assert_eq!(
            error.hint.as_deref(),
            Some("Check that the server is running and listening on this host and port.")
        );
    }

    #[tokio::test]
    async fn an_unresolvable_host_hints_at_its_name() {
        // Arrange
        let profile = Profile {
            host: "no-such-host.invalid".into(),
            ..sample()
        };

        // Act
        let error = failure(profile, "teiu").await;

        // Assert
        assert_eq!(error.hint.as_deref(), Some("Check the host name."));
    }

    #[tokio::test]
    async fn a_server_without_tls_hints_at_the_ssl_mode() {
        // Arrange
        let profile = Profile {
            ssl: SslMode::Require,
            ..sample()
        };

        // Act
        let error = failure(profile, "teiu").await;

        // Assert
        assert_eq!(
            error.hint.as_deref(),
            Some("Check the SSL mode, and the server certificate if you use Verify full.")
        );
    }

    #[test]
    fn a_timeout_hints_at_the_network() {
        // Act
        let hint = hint_for(None, Some(IoErrorKind::TimedOut), "connection timed out");

        // Assert
        assert_eq!(
            hint,
            "Check the host, the port, and that no firewall is blocking the connection."
        );
    }

    #[tokio::test]
    async fn a_failed_connection_never_shows_the_password() {
        // Act
        let error = failure(sample(), "s3cr3t-value").await;

        // Assert
        assert!(!format!("{error:?}").contains("s3cr3t-value"));
    }

    #[tokio::test]
    async fn suggestions_carry_the_column_types() {
        // Arrange
        let session = PgSession::connect(sample(), "teiu".into())
            .await
            .expect("is the compose database up?");

        // Act
        let tables = session.completion().await.unwrap();

        // Assert
        let id = &tables.iter().find(|t| t.table == "orders").unwrap().columns[0];
        assert_eq!((id.name.as_str(), id.data_type.as_str()), ("id", "bigint"));
    }

    /// The diagram of a schema made for the test by `ddl`, where `{s}` is its
    /// name. The schema is gone when this returns.
    async fn diagram_of(ddl: &str) -> SchemaDiagram {
        let session = PgSession::connect(sample(), "teiu".into())
            .await
            .expect("is the compose database up?");
        let schema = format!("teiu_er_{}", uuid::Uuid::new_v4().simple());
        let setup = format!("CREATE SCHEMA {schema}; {}", ddl.replace("{s}", &schema));
        session.execute(&setup, 1, &mut |_| {}).await.unwrap();
        let diagram = session.schema_diagram("shop_dev", &schema).await;
        let drop = format!("DROP SCHEMA {schema} CASCADE");
        session.execute(&drop, 1, &mut |_| {}).await.unwrap();
        diagram.unwrap()
    }

    #[tokio::test]
    async fn a_diagram_marks_primary_and_foreign_key_columns() {
        // Arrange
        let ddl = "CREATE TABLE {s}.a (id bigint PRIMARY KEY); \
                   CREATE TABLE {s}.b (id int PRIMARY KEY, a_id bigint REFERENCES {s}.a, note text)";

        // Act
        let diagram = diagram_of(ddl).await;

        // Assert
        let marks: Vec<_> = diagram.tables[1]
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.data_type.as_str(), c.primary, c.foreign))
            .collect();
        assert_eq!(
            marks,
            [
                ("id", "integer", true, false),
                ("a_id", "bigint", false, true),
                ("note", "text", false, false),
            ]
        );
    }

    #[tokio::test]
    async fn a_diagram_pairs_the_columns_of_a_composite_foreign_key_in_order() {
        // Arrange
        let ddl = "CREATE TABLE {s}.a (x int, y int, PRIMARY KEY (x, y)); \
                   CREATE TABLE {s}.b (p int, q int, FOREIGN KEY (q, p) REFERENCES {s}.a (x, y))";

        // Act
        let diagram = diagram_of(ddl).await;

        // Assert
        let relation = &diagram.relations[0];
        assert_eq!(
            (&relation.columns[..], &relation.target_columns[..]),
            (
                &["q".to_owned(), "p".to_owned()][..],
                &["x".to_owned(), "y".to_owned()][..]
            )
        );
    }

    #[tokio::test]
    async fn a_diagram_has_no_line_to_a_table_of_another_schema() {
        // Arrange
        let ddl = "CREATE TABLE {s}.a (id bigint REFERENCES public.customers)";

        // Act
        let diagram = diagram_of(ddl).await;

        // Assert
        assert!(diagram.relations.is_empty());
    }

    #[tokio::test]
    async fn a_diagram_shows_a_partitioned_table_once() {
        // Arrange
        let ddl = "CREATE TABLE {s}.a (id int) PARTITION BY RANGE (id); \
                   CREATE TABLE {s}.a_1 PARTITION OF {s}.a FOR VALUES FROM (0) TO (10)";

        // Act
        let diagram = diagram_of(ddl).await;

        // Assert
        let names: Vec<_> = diagram.tables.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["a"]);
    }

    #[tokio::test]
    async fn a_diagram_keeps_a_table_without_columns() {
        // Act
        let diagram = diagram_of("CREATE TABLE {s}.empty ()").await;

        // Assert
        assert_eq!(diagram.tables[0].columns.len(), 0);
    }

    #[tokio::test]
    async fn suggestions_mark_views_apart_from_tables() {
        // Arrange
        let session = PgSession::connect(sample(), "teiu".into())
            .await
            .expect("is the compose database up?");

        // Act
        let tables = session.completion().await.unwrap();

        // Assert
        let view = |name: &str| tables.iter().find(|t| t.table == name).unwrap().view;
        assert_eq!(
            (view("orders"), view("paid_orders"), view("sales_by_month")),
            (false, true, true)
        );
    }

    async fn session() -> PgSession {
        PgSession::connect(sample(), "teiu".into())
            .await
            .expect("is the compose database up?")
    }

    async fn run(session: &PgSession, sql: &str) -> Result<()> {
        session.execute(sql, 10, &mut |_| {}).await
    }

    async fn setting(session: &PgSession) -> String {
        let mut value = String::new();
        let mut sink = |event| {
            if let QueryEvent::Rows { rows } = event {
                value = rows[0][0].clone().unwrap_or_default();
            }
        };
        session
            .execute("SHOW statement_timeout", 1, &mut sink)
            .await
            .unwrap();
        value
    }

    #[tokio::test]
    async fn a_statement_longer_than_the_query_timeout_is_stopped() {
        // Arrange
        let session = session().await;
        session.set_query_timeout(Some(1)).await.unwrap();

        // Act
        let result = run(&session, "SELECT pg_sleep(5)").await;

        // Assert
        assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    }

    #[tokio::test]
    async fn a_timed_out_query_points_at_the_setting() {
        // Arrange
        let session = session().await;
        session.set_query_timeout(Some(1)).await.unwrap();

        // Act
        let result = run(&session, "SELECT pg_sleep(5)").await;

        // Assert
        let hint = result.unwrap_err().hint.unwrap_or_default();
        assert!(hint.contains("query timeout"), "{hint}");
    }

    #[tokio::test]
    async fn a_query_cancelled_by_the_user_does_not_blame_the_timeout() {
        // Arrange
        let session = session().await;
        session.set_query_timeout(Some(30)).await.unwrap();
        let cancel = async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            session.cancel().await
        };

        // Act
        let (result, _) = tokio::join!(run(&session, "SELECT pg_sleep(5)"), cancel);

        // Assert
        assert_eq!(result.unwrap_err().hint, None);
    }

    #[tokio::test]
    async fn an_explain_is_stopped_by_the_query_timeout() {
        // Arrange
        let session = session().await;
        session.set_query_timeout(Some(1)).await.unwrap();

        // Act
        let result = session.explain("SELECT pg_sleep(5)", &mut |_| {}).await;

        // Assert
        assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    }

    #[tokio::test]
    async fn an_export_is_not_cut_by_the_query_timeout() {
        // Arrange
        let session = session().await;
        let view = format!("slow_{}", uuid::Uuid::new_v4().simple());
        let create = format!("CREATE VIEW {view} AS SELECT pg_sleep(1.5)::text AS done");
        run(&session, &create).await.unwrap();
        session.set_query_timeout(Some(1)).await.unwrap();
        let (_keep, cancel) = watch::channel(false);

        // Act
        let result = session
            .read_table("public", &view, &mut |_| Ok(()), cancel)
            .await;

        // Assert
        run(&session, &format!("DROP VIEW {view}")).await.unwrap();
        assert!(result.is_ok(), "{result:?}");
    }

    #[tokio::test]
    async fn turning_the_query_timeout_off_restores_the_servers_own() {
        // Arrange
        let session = session().await;
        let servers = setting(&session).await;
        session.set_query_timeout(Some(10)).await.unwrap();

        // Act
        session.set_query_timeout(None).await.unwrap();

        // Assert
        assert_eq!(setting(&session).await, servers);
    }

    #[tokio::test]
    async fn a_new_query_timeout_waits_for_the_open_transaction_to_end() {
        // Arrange
        let session = session().await;
        let before = setting(&session).await;
        run(&session, "BEGIN").await.unwrap();

        // Act
        session.set_query_timeout(Some(10)).await.unwrap();

        // Assert
        assert_eq!(setting(&session).await, before);
    }

    #[tokio::test]
    async fn an_unchanged_query_timeout_keeps_what_a_script_set() {
        // Arrange
        let session = session().await;
        session.set_query_timeout(Some(10)).await.unwrap();
        run(&session, "SET statement_timeout = '7s'").await.unwrap();

        // Act
        session.set_query_timeout(Some(10)).await.unwrap();

        // Assert
        assert_eq!(setting(&session).await, "7s");
    }

    #[tokio::test]
    async fn a_session_with_nothing_open_can_be_closed() {
        // Arrange
        let session = session().await;

        // Act
        let closable = session.can_close().await;

        // Assert
        assert!(closable);
    }

    #[tokio::test]
    async fn a_session_with_an_open_transaction_cannot_be_closed() {
        // Arrange
        let session = session().await;
        run(&session, "BEGIN").await.unwrap();

        // Act
        let closable = session.can_close().await;

        // Assert
        assert!(!closable);
    }

    #[tokio::test]
    async fn a_session_with_a_failed_transaction_cannot_be_closed() {
        // Arrange
        let session = session().await;
        run(&session, "BEGIN").await.unwrap();
        run(&session, "SELECT 1/0").await.unwrap_err();

        // Act
        let closable = session.can_close().await;

        // Assert
        assert!(!closable);
    }

    #[tokio::test]
    async fn a_session_running_a_query_cannot_be_closed() {
        // Arrange
        let session = session().await;
        let ask = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            session.can_close().await
        };

        // Act
        let (_, closable) = tokio::join!(run(&session, "SELECT pg_sleep(1)"), ask);

        // Assert
        assert!(!closable);
    }

    /// Creates a schema of its own, reads one object's script and drops the schema.
    async fn script_of(ddl: &str, kind: &str, name: &str, drop: bool) -> String {
        let session = session().await;
        let schema = format!("Obj_{}", uuid::Uuid::new_v4().simple());
        let setup = format!("CREATE SCHEMA \"{schema}\"; SET search_path = \"{schema}\"; {ddl}");
        run(&session, &setup).await.unwrap();
        let object = NodeRef {
            kind: kind.into(),
            database: Some("shop_dev".into()),
            schema: Some(schema.clone()),
            name: Some(name.into()),
        };
        let script = if drop {
            session.drop_statement(&object).await
        } else {
            session.object_definition(&object).await
        };
        run(&session, &format!("DROP SCHEMA \"{schema}\" CASCADE"))
            .await
            .unwrap();
        script.unwrap().replace(&schema, "s")
    }

    #[tokio::test]
    async fn a_drop_statement_quotes_names_that_need_it() {
        // Act
        let script = script_of(
            r#"CREATE TABLE "Odd ""name" (n int)"#,
            "table",
            "Odd \"name",
            true,
        )
        .await;

        // Assert
        assert_eq!(script, r#"DROP TABLE "s"."Odd ""name";"#);
    }

    #[tokio::test]
    async fn a_drop_statement_names_one_overload_of_a_function() {
        // Arrange
        let ddl = "CREATE FUNCTION f(a int) RETURNS int LANGUAGE sql AS 'SELECT 1'; \
                   CREATE FUNCTION f(a text) RETURNS int LANGUAGE sql AS 'SELECT 2'";

        // Act
        let script = script_of(ddl, "function", "f(a text)", true).await;

        // Assert
        assert_eq!(script, "DROP FUNCTION \"s\".f(a text);");
    }

    #[tokio::test]
    async fn a_table_definition_has_its_columns_constraints_and_indexes() {
        // Arrange
        let ddl = "CREATE TABLE t (id int PRIMARY KEY, label text NOT NULL DEFAULT 'x'); \
                   CREATE INDEX t_label ON t (label)";

        // Act
        let script = script_of(ddl, "table", "t", false).await;

        // Assert
        assert!(
            script.contains("label text DEFAULT 'x'::text NOT NULL"),
            "{script}"
        );
        assert!(
            script.contains("CONSTRAINT t_pkey PRIMARY KEY (id)"),
            "{script}"
        );
        assert!(script.contains("CREATE INDEX t_label ON"), "{script}");
    }

    #[tokio::test]
    async fn a_view_definition_is_a_create_view() {
        // Act
        let script = script_of("CREATE VIEW v AS SELECT 1 AS one", "view", "v", false).await;

        // Assert
        assert!(script.starts_with("CREATE VIEW \"s\".v AS\n"), "{script}");
    }

    #[tokio::test]
    async fn a_sequence_definition_is_a_create_sequence() {
        // Act
        let script = script_of("CREATE SEQUENCE q START 5", "sequence", "q", false).await;

        // Assert
        assert!(script.contains("START WITH 5"), "{script}");
    }

    #[tokio::test]
    async fn an_enum_definition_quotes_its_labels() {
        // Act
        let script = script_of("CREATE TYPE e AS ENUM ('a', 'it''s')", "type", "e", false).await;

        // Assert
        assert_eq!(script, "CREATE TYPE \"s\".e AS ENUM ('a', 'it''s');");
    }
}
