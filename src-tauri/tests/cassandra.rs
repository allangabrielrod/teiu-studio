//! Cassandra against the server of `dev/docker-compose.yml`. Without one the tests
//! are skipped, except in CI (`CI=1`), where they fail.

use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use teiu_studio_lib::drivers::cassandra::{self, CassandraSession};
use teiu_studio_lib::drivers::{
    ALL_ROWS, Change, ClusteringKey, ColumnDefinition, ColumnValue, DbError, Engine, Environment,
    ErrorKind, NodeRef, Profile, QueryEvent, ReadItem, Result, Session, SslMode, TableKeys,
    TableRef,
};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Format, export};
use teiu_studio_lib::import::{ImportData, Rows, parse_csv};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;

/// Whether to run: the server answers, or it must.
fn server() -> bool {
    let address = SocketAddr::from(([127, 0, 0, 1], 59042));
    let answers = TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok();
    let required = std::env::var_os("CI").is_some_and(|v| !v.is_empty());
    if !answers && !required {
        eprintln!("skipped: no Cassandra on {address}");
    }
    answers || required
}

fn profile() -> Profile {
    Profile {
        id: "c".into(),
        name: "events".into(),
        engine: Engine::Cassandra,
        host: "127.0.0.1/datacenter1".into(),
        port: 59042,
        database: "events".into(),
        user: "teiu".into(),
        ssl: SslMode::Off,
        oracle: None,
        redis: None,
        mongo: None,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
    }
}

async fn open(profile: Profile) -> CassandraSession {
    CassandraSession::connect(profile, "teiu".into())
        .await
        .unwrap()
}

async fn writable() -> CassandraSession {
    open(profile()).await
}

async fn read_only() -> CassandraSession {
    open(Profile {
        read_only: true,
        ..profile()
    })
    .await
}

async fn refusal(profile: Profile, password: &str) -> DbError {
    CassandraSession::connect(profile, password.into())
        .await
        .err()
        .expect("it must not connect")
}

async fn events(session: &CassandraSession, sql: &str, limit: usize) -> Result<Vec<QueryEvent>> {
    let mut events = Vec::new();
    session
        .execute(sql, limit, &mut |event| events.push(event))
        .await?;
    Ok(events)
}

async fn rows(session: &CassandraSession, sql: &str) -> Vec<Vec<Option<String>>> {
    events(session, sql, 1000)
        .await
        .unwrap()
        .into_iter()
        .flat_map(|event| match event {
            QueryEvent::Rows { rows } => rows,
            _ => Vec::new(),
        })
        .collect()
}

async fn failure(session: &CassandraSession, sql: &str) -> DbError {
    events(session, sql, 1000).await.expect_err("it must fail")
}

async fn labels(session: &CassandraSession, kind: &str, name: Option<&str>) -> Vec<String> {
    let node = NodeRef {
        kind: kind.into(),
        database: Some("events".into()),
        schema: None,
        name: name.map(str::to_owned),
    };
    session
        .children(&node)
        .await
        .unwrap()
        .into_iter()
        .map(|n| n.label)
        .collect()
}

/// A table of its own for one test, holding one row.
struct Scratch {
    owner: CassandraSession,
    name: String,
}

impl Scratch {
    async fn new() -> Self {
        let owner = writable().await;
        let name = format!("events.scratch_{}", uuid::Uuid::new_v4().simple());
        let sql = format!(
            "CREATE TABLE {name} (k int, n int, PRIMARY KEY (k, n)); \
             INSERT INTO {name} (k, n) VALUES (1, 1)"
        );
        events(&owner, &sql, 10).await.unwrap();
        Self { owner, name }
    }

    async fn count(&self) -> String {
        rows(&self.owner, &format!("SELECT count(*) FROM {}", self.name)).await[0][0]
            .clone()
            .unwrap()
    }

    async fn drop_table(self) {
        let sql = format!("DROP TABLE IF EXISTS {}", self.name);
        events(&self.owner, &sql, 10).await.unwrap();
    }
}

#[tokio::test]
async fn reads_rows_as_text() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(
        &session,
        "SELECT * FROM page_views WHERE day = '2026-12-22' LIMIT 1",
    )
    .await;

    // Assert
    let row = [
        "2026-12-22",
        "2026-12-22 14:02:11.000+0000",
        "/products/12",
        "1001",
    ];
    assert_eq!(found, [row.map(|v| Some(v.to_owned()))]);
}

#[tokio::test]
async fn cuts_a_result_at_the_row_limit() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = events(&session, "SELECT * FROM page_views", 2)
        .await
        .unwrap();

    // Assert
    let end = QueryEvent::StatementEnd {
        affected: 2,
        truncated: true,
        clipped: false,
    };
    assert_eq!(format!("{:?}", found.last().unwrap()), format!("{end:?}"));
}

#[tokio::test]
async fn refuses_a_wrong_password_with_a_hint() {
    if !server() {
        return;
    }
    // Act
    let error = refusal(profile(), "not-the-password").await;

    // Assert
    assert_eq!(
        error.hint.as_deref(),
        Some("Check the user and the password."),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn keeps_the_password_out_of_a_connection_error() {
    if !server() {
        return;
    }
    // Act
    let error = refusal(profile(), "s3cret-never-shown").await;

    // Assert
    assert!(!format!("{error:?}").contains("s3cret-never-shown"));
}

#[tokio::test]
async fn refuses_a_datacenter_the_cluster_does_not_have() {
    if !server() {
        return;
    }
    // Arrange
    let elsewhere = Profile {
        host: "127.0.0.1/mars".into(),
        ..profile()
    };

    // Act
    let error = refusal(elsewhere, "teiu").await;

    // Assert
    assert_eq!(
        error.message, "No node of the cluster is in the datacenter {0}",
        "{:?}",
        error.hint
    );
}

#[tokio::test]
async fn lists_keyspaces_without_those_of_the_server() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "databases", None).await;

    // Assert
    assert!(found.contains(&"events".to_owned()), "{found:?}");
    assert!(!found.contains(&"system".to_owned()), "{found:?}");
}

#[tokio::test]
async fn lists_materialized_views() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "matviews", None).await;

    // Assert
    assert_eq!(found, ["views_by_user"]);
}

#[tokio::test]
async fn lists_user_types() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "types", None).await;

    // Assert
    assert_eq!(found, ["device"]);
}

#[tokio::test]
async fn lists_functions_with_their_argument_types() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "functions", None).await;

    // Assert
    assert_eq!(found, ["twice(int)"]);
}

#[tokio::test]
async fn lists_roles() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "roles", None).await;

    // Assert
    assert!(found.contains(&"teiu".to_owned()), "{found:?}");
}

#[tokio::test]
async fn lists_key_columns_first() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "columns", Some("page_views")).await;

    // Assert
    assert_eq!(
        found,
        [
            "day : date",
            "viewed_at : timestamp",
            "path : text",
            "user_id : int"
        ]
    );
}

#[tokio::test]
async fn tells_the_keys_of_the_table_a_query_reads() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let keys = session
        .table_keys("SELECT * FROM page_views WHERE day = '2026-12-22'")
        .await
        .unwrap();

    // Assert
    let expected = TableKeys {
        partition: vec!["day".into()],
        clustering: vec![ClusteringKey {
            name: "viewed_at".into(),
            descending: true,
        }],
    };
    assert_eq!(keys, Some(expected));
}

#[tokio::test]
async fn resolves_names_in_the_keyspace_of_a_use_statement() {
    if !server() {
        return;
    }
    // Arrange
    let session = open(Profile {
        database: String::new(),
        ..profile()
    })
    .await;

    // Act
    let found = rows(&session, "USE events; SELECT done FROM seeded").await;

    // Assert
    assert_eq!(found, [[Some("1".to_owned())]]);
}

#[tokio::test]
async fn offers_the_columns_of_the_keyspace_for_completion() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = session.completion().await.unwrap();

    // Assert
    assert!(
        found
            .iter()
            .any(|t| t.table == "page_views" && t.columns.iter().any(|c| c.name == "viewed_at"))
    );
}

#[tokio::test]
async fn reads_a_whole_table_for_an_export() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;
    let (_cancel, cancelled) = watch::channel(false);
    let mut count = 0;

    // Act
    session
        .read_table(
            "events",
            "page_views",
            &mut |item| {
                count += usize::from(matches!(item, ReadItem::Row(_)));
                Ok(())
            },
            cancelled,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(count, 3);
}

#[tokio::test]
async fn reports_the_line_of_a_syntax_error_in_a_script() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let error = failure(&session, "SELECT done FROM seeded;\nSELECT done FRM seeded").await;

    // Assert
    assert_eq!(error.line, Some(2), "{}", error.message);
}

#[tokio::test]
async fn opens_production_read_only() {
    if !server() {
        return;
    }
    // Act
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;

    // Assert
    assert!(!session.writable());
}

#[tokio::test]
async fn does_not_write_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;

    // Act
    let error = failure(
        &session,
        &format!("INSERT INTO {} (k, n) VALUES (2, 2)", scratch.name),
    )
    .await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    assert_eq!(scratch.count().await, "1");
    scratch.drop_table().await;
}

#[tokio::test]
async fn does_not_run_a_batch_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;
    let batch = format!(
        "BEGIN BATCH INSERT INTO {} (k, n) VALUES (2, 2); APPLY BATCH",
        scratch.name
    );

    // Act
    let error = failure(&session, &batch).await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    assert_eq!(scratch.count().await, "1");
    scratch.drop_table().await;
}

#[tokio::test]
async fn runs_nothing_of_a_script_that_writes_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let session = read_only().await;
    let mut seen = 0;

    // Act
    let result = session
        .execute("SELECT done FROM seeded; TRUNCATE seeded", 10, &mut |_| {
            seen += 1
        })
        .await;

    // Assert
    assert_eq!(result.err().map(|e| e.kind), Some(ErrorKind::ReadOnly));
    assert_eq!(seen, 0);
}

#[tokio::test]
async fn never_enables_writing_on_a_read_only_connection() {
    if !server() {
        return;
    }
    // Arrange
    let session = read_only().await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert_eq!(result.err().map(|e| e.kind), Some(ErrorKind::ReadOnly));
}

#[tokio::test]
async fn writes_a_batch_once_writing_is_enabled() {
    if !server() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    session.set_writable(true).await.unwrap();
    let batch = format!(
        "BEGIN BATCH INSERT INTO {0} (k, n) VALUES (1, 2); \
         INSERT INTO {0} (k, n) VALUES (1, 3); APPLY BATCH",
        scratch.name
    );

    // Act
    events(&session, &batch, 10).await.unwrap();

    // Assert
    assert_eq!(scratch.count().await, "3");
    scratch.drop_table().await;
}

/// A way to the server that stops passing its answers on while `held`, so that
/// a statement sent then cannot finish, however fast the server is. Returns its
/// port.
async fn relay(held: watch::Receiver<bool>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let mut held = held.clone();
            tokio::spawn(async move {
                let server = tokio::net::TcpStream::connect("127.0.0.1:59042")
                    .await
                    .unwrap();
                let (mut requests, mut to_client) = client.into_split();
                let (mut answers, mut to_server) = server.into_split();
                tokio::spawn(async move { tokio::io::copy(&mut requests, &mut to_server).await });
                let mut buffer = [0; 8192];
                while let Ok(read @ 1..) = answers.read(&mut buffer).await {
                    if held.wait_for(|held| !held).await.is_err()
                        || to_client.write_all(&buffer[..read]).await.is_err()
                    {
                        break;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
async fn stops_a_statement_at_the_query_timeout() {
    if !server() {
        return;
    }
    // Arrange
    let (hold, held) = watch::channel(false);
    let session = open(Profile {
        port: relay(held).await,
        ..profile()
    })
    .await;
    session.set_query_timeout(Some(1)).await.unwrap();
    hold.send_replace(true);

    // Act
    let error = failure(&session, "SELECT * FROM page_views").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::Cancelled, "{}", error.message);
}

/// A keyspace of its own for one test, dropped with everything in it.
struct Keyspace {
    session: CassandraSession,
    name: String,
}

impl Keyspace {
    async fn new(script: &str) -> Self {
        let session = writable().await;
        let name = format!("parity_{}", uuid::Uuid::new_v4().simple());
        let create = format!(
            "CREATE KEYSPACE {name} WITH replication = \
             {{'class': 'SimpleStrategy', 'replication_factor': 1}}"
        );
        events(&session, &create, 10).await.unwrap();
        if !script.is_empty() {
            events(&session, &script.replace("ks.", &format!("{name}.")), 10)
                .await
                .unwrap();
        }
        Self { session, name }
    }

    fn table(&self, name: &str) -> TableRef {
        TableRef {
            database: self.name.clone(),
            schema: self.name.clone(),
            name: name.into(),
        }
    }

    fn sql(&self, text: &str) -> String {
        text.replace("ks.", &format!("{}.", self.name))
    }

    async fn run(&self, text: &str) {
        events(&self.session, &self.sql(text), 10).await.unwrap();
    }

    async fn query(&self, text: &str) -> Vec<Vec<Option<String>>> {
        rows(&self.session, &self.sql(text)).await
    }

    async fn drop_keyspace(self) {
        self.run(&format!("DROP KEYSPACE {}", self.name)).await;
    }
}

const PEOPLE: &str = "CREATE TABLE ks.people (team int, id int, name text, tags set<text>, \
     PRIMARY KEY (team, id)); \
     INSERT INTO ks.people (team, id, name) VALUES (1, 1, 'Ana')";

fn value(column: &str, text: Option<&str>) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        value: text.map(str::to_owned),
    }
}

fn key(id: &str) -> Vec<ColumnValue> {
    vec![value("team", Some("1")), value("id", Some(id))]
}

/// Renames the row `id`, expecting it to hold `old`.
fn rename(id: &str, old: Option<&str>, new: &str) -> Change {
    Change::Update {
        key: key(id),
        values: vec![value("name", Some(new))],
        old: vec![value("name", old)],
    }
}

fn add(id: &str, name: &str) -> Change {
    let mut values = key(id);
    values.push(value("name", Some(name)));
    Change::Insert { values }
}

/// A keyspace with the table of people, loaded as the editor loads it.
async fn people() -> Keyspace {
    let keyspace = Keyspace::new(PEOPLE).await;
    let table = keyspace.table("people");
    keyspace.session.table_rows(&table, "", 10).await.unwrap();
    keyspace
}

async fn apply(keyspace: &Keyspace, changes: &[Change]) -> Result<()> {
    keyspace
        .session
        .apply_changes(&keyspace.table("people"), changes, &mut |_| {})
        .await
}

async fn names(keyspace: &Keyspace) -> Vec<String> {
    keyspace
        .query("SELECT name FROM ks.people WHERE team = 1")
        .await
        .into_iter()
        .map(|mut row| row.remove(0).unwrap_or_default())
        .collect()
}

#[tokio::test]
async fn loads_the_rows_of_a_table_with_its_primary_key() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;

    // Act
    let data = keyspace
        .session
        .table_rows(&keyspace.table("people"), "team = 1", 10)
        .await
        .unwrap();

    // Assert
    assert_eq!(data.primary_key, ["team", "id"]);
    assert_eq!(data.rows.len(), 1);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_add_allow_filtering_on_its_own() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;

    // Act
    let result = keyspace
        .session
        .table_rows(&keyspace.table("people"), "name = 'Ana'", 10)
        .await;

    // Assert
    assert!(result.unwrap_err().message.contains("ALLOW FILTERING"));
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn filters_with_the_allow_filtering_that_was_typed() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;

    // Act
    let data = keyspace
        .session
        .table_rows(
            &keyspace.table("people"),
            "name = 'Ana' ALLOW FILTERING",
            10,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(data.rows.len(), 1);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn updates_a_row_that_holds_what_was_loaded() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;

    // Act
    apply(&keyspace, &[rename("1", Some("Ana"), "Bia")])
        .await
        .unwrap();

    // Assert
    assert_eq!(names(&keyspace).await, ["Bia"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_overwrite_a_change_made_since_the_load() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;

    // Act
    let result = apply(&keyspace, &[rename("1", Some("stale"), "Bia")]).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_create_a_deleted_row_by_setting_a_value_that_was_null() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;

    // Act
    let result = apply(&keyspace, &[rename("2", None, "Bia")]).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_replace_the_row_that_has_the_key_of_a_new_one() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;

    // Act
    let result = apply(&keyspace, &[add("1", "Bia")]).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn says_how_many_changes_stay_when_one_fails() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;

    // Act
    let error = apply(&keyspace, &[add("2", "Bia"), add("1", "Caio")])
        .await
        .unwrap_err();

    // Assert
    assert!(error.values.partial);
    assert_eq!(error.values.detail_args, ["1", "2"]);
    assert_eq!(names(&keyspace).await, ["Ana", "Bia"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn deletes_a_row_compared_on_a_set() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;
    keyspace
        .run("UPDATE ks.people SET tags = {'a', 'b'} WHERE team = 1 AND id = 1")
        .await;
    let delete = Change::Delete {
        key: key("1"),
        old: vec![
            value("name", Some("Ana")),
            value("tags", Some("{'a', 'b'}")),
        ],
    };

    // Act
    apply(&keyspace, &[delete]).await.unwrap();

    // Assert
    assert_eq!(names(&keyspace).await, Vec::<String>::new());
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_apply_changes_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = people().await;
    let session = read_only().await;
    let table = keyspace.table("people");
    session.table_rows(&table, "", 10).await.unwrap();

    // Act
    let result = session
        .apply_changes(&table, &[add("2", "Bia")], &mut |_| {})
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn refuses_to_edit_a_counter_table() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new("CREATE TABLE ks.hits (k int PRIMARY KEY, n counter)").await;
    let table = keyspace.table("hits");
    keyspace.session.table_rows(&table, "", 10).await.unwrap();

    // Act
    let result = keyspace.session.change_statements(&table, &[]);

    // Assert
    assert!(result.is_err());
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn shows_the_structure_with_its_keys_and_indexes() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    keyspace
        .run("CREATE INDEX people_name ON ks.people (name)")
        .await;

    // Act
    let structure = keyspace
        .session
        .table_structure(&keyspace.table("people"))
        .await
        .unwrap();

    // Assert
    let keys: Vec<_> = structure
        .columns
        .iter()
        .filter(|c| c.primary)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(keys, ["team", "id"]);
    assert_eq!(structure.indexes[0].columns, ["name"]);
    keyspace.drop_keyspace().await;
}

fn column(data_type: &str) -> ColumnDefinition {
    ColumnDefinition {
        name: "Notes".into(),
        data_type: data_type.into(),
        nullable: true,
        default: None,
    }
}

#[tokio::test]
async fn adds_a_column() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    let table = keyspace.table("people");

    // Act
    keyspace
        .session
        .add_column(&table, &column("list<frozen<list<int>>>"), &mut |_| {})
        .await
        .unwrap();

    // Assert
    let structure = keyspace.session.table_structure(&table).await.unwrap();
    assert!(structure.columns.iter().any(|c| c.name == "Notes"));
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_add_a_column_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let session = read_only().await;
    let table = TableRef {
        database: "events".into(),
        schema: "events".into(),
        name: "seeded".into(),
    };

    // Act
    let result = session
        .add_column(&table, &column("text"), &mut |_| {})
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn draws_the_tables_of_a_keyspace_without_lines() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let diagram = session.schema_diagram("events", "events").await.unwrap();

    // Assert
    let tables: Vec<_> = diagram.tables.iter().map(|t| t.name.as_str()).collect();
    assert!(tables.contains(&"page_views") && !tables.contains(&"views_by_user"));
    assert!(diagram.relations.is_empty());
}

#[tokio::test]
async fn traces_a_select() {
    if !server() {
        return;
    }
    // Arrange
    let session = read_only().await;

    // Act
    let plan = session
        .explain("SELECT * FROM events.page_views", &mut |_| {})
        .await
        .unwrap();

    // Assert
    let events = plan["cassandraTrace"]["events"].as_array().unwrap();
    assert!(!events.is_empty(), "{plan}");
}

#[tokio::test]
async fn does_not_trace_a_write() {
    if !server() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let mut sent = 0;
    let insert = format!("INSERT INTO {} (k, n) VALUES (2, 2)", scratch.name);

    // Act
    let result = scratch.owner.explain(&insert, &mut |_| sent += 1).await;

    // Assert
    assert!(result.is_err());
    assert_eq!((sent, scratch.count().await.as_str()), (0, "1"));
    scratch.drop_table().await;
}

fn csv(text: &str, keyspace: &Keyspace) -> ImportData {
    let rows: Rows = parse_csv(text).unwrap();
    ImportData::Rows {
        schema: keyspace.name.clone(),
        table: "people".into(),
        rows,
    }
}

#[tokio::test]
async fn imports_rows_of_a_csv_file() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    let data = csv("team,id,name,tags\n1,2,O'Hara,\"{'x', 'y'}\"\n", &keyspace);
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    keyspace.session.import(&data, cancelled).await.unwrap();

    // Assert
    let found = keyspace
        .query("SELECT name, tags FROM ks.people WHERE team = 1 AND id = 2")
        .await;
    assert_eq!(
        found,
        [[Some("O'Hara".to_owned()), Some("{'x', 'y'}".to_owned())]]
    );
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn stops_an_import_at_a_row_that_exists_and_says_what_stayed() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    let data = csv("team,id,name\n1,2,Bia\n1,1,Caio\n", &keyspace);
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    let error = keyspace.session.import(&data, cancelled).await.unwrap_err();

    // Assert
    assert!(error.values.partial);
    assert_eq!(names(&keyspace).await, ["Ana", "Bia"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn checks_every_value_before_the_first_row_is_written() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    let data = csv("team,id,name\n1,2,Bia\n1,3 IF EXISTS,Caio\n", &keyspace);
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    let result = keyspace.session.import(&data, cancelled).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_import_while_read_only() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;
    let session = read_only().await;
    let data = csv("team,id,name\n1,2,Bia\n", &keyspace);
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    let result = session.import(&data, cancelled).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(names(&keyspace).await, ["Ana"]);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn asks_to_confirm_each_statement_of_a_script_that_writes() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;
    let script = cassandra::import::statements("SELECT 1; INSERT INTO t (k) VALUES (1)").unwrap();

    // Act
    let irreversible = session.irreversible(&script).await.unwrap();

    // Assert
    assert_eq!(irreversible, [1]);
}

#[test]
fn refuses_use_in_an_imported_script() {
    // Act
    let result = cassandra::import::statements("USE other; TRUNCATE t");

    // Assert
    assert!(result.is_err());
}

/// Every type a column can have, with the values hardest to write back.
const EVERY_TYPE: &str = r#"
CREATE TYPE ks.inner_t ("Weird Name" text, n int);
CREATE TYPE ks.outer_t (i frozen<inner_t>, when_ timestamp, b blob);
CREATE TABLE ks.every (
    k int, c timeuuid, s text static,
    a ascii, t text, big bigint, small smallint, tiny tinyint, vi varint, de decimal,
    f float, d double, bo boolean, bl blob, u uuid, ts timestamp, da date, ti time,
    du duration, ip inet, l list<text>, se set<int>, m map<text, timestamp>,
    fl frozen<list<frozen<map<int, text>>>>, tu tuple<int, text, date>,
    ud outer_t, ve vector<float, 3>, dl list<double>, dul list<duration>,
    PRIMARY KEY (k, c)
);
INSERT INTO ks.every (k, c, s, a, t, big, small, tiny, vi, de, f, d, bo, bl, u, ts, da, ti,
    du, ip, l, se, m, fl, tu, ud, ve, dl, dul) VALUES (1, 50554d6e-29bb-11e5-b345-feff819cdc9f,
    'sta;tic -- not a comment', 'abc', 'it''s "quoted"; \ /* x */
second line', -9223372036854775808, -32768, -128, -123456789012345678901234567890,
    -0.000000000000000001234, 1.4E-45, 1.7976931348623157E308, false, 0x00ff10,
    550e8400-e29b-41d4-a716-446655440000, '1969-12-31T23:59:59.999+0000', '1582-10-04',
    '23:59:59.999999999', -1y2mo3d4h5m6s7ms8us9ns, '2001:db8::1', ['a''b', ''], {-1, 0, 1},
    {'k''1': '2026-01-02T03:04:05.006+0000'}, [{1: 'x'}, {}], (1, null, '2026-12-22'),
    {i: {"Weird Name": 'w''n', n: null}, when_: 0, b: 0x}, [1.5, -0.0, 3.0E-7],
    [NaN, Infinity, -Infinity], [1mo, -5ns]);
INSERT INTO ks.every (k, c, t, f, d, de, ts) VALUES (2, 50554d6e-29bb-11e5-b345-feff819cdc9f,
    '', NaN, -Infinity, 12E+5, 400000000000000);
INSERT INTO ks.every (k, c, da, ts) VALUES (4, 50554d6e-29bb-11e5-b345-feff819cdc9f, 100, -100000000000000);
INSERT INTO ks.every (k, s) VALUES (3, 'only static')
"#;

fn inserts() -> ExportOptions {
    ExportOptions {
        format: Format::Sql,
        column_names: false,
        guard_formulas: true,
        engine: Engine::Cassandra,
    }
}

/// The rows as the server itself writes them, so no conversion of the app's
/// hides a difference.
async fn as_json(keyspace: &Keyspace) -> Vec<String> {
    let mut found: Vec<String> = keyspace
        .query("SELECT JSON * FROM ks.every")
        .await
        .into_iter()
        .map(|mut row| row.remove(0).unwrap())
        .collect();
    found.sort();
    found
}

async fn exported(keyspace: &Keyspace, table: &str) -> String {
    let path = std::env::temp_dir().join(format!("teiu-{}.cql", uuid::Uuid::new_v4()));
    let (_cancel, cancelled) = watch::channel(false);
    let source = ExportSource::Table {
        schema: keyspace.name.clone(),
        table: table.into(),
    };
    let session = std::sync::Arc::new(writable().await);
    export(&path, source, inserts(), Some(session), cancelled)
        .await
        .unwrap();
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    script
}

#[tokio::test]
async fn replays_every_type_of_an_insert_export_as_it_was() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(EVERY_TYPE).await;
    let before = as_json(&keyspace).await;
    let script = exported(&keyspace, "every").await;
    keyspace.run("TRUNCATE ks.every").await;
    let data = ImportData::Script(cassandra::import::statements(&script).unwrap());
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    keyspace.session.import(&data, cancelled).await.unwrap();

    // Assert
    assert_eq!(before.len(), 4);
    assert_eq!(as_json(&keyspace).await, before);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn leaves_null_columns_out_of_an_insert() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new(PEOPLE).await;

    // Act
    let script = exported(&keyspace, "people").await;

    // Assert
    let expected = format!(
        "INSERT INTO \"{}\".\"people\" (\"team\", \"id\", \"name\") VALUES (1, 1, 'Ana');\n",
        keyspace.name
    );
    assert_eq!(script, expected);
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn does_not_export_counters_as_inserts() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace = Keyspace::new("CREATE TABLE ks.hits (k int PRIMARY KEY, n counter)").await;
    let (_cancel, cancelled) = watch::channel(false);

    // Act
    let result = keyspace
        .session
        .read_table_for_inserts(&keyspace.name, "hits", &mut |_| Ok(()), cancelled)
        .await;

    // Assert
    assert!(result.is_err());
    keyspace.drop_keyspace().await;
}

#[tokio::test]
async fn names_the_keyspace_of_a_table_of_the_tree() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;
    let tables = NodeRef {
        kind: "tables".into(),
        database: Some("events".into()),
        schema: None,
        name: None,
    };

    // Act
    let found = session.children(&tables).await.unwrap();

    // Assert
    assert!(
        found
            .iter()
            .all(|n| n.node.schema.as_deref() == Some("events"))
    );
}

#[tokio::test]
async fn reads_every_row_with_the_largest_limit() {
    if !server() {
        return;
    }
    // Arrange
    let keyspace =
        Keyspace::new("CREATE TABLE ks.many (part int, id int, PRIMARY KEY (part, id))").await;
    // More than the 1,000 rows of one page.
    for id in 0..1100 {
        keyspace
            .run(&format!("INSERT INTO ks.many (part, id) VALUES (1, {id})"))
            .await;
    }

    // Act
    let data = keyspace
        .session
        .table_rows(&keyspace.table("many"), "", ALL_ROWS)
        .await;
    keyspace.drop_keyspace().await;

    // Assert
    assert_eq!(data.unwrap().rows.len(), 1100);
}
