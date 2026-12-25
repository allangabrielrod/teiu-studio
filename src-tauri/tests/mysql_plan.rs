//! The MySQL query planner. Needs the MySQL server from dev/docker-compose.yml.

use std::time::Duration;

use serde_json::Value;
use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode,
};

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

async fn connect(profile: Profile) -> MySqlSession {
    MySqlSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn run(session: &MySqlSession, sql: &str) -> Vec<QueryEvent> {
    let mut events = Vec::new();
    session
        .execute(sql, 100, &mut |e| events.push(e))
        .await
        .unwrap();
    events
}

async fn count(session: &MySqlSession, from: &str) -> String {
    run(session, &format!("SELECT COUNT(*) FROM {from}"))
        .await
        .into_iter()
        .find_map(|e| match e {
            QueryEvent::Rows { mut rows } => rows.remove(0).remove(0),
            _ => None,
        })
        .unwrap()
}

/// A table `name` with one row, and a MyISAM function `name_f` that adds a row to
/// `name_log`, which no rollback would undo. Returns a writable session.
async fn fixture(name: &str) -> MySqlSession {
    let session = connect(profile()).await;
    run(
        &session,
        &format!(
            "DROP TABLE IF EXISTS {name}, {name}_log; DROP FUNCTION IF EXISTS {name}_f; \
             CREATE TABLE {name} (n INT PRIMARY KEY, label VARCHAR(10)); \
             INSERT INTO {name} VALUES (1, 'a'); \
             CREATE TABLE {name}_log (n INT) ENGINE=MyISAM;\n\
             DELIMITER $$\n\
             CREATE FUNCTION {name}_f() RETURNS INT MODIFIES SQL DATA \
             BEGIN INSERT INTO {name}_log VALUES (1); RETURN 1; END$$"
        ),
    )
    .await;
    session
}

async fn explain(session: &MySqlSession, sql: &str) -> Result<Value, DbError> {
    session
        .explain(sql, &mut |_| {})
        .await
        .map(|plan| plan["mysql"].clone())
}

/// Production opens read-only until writing is enabled.
async fn production() -> MySqlSession {
    connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await
}

#[tokio::test]
async fn a_select_is_measured() {
    // Arrange
    let session = fixture("plan_select").await;

    // Act
    let plan = explain(&session, "SELECT * FROM plan_select WHERE label = 'a'").await;

    // Assert
    let plan = plan.unwrap();
    assert!(plan["estimated"].is_null());
    assert!(plan["root"]["actual_last_row_ms"].is_number());
}

#[tokio::test]
async fn a_delete_of_one_table_is_estimated_step_by_step() {
    // Arrange
    let session = fixture("plan_estimate").await;

    // Act
    let plan = explain(&session, "DELETE FROM plan_estimate").await;

    // Assert
    let plan = plan.unwrap();
    assert_eq!(plan["estimated"], "write");
    assert_eq!(plan["root"]["inputs"][0]["table_name"], "plan_estimate");
}

#[tokio::test]
async fn explaining_a_write_leaves_the_data_as_it_was() {
    // Arrange
    let session = fixture("plan_keep").await;
    let sql = "UPDATE plan_keep a JOIN plan_keep b USING (n) SET a.label = 'z'";
    explain(&session, sql).await.unwrap();

    // Act
    let changed = count(&session, "plan_keep WHERE label = 'z'").await;

    // Assert
    assert_eq!(changed, "0");
}

#[tokio::test]
async fn a_function_that_writes_is_not_measured() {
    // Arrange
    let session = fixture("plan_function").await;

    // Act
    let plan = explain(&session, "SELECT plan_function_f() FROM plan_function").await;

    // Assert
    assert_eq!(plan.unwrap()["estimated"], "refused");
}

#[tokio::test]
async fn a_function_cannot_write_to_a_table_without_transactions() {
    // Arrange
    let session = fixture("plan_myisam").await;
    explain(&session, "SELECT plan_myisam_f()").await.unwrap();

    // Act
    let written = count(&session, "plan_myisam_log").await;

    // Assert
    assert_eq!(written, "0");
}

#[tokio::test]
async fn a_delete_behind_a_cte_is_not_run() {
    // Arrange
    let session = fixture("plan_cte").await;
    let sql = "WITH x AS (SELECT 1 n) DELETE p FROM plan_cte p JOIN x USING (n)";
    explain(&session, sql).await.unwrap();

    // Act
    let left = count(&session, "plan_cte").await;

    // Assert
    assert_eq!(left, "1");
}

#[tokio::test]
async fn a_read_only_connection_does_not_explain_a_write() {
    // Arrange
    fixture("plan_readonly").await;
    let reader = production().await;

    // Act
    let outcome = explain(&reader, "DELETE FROM plan_readonly").await;

    // Assert
    assert_eq!(outcome.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn a_read_only_connection_refuses_a_hidden_write() {
    // Arrange
    fixture("plan_hidden").await;
    let reader = production().await;
    let sql = "WITH x AS (SELECT 1 n) DELETE p FROM plan_hidden p JOIN x USING (n)";

    // Act
    let outcome = explain(&reader, sql).await;

    // Assert
    assert_eq!(outcome.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn a_read_only_connection_does_not_let_a_function_write() {
    // Arrange
    let writer = fixture("plan_rofunction").await;
    let reader = production().await;
    let outcome = explain(&reader, "SELECT plan_rofunction_f()").await;

    // Act
    let written = count(&writer, "plan_rofunction_log").await;

    // Assert
    assert_eq!(outcome.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(written, "0");
}

#[tokio::test]
async fn a_second_statement_is_not_run() {
    // Arrange
    let session = fixture("plan_two").await;

    // Act
    let outcome = explain(&session, "SELECT 1; DELETE FROM plan_two").await;

    // Assert
    assert!(outcome.is_err());
    assert_eq!(count(&session, "plan_two").await, "1");
}

#[tokio::test]
async fn writing_a_file_on_the_server_is_refused() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let outcome = explain(&session, "SELECT 1 INTO OUTFILE '/tmp/plan'").await;

    // Assert
    assert!(outcome.unwrap_err().message.starts_with("Only SELECT"));
}

#[tokio::test]
async fn the_editor_transaction_stays_open() {
    // Arrange
    let session = fixture("plan_open").await;
    run(&session, "BEGIN; INSERT INTO plan_open VALUES (2, 'b')").await;

    // Act
    explain(&session, "SELECT * FROM plan_open").await.unwrap();

    // Assert
    assert!(!session.can_close().await);
}

#[tokio::test]
async fn a_plan_is_of_the_database_the_editor_uses() {
    // Arrange
    let session = connect(profile()).await;
    run(&session, "USE information_schema").await;

    // Act
    let plan = explain(&session, "SELECT * FROM ENGINES").await;

    // Assert
    assert!(plan.is_ok());
}

#[tokio::test]
async fn an_explain_is_stopped_by_the_query_timeout() {
    // Arrange
    let session = connect(profile()).await;
    session.set_query_timeout(Some(1)).await.unwrap();

    // Act
    let outcome = explain(&session, "SELECT SLEEP(5)").await;

    // Assert
    assert_eq!(outcome.unwrap_err().kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn an_explain_can_be_cancelled() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let (outcome, cancelled) = tokio::join!(explain(&session, "SELECT SLEEP(5)"), async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        session.cancel().await
    });

    // Assert
    cancelled.unwrap();
    assert_eq!(outcome.unwrap_err().kind, ErrorKind::Cancelled);
}
