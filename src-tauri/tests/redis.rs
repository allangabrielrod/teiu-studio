//! Redis against the server of `dev/docker-compose.yml`. Without one, the tests
//! pass without running, except on CI.

use redis::aio::MultiplexedConnection;
use teiu_studio_lib::drivers::keys::{KeyStore, KeyValue, SaveOutcome};
use teiu_studio_lib::drivers::redis_store::RedisSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, NodeRef, Profile, Result, Session, SslMode,
};

/// A database of its own, so nothing else is in the way.
const DB: u8 = 9;

fn profile() -> Profile {
    Profile {
        id: "r".into(),
        name: "cache".into(),
        engine: Engine::Redis,
        host: "127.0.0.1".into(),
        port: 56379,
        database: DB.to_string(),
        user: "teiu".into(),
        ssl: SslMode::Off,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

/// Whether to run. On CI a missing server fails the tests instead.
fn server() -> bool {
    let up = std::net::TcpStream::connect("127.0.0.1:56379").is_ok();
    let required = std::env::var("CI").is_ok_and(|ci| !ci.is_empty());
    assert!(
        up || !required,
        "the Redis of dev/docker-compose.yml is not running"
    );
    up
}

macro_rules! needs_server {
    () => {
        if !server() {
            return;
        }
    };
}

async fn open(profile: Profile) -> Result<RedisSession> {
    RedisSession::connect(profile, "teiu".into()).await
}

async fn writable() -> RedisSession {
    open(profile()).await.unwrap()
}

async fn read_only() -> RedisSession {
    open(Profile {
        read_only: true,
        ..profile()
    })
    .await
    .unwrap()
}

/// Keys of one test, under a prefix of their own, removed at the end.
struct Scratch {
    conn: MultiplexedConnection,
    prefix: String,
}

impl Scratch {
    async fn new() -> Self {
        let url = format!("redis://teiu:teiu@127.0.0.1:56379/{DB}");
        let client = redis::Client::open(url).unwrap();
        Self {
            conn: client.get_multiplexed_async_connection().await.unwrap(),
            prefix: uuid::Uuid::new_v4().simple().to_string(),
        }
    }

    fn key(&self, name: &str) -> String {
        format!("{}:{name}", self.prefix)
    }

    /// Runs `command key args…` and returns the reply as text.
    async fn run(&mut self, command: &str, name: &str, args: &[&str]) -> String {
        let value: redis::Value = redis::cmd(command)
            .arg(self.key(name))
            .arg(args)
            .query_async(&mut self.conn)
            .await
            .unwrap();
        match value {
            redis::Value::Int(number) => number.to_string(),
            redis::Value::BulkString(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            redis::Value::SimpleString(text) => text,
            redis::Value::Nil => "nil".into(),
            other => format!("{other:?}"),
        }
    }

    async fn remove(mut self) {
        let keys: Vec<String> = redis::cmd("KEYS")
            .arg(format!("{}:*", self.prefix))
            .query_async(&mut self.conn)
            .await
            .unwrap();
        if !keys.is_empty() {
            let _: () = redis::cmd("DEL")
                .arg(keys)
                .query_async(&mut self.conn)
                .await
                .unwrap();
        }
    }
}

fn text(value: &str) -> KeyValue {
    KeyValue::String {
        value: value.into(),
    }
}

fn list(items: &[&str]) -> KeyValue {
    KeyValue::List {
        items: items.iter().map(|i| i.to_string()).collect(),
    }
}

fn node(kind: &str, name: Option<String>) -> NodeRef {
    NodeRef {
        kind: kind.into(),
        database: Some(DB.to_string()),
        schema: None,
        name,
    }
}

/// Every key of a pattern, page by page.
async fn all(session: &RedisSession, pattern: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut cursor = None;
    loop {
        let page = session.scan(pattern, cursor.as_deref()).await.unwrap();
        keys.extend(page.keys.into_iter().map(|k| k.key));
        cursor = page.cursor;
        if cursor.is_none() {
            return keys;
        }
    }
}

fn refusal<T>(result: Result<T>) -> DbError {
    result.err().expect("it must fail")
}

#[tokio::test]
async fn refuses_to_connect_without_a_password_a_server_asks_for() {
    needs_server!();
    // Arrange
    let profile = Profile {
        user: String::new(),
        // Another database would be refused when it is selected.
        database: "0".into(),
        ..profile()
    };

    // Act
    let session = RedisSession::connect(profile, String::new()).await;

    // Assert
    let message = refusal(session).message;
    assert!(message.contains("NOAUTH"), "{message}");
}

#[tokio::test]
async fn lists_the_keys_of_a_pattern_with_their_types() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SADD", "tags", &["a"]).await;
    let session = writable().await;

    // Act
    let page = session.scan(&scratch.key("*"), None).await.unwrap();

    // Assert
    let found: Vec<_> = page.keys.iter().map(|k| (&k.key, &k.kind[..])).collect();
    assert_eq!(found, [(&scratch.key("tags"), "set")]);
    scratch.remove().await;
}

#[tokio::test]
async fn lists_many_keys_a_page_at_a_time() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    for number in 0..300 {
        scratch.run("SET", &number.to_string(), &["v"]).await;
    }
    let session = writable().await;

    // Act
    let mut keys = all(&session, &scratch.key("*")).await;

    // Assert
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 300);
    scratch.remove().await;
}

#[tokio::test]
async fn reads_a_hash_with_its_expiry() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("HSET", "h", &["role", "admin"]).await;
    scratch.run("EXPIRE", "h", &["600"]).await;
    let session = read_only().await;

    // Act
    let details = session.read(&scratch.key("h")).await.unwrap();

    // Assert
    let fields = vec![("role".to_string(), "admin".to_string())];
    assert_eq!(
        (details.value, details.ttl),
        (KeyValue::Hash { fields }, Some(600))
    );
    scratch.remove().await;
}

#[tokio::test]
async fn reads_a_sorted_set_from_the_highest_score() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("ZADD", "z", &["1", "low", "2.5", "high"]).await;
    let session = read_only().await;

    // Act
    let details = session.read(&scratch.key("z")).await.unwrap();

    // Assert
    let members = [("high", "2.5"), ("low", "1")]
        .map(|(m, s)| (m.to_string(), s.to_string()))
        .into();
    assert_eq!(details.value, KeyValue::Zset { members });
    scratch.remove().await;
}

#[tokio::test]
async fn marks_a_long_value_as_cut() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch
        .run("SET", "big", &[&"x".repeat((1 << 20) + 5)])
        .await;
    let session = read_only().await;

    // Act
    let details = session.read(&scratch.key("big")).await.unwrap();

    // Assert
    assert!(details.truncated);
    scratch.remove().await;
}

#[tokio::test]
async fn refuses_to_delete_on_a_read_only_connection() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["v"]).await;
    let session = read_only().await;

    // Act
    let error = refusal(session.delete(&scratch.key("k"), true).await);

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    scratch.remove().await;
}

#[tokio::test]
async fn opens_a_production_connection_without_writing() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["v"]).await;
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await
    .unwrap();

    // Act
    let error = refusal(session.set_expiry(&scratch.key("k"), Some(5)).await);

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    scratch.remove().await;
}

#[tokio::test]
async fn never_enables_writing_on_a_read_only_profile() {
    needs_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn keeps_a_key_whose_deletion_is_not_confirmed() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["v"]).await;
    let session = writable().await;

    // Act
    let _ = session.delete(&scratch.key("k"), false).await;

    // Assert
    assert_eq!(scratch.run("EXISTS", "k", &[]).await, "1");
    scratch.remove().await;
}

#[tokio::test]
async fn deletes_a_confirmed_key() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["v"]).await;
    let session = writable().await;

    // Act
    session.delete(&scratch.key("k"), true).await.unwrap();

    // Assert
    assert_eq!(scratch.run("EXISTS", "k", &[]).await, "0");
    scratch.remove().await;
}

#[tokio::test]
async fn removes_the_expiry_of_a_key() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["v", "EX", "600"]).await;
    let session = writable().await;

    // Act
    session.set_expiry(&scratch.key("k"), None).await.unwrap();

    // Assert
    assert_eq!(scratch.run("TTL", "k", &[]).await, "-1");
    scratch.remove().await;
}

#[tokio::test]
async fn writes_a_string_and_keeps_its_expiry() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["old", "EX", "600"]).await;
    let session = writable().await;

    // Act
    session
        .save(&scratch.key("k"), &text("old"), &text("new"), false)
        .await
        .unwrap();

    // Assert
    let after = (
        scratch.run("GET", "k", &[]).await,
        scratch.run("TTL", "k", &[]).await,
    );
    assert_eq!(after, ("new".into(), "600".into()));
    scratch.remove().await;
}

#[tokio::test]
async fn writes_nothing_over_a_value_that_changed() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "k", &["theirs"]).await;
    let session = writable().await;

    // Act
    let _ = session
        .save(&scratch.key("k"), &text("read"), &text("mine"), false)
        .await;

    // Assert
    assert_eq!(scratch.run("GET", "k", &[]).await, "theirs");
    scratch.remove().await;
}

#[tokio::test]
async fn asks_before_an_edit_drops_elements() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("RPUSH", "l", &["a", "b"]).await;
    let session = writable().await;

    // Act
    let outcome = session
        .save(&scratch.key("l"), &list(&["a", "b"]), &list(&["b"]), false)
        .await
        .unwrap();

    // Assert
    assert_eq!(outcome, SaveOutcome::NeedsConfirmation { removed: 1 });
    scratch.remove().await;
}

#[tokio::test]
async fn keeps_the_expiry_of_a_list_it_writes_again() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("RPUSH", "l", &["a", "b"]).await;
    scratch.run("EXPIRE", "l", &["600"]).await;
    let session = writable().await;

    // Act
    session
        .save(&scratch.key("l"), &list(&["a", "b"]), &list(&["b"]), true)
        .await
        .unwrap();

    // Assert
    let after = (
        scratch.run("LINDEX", "l", &["0"]).await,
        scratch.run("TTL", "l", &[]).await,
    );
    assert_eq!(after, ("b".into(), "600".into()));
    scratch.remove().await;
}

#[tokio::test]
async fn groups_the_keys_of_a_database_by_prefix() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "one", &["v"]).await;
    let session = writable().await;

    // Act
    let nodes = session.children(&node("database", None)).await.unwrap();

    // Assert
    let prefix = scratch.key("*");
    assert!(nodes.iter().any(|n| n.label == prefix && n.expandable));
    scratch.remove().await;
}

#[tokio::test]
async fn lists_the_keys_under_a_prefix() {
    needs_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch.run("SET", "one", &["v"]).await;
    let session = writable().await;
    let parent = node("prefix", Some(scratch.key("")));

    // Act
    let nodes = session.children(&parent).await.unwrap();

    // Assert
    let labels: Vec<_> = nodes.into_iter().map(|n| n.label).collect();
    assert_eq!(labels, [scratch.key("one")]);
    scratch.remove().await;
}

#[tokio::test]
async fn lists_the_acl_users() {
    needs_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let nodes = session.children(&node("users", None)).await.unwrap();

    // Assert
    assert!(nodes.iter().any(|n| n.label == "teiu"));
}

#[tokio::test]
async fn leaves_the_password_out_of_a_refused_sign_in() {
    needs_server!();
    // Act
    let error = refusal(RedisSession::connect(profile(), "not-the-secret".into()).await);

    // Assert
    assert!(!format!("{error:?}").contains("not-the-secret"));
}

#[tokio::test]
async fn creates_a_key_that_expires() {
    // Arrange
    let mut scratch = Scratch::new().await;
    let session = writable().await;
    let value = KeyValue::Set {
        members: vec!["red".into()],
    };

    // Act
    session
        .create(&scratch.key("new"), value, Some(60))
        .await
        .unwrap();

    // Assert
    let left: i64 = scratch.run("TTL", "new", &[]).await.parse().unwrap();
    assert!((1..=60).contains(&left), "{left}");
    scratch.remove().await;
}

#[tokio::test]
async fn does_not_create_over_a_key_that_exists() {
    // Arrange
    let mut scratch = Scratch::new().await;
    let session = writable().await;
    scratch.run("SET", "taken", &["before"]).await;
    let value = KeyValue::String {
        value: "after".into(),
    };

    // Act
    let outcome = session.create(&scratch.key("taken"), value, None).await;

    // Assert
    assert!(outcome.is_err());
    assert_eq!(scratch.run("GET", "taken", &[]).await, "before");
    scratch.remove().await;
}

#[tokio::test]
async fn does_not_create_a_key_on_a_read_only_connection() {
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;
    let value = KeyValue::String { value: "v".into() };

    // Act
    let outcome = session.create(&scratch.key("new"), value, None).await;

    // Assert
    assert!(outcome.is_err());
    scratch.remove().await;
}
