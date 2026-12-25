//! The console, the export and import of keys, Sentinel and Cluster, against the
//! servers of `dev/docker-compose.yml`. Without them, the tests pass without
//! running, except on CI.

use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;

use teiu_studio_lib::drivers::keys::{KeyStore, KeyValue, StoredKey};
use teiu_studio_lib::drivers::redis_store::RedisSession;
use teiu_studio_lib::drivers::{
    Engine, Environment, ErrorKind, Profile, QueryEvent, RedisMode, RedisOptions, Result, Session,
    SslMode,
};
use teiu_studio_lib::key_transfer;
use tokio::sync::watch;

const STANDALONE: u16 = 56379;
const SENTINEL: u16 = 56381;
const CLUSTER: u16 = 56390;

fn profile(mode: RedisMode, port: u16) -> Profile {
    Profile {
        id: "r".into(),
        name: "cache".into(),
        engine: Engine::Redis,
        host: "127.0.0.1".into(),
        port,
        database: "0".into(),
        user: String::new(),
        ssl: SslMode::Off,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: Some(RedisOptions {
            mode,
            master: "mymaster".into(),
        }),
    }
}

/// Whether to run. On CI a missing server fails the tests instead.
fn server(port: u16) -> bool {
    let up = std::net::TcpStream::connect(("127.0.0.1", port)).is_ok();
    let required = std::env::var("CI").is_ok_and(|ci| !ci.is_empty());
    assert!(
        up || !required,
        "the Redis of dev/docker-compose.yml on port {port} is not running"
    );
    up
}

macro_rules! needs_server {
    ($port:expr) => {
        if !server($port) {
            return;
        }
    };
}

async fn open(profile: Profile) -> Result<RedisSession> {
    RedisSession::connect(profile, "teiu".into()).await
}

async fn standalone() -> RedisSession {
    open(profile(RedisMode::Standalone, STANDALONE))
        .await
        .unwrap()
}

async fn sentinel() -> RedisSession {
    open(profile(RedisMode::Sentinel, SENTINEL)).await.unwrap()
}

async fn cluster() -> RedisSession {
    open(profile(RedisMode::Cluster, CLUSTER)).await.unwrap()
}

/// A prefix for the keys of one test.
fn prefix() -> String {
    format!("teiu-test-{}", uuid::Uuid::new_v4().simple())
}

/// Runs a script and returns the rows of each of its results.
async fn run(session: &RedisSession, script: &str) -> Result<Vec<Vec<Vec<Option<String>>>>> {
    let mut results = Vec::new();
    session
        .execute(script, 1000, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                results.push(rows);
            }
        })
        .await?;
    Ok(results)
}

async fn names(session: &RedisSession, prefix: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut cursor = None;
    loop {
        let page = session
            .scan(&format!("{prefix}:*"), cursor.as_deref())
            .await
            .unwrap();
        found.extend(page.keys.into_iter().map(|k| k.key));
        cursor = page.cursor;
        if cursor.is_none() {
            return found;
        }
    }
}

async fn remove(session: &RedisSession, prefix: &str) {
    for key in names(session, prefix).await {
        session.delete(&key, true).await.unwrap();
    }
}

struct TempFile(PathBuf);

impl TempFile {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("{}.json", prefix())))
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn not_cancelled() -> (watch::Sender<bool>, watch::Receiver<bool>) {
    watch::channel(false)
}

fn text(value: &str) -> Option<String> {
    Some(value.into())
}

#[tokio::test]
async fn answers_a_command_with_its_reply() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;
    let p = prefix();
    run(&session, &format!("HSET {p}:h name \"a b\""))
        .await
        .unwrap();

    // Act
    let results = run(&session, &format!("HGETALL {p}:h")).await.unwrap();

    // Assert
    remove(&session, &p).await;
    assert_eq!(results, [vec![vec![text("name"), text("a b")]]]);
}

#[tokio::test]
async fn runs_no_line_of_a_script_with_a_refused_command() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;
    let p = prefix();

    // Act
    let refused = run(&session, &format!("SET {p}:k 1\nFLUSHALL")).await;

    // Assert
    assert_eq!(
        (refused.unwrap_err().line, names(&session, &p).await.len()),
        (Some(2), 0)
    );
}

#[tokio::test]
async fn refuses_a_write_typed_on_a_production_connection() {
    needs_server!(STANDALONE);
    // Arrange
    let session = open(Profile {
        environment: Environment::Production,
        ..profile(RedisMode::Standalone, STANDALONE)
    })
    .await
    .unwrap();

    // Act
    let refused = run(&session, "SET teiu-test-never 1").await;

    // Assert
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn says_the_line_the_server_refused() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;
    let p = prefix();

    // Act
    let failed = run(&session, &format!("SET {p}:k a\n\nHGET {p}:k f")).await;

    // Assert
    remove(&session, &p).await;
    let error = failed.unwrap_err();
    assert_eq!((error.kind, error.line), (ErrorKind::Sql, Some(3)));
}

/// One key of each type that is exported, and a stream, which is not.
async fn fill(session: &RedisSession, p: &str) {
    let script = format!(
        "SET {p}:s \"\\x00\\xff\" \n\
         HSET {p}:h f v\n\
         RPUSH {p}:l a b a\n\
         SADD {p}:set x y\n\
         ZADD {p}:z 1.5 m -inf n\n\
         EXPIRE {p}:h 1000\n\
         XADD {p}:stream * f v"
    );
    run(session, &script).await.unwrap();
}

async fn values(session: &RedisSession, p: &str) -> Vec<(String, KeyValue)> {
    let mut values = Vec::new();
    for key in names(session, p).await {
        let value = session.read(&key).await.unwrap().value;
        values.push((key, value));
    }
    values
}

/// Exports the keys of `fill`, deletes them and imports the file.
async fn round_trip(session: &RedisSession) {
    let p = prefix();
    fill(session, &p).await;
    run(session, &format!("DEL {p}:stream")).await.unwrap();
    let before = values(session, &p).await;
    let file = TempFile::new();
    let (_stop, cancel) = not_cancelled();
    key_transfer::export(session, &format!("{p}:*"), &file.0, cancel.clone())
        .await
        .unwrap();
    remove(session, &p).await;
    let keys = key_transfer::parse(&std::fs::read_to_string(&file.0).unwrap()).unwrap();
    key_transfer::import(session, &keys, &HashSet::new(), cancel)
        .await
        .unwrap();

    let after = values(session, &p).await;
    let ttl = session.read(&format!("{p}:h")).await.unwrap().ttl;

    remove(session, &p).await;
    assert_eq!((after.len(), after), (5, before));
    assert!(ttl.is_some_and(|left| left > 900), "{ttl:?}");
}

#[tokio::test]
async fn gives_back_the_keys_it_exported_with_their_expiry() {
    needs_server!(STANDALONE);
    // Arrange, Act and Assert are those of the round trip.
    round_trip(&standalone().await).await;
}

#[tokio::test]
async fn leaves_a_stream_out_of_an_export_and_counts_it() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;
    let p = prefix();
    fill(&session, &p).await;
    let file = TempFile::new();
    let (_stop, cancel) = not_cancelled();

    // Act
    let done = key_transfer::export(&session, &format!("{p}:*"), &file.0, cancel)
        .await
        .unwrap();

    // Assert
    remove(&session, &p).await;
    assert_eq!((done.keys, done.skipped), (5, 1));
}

#[tokio::test]
async fn does_not_replace_a_key_it_was_not_told_to() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;
    let p = prefix();
    let key = format!("{p}:k");
    run(&session, &format!("SET {key} old")).await.unwrap();
    let entry = StoredKey {
        key: key.clone(),
        ttl_ms: None,
        value: KeyValue::String {
            value: "new".into(),
        },
    };

    // Act
    let written = session.restore(&entry, false).await.unwrap();

    // Assert
    let value = session.read(&key).await.unwrap().value;
    remove(&session, &p).await;
    assert_eq!(
        (written, value),
        (
            false,
            KeyValue::String {
                value: "old".into()
            }
        )
    );
}

#[tokio::test]
async fn reads_how_slow_a_command_must_be_to_be_logged() {
    needs_server!(STANDALONE);
    // Arrange
    let session = standalone().await;

    // Act
    let log = session.slowlog().await.unwrap();

    // Assert
    assert!(log.threshold_micros.is_some());
}

#[tokio::test]
async fn writes_to_the_master_the_sentinel_names() {
    needs_server!(SENTINEL);
    // Arrange
    let session = sentinel().await;
    let p = prefix();

    // Act
    let results = run(&session, &format!("SET {p}:k 1\nGET {p}:k"))
        .await
        .unwrap();

    // Assert
    remove(&session, &p).await;
    assert_eq!(results[1], vec![vec![text("1")]]);
}

#[tokio::test]
async fn keeps_a_sentinel_connection_read_only() {
    needs_server!(SENTINEL);
    // Arrange
    let session = open(Profile {
        read_only: true,
        ..profile(RedisMode::Sentinel, SENTINEL)
    })
    .await
    .unwrap();

    // Act
    let refused = run(&session, "SET teiu-test-never 1").await;

    // Assert
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn says_when_the_sentinel_does_not_know_the_master() {
    needs_server!(SENTINEL);
    // Arrange
    let mut wanted = profile(RedisMode::Sentinel, SENTINEL);
    wanted.redis.as_mut().unwrap().master = "other".into();

    // Act
    let refused = open(wanted).await;

    // Assert
    assert_eq!(
        refused.err().map(|e| e.values.args.clone()),
        Some(vec!["other".into()])
    );
}

/// Writes 40 keys, which fall on every node.
async fn spread(session: &RedisSession, p: &str) -> BTreeSet<String> {
    let keys: BTreeSet<_> = (0..40).map(|n| format!("{p}:{n}")).collect();
    let script: Vec<_> = keys.iter().map(|k| format!("SET {k} 1")).collect();
    run(session, &script.join("\n")).await.unwrap();
    keys
}

#[tokio::test]
async fn scans_the_keys_of_every_node_of_a_cluster() {
    needs_server!(CLUSTER);
    // Arrange
    let session = cluster().await;
    let p = prefix();
    let written = spread(&session, &p).await;

    // Act
    let found = names(&session, &p).await;

    // Assert
    remove(&session, &p).await;
    assert_eq!(found, written);
}

#[tokio::test]
async fn gives_back_the_keys_it_exported_from_a_cluster() {
    needs_server!(CLUSTER);
    // Arrange, Act and Assert are those of the round trip.
    round_trip(&cluster().await).await;
}

#[tokio::test]
async fn keeps_a_cluster_connection_read_only() {
    needs_server!(CLUSTER);
    // Arrange
    let session = open(Profile {
        environment: Environment::Production,
        ..profile(RedisMode::Cluster, CLUSTER)
    })
    .await
    .unwrap();

    // Act
    let refused = run(&session, "DEL teiu-test-never").await;

    // Assert
    assert_eq!(refused.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn refuses_a_cluster_node_as_a_standalone_server() {
    needs_server!(CLUSTER);
    // Act
    let refused = open(profile(RedisMode::Standalone, CLUSTER)).await;

    // Assert
    assert!(refused.is_err());
}
