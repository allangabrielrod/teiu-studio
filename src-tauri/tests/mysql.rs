//! Needs the MySQL server from dev/docker-compose.yml:
//! `docker compose -f dev/docker-compose.yml up -d`

use std::sync::Arc;
use std::time::{Duration, Instant};

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, NodeRef, Profile, QueryEvent, ReadItem, Session,
    SslMode,
};
use tokio::sync::watch;

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        engine: Engine::Mysql,
        host: "127.0.0.1".into(),
        port: 53306,
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

fn read_only() -> Profile {
    Profile {
        read_only: true,
        ..profile()
    }
}

fn production() -> Profile {
    Profile {
        environment: Environment::Production,
        ..profile()
    }
}

async fn connect(profile: Profile) -> MySqlSession {
    MySqlSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn run(
    session: &MySqlSession,
    sql: &str,
    limit: usize,
) -> (Result<(), DbError>, Vec<QueryEvent>) {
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

async fn values_of(session: &MySqlSession, sql: &str) -> Vec<Option<String>> {
    let (result, events) = run(session, sql, 100).await;
    result.unwrap();
    rows(&events).remove(0)
}

async fn count(session: &MySqlSession, table: &str) -> String {
    values_of(session, &format!("SELECT COUNT(*) FROM {table}"))
        .await
        .remove(0)
        .unwrap()
}

async fn script(session: &MySqlSession, sql: &str) {
    let (result, _) = run(session, sql, 10).await;
    result.unwrap();
}

/// A table with one row, for one test alone, and a writable session on it.
async fn one_row(table: &str) -> MySqlSession {
    let session = connect(profile()).await;
    script(
        &session,
        &format!(
            "DROP TABLE IF EXISTS {table}; CREATE TABLE {table} (n INT PRIMARY KEY); \
             INSERT INTO {table} VALUES (1)"
        ),
    )
    .await;
    session
}

/// Runs `sql` on a read-only connection and tells how it ended and what is left
/// in the table.
async fn break_out(table: &str, sql: &str) -> (Option<ErrorKind>, String) {
    let writer = one_row(table).await;
    let reader = connect(read_only()).await;
    let (result, _) = run(&reader, sql, 10).await;
    (result.err().map(|e| e.kind), count(&writer, table).await)
}

fn untouched() -> (Option<ErrorKind>, String) {
    (Some(ErrorKind::ReadOnly), "1".into())
}

#[tokio::test]
async fn a_read_only_connection_refuses_to_delete() {
    // Act
    let outcome = break_out("ro_delete", "DELETE FROM ro_delete").await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_read_only_connection_refuses_ddl_that_would_commit() {
    // Act
    let outcome = break_out("ro_ddl", "DROP TABLE ro_ddl").await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_script_cannot_make_the_session_writable() {
    // Act
    let sql = "SET SESSION TRANSACTION READ WRITE; DELETE FROM ro_set";
    let outcome = break_out("ro_set", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_script_cannot_set_the_read_only_variable() {
    // Act
    let sql = "SET @@session.transaction_read_only = 0; DELETE FROM ro_variable";
    let outcome = break_out("ro_variable", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_script_cannot_commit_its_way_out() {
    // Act
    let sql = "COMMIT; DELETE FROM ro_commit";
    let outcome = break_out("ro_commit", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_script_cannot_start_a_writable_transaction() {
    // Act
    let sql = "START TRANSACTION READ WRITE; DELETE FROM ro_start; COMMIT";
    let outcome = break_out("ro_start", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn an_executable_comment_cannot_make_the_session_writable() {
    // Act
    let sql = "/*! SET SESSION TRANSACTION READ WRITE */; DELETE FROM ro_comment";
    let outcome = break_out("ro_comment", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn an_executable_comment_cannot_add_a_statement() {
    // Act
    let sql = "SELECT 1 /*!; DELETE FROM ro_hidden */";
    let outcome = break_out("ro_hidden", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_delimiter_cannot_send_two_statements_at_once() {
    // Arrange
    let sql = "DELIMITER $$\nSELECT 1; SET SESSION TRANSACTION READ WRITE; DELETE FROM ro_pair$$";

    // Act
    let outcome = break_out("ro_pair", sql).await;

    // Assert
    assert_eq!(outcome, (Some(ErrorKind::Sql), "1".into()));
}

#[tokio::test]
async fn a_prepared_statement_cannot_hide_a_write() {
    // Act
    let sql = "PREPARE gone FROM 'DELETE FROM ro_prepare'; EXECUTE gone";
    let outcome = break_out("ro_prepare", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_delete_behind_a_common_table_expression_is_refused_by_the_server() {
    // Act
    let sql = "WITH one AS (SELECT 1 AS n) DELETE ro_cte FROM ro_cte JOIN one USING (n)";
    let outcome = break_out("ro_cte", sql).await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn explain_analyze_cannot_delete() {
    // Arrange
    let sql = "EXPLAIN ANALYZE DELETE ro_analyze FROM ro_analyze, \
               (SELECT 1 AS n) AS one WHERE ro_analyze.n = one.n";

    // Act
    let (_, left) = break_out("ro_analyze", sql).await;

    // Assert
    assert_eq!(left, "1");
}

#[tokio::test]
async fn a_procedure_cannot_be_called_on_a_read_only_connection() {
    // Arrange
    let writer = connect(profile()).await;
    script(
        &writer,
        "DROP PROCEDURE IF EXISTS ro_call_gone;\n\
         DELIMITER $$\n\
         CREATE PROCEDURE ro_call_gone() BEGIN\n\
           SET SESSION TRANSACTION READ WRITE; DELETE FROM ro_call;\n\
         END$$",
    )
    .await;

    // Act
    let outcome = break_out("ro_call", "CALL ro_call_gone()").await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_function_cannot_write_from_a_select() {
    // Arrange
    let writer = connect(profile()).await;
    script(
        &writer,
        "DROP FUNCTION IF EXISTS ro_func_gone;\n\
         DELIMITER $$\n\
         CREATE FUNCTION ro_func_gone() RETURNS INT MODIFIES SQL DATA BEGIN\n\
           DELETE FROM ro_func; RETURN 1;\n\
         END$$",
    )
    .await;

    // Act
    let outcome = break_out("ro_func", "SELECT ro_func_gone()").await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_function_that_makes_the_session_writable_still_cannot_write() {
    // Arrange
    let writer = connect(profile()).await;
    script(
        &writer,
        "DROP FUNCTION IF EXISTS ro_escape_gone;\n\
         DELIMITER $$\n\
         CREATE FUNCTION ro_escape_gone() RETURNS INT MODIFIES SQL DATA BEGIN\n\
           SET SESSION transaction_read_only = 0; DELETE FROM ro_escape; RETURN 1;\n\
         END$$",
    )
    .await;

    // Act
    let outcome = break_out("ro_escape", "SELECT ro_escape_gone()").await;

    // Assert
    assert_eq!(outcome, untouched());
}

#[tokio::test]
async fn a_function_cannot_write_a_table_without_transactions() {
    // Arrange
    let writer = connect(profile()).await;
    script(
        &writer,
        "DROP TABLE IF EXISTS ro_log;\n\
         CREATE TABLE ro_log (n INT) ENGINE = MyISAM;\n\
         DROP FUNCTION IF EXISTS ro_log_more;\n\
         DELIMITER $$\n\
         CREATE FUNCTION ro_log_more() RETURNS INT MODIFIES SQL DATA BEGIN\n\
           INSERT INTO ro_log VALUES (1); RETURN 1;\n\
         END$$",
    )
    .await;
    let reader = connect(read_only()).await;

    // Act
    let _ = run(&reader, "SELECT ro_log_more()", 10).await;

    // Assert
    assert_eq!(count(&writer, "ro_log").await, "0");
}

#[tokio::test]
async fn a_read_only_connection_writes_no_file_on_the_server() {
    // Arrange
    let reader = connect(read_only()).await;
    let sql = "SELECT 'x' INTO OUTFILE '/var/lib/mysql-files/teiu'";

    // Act
    let (result, _) = run(&reader, sql, 10).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn a_backslash_mode_left_by_a_writable_run_does_not_hide_a_file_write() {
    // Arrange
    let session = connect(production()).await;
    session.set_writable(true).await.unwrap();
    script(&session, "SET SESSION sql_mode = 'NO_BACKSLASH_ESCAPES'").await;
    session.set_writable(false).await.unwrap();

    // Act
    let value = values_of(&session, r"SELECT 'a\'b'").await;

    // Assert
    assert_eq!(value, [Some("a'b".to_owned())]);
}

#[tokio::test]
async fn an_ansi_mode_left_by_a_writable_run_does_not_change_how_quotes_are_read() {
    // Arrange
    let session = connect(production()).await;
    session.set_writable(true).await.unwrap();
    script(&session, "SET SESSION sql_mode = 'ANSI'").await;
    session.set_writable(false).await.unwrap();

    // Act
    let value = values_of(&session, r#"SELECT "a\"b""#).await;

    // Assert
    assert_eq!(value, [Some("a\"b".to_owned())]);
}

#[tokio::test]
async fn a_read_only_connection_reads() {
    // Arrange
    let reader = connect(read_only()).await;
    let sql = "SELECT 1; SHOW TABLES; DESCRIBE orders; EXPLAIN SELECT 1; TABLE customers; \
               VALUES ROW(1); (SELECT 1); USE shop_dev; WITH a AS (SELECT 1) SELECT * FROM a";

    // Act
    let (result, _) = run(&reader, sql, 10).await;

    // Assert
    assert!(result.is_ok(), "{result:?}");
}

#[tokio::test]
async fn production_writes_once_enabled() {
    // Arrange
    let writer = one_row("rw_production").await;
    let session = connect(production()).await;
    session.set_writable(true).await.unwrap();

    // Act
    script(&session, "DELETE FROM rw_production").await;

    // Assert
    assert_eq!(count(&writer, "rw_production").await, "0");
}

#[tokio::test]
async fn writing_cannot_be_enabled_on_a_read_only_connection() {
    // Arrange
    let session = connect(read_only()).await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn writing_cannot_be_disabled_with_a_transaction_open() {
    // Arrange
    let session = connect(profile()).await;
    script(&session, "START TRANSACTION").await;

    // Act
    let result = session.set_writable(false).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Busy);
}

#[tokio::test]
async fn a_session_with_an_open_transaction_cannot_be_closed() {
    // Arrange
    let session = connect(profile()).await;
    script(&session, "START TRANSACTION").await;

    // Act
    let idle = session.can_close().await;

    // Assert
    assert!(!idle);
}

#[tokio::test]
async fn a_session_with_nothing_open_can_be_closed() {
    // Arrange
    let session = connect(profile()).await;
    script(&session, "SELECT * FROM orders").await;

    // Act
    let idle = session.can_close().await;

    // Assert
    assert!(idle);
}

#[tokio::test]
async fn returns_values_as_text() {
    // Arrange
    let session = connect(profile()).await;
    let sql = "SELECT 1.50, NULL, '', CAST('{\"a\":1}' AS JSON), UNHEX('00FF'), \
               CAST('2026-01-02' AS DATE)";

    // Act
    let row = values_of(&session, sql).await;

    // Assert
    let expected = [
        Some("1.50"),
        None,
        Some(""),
        Some("{\"a\": 1}"),
        Some("0x00FF"),
        Some("2026-01-02"),
    ]
    .map(|v| v.map(str::to_owned));
    assert_eq!(row, expected);
}

#[tokio::test]
async fn keeps_only_the_rows_up_to_the_limit() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (_, events) = run(&session, "SELECT * FROM customers", 2).await;

    // Assert
    let truncated = events.iter().any(|e| {
        matches!(
            e,
            QueryEvent::StatementEnd {
                truncated: true,
                ..
            }
        )
    });
    assert_eq!((rows(&events).len(), truncated), (2, true));
}

#[tokio::test]
async fn returns_the_rows_of_a_procedure() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (_, events) = run(&session, "CALL orders_of(2)", 10).await;

    // Assert
    assert_eq!(rows(&events), [[Some("3".into()), Some("99.90".into())]]);
}

#[tokio::test]
async fn names_the_line_of_the_statement_that_failed() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (result, _) = run(&session, "SELECT 1;\n\nSELECT * FROM missing", 10).await;

    // Assert
    assert_eq!(result.unwrap_err().line, Some(3));
}

#[tokio::test]
async fn counts_the_line_of_a_syntax_error_from_the_start_of_the_script() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (result, _) = run(&session, "SELECT 1;\nSELECT 2,\n,3", 10).await;

    // Assert
    assert_eq!(result.unwrap_err().line, Some(3));
}

/// Runs `sql` and cancels it after a moment.
async fn cancelled(session: MySqlSession, sql: &'static str) -> (Option<ErrorKind>, Duration) {
    let session = Arc::new(session);
    let running = session.clone();
    let started = Instant::now();
    let task = tokio::spawn(async move { run(&running, sql, 10).await.0 });
    tokio::time::sleep(Duration::from_millis(500)).await;
    session.cancel().await.unwrap();
    let result = task.await.unwrap();
    (result.err().map(|e| e.kind), started.elapsed())
}

#[tokio::test]
async fn cancel_stops_a_running_query() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (kind, elapsed) = cancelled(session, "SELECT SLEEP(20)").await;

    // Assert
    assert_eq!(kind, Some(ErrorKind::Cancelled));
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

#[tokio::test]
async fn cancel_stops_the_rest_of_a_script() {
    // Arrange
    let writer = one_row("cancel_rest").await;
    let session = connect(profile()).await;

    // Act
    cancelled(session, "SELECT SLEEP(20); DELETE FROM cancel_rest").await;

    // Assert
    assert_eq!(count(&writer, "cancel_rest").await, "1");
}

#[tokio::test]
async fn a_statement_longer_than_the_query_timeout_points_at_the_setting() {
    // Arrange
    let session = connect(profile()).await;
    session.set_query_timeout(Some(1)).await.unwrap();

    // Act
    let (result, _) = run(&session, "SELECT SLEEP(20)", 10).await;

    // Assert
    let error = result.unwrap_err();
    assert_eq!(
        error.hint.as_deref(),
        Some("It ran longer than the query timeout in Settings.")
    );
}

#[tokio::test]
async fn the_query_timeout_stops_a_write() {
    // Arrange
    let session = one_row("timeout_write").await;
    session.set_query_timeout(Some(1)).await.unwrap();

    // Act
    let (result, _) = run(&session, "UPDATE timeout_write SET n = 2 + SLEEP(20)", 10).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn a_local_file_is_never_loaded() {
    // Arrange
    let session = one_row("load_local").await;
    let sql = "LOAD DATA LOCAL INFILE '/etc/hosts' INTO TABLE load_local";

    // Act
    let (result, _) = run(&session, sql, 10).await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "LOAD DATA LOCAL is not supported"
    );
}

async fn labels(session: &MySqlSession, kind: &str, name: Option<&str>) -> Vec<String> {
    let at = NodeRef {
        kind: kind.into(),
        database: Some("shop_dev".into()),
        schema: None,
        name: name.map(str::to_owned),
    };
    let nodes = session.children(&at).await.unwrap();
    nodes.into_iter().map(|n| n.label).collect()
}

#[tokio::test]
async fn lists_stored_procedures_with_their_parameters() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let found = labels(&session, "procedures", None).await;

    // Assert
    assert!(found.contains(&"orders_of(int)".into()), "{found:?}");
}

#[tokio::test]
async fn lists_stored_functions() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let found = labels(&session, "functions", None).await;

    // Assert
    assert!(found.contains(&"order_count(int)".into()), "{found:?}");
}

#[tokio::test]
async fn lists_views() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let found = labels(&session, "views", None).await;

    // Assert
    assert!(found.contains(&"paid_orders".into()), "{found:?}");
}

#[tokio::test]
async fn lists_the_columns_of_a_table_with_their_types() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let found = labels(&session, "columns", Some("customers")).await;

    // Assert
    assert_eq!(
        found,
        ["id : int", "name : varchar(80)", "email : varchar(120)"]
    );
}

#[tokio::test]
async fn lists_the_triggers_of_a_table() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let found = labels(&session, "triggers", Some("orders")).await;

    // Assert
    assert_eq!(found, ["orders_total"]);
}

#[tokio::test]
async fn suggestions_mark_views_apart_from_tables() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let tables = session.completion().await.unwrap();

    // Assert
    let view = |name: &str| {
        tables
            .iter()
            .find(|t| t.schema == "shop_dev" && t.table == name)
            .map(|t| t.view)
    };
    assert_eq!(
        (view("orders"), view("paid_orders")),
        (Some(false), Some(true))
    );
}

#[tokio::test]
async fn estimates_the_rows_of_a_table_named_in_a_script() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let estimate = session.estimate_rows("`shop_dev`.`customers`").await;

    // Assert
    assert!(estimate.unwrap().is_some());
}

#[tokio::test]
async fn reads_a_whole_table_for_an_export() {
    // Arrange
    let session = connect(read_only()).await;
    let (_keep, cancel) = watch::channel(false);
    let mut names = Vec::new();

    // Act
    session
        .read_table(
            "shop_dev",
            "customers",
            &mut |item| {
                if let ReadItem::Row(cells) = item {
                    names.push(cells[1].clone().unwrap());
                }
                Ok(())
            },
            cancel,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(names, ["Ana", "Bruno", "Carla"]);
}

async fn cipher(ssl: SslMode) -> String {
    let session = connect(Profile { ssl, ..profile() }).await;
    values_of(&session, "SHOW SESSION STATUS LIKE 'Ssl_cipher'")
        .await
        .remove(1)
        .unwrap_or_default()
}

#[tokio::test]
async fn off_does_not_encrypt() {
    // Act
    let cipher = cipher(SslMode::Off).await;

    // Assert
    assert_eq!(cipher, "");
}

#[tokio::test]
async fn prefer_encrypts_when_the_server_can() {
    // Act
    let cipher = cipher(SslMode::Prefer).await;

    // Assert
    assert_ne!(cipher, "");
}

#[tokio::test]
async fn require_encrypts_without_checking_the_certificate() {
    // Act
    let cipher = cipher(SslMode::Require).await;

    // Assert
    assert_ne!(cipher, "");
}

async fn failure(profile: Profile, password: &str) -> DbError {
    MySqlSession::connect(profile, password.into())
        .await
        .err()
        .expect("the connection should fail")
}

#[tokio::test]
async fn verify_identity_refuses_a_self_signed_certificate() {
    // Arrange
    let strict = Profile {
        ssl: SslMode::VerifyFull,
        ..profile()
    };

    // Act
    let error = failure(strict, "teiu").await;

    // Assert
    assert_eq!(
        error.hint.as_deref(),
        Some("Check the SSL mode, and the server certificate if you use Verify identity.")
    );
}

#[tokio::test]
async fn a_wrong_password_hints_at_the_credentials() {
    // Act
    let error = failure(profile(), "wrong").await;

    // Assert
    assert_eq!(
        error.hint.as_deref(),
        Some("Check the user and the password.")
    );
}

#[tokio::test]
async fn a_failed_connection_never_shows_the_password() {
    // Act
    let error = failure(profile(), "hunter2-secret").await;

    // Assert
    assert!(!format!("{error:?}").contains("hunter2-secret"));
}

#[tokio::test]
async fn a_closed_port_hints_at_the_server_and_port() {
    // Arrange
    let nowhere = Profile {
        port: 1,
        ..profile()
    };

    // Act
    let error = failure(nowhere, "teiu").await;

    // Assert
    assert_eq!(
        error.hint.as_deref(),
        Some("Check that the server is running and listening on this host and port.")
    );
}
