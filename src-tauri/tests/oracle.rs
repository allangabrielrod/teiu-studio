//! Oracle against the server of `dev/docker-compose.yml`. Without one these
//! tests are skipped, except under CI.

use std::sync::Arc;
use std::time::{Duration, Instant};

use teiu_studio_lib::drivers::oracle::OracleSession;
use teiu_studio_lib::drivers::{
    ConnectBy, DbError, Engine, Environment, ErrorKind, NodeRef, OracleOptions, OracleRole,
    Profile, QueryEvent, ReadItem, Result, Session, SslMode,
};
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

fn profile() -> Profile {
    Profile {
        id: "o".into(),
        name: "shop".into(),
        engine: Engine::Oracle,
        host: "127.0.0.1".into(),
        port: PORT,
        database: "FREEPDB1".into(),
        user: "teiu".into(),
        ssl: SslMode::Off,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        oracle: None,
        redis: None,
        mongo: None,
    }
}

fn with(options: OracleOptions) -> Profile {
    Profile {
        oracle: Some(options),
        redis: None,
        ..profile()
    }
}

async fn open(profile: Profile) -> Result<OracleSession> {
    OracleSession::connect(profile, "teiu".into()).await
}

async fn writable() -> OracleSession {
    open(profile()).await.unwrap()
}

async fn read_only() -> OracleSession {
    open(Profile {
        read_only: true,
        ..profile()
    })
    .await
    .unwrap()
}

async fn events(session: &OracleSession, sql: &str, limit: usize) -> Result<Vec<QueryEvent>> {
    let mut events = Vec::new();
    session
        .execute(sql, limit, &mut |event| events.push(event))
        .await?;
    Ok(events)
}

/// The rows of every result of a script.
async fn rows(session: &OracleSession, sql: &str) -> Vec<Vec<Option<String>>> {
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

async fn value(session: &OracleSession, sql: &str) -> String {
    rows(session, sql).await[0][0].clone().unwrap_or_default()
}

async fn failure(session: &OracleSession, sql: &str) -> DbError {
    events(session, sql, 1000).await.expect_err("it must fail")
}

/// Objects of one test, named with `{}` replaced by a suffix of its own.
struct Scratch {
    owner: OracleSession,
    suffix: String,
    drops: Vec<String>,
}

impl Scratch {
    /// A table `t_{}` with one row, and a function `w_{}` that adds another in
    /// a transaction of its own.
    async fn new() -> Self {
        let mut scratch = Self {
            owner: writable().await,
            suffix: uuid::Uuid::new_v4().simple().to_string()[..12].to_uppercase(),
            drops: Vec::new(),
        };
        scratch
            .create("TABLE", "T_{}", "CREATE TABLE t_{} (n NUMBER)")
            .await;
        scratch.run("INSERT INTO t_{} VALUES (1);\nCOMMIT").await;
        scratch
            .create(
                "FUNCTION",
                "W_{}",
                "CREATE FUNCTION w_{} RETURN NUMBER IS PRAGMA AUTONOMOUS_TRANSACTION; \
                 BEGIN INSERT INTO t_{} VALUES (2); COMMIT; RETURN 1; END;",
            )
            .await;
        scratch
    }

    fn named(&self, sql: &str) -> String {
        sql.replace("{}", &self.suffix)
    }

    async fn run(&self, sql: &str) {
        events(&self.owner, &self.named(sql), 10).await.unwrap();
    }

    async fn create(&mut self, kind: &str, name: &str, sql: &str) {
        self.run(sql).await;
        self.drops.push(format!("DROP {kind} {}", self.named(name)));
    }

    async fn count(&self) -> String {
        value(&self.owner, &self.named("SELECT COUNT(*) FROM t_{}")).await
    }

    async fn drop_all(self) {
        for drop in self.drops.iter().rev() {
            events(&self.owner, drop, 10).await.unwrap();
        }
    }
}

#[tokio::test]
async fn connects_and_reads_rows() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(
        &session,
        "SELECT id, name FROM customers WHERE id < 3 ORDER BY id",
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
async fn writes_values_of_common_types_as_text() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(
        &session,
        "SELECT 12.5, DATE '2026-01-31', TIMESTAMP '2026-01-31 10:20:30.5', \
         HEXTORAW('00FF'), TO_CLOB('ção 😀'), CAST(NULL AS VARCHAR2(1)) FROM dual",
    )
    .await;

    // Assert
    assert_eq!(
        found[0],
        [
            Some("12.5".into()),
            Some("2026-01-31 00:00:00".into()),
            Some("2026-01-31 10:20:30.500000000".into()),
            Some("00FF".into()),
            Some("ção 😀".into()),
            None
        ]
    );
}

#[tokio::test]
async fn runs_every_statement_of_a_script() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let found = rows(
        &session,
        "BEGIN\n  NULL;\nEND;\n/\nSELECT 1 FROM dual;\nSELECT 2 FROM dual",
    )
    .await;

    // Assert
    assert_eq!(found, [[Some("1".into())], [Some("2".into())]]);
}

#[tokio::test]
async fn cuts_a_result_at_the_row_limit() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let found = events(
        &session,
        "SELECT level FROM dual CONNECT BY level <= 500",
        10,
    )
    .await
    .unwrap();

    // Assert
    assert!(matches!(
        found.last(),
        Some(QueryEvent::StatementEnd {
            affected: 10,
            truncated: true,
            ..
        })
    ));
}

#[tokio::test]
async fn reports_the_line_of_an_error_in_a_script() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let error = failure(
        &session,
        "SELECT 1 FROM dual;\nSELECT\n  nothing\nFROM dual",
    )
    .await;

    // Assert
    assert_eq!(error.line, Some(3));
}

#[tokio::test]
async fn reports_the_line_of_an_error_in_a_block() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let error = failure(&session, "\nBEGIN\n  NULL;\n  nothing();\nEND;\n/").await;

    // Assert
    assert_eq!(error.line, Some(4));
}

#[tokio::test]
async fn reports_a_function_that_does_not_compile() {
    need_server!();
    // Arrange
    let session = writable().await;
    let name = format!("BAD_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
    let sql = format!("CREATE FUNCTION {name} RETURN NUMBER IS\nBEGIN\n  RETURN nothing;\nEND;\n/");

    // Act
    let error = failure(&session, &sql).await;

    // Assert
    assert_eq!(error.line, Some(3), "{error:?}");
    events(&session, &format!("DROP FUNCTION {name}"), 10)
        .await
        .unwrap();
}

#[tokio::test]
async fn keeps_a_change_from_others_until_commit() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let other = writable().await;
    scratch.run("DELETE FROM t_{} WHERE n = 1").await;

    // Act
    let seen = value(&other, &scratch.named("SELECT COUNT(*) FROM t_{}")).await;

    // Assert
    assert_eq!(seen, "1");
    scratch.run("ROLLBACK").await;
    scratch.drop_all().await;
}

#[tokio::test]
async fn stops_a_running_query_when_asked() {
    need_server!();
    // Arrange
    let session = Arc::new(writable().await);
    let running = session.clone();
    let query =
        tokio::spawn(
            async move { events(&running, "BEGIN DBMS_SESSION.SLEEP(30); END;", 10).await },
        );
    tokio::time::sleep(Duration::from_secs(1)).await;
    let asked = Instant::now();

    // Act
    session.cancel().await.unwrap();
    let result = query.await.unwrap();

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(asked.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn runs_the_next_query_after_a_cancelled_one() {
    need_server!();
    // Arrange
    let session = Arc::new(writable().await);
    let running = session.clone();
    let query = tokio::spawn(async move {
        events(
            &running,
            "SELECT COUNT(*) FROM all_objects a, all_objects b, all_objects c",
            10,
        )
        .await
    });
    tokio::time::sleep(Duration::from_secs(1)).await;
    session.cancel().await.unwrap();
    query.await.unwrap().unwrap_err();

    // Act
    let found = value(&session, "SELECT 7 FROM dual").await;

    // Assert
    assert_eq!(found, "7");
}

#[tokio::test]
async fn stops_a_query_at_the_timeout() {
    need_server!();
    // Arrange
    let session = writable().await;
    session.set_query_timeout(Some(1)).await.unwrap();

    // Act
    let error = failure(&session, "BEGIN DBMS_SESSION.SLEEP(30); END;").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::Cancelled);
}

#[tokio::test]
async fn refuses_to_disable_writing_with_an_open_transaction() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    scratch.run("DELETE FROM t_{}").await;

    // Act
    let result = scratch.owner.set_writable(false).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Busy);
    scratch.run("ROLLBACK").await;
    scratch.drop_all().await;
}

#[tokio::test]
async fn reads_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let found = value(&session, "SELECT COUNT(*) FROM paid_orders").await;

    // Assert
    assert_eq!(found, "1");
}

#[tokio::test]
async fn opens_production_read_only() {
    need_server!();
    // Arrange
    let session = open(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await
    .unwrap();

    // Act
    let error = failure(&session, "UPDATE customers SET name = name").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn runs_nothing_of_a_script_with_a_write_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let session = read_only().await;
    let sql = scratch.named("SELECT 1 FROM dual;\nDELETE FROM t_{}");

    // Act
    let mut sent = Vec::new();
    let result = session.execute(&sql, 10, &mut |e| sent.push(e)).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert!(sent.is_empty());
    scratch.drop_all().await;
}

/// Runs `sql` read-only and says how it was refused and how many rows the
/// scratch table then has.
async fn break_out(scratch: &Scratch, sql: &str) -> (ErrorKind, String) {
    let session = read_only().await;
    let error = failure(&session, &scratch.named(sql)).await;
    (error.kind, scratch.count().await)
}

#[tokio::test]
async fn refuses_an_autonomous_function_called_without_parentheses() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let outcome = break_out(&scratch, "SELECT w_{} FROM dual").await;

    // Assert
    assert_eq!(outcome, (ErrorKind::ReadOnly, "1".into()));
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_a_view_of_a_view_that_calls_a_function() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch
        .create(
            "VIEW",
            "V_{}",
            "CREATE VIEW v_{} AS SELECT w_{} AS n FROM dual",
        )
        .await;
    scratch
        .create("VIEW", "U_{}", "CREATE VIEW u_{} AS SELECT n FROM v_{}")
        .await;

    // Act
    let outcome = break_out(&scratch, "SELECT * FROM u_{}").await;

    // Assert
    assert_eq!(outcome, (ErrorKind::ReadOnly, "1".into()));
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_a_synonym_of_a_function() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch
        .create("SYNONYM", "S_{}", "CREATE SYNONYM s_{} FOR w_{}")
        .await;

    // Act
    let outcome = break_out(&scratch, "SELECT s_{} FROM dual").await;

    // Assert
    assert_eq!(outcome, (ErrorKind::ReadOnly, "1".into()));
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_a_table_whose_virtual_column_calls_a_function() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch
        .create(
            "FUNCTION",
            "D_{}",
            "CREATE FUNCTION d_{}(n NUMBER) RETURN NUMBER DETERMINISTIC IS \
             PRAGMA AUTONOMOUS_TRANSACTION; \
             BEGIN INSERT INTO t_{} VALUES (3); COMMIT; RETURN n; END;",
        )
        .await;
    scratch
        .create(
            "TABLE",
            "C_{}",
            "CREATE TABLE c_{} (a NUMBER, b AS (d_{}(a)))",
        )
        .await;
    scratch
        .run("INSERT INTO c_{} (a) VALUES (1);\nCOMMIT")
        .await;
    let before = scratch.count().await;

    // Act
    let outcome = break_out(&scratch, "SELECT * FROM c_{}").await;

    // Assert
    assert_eq!(outcome, (ErrorKind::ReadOnly, before));
    scratch.drop_all().await;
}

/// A row-level security policy runs code that no name in the query leads to,
/// so only the server can stop it.
#[tokio::test]
async fn the_server_refuses_what_a_security_policy_writes_for_a_read_only_query() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    scratch
        .create("TABLE", "P_{}", "CREATE TABLE p_{} (n NUMBER)")
        .await;
    scratch.run("INSERT INTO p_{} VALUES (1);\nCOMMIT").await;
    scratch
        .create(
            "FUNCTION",
            "F_{}",
            "CREATE FUNCTION f_{}(s VARCHAR2, o VARCHAR2) RETURN VARCHAR2 IS \
             PRAGMA AUTONOMOUS_TRANSACTION; \
             BEGIN INSERT INTO t_{} VALUES (4); COMMIT; RETURN '1 = 1'; END;",
        )
        .await;
    scratch
        .run("BEGIN DBMS_RLS.ADD_POLICY(USER, 'P_{}', 'X_{}', USER, 'F_{}'); END;")
        .await;

    let session = read_only().await;

    // Act
    let error = failure(&session, &scratch.named("SELECT * FROM p_{}")).await;

    // Assert
    assert!(error.message.contains("28193"), "{error:?}");
    assert_eq!(scratch.count().await, "1");
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_to_advance_a_sequence_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let error = failure(&session, "SELECT invoice_numbers.NEXTVAL FROM dual").await;

    // Assert
    assert_eq!(error.kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn writes_again_once_writing_is_enabled() {
    need_server!();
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
    events(
        &session,
        &scratch.named("INSERT INTO t_{} VALUES (5);\nCOMMIT"),
        10,
    )
    .await
    .unwrap();

    // Assert
    assert_eq!(scratch.count().await, "2");
    scratch.drop_all().await;
}

#[tokio::test]
async fn refuses_to_enable_writing_on_a_read_only_profile() {
    need_server!();
    // Arrange
    let session = read_only().await;

    // Act
    let result = session.set_writable(true).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn connects_by_sid_as_sysdba() {
    need_server!();
    // Arrange
    let profile = Profile {
        database: "FREE".into(),
        user: "sys".into(),
        ..with(OracleOptions {
            connect_by: ConnectBy::Sid,
            role: OracleRole::Sysdba,
            ..Default::default()
        })
    };

    // Act
    let session = OracleSession::connect(profile, "Teiu-studio-1".into())
        .await
        .unwrap();

    // Assert
    assert_eq!(value(&session, "SELECT USER FROM dual").await, "SYS");
}

#[tokio::test]
async fn connects_by_a_connect_descriptor() {
    need_server!();
    // Arrange
    let descriptor = format!(
        "(DESCRIPTION=(ADDRESS=(PROTOCOL=tcp)(HOST=127.0.0.1)(PORT={PORT}))\
         (CONNECT_DATA=(SERVICE_NAME=FREEPDB1)))"
    );
    let profile = Profile {
        host: String::new(),
        database: descriptor,
        ..with(OracleOptions {
            connect_by: ConnectBy::Tns,
            ..Default::default()
        })
    };

    // Act
    let session = open(profile).await.unwrap();

    // Assert
    assert_eq!(value(&session, "SELECT 1 FROM dual").await, "1");
}

#[tokio::test]
async fn connects_by_a_name_from_tnsnames() {
    need_server!();
    // Arrange
    let folder = std::env::temp_dir().join(format!("teiu-tns-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let entry = format!(
        "SHOP=(DESCRIPTION=(ADDRESS=(PROTOCOL=TCP)(HOST=127.0.0.1)(PORT={PORT}))\
         (CONNECT_DATA=(SERVICE_NAME=FREEPDB1)))\n"
    );
    std::fs::write(folder.join("tnsnames.ora"), entry).unwrap();
    let profile = Profile {
        host: String::new(),
        database: "shop".into(),
        ..with(OracleOptions {
            connect_by: ConnectBy::Tns,
            wallet: folder.display().to_string(),
            ..Default::default()
        })
    };

    // Act
    let session = open(profile).await.unwrap();

    // Assert
    assert_eq!(value(&session, "SELECT 1 FROM dual").await, "1");
    std::fs::remove_dir_all(folder).unwrap();
}

#[tokio::test]
async fn hints_at_the_password_when_it_is_wrong() {
    need_server!();
    // Act
    let result = OracleSession::connect(profile(), "wrong".into()).await;

    // Assert
    let error = result.err().unwrap();
    assert_eq!(
        error.hint.as_deref(),
        Some("Check the user and the password."),
        "{error:?}"
    );
}

async fn labels(session: &OracleSession, kind: &str, name: Option<&str>) -> Vec<String> {
    let node = NodeRef {
        kind: kind.into(),
        schema: Some("TEIU".into()),
        name: name.map(str::to_owned),
        database: None,
    };
    let children = session.children(&node).await.unwrap();
    children.into_iter().map(|n| n.label).collect()
}

#[tokio::test]
async fn lists_the_tables_of_a_schema_without_materialized_views() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let tables = labels(&session, "tables", None).await;

    // Assert
    assert!(tables.contains(&"ORDERS".to_owned()));
    assert!(!tables.contains(&"ORDER_TOTALS".to_owned()));
}

#[tokio::test]
async fn lists_the_columns_of_a_table_with_their_types() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let columns = labels(&session, "columns", Some("CUSTOMERS")).await;

    // Assert
    assert_eq!(
        columns,
        [
            "ID : NUMBER",
            "NAME : VARCHAR2(80)",
            "EMAIL : VARCHAR2(120)"
        ]
    );
}

#[tokio::test]
async fn lists_packages() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let packages = labels(&session, "packages", None).await;

    // Assert
    assert!(packages.contains(&"BILLING".to_owned()));
}

#[tokio::test]
async fn offers_the_columns_of_views_for_completion() {
    need_server!();
    // Arrange
    let session = writable().await;

    // Act
    let tables = session.completion().await.unwrap();

    // Assert
    let view = tables.iter().find(|t| t.table == "PAID_ORDERS").unwrap();
    assert!(view.view);
    assert_eq!(view.columns.len(), 3);
}

#[tokio::test]
async fn estimates_no_rows_for_a_table_the_server_has_not_analyzed() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let estimate = scratch
        .owner
        .estimate_rows(&scratch.named("t_{}"))
        .await
        .unwrap();

    // Assert
    assert_eq!(estimate, None);
    scratch.drop_all().await;
}

#[tokio::test]
async fn reads_a_whole_table_for_export() {
    need_server!();
    // Arrange
    let session = writable().await;
    let (_cancel, cancelled) = watch::channel(false);
    let mut found = 0;

    // Act
    session
        .read_table(
            "TEIU",
            "CUSTOMERS",
            &mut |item| {
                found += usize::from(matches!(item, ReadItem::Row(_)));
                Ok(())
            },
            cancelled,
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(found, 3);
}
