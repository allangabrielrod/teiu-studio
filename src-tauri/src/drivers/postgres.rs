use std::collections::HashMap;
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::TryStreamExt;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{aws_lc_rs, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use rustls_platform_verifier::BuilderVerifierExt;
use tokio::sync::Mutex;
use tokio_postgres::config::SslMode as PgSslMode;
use tokio_postgres::error::{ErrorPosition, SqlState};
use tokio_postgres::tls::MakeTlsConnect;
use tokio_postgres::{CancelToken, Client, Config, SimpleQueryMessage};
use tokio_postgres_rustls::MakeRustlsConnect;

use super::{
    DbError, ErrorKind, EventSink, Node, NodeRef, Profile, QueryEvent, Result, Session, SslMode,
    TableColumns,
};
use crate::ssh::{SshAccess, Tunnel};

const ROWS_PER_EVENT: usize = 200;
const MAX_CELL_CHARS: usize = 10_000;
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
fn db_error(error: tokio_postgres::Error, sql: &str) -> DbError {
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
    }
}

fn clip(value: &str) -> String {
    match value.char_indices().nth(MAX_CELL_CHARS) {
        Some((end, _)) => format!("{}…", &value[..end]),
        None => value.to_owned(),
    }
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
    /// One catalog session per database, so browsing never waits on the editor.
    meta: Mutex<HashMap<String, Arc<Client>>>,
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
        let cancel = client.cancel_token();
        Ok(Self {
            profile,
            password,
            tls,
            tunnel,
            query: Mutex::new(client),
            cancel,
            meta: Default::default(),
        })
    }

    async fn meta(&self, database: Option<&str>) -> Result<Arc<Client>> {
        let database = database.unwrap_or(&self.profile.database);
        let mut clients = self.meta.lock().await;
        if let Some(client) = clients.get(database).filter(|c| !c.is_closed()) {
            return Ok(client.clone());
        }
        let tunnel = self.tunnel.as_ref();
        let client = open(&self.profile, &self.password, database, &self.tls, tunnel).await?;
        let client = Arc::new(client);
        clients.insert(database.to_owned(), client.clone());
        Ok(client)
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
        .application_name("teiu studio")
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
        let mut error = db_error(e, "");
        error.kind = ErrorKind::Connection;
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

/// A guard against mistakes, not a security boundary: a script can turn it off.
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
            "sequences" => leaves(self.names(database, RELATIONS, &[schema, "S"]).await?, "sequence", at),
            "functions" => leaves(
                self.names(
                    database,
                    "SELECT p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')' \
                     FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
                     WHERE n.nspname = $1 AND p.prokind IN ('f', 'p') ORDER BY 1",
                    &[schema],
                )
                .await?,
                "function",
                at,
            ),
            "types" => leaves(
                self.names(
                    database,
                    "SELECT t.typname::text FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
                     LEFT JOIN pg_class c ON c.oid = t.typrelid \
                     WHERE n.nspname = $1 AND (t.typtype IN ('e', 'd') OR c.relkind = 'c') ORDER BY 1",
                    &[schema],
                )
                .await?,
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
            other => return Err(DbError::other(format!("unknown tree node: {other}"))),
        })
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
        let mut stream = pin!(
            client
                .simple_query_raw(sql)
                .await
                .map_err(|e| db_error(e, sql))?
        );
        let mut rows = Vec::new();
        let (mut count, mut truncated) = (0, false);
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
                    return Err(db_error(error, sql));
                }
            };
            match message {
                SimpleQueryMessage::RowDescription(columns) => {
                    (count, truncated) = (0, false);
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
                        cells.push(value.map(clip));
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
                    });
                }
                _ => {}
            }
        }
    }

    async fn cancel(&self) -> Result<()> {
        let Some(tunnel) = &self.tunnel else {
            return self
                .cancel
                .cancel_query(self.tls.clone())
                .await
                .map_err(|e| db_error(e, ""));
        };
        let stream = tunnel.stream(&self.profile.host, self.profile.port).await?;
        let tls = tls_for(&self.tls, &self.profile.host)?;
        self.cancel
            .cancel_query_raw(stream, tls)
            .await
            .map_err(|e| db_error(e, ""))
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
        set_read_only(&client, !writable).await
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
        let sql = "SELECT n.nspname::text, c.relname::text, array_agg(a.attname::text ORDER BY a.attnum) \
                   FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                   JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
                   WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f') \
                   AND n.nspname !~ '^pg_' AND n.nspname <> 'information_schema' \
                   GROUP BY 1, 2 ORDER BY 1, 2";
        let rows = client.query(sql, &[]).await.map_err(|e| db_error(e, sql))?;
        Ok(rows
            .iter()
            .map(|r| TableColumns {
                schema: r.get(0),
                table: r.get(1),
                columns: r.get(2),
            })
            .collect())
    }
}
