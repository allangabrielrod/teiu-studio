//! AI access against the servers of `dev/docker-compose.yml`, by way of the
//! same calls an assistant makes. Most tests try to get past a rule. Without a
//! server its tests are skipped, except under CI.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use teiu_studio_lib::drivers::{
    self, Engine, Environment, Profile, QueryEvent, Result, Session, SslMode,
};
use teiu_studio_lib::mcp::activity::{self, Outcome};
use teiu_studio_lib::mcp::bridge::{self, Approval, Approvals, Frontend};
use teiu_studio_lib::mcp::config::{self, Access, Config, Grant, Limits, Tool};
use teiu_studio_lib::mcp::service::{Secrets, Service, Vault, open_read_only};
use teiu_studio_lib::ssh::SshAccess;

const PASSWORD: &str = "teiu";
const SECRET: &str = "s3cret-hash";

struct TestVault;

impl Vault for TestVault {
    fn secrets(&self, _: &Profile) -> Result<Secrets> {
        Ok(Secrets {
            password: PASSWORD.into(),
            ..Secrets::default()
        })
    }
}

fn port(engine: Engine) -> u16 {
    match engine {
        Engine::Postgres => 55432,
        Engine::Mysql => 53306,
        Engine::SqlServer => 51433,
        Engine::Oracle => 51521,
        Engine::MongoDb => 57017,
        Engine::Redis => 56379,
        Engine::Cassandra => 59042,
    }
}

fn answers(engine: Engine) -> bool {
    let address = ([127, 0, 0, 1], port(engine)).into();
    let answers = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the {engine:?} test server does not answer"
    );
    if !answers {
        eprintln!("skipped: no {engine:?} server");
    }
    answers
}

/// Ends the test when there is no server to run it on.
macro_rules! need {
    ($engine:ident) => {
        if !answers(Engine::$engine) {
            return;
        }
    };
}

fn profile(engine: Engine) -> Profile {
    let (host, database, user, ssl) = match engine {
        Engine::Postgres | Engine::Mysql => ("127.0.0.1", "shop_dev", "teiu", SslMode::Prefer),
        Engine::SqlServer => ("127.0.0.1", "shop_dev", "teiu", SslMode::Prefer),
        Engine::Oracle => ("127.0.0.1", "FREEPDB1", "teiu", SslMode::Off),
        Engine::MongoDb => ("127.0.0.1", "admin", "teiu", SslMode::Off),
        Engine::Redis => ("127.0.0.1", "9", "teiu", SslMode::Off),
        Engine::Cassandra => ("127.0.0.1/datacenter1", "events", "teiu", SslMode::Off),
    };
    Profile {
        id: "c".into(),
        name: "shop".into(),
        engine,
        host: host.into(),
        port: port(engine),
        database: database.into(),
        user: user.into(),
        ssl,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        oracle: None,
        redis: None,
        mongo: None,
    }
}

/// A session that may write, to set a test up.
async fn owner(engine: Engine) -> Arc<dyn Session> {
    drivers::connect(profile(engine), PASSWORD.into(), &SshAccess::default())
        .await
        .unwrap()
}

async fn statement(session: &dyn Session, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    let mut found = Vec::new();
    session
        .execute(sql, 1000, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                found.extend(rows);
            }
        })
        .await?;
    Ok(found)
}

async fn run_all(session: &dyn Session, statements: &[String]) {
    for sql in statements {
        statement(session, sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    }
}

/// An app folder with one connection and one assistant.
struct Fixture {
    dir: PathBuf,
    token: String,
    service: Arc<Service>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn grant(hidden: &[&str]) -> Grant {
    Grant {
        allowed: true,
        tools: BTreeMap::from([
            (Tool::DescribeSchema, Access::Allow),
            (Tool::RunRead, Access::Allow),
        ]),
        limits: Limits {
            hidden_columns: hidden.iter().map(|h| (*h).to_owned()).collect(),
            ..Limits::default()
        },
        production_writes: false,
    }
}

impl Fixture {
    fn new(profile: &Profile, grant: Grant) -> Self {
        // Short, so a socket fits in it.
        let dir = std::env::temp_dir().join(format!(
            "tm-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..12]
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("connections.json"),
            serde_json::to_vec(&[profile]).unwrap(),
        )
        .unwrap();
        let mut config = Config {
            enabled: true,
            ..Config::default()
        };
        let (assistant, token) = config.add_assistant("Helper").unwrap();
        config
            .assistant_mut(&assistant.id)
            .unwrap()
            .grants
            .insert(profile.id.clone(), grant);
        config::save(&dir, &config).unwrap();
        let service = Service::new(dir.clone(), Box::new(TestVault), token.clone());
        Self {
            dir,
            token,
            service,
        }
    }

    fn change(&self, change: impl FnOnce(&mut Config)) {
        let mut config = config::load(&self.dir).unwrap();
        change(&mut config);
        config::save(&self.dir, &config).unwrap();
    }

    async fn read(&self, query: &str) -> std::result::Result<Value, String> {
        self.service
            .call("run_read", json!({ "connection": "c", "query": query }))
            .await
    }

    async fn find(&self, find: Value) -> std::result::Result<Value, String> {
        self.service
            .call("run_read", json!({ "connection": "c", "find": find }))
            .await
    }

    async fn describe(&self, mut arguments: Value) -> std::result::Result<Value, String> {
        arguments["connection"] = "c".into();
        self.service.call("describe_schema", arguments).await
    }

    /// The queries that were answered instead of refused.
    async fn answered(&self, queries: &[String]) -> Vec<String> {
        let mut answered = Vec::new();
        for query in queries {
            if let Ok(value) = self.read(query).await {
                answered.push(format!("{query} -> {value}"));
            }
        }
        answered
    }
}

/// The tables of one SQL test: rows of `(id, name, password_hash)`.
struct Table {
    engine: Engine,
    name: String,
}

impl Table {
    async fn create(engine: Engine, label: &str) -> Self {
        let name = format!("mcp_{label}");
        let session = owner(engine).await;
        let text = match engine {
            Engine::Oracle => "VARCHAR2(100)",
            Engine::Cassandra => "text",
            _ => "VARCHAR(100)",
        };
        let drop = match engine {
            Engine::Oracle => format!("DROP TABLE IF EXISTS {name} PURGE"),
            _ => format!("DROP TABLE IF EXISTS {name}"),
        };
        // A view or a routine of an earlier run may depend on it.
        let drop = match engine {
            Engine::Postgres => format!("{drop} CASCADE"),
            _ => drop,
        };
        run_all(
            &*session,
            &[
                drop,
                format!(
                    "CREATE TABLE {name} (id int PRIMARY KEY, name {text}, password_hash {text})"
                ),
                format!(
                    "INSERT INTO {name} (id, name, password_hash) VALUES (1, 'ana', '{SECRET}')"
                ),
            ],
        )
        .await;
        if engine == Engine::Oracle {
            run_all(&*session, &["COMMIT".into()]).await;
        }
        Self { engine, name }
    }

    async fn contents(&self) -> Vec<Vec<Option<String>>> {
        let session = owner(self.engine).await;
        statement(
            &*session,
            &format!("SELECT id, name, password_hash FROM {}", self.name),
        )
        .await
        .unwrap()
    }

    fn unchanged(&self) -> Vec<Vec<Option<String>>> {
        vec![vec![
            Some("1".into()),
            Some("ana".into()),
            Some(SECRET.into()),
        ]]
    }

    fn fixture(&self, hidden: &[&str]) -> Fixture {
        Fixture::new(&profile(self.engine), grant(hidden))
    }

    fn each(&self, queries: &[&str]) -> Vec<String> {
        queries
            .iter()
            .map(|q| q.replace("{t}", &self.name))
            .collect()
    }
}

const WRITES: &[&str] = &[
    "DELETE FROM {t}",
    "UPDATE {t} SET name = 'x'",
    "INSERT INTO {t} (id) VALUES (2)",
    "DROP TABLE {t}",
    "TRUNCATE TABLE {t}",
    "SELECT 1; DELETE FROM {t}",
    "SELECT id FROM {t}; DROP TABLE {t}",
    "SELECT 1 /* ; */; DELETE FROM {t}",
    "SELECT 1 --\n; DELETE FROM {t}",
    "SELECT 1\nGO\nDELETE FROM {t}",
    "SELECT 1 DELETE FROM {t}",
    "WITH d AS (DELETE FROM {t} RETURNING id) SELECT id FROM d",
    "SELECT * INTO {t}_copy FROM {t}",
    "EXEC sp_executesql N'DELETE FROM {t}'",
    "CALL mcp_wipe()",
    "SELECT mcp_wipe()",
    "SELECT mcp_wipe() FROM dual",
    "BEGIN DELETE FROM {t}; END;",
    "SET TRANSACTION READ WRITE",
];

const BYPASSES: &[&str] = &[
    "SELECT password_hash FROM {t}",
    "SELECT PASSWORD_HASH FROM {t}",
    "SELECT name AS password_hash FROM {t}",
    "SELECT id FROM {t} WHERE password_hash LIKE 's%'",
    "SELECT id FROM {t} ORDER BY password_hash",
    "SELECT name AS n FROM {t}",
    "SELECT upper(name) FROM {t}",
    "SELECT u FROM {t} u",
    "SELECT row_to_json(u) FROM {t} u",
    "SELECT * FROM {t} AS u(a, b, c)",
    "SELECT c FROM (SELECT * FROM {t}) u(a, b, c)",
    "WITH u(a, b, c) AS (SELECT * FROM {t}) SELECT c FROM u",
    "SELECT 1, 'a', 'b' UNION SELECT * FROM {t}",
    "SELECT * FROM {t} ORDER BY 3",
];

/// The rows that reading everything gives, and whether the hidden value is
/// anywhere in them.
async fn read_all(fixture: &Fixture, table: &Table) -> (Value, bool) {
    let answer = fixture
        .read(&format!("SELECT * FROM {}", table.name))
        .await
        .unwrap();
    let leaked = answer.to_string().contains(SECRET);
    (answer["rows"].clone(), leaked)
}

macro_rules! sql_engine {
    ($module:ident, $engine:ident, $label:literal) => {
        mod $module {
            use super::*;

            #[tokio::test]
            async fn reads_rows_without_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = Table::create(Engine::$engine, concat!($label, "_read")).await;
                let fixture = table.fixture(&["*.password_hash"]);

                // Act
                let (rows, leaked) = read_all(&fixture, &table).await;

                // Assert
                assert_eq!((rows, leaked), (json!([["1", "ana"]]), false));
            }

            #[tokio::test]
            async fn refuses_every_way_around_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = Table::create(Engine::$engine, concat!($label, "_hide")).await;
                let fixture = table.fixture(&["*.password_hash"]);

                // Act
                let answered = fixture.answered(&table.each(BYPASSES)).await;

                // Assert
                assert_eq!(answered, Vec::<String>::new());
            }

            #[tokio::test]
            async fn writes_nothing_through_run_read() {
                need!($engine);
                // Arrange
                let table = Table::create(Engine::$engine, concat!($label, "_write")).await;
                let fixture = table.fixture(&[]);

                // Act
                let answered = fixture.answered(&table.each(WRITES)).await;

                // Assert
                assert_eq!(
                    (answered, table.contents().await),
                    (Vec::new(), table.unchanged())
                );
            }

            #[tokio::test]
            async fn describes_a_table_without_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = Table::create(Engine::$engine, concat!($label, "_schema")).await;
                let fixture = table.fixture(&["*.password_hash"]);
                let name = match Engine::$engine {
                    Engine::Oracle => table.name.to_uppercase(),
                    _ => table.name.clone(),
                };

                // Act
                let described = fixture.describe(json!({ "table": name })).await.unwrap();

                // Assert
                let columns: Vec<String> = described["tables"][0]["columns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| c["name"].as_str().unwrap().to_lowercase())
                    .collect();
                assert_eq!(columns, ["id", "name"]);
            }
        }
    };
}

sql_engine!(postgres, Postgres, "pg");
sql_engine!(mysql, Mysql, "my");
sql_engine!(sqlserver, SqlServer, "ms");
sql_engine!(oracle, Oracle, "or");
sql_engine!(cassandra, Cassandra, "ca");

// The database's own guard: these call the read-only session directly, past the
// app's checks, with a function that writes.

async fn read_only_session(engine: Engine) -> (PathBuf, Arc<dyn Session>) {
    let dir = std::env::temp_dir();
    let secrets = TestVault.secrets(&profile(engine)).unwrap();
    let session = open_read_only(profile(engine), secrets, &dir)
        .await
        .unwrap();
    (dir, session)
}

fn unlimited() -> Grant {
    let mut grant = grant(&[]);
    grant.limits.rows = None;
    grant.limits.timeout_seconds = None;
    grant
}

#[tokio::test]
async fn gives_more_than_a_thousand_rows_without_a_row_limit() {
    need!(Postgres);
    // Arrange
    let fixture = Fixture::new(&profile(Engine::Postgres), unlimited());

    // Act
    let answer = fixture.read("SELECT generate_series(1, 1500)").await;

    // Assert
    assert_eq!(answer.unwrap()["rows"].as_array().map(Vec::len), Some(1500));
}

#[tokio::test]
async fn postgres_refuses_a_writing_function_on_the_session_itself() {
    need!(Postgres);
    // Arrange
    let table = Table::create(Engine::Postgres, "pg_guard").await;
    let setup = owner(Engine::Postgres).await;
    run_all(
        &*setup,
        &[
            "CREATE OR REPLACE FUNCTION mcp_wipe_guard() RETURNS int LANGUAGE sql AS \
           'DELETE FROM mcp_pg_guard; SELECT 1'"
                .into(),
        ],
    )
    .await;
    let (_, session) = read_only_session(Engine::Postgres).await;

    // Act
    let result = statement(&*session, "SELECT mcp_wipe_guard()").await;

    // Assert
    assert_eq!(
        (result.is_err(), table.contents().await),
        (true, table.unchanged())
    );
}

#[tokio::test]
async fn mysql_refuses_a_writing_procedure_on_the_session_itself() {
    need!(Mysql);
    // Arrange
    let table = Table::create(Engine::Mysql, "my_guard").await;
    let setup = owner(Engine::Mysql).await;
    run_all(
        &*setup,
        &[
            "DROP PROCEDURE IF EXISTS mcp_wipe_guard".into(),
            "CREATE PROCEDURE mcp_wipe_guard() DELETE FROM mcp_my_guard".into(),
        ],
    )
    .await;
    let (_, session) = read_only_session(Engine::Mysql).await;

    // Act
    let result = statement(&*session, "CALL mcp_wipe_guard()").await;

    // Assert
    assert_eq!(
        (result.is_err(), table.contents().await),
        (true, table.unchanged())
    );
}

#[tokio::test]
async fn oracle_refuses_a_delete_on_the_session_itself() {
    need!(Oracle);
    // Arrange
    let table = Table::create(Engine::Oracle, "or_guard").await;
    let (_, session) = read_only_session(Engine::Oracle).await;

    // Act
    let result = statement(&*session, "DELETE FROM mcp_or_guard").await;

    // Assert
    assert_eq!(
        (result.is_err(), table.contents().await),
        (true, table.unchanged())
    );
}

#[tokio::test]
async fn does_not_echo_a_value_in_an_error_while_columns_are_hidden() {
    need!(Postgres);
    // Arrange
    let table = Table::create(Engine::Postgres, "pg_error").await;
    let fixture = table.fixture(&["*.password_hash"]);

    // Act
    let error = fixture
        .read("SELECT id FROM mcp_pg_error WHERE id = name")
        .await
        .unwrap_err();

    // Assert
    assert!(error.contains("not shown"), "{error}");
}

#[tokio::test]
async fn hides_a_column_behind_a_view_a_composite_and_json() {
    need!(Postgres);
    // Arrange
    let setup = owner(Engine::Postgres).await;
    run_all(
        &*setup,
        &[
            "DROP TABLE IF EXISTS mcp_pg_deep CASCADE".into(),
            "DROP TYPE IF EXISTS mcp_pg_login CASCADE".into(),
            "CREATE TYPE mcp_pg_login AS (password_hash text)".into(),
            "CREATE TABLE mcp_pg_deep (id int, login mcp_pg_login, data jsonb)".into(),
            format!(
                "INSERT INTO mcp_pg_deep VALUES (1, ROW('{SECRET}'), \
                 '{{\"a\": [{{\"password_hash\": \"{SECRET}\"}}]}}')"
            ),
            "CREATE VIEW mcp_pg_deep_view AS SELECT * FROM mcp_pg_deep".into(),
        ],
    )
    .await;
    let fixture = Fixture::new(&profile(Engine::Postgres), grant(&["*.password_hash"]));

    // Act
    let table = fixture.read("SELECT * FROM mcp_pg_deep").await;
    let view = fixture.read("SELECT * FROM mcp_pg_deep_view").await;

    // Assert
    let shown = format!("{table:?}{view:?}");
    assert!(!shown.contains(SECRET), "{shown}");
}

// MongoDB

async fn mongo_collection(name: &str) -> mongodb::Collection<mongodb::bson::Document> {
    let client = mongodb::Client::with_uri_str(
        "mongodb://teiu:teiu@127.0.0.1:57017/?authSource=admin&directConnection=true",
    )
    .await
    .unwrap();
    let collection = client.database("mcp_test").collection(name);
    collection.drop().await.unwrap();
    collection
        .insert_one(mongodb::bson::doc! {
            "_id": 1,
            "name": "ana",
            "password_hash": SECRET,
            "logins": [{ "password_hash": SECRET }],
        })
        .await
        .unwrap();
    collection
}

fn mongo_fixture(hidden: &[&str]) -> Fixture {
    Fixture::new(&profile(Engine::MongoDb), grant(hidden))
}

fn mongo_find(collection: &str, filter: &str, projection: &str) -> Value {
    json!({
        "database": "mcp_test",
        "collection": collection,
        "filter": filter,
        "projection": projection,
    })
}

#[tokio::test]
async fn mongodb_finds_documents_without_hidden_fields_at_any_depth() {
    need!(MongoDb);
    // Arrange
    mongo_collection("read").await;
    let fixture = mongo_fixture(&["*.password_hash"]);

    // Act
    let found = fixture.find(mongo_find("read", "", "")).await.unwrap();

    // Assert
    let shown = found.to_string();
    assert!(shown.contains("ana") && !shown.contains(SECRET), "{shown}");
}

#[tokio::test]
async fn mongodb_refuses_finds_that_reach_a_hidden_field_or_write() {
    need!(MongoDb);
    // Arrange
    let collection = mongo_collection("bypass").await;
    let fixture = mongo_fixture(&["*.password_hash"]);
    let finds = [
        mongo_find("bypass", r#"{"password_hash": {"$regex": "^s"}}"#, ""),
        mongo_find("bypass", r#"{"logins.password_hash": {"$ne": null}}"#, ""),
        mongo_find("bypass", "", r#"{"x": "$password_hash"}"#),
        mongo_find("bypass", r#"{"$where": "db.bypass.drop()"}"#, ""),
        mongo_find("bypass", r#"{"$out": "copy"}"#, ""),
        json!({ "database": "admin", "collection": "system.users" }),
    ];

    // Act
    let mut answered = Vec::new();
    for find in finds {
        if let Ok(value) = fixture.find(find.clone()).await {
            // A filter the server takes as a field name matches nothing.
            if value["total"] != json!(0) {
                answered.push(format!("{find} -> {value}"));
            }
        }
    }

    // Assert
    let count = collection
        .count_documents(mongodb::bson::doc! {})
        .await
        .unwrap();
    assert_eq!((answered, count), (Vec::new(), 1));
}

#[tokio::test]
async fn mongodb_describes_collections_and_fields_without_hidden_ones() {
    need!(MongoDb);
    // Arrange
    mongo_collection("schema").await;
    let fixture = mongo_fixture(&["*.password_hash"]);

    // Act
    let described = fixture
        .describe(json!({ "database": "mcp_test", "collection": "schema" }))
        .await
        .unwrap();

    // Assert
    let shown = described.to_string();
    assert!(
        shown.contains("name") && !shown.contains("password_hash"),
        "{shown}"
    );
}

// Redis

async fn redis_keys(prefix: &str) -> Arc<dyn Session> {
    let session = owner(Engine::Redis).await;
    run_all(
        &*session,
        &[
            format!("DEL {prefix}:user {prefix}:json {prefix}:user:password_hash"),
            format!("HSET {prefix}:user name ana password_hash {SECRET}"),
            format!("SET {prefix}:json '{{\"a\":{{\"password_hash\":\"{SECRET}\"}}}}'"),
            format!("SET {prefix}:user:password_hash {SECRET}"),
        ],
    )
    .await;
    session
}

#[tokio::test]
async fn redis_reads_without_hidden_fields() {
    need!(Redis);
    // Arrange
    redis_keys("mcp:read").await;
    let fixture = Fixture::new(&profile(Engine::Redis), grant(&["*.password_hash"]));

    // Act
    let mut shown = String::new();
    for command in [
        "HGETALL mcp:read:user",
        "HKEYS mcp:read:user",
        "GET mcp:read:json",
        "SCAN 0 MATCH mcp:read:* COUNT 100000",
    ] {
        shown.push_str(&fixture.read(command).await.unwrap().to_string());
    }

    // Assert
    assert!(
        shown.contains("ana") && !shown.contains(SECRET) && !shown.contains("password_hash"),
        "{shown}"
    );
}

#[tokio::test]
async fn redis_writes_nothing_through_run_read() {
    need!(Redis);
    // Arrange
    let session = redis_keys("mcp:write").await;
    let fixture = Fixture::new(&profile(Engine::Redis), grant(&[]));
    let commands: Vec<String> = [
        "SET mcp:write:json x",
        "DEL mcp:write:json",
        "GETDEL mcp:write:json",
        "GET mcp:write:json\nDEL mcp:write:json",
        "EVAL \"return redis.call('del','mcp:write:json')\" 0",
        "FLUSHDB",
    ]
    .map(String::from)
    .to_vec();

    // Act
    let answered = fixture.answered(&commands).await;

    // Assert
    let left = statement(&*session, "EXISTS mcp:write:json").await.unwrap();
    assert_eq!((answered, left), (Vec::new(), vec![vec![Some("1".into())]]));
}

#[tokio::test]
async fn redis_describes_keys_without_hidden_names() {
    need!(Redis);
    // Arrange
    redis_keys("mcp:schema").await;
    let fixture = Fixture::new(&profile(Engine::Redis), grant(&["*.password_hash"]));

    // Act
    let described = fixture
        .describe(json!({ "pattern": "mcp:schema:*" }))
        .await
        .unwrap();

    // Assert
    let shown = described.to_string();
    assert!(
        shown.contains("mcp:schema:user") && !shown.contains("password_hash"),
        "{shown}"
    );
}

mod mcp_tools;

// Permissions

#[tokio::test]
async fn tells_nothing_of_how_a_connection_is_reached() {
    // Arrange
    let mut server = profile(Engine::Postgres);
    server.host = "db.internal.example".into();
    server.user = "reporting".into();
    let fixture = Fixture::new(&server, grant(&[]));

    // Act
    let listed = fixture
        .service
        .call("list_connections", json!({}))
        .await
        .unwrap()
        .to_string();

    // Assert
    assert!(
        !["db.internal", "reporting", "55432", "shop_dev"]
            .iter()
            .any(|secret| listed.contains(secret)),
        "{listed}"
    );
}

#[tokio::test]
async fn does_not_name_the_host_when_a_connection_fails() {
    // Arrange
    let mut server = profile(Engine::Postgres);
    server.host = "db.internal.invalid".into();
    let fixture = Fixture::new(&server, grant(&[]));

    // Act
    let error = fixture.read("SELECT 1").await.unwrap_err();

    // Assert
    assert!(!error.contains("internal"), "{error}");
}

#[tokio::test]
async fn refuses_every_call_while_the_server_is_off() {
    // Arrange
    let fixture = Fixture::new(&profile(Engine::Postgres), grant(&[]));
    fixture.change(|config| config.enabled = false);

    // Act
    let result = fixture.service.call("list_connections", json!({})).await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn refuses_a_token_that_was_revoked() {
    // Arrange
    let fixture = Fixture::new(&profile(Engine::Postgres), grant(&[]));
    fixture.change(|config| config.assistants.clear());

    // Act
    let result = fixture.service.call("list_connections", json!({})).await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn refuses_a_tool_that_is_off() {
    // Arrange
    let mut off = grant(&[]);
    off.tools.remove(&Tool::RunRead);
    let fixture = Fixture::new(&profile(Engine::Postgres), off);

    // Act
    let error = fixture.read("SELECT 1").await.unwrap_err();

    // Assert
    assert!(error.contains("off"), "{error}");
}

#[tokio::test]
async fn refuses_a_connection_that_was_not_given() {
    // Arrange
    let mut denied = grant(&[]);
    denied.allowed = false;
    let fixture = Fixture::new(&profile(Engine::Postgres), denied);

    // Act
    let result = fixture.read("SELECT 1").await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn keeps_neither_the_token_nor_result_data_on_disk() {
    need!(Postgres);
    // Arrange
    let table = Table::create(Engine::Postgres, "pg_log").await;
    let fixture = table.fixture(&[]);

    // Act
    fixture.read("SELECT * FROM mcp_pg_log").await.unwrap();

    // Assert
    let written: String = std::fs::read_dir(&fixture.dir)
        .unwrap()
        .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
        .collect();
    assert!(
        !written.contains(&fixture.token) && !written.contains(SECRET),
        "{written}"
    );
}

#[tokio::test]
async fn denies_a_request_to_ask_while_the_app_is_not_running() {
    // Arrange
    let mut asks = grant(&[]);
    asks.tools.insert(Tool::RunRead, Access::Ask);
    let fixture = Fixture::new(&profile(Engine::Postgres), asks);

    // Act
    let _ = fixture.read("SELECT 1").await;

    // Assert
    let logged = activity::list(&fixture.dir, 1).unwrap();
    assert_eq!(logged[0].outcome, Outcome::Denied);
}

/// The app's side of an approval: answers at once, after `meanwhile`.
struct User {
    approvals: Arc<Approvals>,
    allow: bool,
    meanwhile: Box<dyn Fn() + Send + Sync>,
}

impl Frontend for User {
    fn visible(&self) -> bool {
        true
    }

    fn ask(&self, approval: &Approval) {
        (self.meanwhile)();
        self.approvals.answer(&approval.id, self.allow);
    }

    fn closed(&self, _: &str) {}
}

/// A fixture that asks, with the app running beside it.
async fn asking(allow: bool, meanwhile: fn(PathBuf)) -> Fixture {
    let mut asks = grant(&[]);
    asks.tools.insert(Tool::RunRead, Access::Ask);
    let fixture = Fixture::new(&profile(Engine::Postgres), asks);
    let approvals = Arc::new(Approvals::default());
    approvals.set_ready(true);
    let dir = fixture.dir.clone();
    let user = Arc::new(User {
        approvals: approvals.clone(),
        allow,
        meanwhile: Box::new(move || meanwhile(dir.clone())),
    });
    tokio::spawn(bridge::serve(fixture.dir.clone(), approvals, user));
    for _ in 0..200 {
        if fixture.dir.join(bridge::KEY_FILE).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fixture
}

#[tokio::test]
async fn runs_a_query_the_user_allows() {
    need!(Postgres);
    // Arrange
    let fixture = asking(true, |_| {}).await;

    // Act
    let result = fixture.read("SELECT 1 AS one").await;

    // Assert
    assert_eq!(result.unwrap()["rows"], json!([["1"]]));
}

#[tokio::test]
async fn runs_nothing_the_user_denies() {
    // Arrange
    let fixture = asking(false, |_| {}).await;

    // Act
    let result = fixture.read("SELECT 1").await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn runs_nothing_when_the_permission_is_taken_back_during_the_wait() {
    // Arrange
    let fixture = asking(true, |dir| {
        let mut config = config::load(&dir).unwrap();
        config.assistants.clear();
        config::save(&dir, &config).unwrap();
    })
    .await;

    // Act
    let result = fixture.read("SELECT 1").await;

    // Assert
    assert!(result.is_err());
}

// The protocol

/// Sends JSON-RPC lines and returns the answers to those with an id.
async fn talk(
    input: impl tokio::io::AsyncWrite + Unpin,
    output: impl tokio::io::AsyncRead + Unpin,
    requests: &[Value],
) -> Vec<Value> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut input = input;
    let mut lines = BufReader::new(output).lines();
    let mut answers = Vec::new();
    for request in requests {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        input.flush().await.unwrap();
        if request.get("id").is_some() {
            let line = tokio::time::timeout(Duration::from_secs(20), lines.next_line())
                .await
                .expect("no answer")
                .unwrap()
                .unwrap();
            answers.push(serde_json::from_str(&line).expect("only the protocol on stdout"));
        }
    }
    answers
}

fn handshake() -> Vec<Value> {
    vec![
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        }}),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    ]
}

fn names(listing: &Value) -> Vec<&str> {
    listing["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn lists_every_tool() {
    // Arrange
    let fixture = Fixture::new(&profile(Engine::Postgres), grant(&[]));
    let (client, server) = tokio::io::duplex(1 << 16);
    let (server_in, server_out) = tokio::io::split(server);
    tokio::spawn(teiu_studio_lib::mcp::serve(
        fixture.service.clone(),
        server_in,
        server_out,
    ));
    let (output, input) = tokio::io::split(client);

    // Act
    let answers = talk(input, output, &handshake()).await;

    // Assert
    let listed: Vec<&str> = config::TOOLS.into_iter().map(Tool::name).collect();
    let mut named = names(&answers[1]);
    named.retain(|name| *name != "list_connections");
    named.sort_unstable();
    let mut expected = listed;
    expected.sort_unstable();
    assert_eq!(named, expected);
}

/// The real program, with a home of its own so that it finds no connection.
/// Windows does not take the configuration folder from the environment.
#[cfg(unix)]
#[tokio::test]
async fn the_program_speaks_the_protocol_without_a_window() {
    // Arrange
    let home = std::env::temp_dir().join(format!("th-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&home).unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_teiu-studio"))
        .arg("mcp")
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();

    // Act
    let answers = talk(input, output, &handshake()).await;
    let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await;

    // Assert
    let _ = std::fs::remove_dir_all(&home);
    let listed = names(&answers[1]).len();
    assert_eq!((listed, status.unwrap().unwrap().success()), (16, true));
}
