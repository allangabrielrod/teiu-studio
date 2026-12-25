//! Import, planner and profiler against the Oracle server of
//! `dev/docker-compose.yml`. Without one these tests are skipped, except under CI.

use std::time::Duration;

use teiu_studio_lib::drivers::oracle::OracleSession;
use teiu_studio_lib::drivers::oracle_import::statements;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode, StatsSnapshot,
};
use teiu_studio_lib::import::{ImportData, Imported, parse_csv, parse_json};
use tokio::sync::watch;

const PORT: u16 = 51521;

fn server_answers() -> bool {
    let address = ([127, 0, 0, 1], PORT).into();
    let answers = std::net::TcpStream::connect_timeout(&address, Duration::from_secs(2)).is_ok();
    assert!(
        answers || std::env::var_os("CI").is_none(),
        "the Oracle test server does not answer"
    );
    if !answers {
        eprintln!("skipped: no Oracle server on port {PORT}");
    }
    answers
}

/// Ends the test when there is no server to run it on.
macro_rules! need_server {
    () => {
        if !server_answers() {
            return;
        }
    };
}

fn profile(user: &str) -> Profile {
    Profile {
        id: "o".into(),
        name: "shop".into(),
        engine: Engine::Oracle,
        host: "127.0.0.1".into(),
        port: PORT,
        database: "FREEPDB1".into(),
        user: user.into(),
        ssl: SslMode::Off,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        oracle: None,
        redis: None,
        mongo: None,
    }
}

async fn writable() -> OracleSession {
    OracleSession::connect(profile("teiu"), "teiu".into())
        .await
        .unwrap()
}

async fn read_only() -> OracleSession {
    let profile = Profile {
        read_only: true,
        ..profile("teiu")
    };
    OracleSession::connect(profile, "teiu".into())
        .await
        .unwrap()
}

async fn run(session: &OracleSession, sql: &str) {
    session.execute(sql, 100, &mut |_| {}).await.unwrap();
}

async fn value(session: &OracleSession, sql: &str) -> String {
    let mut found = String::new();
    session
        .execute(sql, 100, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                found = rows[0][0].clone().unwrap_or_default();
            }
        })
        .await
        .unwrap();
    found
}

fn suffix() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_uppercase()
}

/// A table of one test, `id` being its primary key.
struct Table {
    session: OracleSession,
    name: String,
}

impl Table {
    async fn new() -> Self {
        let session = writable().await;
        let name = format!("IMP_{}", suffix());
        run(
            &session,
            &format!(
                "CREATE TABLE {name} (id NUMBER PRIMARY KEY, note VARCHAR2(100) DEFAULT 'none', \
                 day DATE, at TIMESTAMP, data RAW(16), body CLOB, flag NUMBER(1))"
            ),
        )
        .await;
        Self { session, name }
    }

    async fn count(&self) -> String {
        value(
            &self.session,
            &format!("SELECT COUNT(*) FROM {}", self.name),
        )
        .await
    }

    async fn drop_it(self) {
        run(&self.session, &format!("DROP TABLE {} PURGE", self.name)).await;
    }

    fn csv(&self, text: &str) -> ImportData {
        ImportData::Rows {
            schema: "TEIU".into(),
            table: self.name.clone(),
            rows: parse_csv(text).unwrap(),
        }
    }

    fn script(&self, sql: &str) -> ImportData {
        ImportData::Script(statements(&sql.replace("{t}", &self.name)).unwrap())
    }
}

async fn import(session: &OracleSession, data: &ImportData) -> Result<Imported, DbError> {
    let (_keep, cancel) = watch::channel(false);
    session.import(data, cancel).await
}

#[tokio::test]
async fn imports_csv_values_of_common_types() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let body = "x".repeat(40_000);
    let data = table.csv(&format!(
        "id,note,day,at,data,body,flag\n1,,2024-02-03,2024-02-03T04:05:06.5,0aff,{body},true\n"
    ));

    // Act
    import(&table.session, &data).await.unwrap();

    // Assert
    let sql = format!(
        "SELECT NVL(note, 'null') || '|' || TO_CHAR(day, 'YYYY-MM-DD') || '|' || \
         TO_CHAR(at, 'HH24:MI:SS.FF1') || '|' || RAWTOHEX(data) || '|' || LENGTH(body) || '|' || \
         flag FROM {}",
        table.name
    );
    assert_eq!(
        value(&table.session, &sql).await,
        "null|2024-02-03|04:05:06.5|0AFF|40000|1"
    );
    table.drop_it().await;
}

#[tokio::test]
async fn gives_a_missing_json_key_the_columns_default() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = ImportData::Rows {
        schema: "TEIU".into(),
        table: table.name.clone(),
        rows: parse_json(r#"[{"id":1,"note":"a"},{"id":2},{"id":3,"note":null}]"#).unwrap(),
    };

    // Act
    import(&table.session, &data).await.unwrap();

    // Assert
    let sql = format!(
        "SELECT LISTAGG(NVL(note, 'null'), ',') WITHIN GROUP (ORDER BY id) FROM {}",
        table.name
    );
    assert_eq!(value(&table.session, &sql).await, "a,none,null");
    table.drop_it().await;
}

#[tokio::test]
async fn keeps_no_row_of_a_file_that_fails() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let rows: String = (1..=600).map(|id| format!("{id}\n")).collect();
    let data = table.csv(&format!("id\n{rows}1\n"));

    // Act
    let error = import(&table.session, &data).await.unwrap_err();

    // Assert
    assert_eq!(
        (table.count().await, error.values.detail_args),
        ("0".to_owned(), vec!["501".to_owned(), "601".to_owned()])
    );
    table.drop_it().await;
}

#[tokio::test]
async fn counts_the_rows_a_script_inserts() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = table.script(
        "INSERT INTO {t} (id) VALUES (1);\nBEGIN NULL; END;\n/\nUPDATE {t} SET note = 'b' WHERE id = 1;",
    );

    // Act
    let done = import(&table.session, &data).await.unwrap();

    // Assert
    assert_eq!(
        done,
        Imported {
            rows: 1,
            statements: 3
        }
    );
    table.drop_it().await;
}

#[tokio::test]
async fn rolls_back_a_script_of_writes_that_fails() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = table.script("INSERT INTO {t} (id) VALUES (1);\nINSERT INTO {t} (id) VALUES (1);");

    // Act
    let error = import(&table.session, &data).await.unwrap_err();

    // Assert
    assert_eq!(
        (table.count().await, error.values.partial, error.line),
        ("0".to_owned(), false, Some(2))
    );
    table.drop_it().await;
}

#[tokio::test]
async fn says_up_to_where_a_script_with_ddl_was_kept() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = table.script(
        "INSERT INTO {t} (id) VALUES (1);\nCOMMENT ON TABLE {t} IS 'x';\n\
         INSERT INTO {t} (id) VALUES (2);\nINSERT INTO {t} (id) VALUES (2);",
    );

    // Act
    let error = import(&table.session, &data).await.unwrap_err();

    // Assert
    assert_eq!(
        (table.count().await, error.values.detail_args),
        ("1".to_owned(), vec!["2".to_owned()])
    );
    table.drop_it().await;
}

#[tokio::test]
async fn says_that_a_block_which_commits_was_kept() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = table.script(
        "BEGIN INSERT INTO {t} (id) VALUES (1); COMMIT; END;\n/\nINSERT INTO {t} (id) VALUES (1);",
    );

    // Act
    let error = import(&table.session, &data).await.unwrap_err();

    // Assert
    assert_eq!(
        (table.count().await, error.values.partial),
        ("1".to_owned(), true)
    );
    table.drop_it().await;
}

#[tokio::test]
async fn does_not_call_a_failed_first_ddl_partial() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data = table.script("CREATE TABLE {t} (n NUMBER);");

    // Act
    let error = import(&table.session, &data).await.unwrap_err();

    // Assert
    assert!(!error.values.partial);
    table.drop_it().await;
}

#[tokio::test]
async fn refuses_to_import_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let session = read_only().await;

    // Act
    let error = import(&session, &table.csv("id\n1\n")).await.unwrap_err();

    // Assert
    assert_eq!(
        (error.kind, table.count().await),
        (ErrorKind::ReadOnly, "0".to_owned())
    );
    table.drop_it().await;
}

#[tokio::test]
async fn keeps_nothing_of_a_cancelled_import() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let data =
        table.script("INSERT INTO {t} (id) VALUES (1);\nBEGIN DBMS_SESSION.SLEEP(20); END;\n/");
    let (cancel, cancelled) = watch::channel(false);
    let stop = async {
        tokio::time::sleep(Duration::from_secs(2)).await;
        cancel.send(true).unwrap();
    };

    // Act
    let (result, ()) = tokio::join!(table.session.import(&data, cancelled), stop);

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, table.count().await),
        (ErrorKind::Cancelled, "0".to_owned())
    );
    table.drop_it().await;
}

async fn explain(session: &OracleSession, sql: &str) -> Result<serde_json::Value, DbError> {
    session.explain(sql, &mut |_| {}).await
}

#[tokio::test]
async fn measures_the_plan_of_a_query() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    run(
        &table.session,
        &format!("INSERT INTO {} (id) VALUES (1);\nCOMMIT", table.name),
    )
    .await;
    let sql = format!("SELECT * FROM {} WHERE note = 'none'", table.name);

    // Act
    let plan = explain(&table.session, &sql).await.unwrap();

    // Assert
    let scan = plan["oracle"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["operation"] == "TABLE ACCESS")
        .unwrap();
    assert_eq!(
        (&plan["oracle"]["estimated"], scan["actualRows"].as_f64()),
        (&serde_json::Value::Null, Some(1.0))
    );
    table.drop_it().await;
}

#[tokio::test]
async fn does_not_run_a_delete_to_explain_it() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    run(
        &table.session,
        &format!("INSERT INTO {} (id) VALUES (1);\nCOMMIT", table.name),
    )
    .await;

    // Act
    let plan = explain(&table.session, &format!("DELETE FROM {}", table.name))
        .await
        .unwrap();

    // Assert
    assert_eq!(
        (plan["oracle"]["estimated"].as_str(), table.count().await),
        (Some("write"), "1".to_owned())
    );
    table.drop_it().await;
}

#[tokio::test]
async fn estimates_a_query_that_calls_a_users_function() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let function = format!("F_{}", suffix());
    run(
        &table.session,
        &format!(
            "CREATE FUNCTION {function} RETURN NUMBER IS PRAGMA AUTONOMOUS_TRANSACTION; \
             BEGIN INSERT INTO {} (id) VALUES (9); COMMIT; RETURN 1; END;",
            table.name
        ),
    )
    .await;

    // Act
    let plan = explain(&table.session, &format!("SELECT {function} FROM dual"))
        .await
        .unwrap();

    // Assert
    assert_eq!(
        (plan["oracle"]["estimated"].as_str(), table.count().await),
        (Some("refused"), "0".to_owned())
    );
    run(&table.session, &format!("DROP FUNCTION {function}")).await;
    table.drop_it().await;
}

#[tokio::test]
async fn explains_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let plan = explain(&session, "SELECT * FROM dual").await.unwrap();

    // Assert
    assert!(
        plan["oracle"]["steps"]
            .as_array()
            .is_some_and(|s| !s.is_empty())
    );
}

#[tokio::test]
async fn does_not_explain_a_write_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let table = Table::new().await;
    let session = read_only().await;

    // Act
    let error = explain(&session, &format!("DELETE FROM {}", table.name))
        .await
        .unwrap_err();

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
    table.drop_it().await;
}

/// A user that may only sign in, dropped when the test ends.
struct Visitor {
    owner: OracleSession,
    name: String,
}

impl Visitor {
    async fn new() -> Self {
        let owner = writable().await;
        let name = format!("V_{}", suffix());
        run(
            &owner,
            &format!("CREATE USER {name} IDENTIFIED BY visitor1;\nGRANT CREATE SESSION TO {name}"),
        )
        .await;
        Self { owner, name }
    }

    async fn connect(&self) -> OracleSession {
        OracleSession::connect(profile(&self.name), "visitor1".into())
            .await
            .unwrap()
    }

    async fn drop_it(self, session: OracleSession) {
        drop(session);
        for _ in 0..20 {
            let dropped = self
                .owner
                .execute(&format!("DROP USER {}", self.name), 1, &mut |_| {})
                .await;
            if dropped.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("the user {} was not dropped", self.name);
    }
}

#[tokio::test]
async fn estimates_for_a_user_who_may_not_read_the_measured_figures() {
    need_server!();
    // Arrange
    let visitor = Visitor::new().await;
    let session = visitor.connect().await;

    // Act
    let plan = explain(&session, "SELECT * FROM dual").await.unwrap();

    // Assert
    assert_eq!(plan["oracle"]["estimated"].as_str(), Some("privilege"));
    visitor.drop_it(session).await;
}

#[tokio::test]
async fn says_that_the_statistics_need_a_privilege() {
    need_server!();
    // Arrange
    let visitor = Visitor::new().await;
    let session = visitor.connect().await;

    // Act
    let snapshot = session.statement_stats().await.unwrap();

    // Assert
    assert!(matches!(snapshot, StatsSnapshot::NoPrivilege));
    visitor.drop_it(session).await;
}

#[tokio::test]
async fn reports_a_statement_that_ran() {
    need_server!();
    // Arrange
    let session = writable().await;
    let marker = format!("M_{}", suffix());
    run(&session, &format!("SELECT 1 AS {marker} FROM dual")).await;

    // Act
    let snapshot = session.statement_stats().await.unwrap();

    // Assert
    let StatsSnapshot::Ready { statements, .. } = snapshot else {
        panic!("no statistics");
    };
    let ran = statements.iter().find(|s| s.query.contains(&marker));
    assert_eq!(ran.map(|s| s.calls), Some(1));
}
