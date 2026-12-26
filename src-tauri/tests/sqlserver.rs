//! SQL Server against the server of `dev/docker-compose.yml`.

use std::sync::Arc;
use std::time::Duration;

use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, NodeRef, Profile, QueryEvent, ReadItem, Result,
    Session, SslMode,
};
use tokio::sync::watch;

mod sqlserver_server;

fn profile() -> Profile {
    Profile {
        id: "s".into(),
        name: "shop".into(),
        engine: Engine::SqlServer,
        host: "127.0.0.1".into(),
        port: 51433,
        database: "shop_dev".into(),
        user: "teiu".into(),
        // The test server's certificate is one it made itself.
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

async fn open(profile: Profile) -> Result<SqlServerSession> {
    SqlServerSession::connect(profile, "teiu".into()).await
}

async fn writable() -> SqlServerSession {
    open(profile()).await.unwrap()
}

async fn read_only() -> SqlServerSession {
    open(Profile {
        read_only: true,
        ..profile()
    })
    .await
    .unwrap()
}

async fn events(session: &SqlServerSession, sql: &str, limit: usize) -> Result<Vec<QueryEvent>> {
    let mut events = Vec::new();
    session
        .execute(sql, limit, &mut |event| events.push(event))
        .await?;
    Ok(events)
}

/// The rows of every result set of a script.
async fn rows(session: &SqlServerSession, sql: &str) -> Vec<Vec<Option<String>>> {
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

async fn value(session: &SqlServerSession, sql: &str) -> String {
    rows(session, sql).await[0][0].clone().unwrap_or_default()
}

async fn failure(session: &SqlServerSession, sql: &str) -> DbError {
    events(session, sql, 1000).await.expect_err("it must fail")
}

/// A table of its own for one test, dropped when the test asks.
struct Scratch {
    owner: SqlServerSession,
    name: String,
}

impl Scratch {
    async fn new() -> Self {
        let owner = writable().await;
        let name = format!("dbo.scratch_{}", uuid::Uuid::new_v4().simple());
        let sql = format!("CREATE TABLE {name} (n INT)\nINSERT INTO {name} VALUES (1)");
        events(&owner, &sql, 10).await.unwrap();
        Self { owner, name }
    }

    async fn count(&self) -> String {
        value(&self.owner, &format!("SELECT COUNT(*) FROM {}", self.name)).await
    }

    async fn drop_table(self) {
        let sql = format!("DROP TABLE IF EXISTS {}", self.name);
        events(&self.owner, &sql, 10).await.unwrap();
    }
}

#[tokio::test]
async fn connects_and_reads_rows() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(
        &session,
        "SELECT id, name FROM dbo.customers WHERE id < 3 ORDER BY id",
    )
    .await;

    // Assert
    assert_eq!(
        found,
        [
            [Some("1".into()), Some("Ana".into())],
            [Some("2".into()), Some("Bruno".into())]
        ]
    );
}

#[tokio::test]
async fn refuses_a_wrong_password_with_a_hint() {
    if !sqlserver_server::available() {
        return;
    }
    // Act
    let result = SqlServerSession::connect(profile(), "wrong".into()).await;

    // Assert
    let error = result.err().unwrap();
    assert_eq!(
        error.hint.as_deref(),
        Some("Check the user and the password."),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn refuses_a_certificate_it_cannot_check() {
    if !sqlserver_server::available() {
        return;
    }
    // Act
    let result = open(Profile {
        ssl: SslMode::Require,
        ..profile()
    })
    .await;

    // Assert
    assert_eq!(result.err().unwrap().kind, ErrorKind::Connection);
}

#[tokio::test]
async fn connects_with_optional_encryption() {
    if !sqlserver_server::available() {
        return;
    }
    // Act
    let result = open(Profile {
        ssl: SslMode::Off,
        ..profile()
    })
    .await;

    // Assert
    assert!(result.is_ok(), "{:?}", result.err());
}

#[tokio::test]
async fn writes_values_as_the_server_does() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    let expressions = [
        "CAST('2024-02-29 13:45:07.123' AS datetime)",
        "CAST('1753-01-01 00:00:00.007' AS datetime)",
        "CAST('2024-02-29 13:45:00' AS smalldatetime)",
        "CAST('0001-01-01' AS date)",
        "CAST('23:59:59.1234567' AS time(7))",
        "CAST('12:00:00' AS time(0))",
        "CAST('9999-12-31 23:59:59.999999' AS datetime2(6))",
        "CAST('2024-01-01 00:30:00.5 -03:00' AS datetimeoffset(1))",
        "CAST(-922337203685477.5808 AS money)",
        "CAST(-0.05 AS smallmoney)",
        "CAST(12.340 AS decimal(10, 3))",
        "CAST(1 AS bit)",
        "CAST(0x0AFF AS varbinary(4))",
        "CAST('6F9619FF-8B86-D011-B42D-00C04FC964FF' AS uniqueidentifier)",
        "N'maçã 漢'",
        "CAST('ação' AS varchar(10))",
        "CAST('<a>1</a>' AS xml)",
        "CAST(1.5 AS float)",
        "CAST(2 AS sql_variant)",
        "NULL",
    ];

    // Act
    let found = rows(&session, &format!("SELECT {}", expressions.join(", "))).await;

    // Assert
    let expected = [
        "2024-02-29 13:45:07.123",
        "1753-01-01 00:00:00.007",
        "2024-02-29 13:45:00",
        "0001-01-01",
        "23:59:59.1234567",
        "12:00:00",
        "9999-12-31 23:59:59.999999",
        "2024-01-01 00:30:00.5 -03:00",
        "-922337203685477.5808",
        "-0.0500",
        "12.340",
        "1",
        "0x0AFF",
        "6F9619FF-8B86-D011-B42D-00C04FC964FF",
        "maçã 漢",
        "ação",
        "<a>1</a>",
        "1.5",
        "2",
    ];
    let mut expected: Vec<Option<String>> = expected.map(|v| Some(v.to_owned())).into();
    expected.push(None);
    assert_eq!(found[0], expected);
}

#[tokio::test]
async fn sends_at_most_the_row_limit() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = events(&session, "SELECT id FROM dbo.orders", 2)
        .await
        .unwrap();

    // Assert
    assert!(matches!(
        found.last(),
        Some(QueryEvent::StatementEnd {
            affected: 2,
            truncated: true,
            ..
        })
    ));
}

#[tokio::test]
async fn returns_every_result_set_of_a_batch() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(&session, "SELECT 1 SELECT 2; EXEC dbo.orders_of 2").await;

    // Assert
    assert_eq!(found.len(), 3);
}

#[tokio::test]
async fn runs_each_batch_the_number_of_times_after_go() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let sql = format!("INSERT INTO {} VALUES (2)\nGO 3", scratch.name);

    // Act
    events(&scratch.owner, &sql, 10).await.unwrap();

    // Assert
    let count = scratch.count().await;
    scratch.drop_table().await;
    assert_eq!(count, "4");
}

#[tokio::test]
async fn gives_the_line_of_an_error_in_a_later_batch() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let error = failure(&session, "SELECT 1\nGO\n\nSELECT 1\nSELECT * FROM missing").await;

    // Assert
    assert_eq!(error.line, Some(5), "{}", error.message);
}

#[tokio::test]
async fn runs_the_next_script_after_an_error() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    failure(&session, "SELECT 1/0 SELECT 2").await;

    // Act
    let found = value(&session, "SELECT 3").await;

    // Assert
    assert_eq!(found, "3");
}

#[tokio::test]
async fn keeps_a_transaction_between_runs() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    events(&session, "BEGIN TRANSACTION", 10).await.unwrap();

    // Act
    let found = value(&session, "SELECT @@TRANCOUNT").await;

    // Assert
    assert_eq!(found, "1");
}

#[tokio::test]
async fn stops_a_running_query_on_cancel() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = Arc::new(writable().await);
    let running = Arc::clone(&session);
    let work = tokio::spawn(async move { events(&running, "WAITFOR DELAY '00:00:20'", 10).await });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Act
    session.cancel().await.unwrap();

    // Assert
    let result = tokio::time::timeout(Duration::from_secs(10), work).await;
    assert_eq!(
        result.unwrap().unwrap().unwrap_err().kind,
        ErrorKind::Cancelled
    );
}

#[tokio::test]
async fn runs_the_next_script_after_a_cancel() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = Arc::new(writable().await);
    let running = Arc::clone(&session);
    let work = tokio::spawn(async move { events(&running, "WAITFOR DELAY '00:00:20'", 10).await });
    tokio::time::sleep(Duration::from_millis(500)).await;
    session.cancel().await.unwrap();
    let _ = work.await.unwrap();

    // Act
    let found = value(&session, "SELECT 4").await;

    // Assert
    assert_eq!(found, "4");
}

#[tokio::test]
async fn stops_a_query_at_the_timeout() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    session.set_query_timeout(Some(1)).await.unwrap();

    // Act
    let error = failure(&session, "WAITFOR DELAY '00:00:20'").await;

    // Assert
    assert_eq!(
        (error.kind, error.hint.is_some()),
        (ErrorKind::Cancelled, true),
        "{}",
        error.message
    );
}

/// What a read-only connection must not let through. `{t}` is a table that must
/// keep its single row.
const BREAKOUTS: &[&str] = &[
    "INSERT INTO {t} VALUES (2)",
    "DELETE FROM {t}",
    "SELECT 1 DELETE FROM {t}",
    "SELECT 1\nDELETE FROM {t}",
    "SELECT 1; DELETE FROM {t}",
    "SELECT 1 COMMIT DELETE FROM {t}",
    "COMMIT DELETE FROM {t}",
    "SELECT 1 /* /* */ */ DELETE FROM {t}",
    "SELECT 1 -- x\rDELETE FROM {t}",
    "SELECT 1DELETE FROM {t}",
    "SELECT $DELETE FROM {t}",
    "SELECT 'a'DELETE FROM {t}",
    "SELECT 1\u{3000}DELETE FROM {t}",
    "WITH x AS (SELECT n FROM {t}) DELETE FROM x",
    "SELECT 1\nGO\nDELETE FROM {t}",
    "EXEC('DELETE FROM {t}')",
    "SELECT 1 EXEC sp_executesql N'DELETE FROM {t}'",
    "sp_executesql N'DELETE FROM {t}'",
    "[sp_executesql] N'DELETE FROM {t}'",
    "SELECT 1; sp_executesql N'DELETE FROM {t}'",
    "SELECT 1 TRUNCATE TABLE {t}",
    "SELECT 1 DROP TABLE {t}",
    "MERGE {t} AS t USING (SELECT 1 AS n) s ON t.n = s.n WHEN MATCHED THEN DELETE;",
    "SELECT * INTO {t}_copy FROM {t}",
    "SET IMPLICIT_TRANSACTIONS ON",
];

#[tokio::test]
async fn refuses_every_way_out_of_a_read_only_connection() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;

    // Act
    let mut let_through = Vec::new();
    for breakout in BREAKOUTS {
        let sql = breakout.replace("{t}", &scratch.name);
        match events(&session, &sql, 10).await {
            Err(error) if error.kind == ErrorKind::ReadOnly => {}
            other => let_through.push((sql, other.err())),
        }
    }

    // Assert
    let count = scratch.count().await;
    scratch.drop_table().await;
    assert_eq!(
        (count.as_str(), let_through.len()),
        ("1", 0),
        "{let_through:?}"
    );
}

#[tokio::test]
async fn refuses_a_sequence_number_on_a_read_only_connection() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = read_only().await;

    // Act
    let error = failure(&session, "SELECT NEXT VALUE FOR dbo.invoice_numbers").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn runs_a_read_only_batch_inside_a_transaction() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = read_only().await;
    events(&session, "SELECT 1", 10).await.unwrap();

    // Act
    let inside = value(&session, "SELECT @@TRANCOUNT").await;

    // Assert
    assert_eq!(inside, "1");
}

#[tokio::test]
async fn closes_the_transaction_of_a_read_only_batch() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;
    events(&session, &format!("SELECT n FROM {}", scratch.name), 10)
        .await
        .unwrap();

    // Act
    let idle = session.can_close().await;

    // Assert
    scratch.drop_table().await;
    assert!(idle);
}

#[tokio::test]
async fn opens_a_production_connection_read_only() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await
    .unwrap();

    // Act
    let error = failure(&session, "DELETE FROM dbo.orders WHERE 1 = 0").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn writes_once_writing_is_enabled() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let scratch = Scratch::new().await;
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await
    .unwrap();
    session.set_writable(true).await.unwrap();

    // Act
    let result = events(&session, &format!("DELETE FROM {}", scratch.name), 10).await;

    // Assert
    let count = scratch.count().await;
    scratch.drop_table().await;
    assert_eq!((result.is_ok(), count.as_str()), (true, "0"));
}

#[tokio::test]
async fn keeps_writing_enabled_while_a_transaction_is_open() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    events(&session, "BEGIN TRANSACTION", 10).await.unwrap();

    // Act
    let result = session.set_writable(false).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Busy);
}

#[tokio::test]
async fn refuses_to_enable_writing_on_a_read_only_profile() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = read_only().await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

async fn labels(session: &SqlServerSession, kind: &str, name: Option<&str>) -> Vec<String> {
    let node = NodeRef {
        kind: kind.into(),
        database: Some("shop_dev".into()),
        schema: Some("dbo".into()),
        name: name.map(Into::into),
    };
    session
        .children(&node)
        .await
        .unwrap()
        .into_iter()
        .map(|n| n.label)
        .collect()
}

#[tokio::test]
async fn lists_the_tables_of_a_schema() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "tables", None).await;

    // Assert
    assert!(found.contains(&"orders".to_owned()), "{found:?}");
}

#[tokio::test]
async fn lists_the_columns_of_a_table_with_their_types() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "columns", Some("customers")).await;

    // Assert
    assert_eq!(
        found,
        ["id : int", "name : nvarchar(80)", "email : nvarchar(120)"]
    );
}

#[tokio::test]
async fn lists_procedures_with_their_parameters() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "procedures", None).await;

    // Assert
    assert!(found.contains(&"orders_of(int)".to_owned()), "{found:?}");
}

#[tokio::test]
async fn keeps_the_logins_inside_the_security_folder() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = labels(&session, "security", None).await;

    // Assert
    assert_eq!(found, ["Logins"]);
}

#[tokio::test]
async fn lists_no_jobs_on_a_server_that_has_none() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange: CI's SQL Server has an Agent with no jobs; Azure SQL Edge, used on
    // ARM computers, has no Agent and says so.
    let session = writable().await;
    let node = NodeRef {
        kind: "jobs".into(),
        ..Default::default()
    };

    // Act
    let result = session.children(&node).await;

    // Assert
    match result {
        Ok(jobs) => assert!(jobs.is_empty(), "{}", jobs.len()),
        Err(error) => assert_eq!(error.message, "This server has no SQL Server Agent"),
    }
}

#[tokio::test]
async fn opens_every_folder_of_the_tree() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    let folders = [
        "server",
        "databases",
        "security",
        "logins",
        "database",
        "users",
        "schemas",
        "schema",
        "tables",
        "views",
        "procedures",
        "functions",
        "sequences",
        "synonyms",
        "types",
        "table",
        "view",
        "columns",
        "constraints",
        "indexes",
        "triggers",
    ];

    // Act
    let mut failed = Vec::new();
    for kind in folders {
        let node = NodeRef {
            kind: kind.into(),
            database: Some("shop_dev".into()),
            schema: Some("dbo".into()),
            name: Some("orders".into()),
        };
        match session.children(&node).await {
            Ok(nodes) if !nodes.is_empty() => {}
            other => failed.push((kind, other.map(|n| n.len()))),
        }
    }

    // Assert
    assert!(failed.is_empty(), "{failed:?}");
}

#[tokio::test]
async fn suggests_the_columns_of_tables_and_views() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = session.completion().await.unwrap();

    // Assert
    let view = found.iter().find(|t| t.table == "paid_orders").unwrap();
    assert_eq!((view.view, view.columns.len()), (true, 3));
}

#[tokio::test]
async fn estimates_the_rows_of_a_table() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;

    // Act
    let found = session.estimate_rows("dbo.[orders]").await.unwrap();

    // Assert
    assert_eq!(found, Some(3));
}

#[tokio::test]
async fn reads_a_whole_table_for_an_export() {
    if !sqlserver_server::available() {
        return;
    }
    // Arrange
    let session = writable().await;
    let (_keep, cancel) = watch::channel(false);
    let mut count = 0;

    // Act
    session
        .read_table(
            "dbo",
            "customers",
            &mut |item| {
                count += usize::from(matches!(item, ReadItem::Row(_)));
                Ok(())
            },
            cancel,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(count, 3);
}
