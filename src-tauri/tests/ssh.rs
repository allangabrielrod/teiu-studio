//! Tunneled connections, through an SSH server run by the test itself on
//! 127.0.0.1. Needs the database from dev/docker-compose.yml.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use russh::keys::ssh_key::LineEnding;
use russh::keys::ssh_key::certificate::{Builder, CertType};
use russh::keys::{Algorithm, Certificate, PrivateKey, PublicKey};
use russh::server::{self, Auth, Msg};
use russh::{Channel, ChannelOpenFailure};
use rustls::server::Acceptor;
use teiu_studio_lib::backup::{
    self, Backup, Backups, Check, Contents, Job, Restore, ScheduleSettings, Target,
};
use teiu_studio_lib::drivers::cassandra::CassandraSession;
use teiu_studio_lib::drivers::documents::{CollectionRef, DocumentStore};
use teiu_studio_lib::drivers::keys::KeyStore;
use teiu_studio_lib::drivers::mongo::MongoSession;
use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::oracle::OracleSession;
use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::redis_store::RedisSession;
use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    Change, ColumnDefinition, ColumnValue, DbError, Engine, Environment, ErrorKind, NodeRef,
    Profile, QueryEvent, ReadItem, Session, Ssh, SshMethod, SslMode, TableRef,
};
use teiu_studio_lib::import::{ImportData, split};
use teiu_studio_lib::ssh::{self, Forward, SshAccess, Tunnel};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

mod sqlserver_server;

/// Resolved only by the SSH server, as a database behind a bastion would be.
const DATABASE_HOST: &str = "db.internal";

/// The only password the test server accepts.
const SSH_PASSWORD: &str = "correct horse";

struct Handler {
    allowed: PublicKey,
    database: u16,
    /// How many passwords clients have sent.
    passwords: Arc<AtomicUsize>,
}

impl server::Handler for Handler {
    type Error = russh::Error;

    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, Self::Error> {
        self.passwords.fetch_add(1, Ordering::SeqCst);
        Ok(if password == SSH_PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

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
    /// The key the client signs in with.
    client_key: PrivateKey,
    passwords: Arc<AtomicUsize>,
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
    serve(database, new_key(), Vec::new()).await
}

/// A server that proves who it is with `host`, or with `certificates` of it.
async fn serve(database: u16, host: PrivateKey, certificates: Vec<Certificate>) -> Bastion {
    let dir = std::env::temp_dir().join(format!("teiu-ssh-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let client = new_key();
    write_key(&dir.join("id"), &client);
    let host_key = host.public_key().clone();
    let mut config = server::Config::default();
    config.keys = vec![host];
    config.certificates = certificates;
    config.auth_rejection_time = Duration::ZERO;
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (count, closed) = watch::channel(0);
    let count = Arc::new(count);
    let passwords = Arc::new(AtomicUsize::new(0));
    let attempts = passwords.clone();
    let client_key = client.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let config = config.clone();
            let count = count.clone();
            let handler = Handler {
                allowed: client.public_key().clone(),
                database,
                passwords: attempts.clone(),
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
        client_key,
        passwords,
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

    /// Lists `authority` for the hosts matching `pattern`.
    fn trust_authority(&self, pattern: &str, authority: &PrivateKey) {
        let key = authority.public_key().to_openssh().unwrap();
        let line = format!("@cert-authority {pattern} {key}\n");
        std::fs::write(self.known_hosts(), line).unwrap();
    }

    fn append_known_hosts(&self, line: &str) {
        let mut text = std::fs::read_to_string(self.known_hosts()).unwrap_or_default();
        text.push_str(line);
        text.push('\n');
        std::fs::write(self.known_hosts(), text).unwrap();
    }

    fn password_profile(&self) -> Profile {
        let mut profile = self.profile();
        let ssh = profile.ssh.as_mut().unwrap();
        ssh.method = SshMethod::Password;
        ssh.key_file = String::new();
        profile
    }

    async fn sign_in(&self, profile: Profile, access: SshAccess) -> Result<(), DbError> {
        PgSession::connect_with(profile, "teiu".into(), &access)
            .await
            .map(drop)
    }

    async fn password_sign_in(&self, password: &str) -> Result<(), DbError> {
        let access = SshAccess {
            password: password.into(),
            ..self.access("")
        };
        self.sign_in(self.password_profile(), access).await
    }

    fn profile(&self) -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: DATABASE_HOST.into(),
            port: 5432,
            engine: Default::default(),
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: Some(Ssh {
                host: "127.0.0.1".into(),
                port: self.port,
                user: "deploy".into(),
                method: SshMethod::Key,
                key_file: self.dir.join("id").display().to_string(),
            }),
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    fn access(&self, passphrase: &str) -> SshAccess {
        SshAccess {
            passphrase: passphrase.into(),
            known_hosts: vec![self.known_hosts()],
            ..Default::default()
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

#[tokio::test]
async fn signs_in_with_a_password() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);

    // Act
    let result = bastion.password_sign_in(SSH_PASSWORD).await;

    // Assert
    result.expect("is the compose database up?");
}

#[tokio::test]
async fn says_that_the_server_refused_the_password() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);

    // Act
    let result = bastion.password_sign_in("hunter2-wrong").await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "The SSH server refused the user or password"
    );
}

#[tokio::test]
async fn leaves_a_refused_password_out_of_the_error() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", &bastion.host_key);

    // Act
    let result = bastion.password_sign_in("hunter2-wrong").await;

    // Assert
    assert!(!format!("{:?}", result.unwrap_err()).contains("hunter2-wrong"));
}

#[tokio::test]
async fn asks_for_the_ssh_password_when_there_is_none() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let result = bastion.password_sign_in("").await;

    // Assert
    assert_eq!(result.unwrap_err().message, "Enter the SSH password");
}

#[tokio::test]
async fn sends_no_password_to_a_server_with_an_unknown_host_key() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let _ = bastion.password_sign_in(SSH_PASSWORD).await;

    // Assert
    assert_eq!(bastion.passwords.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn sends_no_password_to_a_server_with_a_changed_host_key() {
    // Arrange
    let bastion = bastion().await;
    bastion.record("", new_key().public_key());

    // Act
    let _ = bastion.password_sign_in(SSH_PASSWORD).await;

    // Assert
    assert_eq!(bastion.passwords.load(Ordering::SeqCst), 0);
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// What a test certificate says about a host.
struct Claims {
    principal: &'static str,
    valid_before: u64,
    critical_option: Option<&'static str>,
}

impl Default for Claims {
    fn default() -> Self {
        Self {
            principal: "127.0.0.1",
            valid_before: now() + 3600,
            critical_option: None,
        }
    }
}

/// A server that presents a certificate of its host key, signed by `authority`.
async fn certified(authority: &PrivateKey, claims: Claims) -> Bastion {
    let host = new_key();
    let mut builder = Builder::new_with_random_nonce(
        &mut rand::rng(),
        host.public_key(),
        now() - 7200,
        claims.valid_before,
    )
    .unwrap();
    builder.cert_type(CertType::Host).unwrap();
    builder.valid_principal(claims.principal).unwrap();
    if let Some(option) = claims.critical_option {
        builder.critical_option(option, "").unwrap();
    }
    let certificate = builder.sign(authority).unwrap();
    serve(55432, host, vec![certificate]).await
}

/// The outcome of connecting to a server certified by an authority the user
/// trusts for every host.
async fn certified_failure(claims: Claims) -> DbError {
    let authority = new_key();
    let bastion = certified(&authority, claims).await;
    bastion.trust_authority("*", &authority);
    bastion.failure(bastion.profile(), "").await
}

#[tokio::test]
async fn accepts_a_host_certificate_from_a_trusted_authority() {
    // Arrange
    let authority = new_key();
    let bastion = certified(&authority, Claims::default()).await;
    bastion.trust_authority(&format!("[127.0.0.1]:{}", bastion.port), &authority);

    // Act
    let session = bastion.connect(bastion.profile(), "").await;

    // Assert
    session.expect("is the compose database up?");
}

#[tokio::test]
async fn asks_about_a_certified_host_when_the_authority_is_for_other_hosts() {
    // Arrange
    let authority = new_key();
    let bastion = certified(&authority, Claims::default()).await;
    bastion.trust_authority("*.example.com", &authority);

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.host_key.is_some(), "{}", error.message);
}

#[tokio::test]
async fn asks_about_a_host_certified_by_another_authority() {
    // Arrange
    let bastion = certified(&new_key(), Claims::default()).await;
    bastion.trust_authority("*", &new_key());

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.host_key.is_some(), "{}", error.message);
}

#[tokio::test]
async fn refuses_an_expired_host_certificate_without_offering_trust() {
    // Arrange
    let claims = Claims {
        valid_before: now() - 3600,
        ..Claims::default()
    };

    // Act
    let error = certified_failure(claims).await;

    // Assert
    assert_eq!(
        (error.message.as_str(), error.host_key.is_none()),
        (
            "The SSH server's host certificate has expired or is not valid yet",
            true
        )
    );
}

#[tokio::test]
async fn refuses_a_host_certificate_issued_for_another_name() {
    // Arrange
    let claims = Claims {
        principal: "elsewhere.example.com",
        ..Claims::default()
    };

    // Act
    let error = certified_failure(claims).await;

    // Assert
    assert_eq!(
        error.message,
        "The SSH server's host certificate was not issued for this host name"
    );
}

#[tokio::test]
async fn refuses_a_host_certificate_with_a_critical_option() {
    // Arrange
    let claims = Claims {
        critical_option: Some("force-command"),
        ..Claims::default()
    };

    // Act
    let error = certified_failure(claims).await;

    // Assert
    assert_eq!(
        error.message,
        "The SSH server's host certificate is not valid"
    );
}

#[tokio::test]
async fn refuses_a_certificate_over_a_changed_host_key() {
    // Arrange
    let authority = new_key();
    let bastion = certified(&authority, Claims::default()).await;
    bastion.record("", new_key().public_key());
    let authority_key = authority.public_key().to_openssh().unwrap();
    bastion.append_known_hosts(&format!("@cert-authority * {authority_key}"));

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.message.contains("has changed"), "{}", error.message);
}

#[tokio::test]
async fn refuses_a_certificate_from_a_revoked_authority() {
    // Arrange
    let authority = new_key();
    let bastion = certified(&authority, Claims::default()).await;
    bastion.trust_authority("*", &authority);
    let authority_key = authority.public_key().to_openssh().unwrap();
    bastion.append_known_hosts(&format!("@revoked * {authority_key}"));

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.message.contains("revoked"), "{}", error.message);
}

#[tokio::test]
async fn refuses_a_certificate_of_a_revoked_host_key() {
    // Arrange
    let authority = new_key();
    let bastion = certified(&authority, Claims::default()).await;
    bastion.trust_authority("*", &authority);
    let host_key = bastion.host_key.to_openssh().unwrap();
    bastion.append_known_hosts(&format!("@revoked * {host_key}"));

    // Act
    let error = bastion.failure(bastion.profile(), "").await;

    // Assert
    assert!(error.message.contains("revoked"), "{}", error.message);
}

#[tokio::test]
async fn connects_to_a_recorded_key_that_has_a_certificate_from_another_authority() {
    // Arrange
    let bastion = certified(&new_key(), Claims::default()).await;
    bastion.record("", &bastion.host_key);
    let other = new_key().public_key().to_openssh().unwrap();
    bastion.append_known_hosts(&format!("@cert-authority * {other}"));

    // Act
    let session = bastion.connect(bastion.profile(), "").await;

    // Assert
    session.expect("is the compose database up?");
}

#[cfg(unix)]
mod agent {
    use russh::keys::agent::client::AgentClient;
    use russh::keys::agent::server::Agent;
    use tokio::net::UnixListener;

    use super::*;

    #[derive(Clone)]
    struct Approves;

    impl Agent for Approves {}

    /// An agent of the test's own holding `keys`, never the user's.
    struct TestAgent {
        socket: PathBuf,
    }

    impl Drop for TestAgent {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.socket);
        }
    }

    async fn agent_with(keys: &[&PrivateKey]) -> TestAgent {
        // Socket paths are limited to about a hundred characters.
        let name = uuid::Uuid::new_v4().simple().to_string();
        let socket = std::env::temp_dir().join(format!("ta-{}", &name[..12]));
        let listener = UnixListener::bind(&socket).unwrap();
        let connections = Box::pin(futures_util::stream::unfold(listener, |listener| async {
            let stream = listener.accept().await.map(|(stream, _)| stream);
            Some((stream, listener))
        }));
        tokio::spawn(russh::keys::agent::server::serve(connections, Approves));
        let mut client = AgentClient::connect_uds(&socket).await.unwrap();
        for key in keys {
            client.add_identity(key, &[]).await.unwrap();
        }
        TestAgent { socket }
    }

    async fn sign_in(bastion: &Bastion, socket: Option<PathBuf>) -> Result<(), DbError> {
        let mut profile = bastion.profile();
        let ssh = profile.ssh.as_mut().unwrap();
        ssh.method = SshMethod::Agent;
        ssh.key_file = String::new();
        let access = SshAccess {
            agent: socket,
            ..bastion.access("")
        };
        bastion.sign_in(profile, access).await
    }

    #[tokio::test]
    async fn signs_in_with_the_key_the_server_accepts() {
        // Arrange
        let bastion = bastion().await;
        bastion.record("", &bastion.host_key);
        let agent = agent_with(&[&new_key(), &bastion.client_key]).await;

        // Act
        let result = sign_in(&bastion, Some(agent.socket.clone())).await;

        // Assert
        result.expect("is the compose database up?");
    }

    #[tokio::test]
    async fn says_that_the_server_accepted_no_key_of_the_agent() {
        // Arrange
        let bastion = bastion().await;
        bastion.record("", &bastion.host_key);
        let agent = agent_with(&[&new_key()]).await;

        // Act
        let result = sign_in(&bastion, Some(agent.socket.clone())).await;

        // Assert
        assert_eq!(
            result.unwrap_err().message,
            "The SSH server did not accept any key from the SSH agent"
        );
    }

    #[tokio::test]
    async fn says_that_the_agent_has_no_keys() {
        // Arrange
        let bastion = bastion().await;
        let agent = agent_with(&[]).await;

        // Act
        let result = sign_in(&bastion, Some(agent.socket.clone())).await;

        // Assert
        assert_eq!(result.unwrap_err().message, "The SSH agent has no keys");
    }

    #[tokio::test]
    async fn says_that_no_agent_is_running() {
        // Arrange
        let bastion = bastion().await;

        // Act
        let result = sign_in(&bastion, None).await;

        // Assert
        assert_eq!(result.unwrap_err().message, "No SSH agent is running");
    }

    #[tokio::test]
    async fn says_that_the_agent_cannot_be_reached() {
        // Arrange
        let bastion = bastion().await;

        // Act
        let result = sign_in(&bastion, Some(bastion.dir.join("nobody"))).await;

        // Assert
        assert_eq!(result.unwrap_err().message, "Could not reach the SSH agent");
    }
}

// Backup and restore, whose client tools reach the server through a local port.

/// The sample database's own tools, run through dev/pg-tools.
fn container_tools() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TEIU_PG_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/pg-tools"));
    vec![chosen]
}

fn not_cancelled() -> watch::Receiver<bool> {
    watch::channel(false).1
}

fn backups_of(bastion: &Bastion) -> Backups {
    Backups::new(bastion.dir.clone(), bastion.dir.join("backups"))
}

/// An empty database of its own: other tests change the sample one while
/// `pg_dump` reads it.
async fn own_database(session: &PgSession) -> String {
    let name = format!("tunnel_{}", uuid::Uuid::new_v4().simple());
    session.create_database(&name).await.unwrap();
    name
}

async fn back_up_with(
    bastion: &Bastion,
    session: &PgSession,
    database: &str,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<Backup, DbError> {
    let profile = bastion.profile();
    let job = Job {
        profile: &profile,
        password: "teiu",
        database,
        contents: Contents::Full,
        compress: true,
        encryption: None,
        scheduled: false,
    };
    backup::back_up(&backups_of(bastion), session, job, dirs, cancel).await
}

async fn is_closed(address: std::net::SocketAddr) -> bool {
    for _ in 0..100 {
        if TcpStream::connect(address).await.is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    false
}

async fn forward_to(bastion: &Bastion, host: &str) -> (Tunnel, Forward) {
    bastion.record("", &bastion.host_key);
    let settings = bastion.profile().ssh.unwrap();
    let tunnel = Tunnel::open(&settings, &bastion.access("")).await.unwrap();
    let forward = tunnel.forward(host, 5432).await.unwrap();
    (tunnel, forward)
}

#[tokio::test]
async fn a_forward_listens_only_on_the_loopback_address() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let (_tunnel, forward) = forward_to(&bastion, DATABASE_HOST).await;

    // Assert
    assert_eq!(forward.address().ip(), std::net::Ipv4Addr::LOCALHOST);
}

#[tokio::test]
async fn a_dropped_forward_stops_listening() {
    // Arrange
    let bastion = bastion().await;
    let (_tunnel, forward) = forward_to(&bastion, DATABASE_HOST).await;
    let address = forward.address();

    // Act
    drop(forward);

    // Assert
    assert!(is_closed(address).await);
}

#[tokio::test]
async fn a_dropped_forward_closes_the_connections_made_to_it() {
    // Arrange
    let bastion = bastion().await;
    let (_tunnel, forward) = forward_to(&bastion, DATABASE_HOST).await;
    let mut socket = TcpStream::connect(forward.address()).await.unwrap();
    // The database's refusal of TLS shows that the connection is carried.
    let ssl_request = [0, 0, 0, 8, 4, 210, 22, 47];
    socket.write_all(&ssl_request).await.unwrap();
    socket.read_u8().await.unwrap();

    // Act
    drop(forward);
    let end = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut [0])).await;

    // Assert
    assert!(matches!(end, Ok(Ok(0) | Err(_))));
}

#[tokio::test]
async fn a_forward_says_why_the_tunnel_could_not_carry_a_connection() {
    // Arrange
    let bastion = bastion().await;
    let (_tunnel, forward) = forward_to(&bastion, "nowhere.internal").await;
    let mut socket = TcpStream::connect(forward.address()).await.unwrap();

    // Act
    let _ = socket.read(&mut [0]).await;

    // Assert
    let message = forward.failure().expect("no reason kept").message;
    assert!(
        message.contains("could not reach the database"),
        "{message}"
    );
}

#[tokio::test]
async fn backs_up_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let dirs = container_tools();
    let source = own_database(&session).await;

    // Act
    let backup = back_up_with(&bastion, &session, &source, &dirs, not_cancelled()).await;

    // Assert
    let _ = session.drop_database(&source).await;
    assert_eq!(backup.unwrap().check, Check::Verified);
}

#[tokio::test]
async fn restores_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let dirs = container_tools();
    let source = own_database(&session).await;
    let backup = back_up_with(&bastion, &session, &source, &dirs, not_cancelled())
        .await
        .unwrap();
    let database = format!("{source}_restored");
    let profile = bastion.profile();
    let target = Target::New {
        database: database.clone(),
    };
    let job = Restore {
        profile: &profile,
        password: "teiu",
        file: Path::new(&backup.path),
        encryption: None,
        target: &target,
    };

    // Act
    let result = backup::restore(&session, job, &dirs, not_cancelled()).await;

    // Assert
    let _ = session.drop_database(&database).await;
    let _ = session.drop_database(&source).await;
    assert!(result.is_ok(), "{result:?}");
}

/// A folder with a `pg_dump` that notes where it was told to connect, then runs
/// `then`.
#[cfg(unix)]
fn noting_tool(bastion: &Bastion, then: &str) -> Vec<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let dir = bastion.dir.join("tools");
    std::fs::create_dir_all(&dir).unwrap();
    let noted = bastion.dir.join("noted");
    let script = format!(
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && {{ echo 'pg_dump (PostgreSQL) 99.0'; exit; }}\n\
         for a in \"$@\"; do case $a in --port=*) echo \"$PGHOSTADDR:${{a#--port=}}\" > '{0}.part';; esac; done\n\
         mv '{0}.part' '{0}'\n{then}\n",
        noted.display()
    );
    let tool = dir.join("pg_dump");
    std::fs::write(&tool, script).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    vec![dir]
}

#[cfg(unix)]
async fn noted_address(bastion: &Bastion) -> std::net::SocketAddr {
    loop {
        if let Ok(text) = std::fs::read_to_string(bastion.dir.join("noted")) {
            return text.trim().parse().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_tool_leaves_no_port_open() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let dirs = noting_tool(&bastion, "exit 1");

    // Act
    let _ = back_up_with(&bastion, &session, "shop_dev", &dirs, not_cancelled()).await;

    // Assert
    assert!(is_closed(noted_address(&bastion).await).await);
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancelled_backup_leaves_no_port_open() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let dirs = noting_tool(&bastion, "exec sleep 30");
    let (cancel, cancelled) = watch::channel(false);

    // Act
    let (result, ()) = tokio::join!(
        back_up_with(&bastion, &session, "shop_dev", &dirs, cancelled),
        async {
            noted_address(&bastion).await;
            cancel.send(true).unwrap();
        }
    );

    // Assert
    let address = noted_address(&bastion).await;
    assert_eq!(
        (result.unwrap_err().kind, is_closed(address).await),
        (ErrorKind::Cancelled, true)
    );
}

async fn run_scheduled(
    bastion: &Bastion,
    backups: &Backups,
    database: &str,
) -> Result<Backup, DbError> {
    let settings = ScheduleSettings {
        database: database.into(),
        repeat: backup::Repeat::Daily,
        keep: None,
        compress: true,
    };
    backups.set_schedule("test", Some(settings)).unwrap();
    let login = Ok(("teiu".into(), bastion.access("")));
    let dirs = container_tools();
    backup::run_scheduled(backups, &bastion.profile(), login, &dirs, not_cancelled()).await
}

#[tokio::test]
async fn a_scheduled_backup_goes_through_the_tunnel() {
    // Arrange
    let bastion = bastion().await;
    let session = bastion.connect_trusted().await;
    let source = own_database(&session).await;

    // Act
    let backup = run_scheduled(&bastion, &backups_of(&bastion), &source).await;

    // Assert
    let _ = session.drop_database(&source).await;
    assert_eq!(backup.unwrap().check, Check::Verified);
}

#[tokio::test]
async fn a_scheduled_backup_fails_on_an_unknown_host_key() {
    // Arrange
    let bastion = bastion().await;
    let backups = backups_of(&bastion);

    // Act
    let result = run_scheduled(&bastion, &backups, "shop_dev").await;

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, backups.list().unwrap()[0].check),
        (ErrorKind::Ssh, Check::Failed)
    );
}

#[tokio::test]
async fn a_scheduled_backup_does_not_trust_an_unknown_host_key() {
    // Arrange
    let bastion = bastion().await;

    // Act
    let _ = run_scheduled(&bastion, &backups_of(&bastion), "shop_dev").await;

    // Assert
    assert!(!bastion.known_hosts().exists());
}

#[tokio::test]
async fn a_mysql_connection_goes_through_the_tunnel_with_its_encryption() {
    // Arrange
    let bastion = bastion_to(53306).await;
    let profile = Profile {
        engine: Engine::Mysql,
        port: 3306,
        ssl: SslMode::Require,
        ..bastion.profile()
    };
    bastion.record("", &bastion.host_key);
    let session = MySqlSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .expect("is the compose database up?");
    let mut events = Vec::new();

    // Act
    session
        .execute(
            "SELECT name FROM customers ORDER BY id LIMIT 1",
            1,
            &mut |e| events.push(e),
        )
        .await
        .unwrap();

    // Assert
    let ana = events
        .iter()
        .any(|e| matches!(e, QueryEvent::Rows { rows } if rows[0][0].as_deref() == Some("Ana")));
    assert!(ana, "{events:?}");
}

#[tokio::test]
async fn a_sql_server_connection_goes_through_the_tunnel_with_its_encryption() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let bastion = bastion_to(51433).await;
    let profile = Profile {
        engine: Engine::SqlServer,
        port: 1433,
        ssl: SslMode::Prefer,
        ..bastion.profile()
    };
    bastion.record("", &bastion.host_key);
    let session = SqlServerSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .expect("is the compose database up?");
    let mut events = Vec::new();

    // Act
    session
        .execute(
            "SELECT TOP 1 name FROM dbo.customers ORDER BY id",
            1,
            &mut |e| events.push(e),
        )
        .await
        .unwrap();

    // Assert
    let ana = events
        .iter()
        .any(|e| matches!(e, QueryEvent::Rows { rows } if rows[0][0].as_deref() == Some("Ana")));
    assert!(ana, "{events:?}");
}

fn mysql_tools() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TEIU_MYSQL_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/mysql-tools"));
    vec![chosen]
}

#[tokio::test]
async fn backs_up_mysql_through_the_tunnel() {
    // Arrange
    let bastion = bastion_to(53306).await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        engine: Engine::Mysql,
        ..bastion.profile()
    };
    let session = MySqlSession::connect_with(profile.clone(), "teiu".into(), &bastion.access(""))
        .await
        .unwrap();
    let job = Job {
        profile: &profile,
        password: "teiu",
        database: "shop_dev",
        // Only the structure: other tests change the rows of the sample database.
        contents: Contents::Schema,
        compress: false,
        encryption: None,
        scheduled: false,
    };

    // Act
    let backup = backup::back_up(
        &backups_of(&bastion),
        &session,
        job,
        &mysql_tools(),
        not_cancelled(),
    )
    .await;

    // Assert
    assert_eq!(backup.unwrap().check, Check::Verified);
}

/// Skipped without the Oracle server, except under CI.
fn oracle_answers() -> bool {
    let answers = std::net::TcpStream::connect(("127.0.0.1", 51521)).is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the Oracle test server does not answer"
    );
    answers
}

async fn oracle_through(bastion: &Bastion) -> OracleSession {
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        engine: Engine::Oracle,
        port: 1521,
        database: "FREEPDB1".into(),
        ssl: SslMode::Off,
        ..bastion.profile()
    };
    OracleSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .unwrap()
}

#[tokio::test]
async fn an_oracle_connection_goes_through_the_tunnel() {
    if !oracle_answers() {
        return;
    }
    // Arrange
    let bastion = bastion_to(51521).await;
    let session = oracle_through(&bastion).await;
    let mut events = Vec::new();

    // Act
    session
        .execute("SELECT 7 FROM dual", 10, &mut |event| events.push(event))
        .await
        .unwrap();

    // Assert
    assert!(events.iter().any(|event| matches!(
        event,
        QueryEvent::Rows { rows } if rows[0][0].as_deref() == Some("7")
    )));
}

#[tokio::test]
async fn an_oracle_query_is_cancelled_through_the_tunnel() {
    if !oracle_answers() {
        return;
    }
    // Arrange
    let bastion = bastion_to(51521).await;
    let session = Arc::new(oracle_through(&bastion).await);
    let running = session.clone();
    let query = tokio::spawn(async move {
        running
            .execute("BEGIN DBMS_SESSION.SLEEP(30); END;", 10, &mut |_| {})
            .await
    });
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Act
    session.cancel().await.unwrap();
    let result = query.await.unwrap();

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn reads_cassandra_through_the_tunnel() {
    let listening = std::net::TcpStream::connect("127.0.0.1:59042").is_ok();
    if !listening && std::env::var_os("CI").is_none_or(|v| v.is_empty()) {
        eprintln!("skipped: no Cassandra on 127.0.0.1:59042");
        return;
    }
    // Arrange
    let bastion = bastion_to(59042).await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        engine: Engine::Cassandra,
        host: format!("{DATABASE_HOST}/datacenter1"),
        port: 9042,
        database: "events".into(),
        ssl: SslMode::Off,
        ..bastion.profile()
    };
    let session = CassandraSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .unwrap();
    let mut cell = None;

    // Act
    session
        .execute("SELECT done FROM seeded", 10, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                cell = rows[0][0].clone();
            }
        })
        .await
        .unwrap();

    // Assert
    assert_eq!(cell, Some("1".into()));
}

#[tokio::test]
async fn reads_mongodb_documents_through_the_tunnel() {
    let answers = TcpStream::connect(("127.0.0.1", 57017)).await.is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the MongoDB of dev/docker-compose.yml does not answer"
    );
    if !answers {
        return;
    }
    // Arrange
    let bastion = bastion_to(57017).await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        engine: Engine::MongoDb,
        port: 27017,
        database: "admin".into(),
        ssl: SslMode::Off,
        ..bastion.profile()
    };
    let session = MongoSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .unwrap();
    let users = CollectionRef {
        database: "admin".into(),
        name: "system.users".into(),
    };

    // Act
    let page = session
        .find(&users, &Default::default(), 0, 1)
        .await
        .unwrap();

    // Assert
    assert_eq!(page.documents.len(), 1);
}

#[tokio::test]
async fn reads_redis_through_the_tunnel() {
    // Without the server there is nothing to reach, except on CI, where it must be.
    let up = std::net::TcpStream::connect("127.0.0.1:56379").is_ok();
    if !up && std::env::var_os("CI").is_none() {
        return;
    }
    // Arrange
    let bastion = bastion_to(56379).await;
    bastion.record("", &bastion.host_key);
    let profile = Profile {
        engine: Engine::Redis,
        port: 6379,
        database: "0".into(),
        ssl: SslMode::Off,
        ..bastion.profile()
    };
    let session = RedisSession::connect_with(profile, "teiu".into(), &bastion.access(""))
        .await
        .unwrap();

    // Act
    let page = session.scan("no-such-key", None).await;

    // Assert
    assert!(page.is_ok());
}
