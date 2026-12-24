//! Tunneled connections, through an SSH server run by the test itself on
//! 127.0.0.1. Needs the database from dev/docker-compose.yml.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg};
use russh::{Channel, ChannelOpenFailure};
use rustls::server::Acceptor;
use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{
    Change, ColumnDefinition, ColumnValue, DbError, Environment, ErrorKind, NodeRef, Profile,
    QueryEvent, ReadItem, Session, Ssh, SslMode, TableRef,
};
use teiu_studio_lib::import::{ImportData, split};
use teiu_studio_lib::ssh::{self, SshAccess};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

/// Resolved only by the SSH server, as a database behind a bastion would be.
const DATABASE_HOST: &str = "db.internal";

struct Handler {
    allowed: PublicKey,
    database: u16,
}

impl server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        _: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(if key.public_key.key_data() == self.allowed.key_data() {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        host: &str,
        _: u32,
        _: &str,
        _: u32,
        reply: server::ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if host != DATABASE_HOST {
            reply.reject(ChannelOpenFailure::ConnectFailed).await;
            return Ok(());
        }
        let port = self.database;
        let mut database = TcpStream::connect(("127.0.0.1", port)).await?;
        reply.accept().await;
        tokio::spawn(async move {
            let mut channel = channel.into_stream();
            let _ = tokio::io::copy_bidirectional(&mut channel, &mut database).await;
        });
        Ok(())
    }
}

/// An SSH server, the files a client needs to use it, and their directory.
struct Bastion {
    port: u16,
    host_key: PublicKey,
    dir: PathBuf,
    /// How many client connections have ended.
    closed: watch::Receiver<usize>,
}

impl Drop for Bastion {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn new_key() -> PrivateKey {
    PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap()
}

fn write_key(path: &Path, key: &PrivateKey) {
    std::fs::write(path, key.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
}

/// A server that forwards `db.internal` to `database` on this machine.
async fn bastion_to(database: u16) -> Bastion {
    let dir = std::env::temp_dir().join(format!("teiu-ssh-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let client = new_key();
    write_key(&dir.join("id"), &client);
    let host = new_key();
    let host_key = host.public_key().clone();
    let mut config = server::Config::default();
    config.keys = vec![host];
    config.auth_rejection_time = Duration::ZERO;
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (count, closed) = watch::channel(0);
    let count = Arc::new(count);
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let config = config.clone();
            let count = count.clone();
            let handler = Handler {
                allowed: client.public_key().clone(),
                database,
            };
            tokio::spawn(async move {
                if let Ok(session) = server::run_stream(config, stream, handler).await {
                    let _ = session.await;
                }
                count.send_modify(|n| *n += 1);
            });
        }
    });
    Bastion {
        port,
        host_key,
        dir,
        closed,
    }
}

async fn bastion() -> Bastion {
    bastion_to(55432).await
}

impl Bastion {
    fn known_hosts(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }

    fn record(&self, marker: &str, key: &PublicKey) {
        let line = format!(
            "{marker}[127.0.0.1]:{} {}\n",
            self.port,
            key.to_openssh().unwrap()
        );
        std::fs::write(self.known_hosts(), line).unwrap();
    }

    fn profile(&self) -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: DATABASE_HOST.into(),
            port: 5432,
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: Some(Ssh {
                host: "127.0.0.1".into(),
                port: self.port,
                user: "deploy".into(),
                key_file: self.dir.join("id").display().to_string(),
            }),
        }
    }

    fn access(&self, passphrase: &str) -> SshAccess {
        SshAccess {
            passphrase: passphrase.into(),
            known_hosts: vec![self.known_hosts()],
        }
    }

    async fn connect(&self, profile: Profile, passphrase: &str) -> Result<PgSession, DbError> {
        PgSession::connect_with(profile, "teiu".into(), &self.access(passphrase)).await
    }

    async fn connect_trusted(&self) -> PgSession {
        self.record("", &self.host_key);
        self.connect(self.profile(), "")
            .await
            .expect("is the compose database up?")
    }

    async fn failure(&self, profile: Profile, passphrase: &str) -> DbError {
        self.connect(profile, passphrase).await.err().unwrap()
    }
}

async fn first_cell(session: &PgSession, sql: &str) -> Result<Option<String>, DbError> {
    let mut cell = None;
    session
        .execute(sql, 10, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                cell = rows[0][0].clone();
            }
        })
        .await?;
    Ok(cell)
}

#[tokio::test]
async fn runs_queries_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;

    // Act
    let cell = first_cell(&session, "SELECT 'through'").await;

    // Assert
    assert_eq!(cell.unwrap(), Some("through".into()));
}

#[tokio::test]
async fn browses_the_catalog_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let databases = NodeRef {
        kind: "databases".into(),
        ..Default::default()
    };

    // Act
    let nodes = session.children(&databases).await;

    // Assert
    assert!(nodes.unwrap().iter().any(|n| n.label == "shop_dev"));
}

#[tokio::test]
async fn cancels_a_running_query_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = Arc::new(bastion.connect_trusted().await);
    let running = tokio::spawn({
        let session = session.clone();
        async move { first_cell(&session, "SELECT pg_sleep(30)").await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Act
    session.cancel().await.unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(5), running).await;

    // Assert
    let error = outcome
        .expect("cancel did not stop the query")
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn closes_the_tunnel_with_the_session() {
    // Arrange
    let mut bastion = bastion().await;
    let session = bastion.connect_trusted().await;

    // Act
    drop(session);
    let closed =
        tokio::time::timeout(Duration::from_secs(5), bastion.closed.wait_for(|n| *n == 1)).await;

    // Assert
    assert!(closed.is_ok(), "the SSH connection is still open");
}

#[tokio::test]
async fn offers_the_fingerprint_of_an_unknown_host_key() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    let offered = error.host_key.expect("no key offered").fingerprint;
    let expected = bastion.host_key.fingerprint(Default::default()).to_string();
    assert_eq!(offered, expected);
}

#[tokio::test]
async fn does_not_record_an_unknown_host_key() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let _ = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(!bastion.known_hosts().exists());
}

#[tokio::test]
async fn connects_after_the_user_trusts_the_host_key() {
    // Arrange
    let bastion = bastion().await;
    let error = bastion.failure(bastion.profile(), "").await;
    let file = bastion.known_hosts();
    ssh::trust(&error.host_key.unwrap(), &file, std::slice::from_ref(&file)).unwrap();

    // Act
    let session = bastion.connect(bastion.profile(), "").await;

    // Assert
    assert!(session.is_ok());
}

#[tokio::test]
async fn refuses_a_changed_host_key_without_offering_to_trust_it() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", new_key().public_key());

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert_eq!(
        (
            error.kind,
            error.message.contains("has changed"),
            error.host_key.is_none()
        ),
        (ErrorKind::Ssh, true, true)
    );
}

#[tokio::test]
async fn does_not_trust_a_key_over_the_recorded_one() {
    // Arrange
    let bastion = bastion().await;
    let error = bastion.failure(bastion.profile(), "").await;
    bastion.record("", new_key().public_key());
    let file = bastion.known_hosts();

    // Act
    let result = ssh::trust(&error.host_key.unwrap(), &file, std::slice::from_ref(&file));

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn refuses_a_revoked_host_key() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("@revoked ", &bastion.host_key);

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.message.contains("revoked"), "{}", error.message);
}

#[tokio::test]
async fn reports_ssh_when_the_server_refuses_the_key() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);
    write_key(&bastion.dir.join("id"), &new_key());

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::Ssh);
}

/// Replaces the client's key file with the same key locked by `passphrase`.
fn lock_key(bastion: &Bastion, passphrase: &str) {
    let path = bastion.dir.join("id");
    let key = PrivateKey::read_openssh_file(&path).unwrap();
    write_key(&path, &key.encrypt(&mut rand::rng(), passphrase).unwrap());
}

#[tokio::test]
async fn opens_a_key_protected_by_a_passphrase() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);
    lock_key(&bastion, "open sesame");

    // Act
    let session = bastion.connect(bastion.profile(), "open sesame").await;

    // Assert
    assert!(session.is_ok());
}

#[tokio::test]
async fn asks_for_the_passphrase_of_a_locked_key() {
    // Arrange
    let bastion = bastion().await;
    lock_key(&bastion, "open sesame");

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(
        error.message.contains("needs a passphrase"),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn leaves_a_wrong_passphrase_out_of_the_error() {
    // Arrange
    let bastion = bastion().await;
    lock_key(&bastion, "open sesame");

    // Act
    let error = bastion.failure(bastion.profile(), "hunter2-wrong").await;

    // Assert
    assert!(!format!("{error:?}").contains("hunter2-wrong"));
}

#[tokio::test]
async fn reports_the_database_when_the_ssh_server_cannot_reach_it() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        host: "nowhere.internal".into(),
        ..bastion.profile()
    };

    // Act
    let error = bastion.failure(profile, "").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::Connection);
}

#[tokio::test]
async fn reports_the_database_when_it_refuses_the_password() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);

    // Act
    let result =
        PgSession::connect_with(bastion.profile(), "nope".into(), &bastion.access("")).await;

    // Assert
    assert_eq!(result.err().unwrap().kind, ErrorKind::Connection);
}

/// A server that accepts the TLS request and reports the name the client asks
/// for, without finishing the handshake.
async fn tls_name_probe() -> (u16, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (names, received) = mpsc::channel(1);
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        stream.read_exact(&mut [0; 8]).await.unwrap();
        stream.write_all(b"S").await.unwrap();
        let mut acceptor = Acceptor::default();
        let mut buffer = [0; 4096];
        loop {
            let read = stream.read(&mut buffer).await.unwrap();
            assert!(read > 0, "closed before the client hello");
            acceptor.read_tls(&mut &buffer[..read]).unwrap();
            if let Ok(Some(hello)) = acceptor.accept() {
                let name = hello.client_hello().server_name().unwrap_or("").to_owned();
                names.send(name).await.unwrap();
                break;
            }
        }
    });
    (port, received)
}

#[tokio::test]
async fn verify_full_checks_the_database_host_name_through_the_tunnel() {
    // Arrange
    let (port, mut names) = tls_name_probe().await;
    let bastion = bastion_to(port).await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        ssl: SslMode::VerifyFull,
        ..bastion.profile()
    };

    // Act
    let _ = bastion.failure(profile, "").await;

    // Assert
    assert_eq!(names.recv().await.as_deref(), Some(DATABASE_HOST));
}

/// A schema of its own holding `items`, on a session through the tunnel. The
/// sample database is shared, so the test drops it.
struct Items {
    session: PgSession,
    table: TableRef,
    _bastion: Bastion,
}

impl Items {
    async fn new() -> Self {
        let bastion = bastion().await;
        let session = bastion.connect_trusted().await;
        let schema = format!("ssh_{}", uuid::Uuid::new_v4().simple());
        let sql = format!(
            "CREATE SCHEMA {schema}; CREATE TABLE {schema}.items (id int PRIMARY KEY); \
             INSERT INTO {schema}.items VALUES (1)"
        );
        first_cell(&session, &sql).await.unwrap();
        let table = TableRef {
            database: "shop_dev".into(),
            schema,
            name: "items".into(),
        };
        Self {
            session,
            table,
            _bastion: bastion,
        }
    }

    async fn count(&self) -> Option<String> {
        let sql = format!("SELECT count(*) FROM {}.items", self.table.schema);
        first_cell(&self.session, &sql).await.unwrap()
    }

    async fn drop(self) {
        let sql = format!("DROP SCHEMA {} CASCADE", self.table.schema);
        first_cell(&self.session, &sql).await.unwrap();
    }
}

#[tokio::test]
async fn reads_table_rows_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;

    // Act
    let data = items.session.table_rows(&items.table, "", 10).await;

    // Assert
    items.drop().await;
    assert_eq!(data.unwrap().rows, vec![vec![Some("1".to_owned())]]);
}

#[tokio::test]
async fn applies_table_edits_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;
    let insert = Change::Insert {
        values: vec![ColumnValue {
            column: "id".into(),
            value: Some("2".into()),
        }],
    };

    // Act
    let result = items
        .session
        .apply_changes(&items.table, &[insert], &mut |_| {})
        .await;

    // Assert
    let count = items.count().await;
    items.drop().await;
    result.unwrap();
    assert_eq!(count, Some("2".into()));
}

#[tokio::test]
async fn reads_the_table_structure_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;

    // Act
    let structure = items.session.table_structure(&items.table).await;

    // Assert
    items.drop().await;
    assert_eq!(structure.unwrap().columns[0].name, "id");
}

#[tokio::test]
async fn adds_a_column_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;
    let column = ColumnDefinition {
        name: "note".into(),
        data_type: "text".into(),
        nullable: true,
        default: None,
    };

    // Act
    let result = items
        .session
        .add_column(&items.table, &column, &mut |_| {})
        .await;

    // Assert
    items.drop().await;
    result.unwrap();
}

#[tokio::test]
async fn draws_the_diagram_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;

    // Act
    let diagram = items
        .session
        .schema_diagram("shop_dev", &items.table.schema)
        .await;

    // Assert
    items.drop().await;
    assert_eq!(diagram.unwrap().tables[0].name, "items");
}

#[tokio::test]
async fn loads_completion_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;

    // Act
    let tables = session.completion().await;

    // Assert
    assert!(tables.unwrap().iter().any(|t| t.table == "orders"));
}

#[tokio::test]
async fn explains_a_query_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;

    // Act
    let plan = session.explain("SELECT 1", &mut |_| {}).await;

    // Assert
    assert!(plan.is_ok(), "{plan:?}");
}

#[tokio::test]
async fn reads_a_table_for_export_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;
    let mut rows = Vec::new();
    let mut sink = |item| {
        if let ReadItem::Row(row) = item {
            rows.push(row);
        }
        Ok(())
    };

    // Act
    let result = items
        .session
        .read_table(
            &items.table.schema,
            "items",
            &mut sink,
            watch::channel(false).1,
        )
        .await;

    // Assert
    items.drop().await;
    result.unwrap();
    assert_eq!(rows, vec![vec![Some("1".to_owned())]]);
}

#[tokio::test]
async fn imports_through_the_tunnel() {
    // Arrange
    let items = Items::new().await;
    let sql = format!("INSERT INTO {}.items VALUES (2)", items.table.schema);
    let data = ImportData::Script(split(&sql));

    // Act
    let result = items.session.import(&data, watch::channel(false).1).await;

    // Assert
    let count = items.count().await;
    items.drop().await;
    result.unwrap();
    assert_eq!(count, Some("2".into()));
}

/// Whether the server is still running a statement that names `marker`, giving
/// a cancel request time to arrive.
async fn still_running(session: &PgSession, marker: &str) -> bool {
    let sql = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE state = 'active' \
         AND pid <> pg_backend_pid() AND query LIKE '%{marker}%'"
    );
    for _ in 0..30 {
        if first_cell(session, &sql).await.unwrap() == Some("0".into()) {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    true
}

#[tokio::test]
async fn cancelling_an_export_stops_the_query_behind_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = Arc::new(bastion.connect_trusted().await);
    let view = format!("ssh_slow_{}", uuid::Uuid::new_v4().simple());
    let create = format!("CREATE VIEW {view} AS SELECT 1 AS n FROM pg_sleep(30)");
    first_cell(&session, &create).await.unwrap();
    let (cancel, cancelled) = watch::channel(false);
    let running = tokio::spawn({
        let (session, view) = (session.clone(), view.clone());
        async move {
            session
                .read_table("public", &view, &mut |_| Ok(()), cancelled)
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Act
    cancel.send(true).unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), running).await;

    // Assert
    let running = still_running(&session, &view).await;
    first_cell(&session, &format!("DROP VIEW {view}"))
        .await
        .unwrap();
    assert!(!running, "the server is still running the export");
}

#[tokio::test]
async fn cancelling_an_import_stops_the_query_behind_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = Arc::new(bastion.connect_trusted().await);
    let marker = format!("ssh_{}", uuid::Uuid::new_v4().simple());
    let data = ImportData::Script(split(&format!("SELECT pg_sleep(30) AS {marker}")));
    let (cancel, cancelled) = watch::channel(false);
    let running = tokio::spawn({
        let session = session.clone();
        async move { session.import(&data, cancelled).await }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Act
    cancel.send(true).unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), running).await;

    // Assert
    assert!(!still_running(&session, &marker).await);
}

/// How many databases of the server carry `name`.
async fn databases_named(session: &PgSession, name: &str) -> Option<String> {
    let sql = format!("SELECT count(*) FROM pg_database WHERE datname = '{name}'");
    first_cell(session, &sql).await.unwrap()
}

#[tokio::test]
async fn creates_a_database_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let name = format!("ssh_{}", uuid::Uuid::new_v4().simple());

    // Act
    let result = session.create_database(&name).await;

    // Assert
    let found = databases_named(&session, &name).await;
    let _ = session.drop_database(&name).await;
    result.unwrap();
    assert_eq!(found, Some("1".into()));
}

#[tokio::test]
async fn drops_a_database_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let name = format!("ssh_{}", uuid::Uuid::new_v4().simple());
    session.create_database(&name).await.unwrap();

    // Act
    let result = session.drop_database(&name).await;

    // Assert
    result.unwrap();
    assert_eq!(databases_named(&session, &name).await, Some("0".into()));
}
