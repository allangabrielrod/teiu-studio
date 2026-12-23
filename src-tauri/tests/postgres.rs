//! Needs the database from dev/docker-compose.yml:
//! `docker compose -f dev/docker-compose.yml up -d`

use std::sync::Arc;
use std::time::Duration;

use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{
    Environment, ErrorKind, NodeRef, Profile, QueryEvent, Session, SslMode,
};

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: 55432,
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
    }
}

async fn connect(profile: Profile) -> PgSession {
    PgSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn run(
    session: &PgSession,
    sql: &str,
    limit: usize,
) -> (
    Result<(), teiu_studio_lib::drivers::DbError>,
    Vec<QueryEvent>,
) {
    let mut events = Vec::new();
    let result = session.execute(sql, limit, &mut |e| events.push(e)).await;
    (result, events)
}

fn rows(events: &[QueryEvent]) -> Vec<Vec<Option<String>>> {
    events
        .iter()
        .flat_map(|e| match e {
            QueryEvent::Rows { rows } => rows.clone(),
            _ => Vec::new(),
        })
        .collect()
}

#[tokio::test]
async fn returns_any_type_as_text_and_keeps_null() {
    let session = connect(profile()).await;
    let sql = "SELECT 1.50::numeric(10,2), ARRAY[1,2], '{\"a\":1}'::jsonb, NULL::int, ''::text, \
               'paid'::order_status, '1 day'::interval";
    let (result, events) = run(&session, sql, 10).await;
    result.unwrap();
    let expected = ["1.50", "{1,2}", "{\"a\": 1}"].map(|s| Some(s.to_owned()));
    let row = &rows(&events)[0];
    assert_eq!(row[..3], expected);
    assert_eq!(row[3], None);
    assert_eq!(row[4], Some(String::new()));
    assert_eq!(row[5], Some("paid".into()));
    assert_eq!(row[6], Some("1 day".into()));
}

#[tokio::test]
async fn reports_the_line_of_a_syntax_error_and_stays_usable() {
    let session = connect(profile()).await;
    let (result, _) = run(&session, "SELECT 1\nFROM\nWHERE", 10).await;
    let error = result.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Sql);
    assert_eq!(error.line, Some(3));
    run(&session, "SELECT 1", 10).await.0.unwrap();
}

#[tokio::test]
async fn returns_columns_for_an_empty_result() {
    let session = connect(profile()).await;
    let (result, events) = run(&session, "SELECT id, total FROM orders WHERE false", 10).await;
    result.unwrap();
    assert!(matches!(&events[0], QueryEvent::Columns { names } if names == &["id", "total"]));
    assert!(rows(&events).is_empty());
}

#[tokio::test]
async fn stops_sending_rows_at_the_limit_without_undoing_writes() {
    // Arrange
    let session = connect(profile()).await;
    let sql =
        "CREATE TEMP TABLE t (n int); INSERT INTO t SELECT generate_series(1, 500) RETURNING n";

    // Act
    let (result, events) = run(&session, sql, 100).await;
    let (_, kept) = run(&session, "SELECT count(*) FROM t", 10).await;

    // Assert
    result.unwrap();
    assert_eq!(rows(&events).len(), 100);
    assert!(matches!(
        events.last(),
        Some(QueryEvent::StatementEnd {
            affected: 500,
            truncated: true,
            ..
        })
    ));
    assert_eq!(rows(&kept)[0][0], Some("500".into()));
}

#[tokio::test]
async fn cancels_a_running_query_and_rejects_a_second_one() {
    let session = Arc::new(connect(profile()).await);
    let running = tokio::spawn({
        let session = session.clone();
        async move { run(&session, "SELECT pg_sleep(30)", 10).await.0 }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    let busy = run(&session, "SELECT 1", 10).await.0.unwrap_err();
    assert_eq!(busy.kind, ErrorKind::Busy);
    session.cancel().await.unwrap();
    let error = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("cancel did not stop the query")
        .unwrap()
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn production_blocks_writes_until_enabled() {
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    let sql = "UPDATE products SET stock = stock WHERE id = 1";
    assert_eq!(
        run(&session, sql, 10).await.0.unwrap_err().kind,
        ErrorKind::ReadOnly
    );
    session.set_writable(true).await.unwrap();
    run(&session, sql, 10).await.0.unwrap();
    session.set_writable(false).await.unwrap();
    assert_eq!(
        run(&session, sql, 10).await.0.unwrap_err().kind,
        ErrorKind::ReadOnly
    );
}

#[tokio::test]
async fn read_only_connections_cannot_be_made_writable() {
    // Arrange
    let session = connect(Profile {
        read_only: true,
        ssh: None,
        ..profile()
    })
    .await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn wrong_password_is_a_connection_error() {
    let error = PgSession::connect(profile(), "nope".into())
        .await
        .err()
        .unwrap();
    assert_eq!(error.kind, ErrorKind::Connection);
}

#[tokio::test]
async fn walks_the_object_tree() {
    let session = connect(profile()).await;
    let child = |node: NodeRef, label: &'static str| {
        let session = &session;
        async move {
            let nodes = session.children(&node).await.unwrap();
            let found = nodes.iter().find(|n| n.label.starts_with(label));
            found
                .unwrap_or_else(|| panic!("{label} not under {}", node.kind))
                .node
                .clone()
        }
    };
    let server = NodeRef {
        kind: "server".into(),
        ..Default::default()
    };
    let mut node = server;
    for label in [
        "Databases",
        "shop_dev",
        "Schemas",
        "public",
        "Tables",
        "orders",
    ] {
        node = child(node, label).await;
    }
    for (folder, expected) in [
        ("Columns", "customer_id : bigint"),
        ("Constraints", "orders_pkey"),
        ("Indexes", "orders_customer_idx"),
        ("Triggers", "orders_touch_updated"),
    ] {
        let at = child(node.clone(), folder).await;
        child(at, expected).await;
    }
    let schema = NodeRef {
        name: None,
        kind: "schema".into(),
        ..node.clone()
    };
    for folder in [
        "Views",
        "Materialized views",
        "Functions",
        "Sequences",
        "Types",
    ] {
        let at = child(schema.clone(), folder).await;
        assert!(
            !session.children(&at).await.unwrap().is_empty(),
            "{folder} is empty"
        );
    }
    assert!(
        session
            .completion()
            .await
            .unwrap()
            .iter()
            .any(|t| t.table == "orders")
    );
    assert!(session.estimate_rows("orders").await.unwrap().unwrap() > 0);
}

#[tokio::test]
async fn explain_returns_the_measured_plan() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let plan = session.explain("SELECT * FROM orders;").await.unwrap();

    // Assert
    assert!(plan[0]["Plan"]["Actual Total Time"].is_number());
}

#[tokio::test]
async fn explain_never_runs_a_second_statement() {
    // Arrange
    let session = connect(profile()).await;
    run(&session, "CREATE TEMP TABLE second (n int)", 1)
        .await
        .0
        .unwrap();

    // Act
    let result = session
        .explain("SELECT 1; INSERT INTO second VALUES (1)")
        .await;
    let (_, events) = run(&session, "SELECT n FROM second", 1).await;

    // Assert
    assert!(result.is_err());
    assert!(rows(&events).is_empty());
}

#[tokio::test]
async fn explain_cannot_write_on_a_read_only_session() {
    // Arrange
    let session = connect(Profile {
        read_only: true,
        ssh: None,
        ..profile()
    })
    .await;

    // Act
    let result = session
        .explain("UPDATE orders SET total = total WHERE false")
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn explain_cannot_write_through_a_function_on_a_read_only_session() {
    // Arrange
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    session.set_writable(true).await.unwrap();
    let function = "CREATE FUNCTION pg_temp.touch() RETURNS void LANGUAGE sql \
                    AS 'UPDATE public.orders SET total = total WHERE false'";
    run(&session, function, 1).await.0.unwrap();
    session.set_writable(false).await.unwrap();

    // Act
    let result = session.explain("SELECT pg_temp.touch()").await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn explain_refuses_placeholders_as_a_query_error() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let result = session.explain("SELECT * FROM orders WHERE id = $1").await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Sql);
}

#[tokio::test]
async fn says_when_a_value_was_cut() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (_, events) = run(&session, "SELECT repeat('x', 10001)", 10).await;

    // Assert
    assert!(matches!(
        events.last(),
        Some(QueryEvent::StatementEnd { clipped: true, .. })
    ));
}

/// A table of its own in the shared database, dropped by `drop_scratch`.
async fn scratch(test: &str) -> (PgSession, String) {
    let admin = connect(profile()).await;
    let table = format!("ro_{}_{test}", std::process::id());
    let sql = format!("DROP TABLE IF EXISTS {table}; CREATE TABLE {table} (n int)");
    run(&admin, &sql, 1).await.0.unwrap();
    (admin, table)
}

async fn count(session: &PgSession, table: &str) -> String {
    let (result, events) = run(session, &format!("SELECT count(*) FROM {table}"), 1).await;
    result.unwrap();
    rows(&events)[0][0].clone().unwrap()
}

async fn drop_scratch(admin: &PgSession, table: &str) {
    run(admin, &format!("DROP TABLE {table}"), 1)
        .await
        .0
        .unwrap();
}

async fn read_only() -> PgSession {
    connect(Profile {
        read_only: true,
        ..profile()
    })
    .await
}

#[tokio::test]
async fn read_only_refuses_a_read_write_transaction() {
    // Arrange
    let (admin, table) = scratch("read_only_refuses_a_read").await;
    let session = read_only().await;
    let sql = "BEGIN READ WRITE; INSERT INTO {t} VALUES (1); COMMIT".replace("{t}", &table);

    // Act
    let (result, _) = run(&session, &sql, 1).await;

    // Assert
    let written = count(&admin, &table).await;
    drop_scratch(&admin, &table).await;
    assert_eq!(
        (result.unwrap_err().kind, written.as_str()),
        (ErrorKind::ReadOnly, "0")
    );
}

#[tokio::test]
async fn read_only_refuses_to_end_the_guard() {
    // Arrange
    let (admin, table) = scratch("read_only_refuses_to_end").await;
    let session = read_only().await;
    let sql = "COMMIT; INSERT INTO {t} VALUES (1)".replace("{t}", &table);

    // Act
    let (result, _) = run(&session, &sql, 1).await;

    // Assert
    let written = count(&admin, &table).await;
    drop_scratch(&admin, &table).await;
    assert_eq!(
        (result.unwrap_err().kind, written.as_str()),
        (ErrorKind::ReadOnly, "0")
    );
}

#[tokio::test]
async fn read_only_cannot_be_made_read_write_midway() {
    // Arrange
    let (admin, table) = scratch("read_only_cannot_be_made").await;
    let session = read_only().await;
    let sql = "SET TRANSACTION READ WRITE; INSERT INTO {t} VALUES (1)".replace("{t}", &table);

    // Act
    let (result, _) = run(&session, &sql, 1).await;

    // Assert
    let written = count(&admin, &table).await;
    drop_scratch(&admin, &table).await;
    assert_eq!(
        (result.unwrap_err().kind, written.as_str()),
        (ErrorKind::Sql, "0")
    );
}

#[tokio::test]
async fn read_only_holds_after_a_script_turns_the_default_off() {
    // Arrange
    let (admin, table) = scratch("default_off").await;
    let session = read_only().await;
    run(&session, "SET default_transaction_read_only = off", 1)
        .await
        .0
        .unwrap();

    // Act
    let (result, _) = run(&session, &format!("INSERT INTO {table} VALUES (1)"), 1).await;

    // Assert
    let written = count(&admin, &table).await;
    drop_scratch(&admin, &table).await;
    assert_eq!(
        (result.unwrap_err().kind, written.as_str()),
        (ErrorKind::ReadOnly, "0")
    );
}

#[tokio::test]
async fn read_only_keeps_what_a_script_sets_for_the_session() {
    // Arrange
    let session = read_only().await;
    run(&session, "SET application_name = 'kept'", 1)
        .await
        .0
        .unwrap();

    // Act
    let (result, events) = run(&session, "SHOW application_name", 1).await;

    // Assert
    result.unwrap();
    assert_eq!(rows(&events)[0][0].as_deref(), Some("kept"));
}

#[tokio::test]
async fn refuses_to_disable_writing_inside_a_transaction() {
    // Arrange
    let session = connect(profile()).await;
    run(&session, "BEGIN", 1).await.0.unwrap();

    // Act
    let result = session.set_writable(false).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Busy);
}

#[tokio::test]
async fn explain_undoes_what_the_statement_wrote() {
    // Arrange
    let (admin, table) = scratch("explain_undo").await;

    // Act
    let result = admin
        .explain(&format!("INSERT INTO {table} VALUES (1)"))
        .await;

    // Assert
    let written = count(&admin, &table).await;
    drop_scratch(&admin, &table).await;
    result.unwrap();
    assert_eq!(written, "0");
}

#[tokio::test]
async fn explain_keeps_the_open_transaction_of_the_user() {
    // Arrange
    let (admin, table) = scratch("explain_open").await;
    run(&admin, &format!("BEGIN; INSERT INTO {table} VALUES (1)"), 1)
        .await
        .0
        .unwrap();

    // Act
    let result = admin
        .explain(&format!("INSERT INTO {table} VALUES (2)"))
        .await;

    // Assert
    let in_transaction = count(&admin, &table).await;
    run(&admin, "ROLLBACK", 1).await.0.unwrap();
    drop_scratch(&admin, &table).await;
    result.unwrap();
    assert_eq!(in_transaction, "1");
}
