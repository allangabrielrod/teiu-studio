//! Cassandra against the server of `dev/docker-compose.yml`. Without one the tests
//! are skipped, except in CI (`CI=1`), where they fail.

use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use teiu_studio_lib::drivers::cassandra::CassandraSession;
use teiu_studio_lib::drivers::{
    ClusteringKey, DbError, Engine, Environment, ErrorKind, NodeRef, Profile, QueryEvent, ReadItem,
    Result, Session, SslMode, TableKeys,
};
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

#[tokio::test]
async fn stops_a_statement_at_the_query_timeout() {
    if !server() {
        return;
    }
    // Arrange
    let session = writable().await;
    session.set_query_timeout(Some(0)).await.unwrap();

    // Act
    let error = failure(&session, "SELECT * FROM page_views").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::Cancelled, "{}", error.message);
}
