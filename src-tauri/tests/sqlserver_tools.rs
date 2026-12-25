//! Import, planner and profiler of SQL Server, against the server of
//! `dev/docker-compose.yml`.

use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::sqlserver_import::statements;
use teiu_studio_lib::drivers::{
    Engine, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode, StatsSnapshot,
};
use teiu_studio_lib::import::{self, ImportData, Imported};
use tokio::sync::watch;

mod sqlserver_server;

/// Passes the test without running it when there is no server.
macro_rules! need_server {
    () => {
        if !sqlserver_server::available() {
            return;
        }
    };
}

fn profile() -> Profile {
    Profile {
        id: "s".into(),
        name: "shop".into(),
        engine: Engine::SqlServer,
        host: "127.0.0.1".into(),
        port: 51433,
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

async fn open(profile: Profile, password: &str) -> SqlServerSession {
    SqlServerSession::connect(profile, password.into())
        .await
        .unwrap()
}

async fn writable() -> SqlServerSession {
    open(profile(), "teiu").await
}

async fn read_only() -> SqlServerSession {
    let profile = Profile {
        read_only: true,
        ..profile()
    };
    open(profile, "teiu").await
}

async fn run(session: &SqlServerSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut found = Vec::new();
    session
        .execute(sql, 1000, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                found.extend(rows);
            }
        })
        .await
        .unwrap();
    found
}

async fn value(session: &SqlServerSession, sql: &str) -> String {
    run(session, sql).await[0][0].clone().unwrap_or_default()
}

fn unique(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

/// A table of its own for one test, dropped when the test asks.
struct Scratch {
    owner: SqlServerSession,
    name: String,
}

impl Scratch {
    async fn new(columns: &str) -> Self {
        let owner = writable().await;
        let name = unique("tools");
        run(&owner, &format!("CREATE TABLE dbo.{name} ({columns})")).await;
        Self { owner, name }
    }

    async fn count(&self) -> String {
        value(
            &self.owner,
            &format!("SELECT COUNT(*) FROM dbo.{}", self.name),
        )
        .await
    }

    async fn drop_table(self) {
        run(&self.owner, &format!("DROP TABLE dbo.{}", self.name)).await;
    }
}

async fn import(
    session: &SqlServerSession,
    data: ImportData,
) -> teiu_studio_lib::drivers::Result<Imported> {
    let (_cancel, cancelled) = watch::channel(false);
    session.import(&data, cancelled).await
}

fn csv(table: &str, text: &str) -> ImportData {
    ImportData::Rows {
        schema: "dbo".into(),
        table: table.into(),
        rows: import::parse_csv(text).unwrap(),
    }
}

fn script(sql: &str) -> ImportData {
    ImportData::Script(statements(sql).unwrap())
}

#[tokio::test]
async fn imports_values_of_the_column_types() {
    need_server!();

    // Arrange
    let table = Scratch::new(
        "n int, price decimal(10,2), at datetime, ok bit, data varbinary(4), name nvarchar(20)",
    )
    .await;
    let data = csv(
        &table.name,
        "n,price,at,ok,data,name\n7,1.50,2024-02-29 13:45:00.123,true,0x0AFF,O'Hara 漢\n",
    );

    // Act
    import(&table.owner, data).await.unwrap();

    // Assert
    let found = run(&table.owner, &format!("SELECT * FROM dbo.{}", table.name)).await;
    let expected = [
        "7",
        "1.50",
        "2024-02-29 13:45:00.123",
        "1",
        "0x0AFF",
        "O'Hara 漢",
    ]
    .map(|v| Some(v.to_owned()));
    assert_eq!(found, [expected.to_vec()]);
    table.drop_table().await;
}

#[tokio::test]
async fn imports_identity_values_given_by_the_file() {
    need_server!();

    // Arrange
    let table = Scratch::new("id int IDENTITY, n int").await;

    // Act
    import(&table.owner, csv(&table.name, "id,n\n41,1\n"))
        .await
        .unwrap();

    // Assert
    let id = value(&table.owner, &format!("SELECT id FROM dbo.{}", table.name)).await;
    assert_eq!(id, "41");
    table.drop_table().await;
}

#[tokio::test]
async fn keeps_no_row_when_one_does_not_fit() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let text = format!("n\n{}x\n", "1\n".repeat(600));

    // Act
    let result = import(&table.owner, csv(&table.name, &text)).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(table.count().await, "0");
    table.drop_table().await;
}

#[tokio::test]
async fn refuses_empty_text_for_a_number() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;

    // Act
    let result = import(&table.owner, csv(&table.name, "n\n\"\"\n")).await;

    // Assert
    assert!(result.is_err());
    table.drop_table().await;
}

#[tokio::test]
async fn refuses_characters_the_column_cannot_store() {
    need_server!();

    // Arrange
    let table = Scratch::new("name varchar(10) COLLATE Latin1_General_CI_AS").await;

    // Act
    let result = import(&table.owner, csv(&table.name, "name\nação\n漢\n")).await;

    // Assert
    assert_eq!(result.unwrap_err().values.args, ["name"]);
    table.drop_table().await;
}

#[tokio::test]
async fn runs_every_batch_of_a_script_and_repeats_one() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let sql = format!("INSERT INTO dbo.{} VALUES (1)\nGO 3", table.name);

    // Act
    let done = import(&table.owner, script(&sql)).await.unwrap();

    // Assert
    assert_eq!(done.rows, 3);
    table.drop_table().await;
}

#[tokio::test]
async fn undoes_the_ddl_of_a_script_that_fails() {
    need_server!();

    // Arrange
    let session = writable().await;
    let name = unique("tools");
    let sql = format!("CREATE TABLE dbo.{name} (n int)\nGO\nSELECT 1/0");

    // Act
    let result = import(&session, script(&sql)).await;

    // Assert
    assert!(!result.unwrap_err().values.partial);
    let found = value(&session, &format!("SELECT OBJECT_ID('dbo.{name}')")).await;
    assert_eq!(found, "");
}

#[tokio::test]
async fn says_which_line_of_the_file_failed() {
    need_server!();

    // Arrange
    let session = writable().await;

    // Act
    let result = import(&session, script("SELECT 1\nGO\n\nSELECT 1/0")).await;

    // Assert
    assert_eq!(result.unwrap_err().line, Some(4));
}

#[tokio::test]
async fn says_when_dynamic_text_committed_before_a_failure() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let sql = format!(
        "INSERT INTO dbo.{} VALUES (1)\nGO\nEXEC('COMMIT'); SELECT 1/0",
        table.name
    );

    // Act
    let result = import(&table.owner, script(&sql)).await;

    // Assert
    assert!(result.unwrap_err().values.partial);
    table.drop_table().await;
}

#[tokio::test]
async fn says_when_dynamic_text_ended_the_transaction() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let sql = format!(
        "INSERT INTO dbo.{0} VALUES (1)\nGO\nEXEC('COMMIT')\nGO\nINSERT INTO dbo.{0} VALUES (2)",
        table.name
    );

    // Act
    let result = import(&table.owner, script(&sql)).await;

    // Assert
    assert!(result.unwrap_err().values.partial);
    assert_eq!(table.count().await, "1");
    table.drop_table().await;
}

#[tokio::test]
async fn does_not_import_on_a_read_only_connection() {
    need_server!();

    // Arrange
    let session = read_only().await;

    // Act
    let result = import(&session, script("SELECT 1")).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_import_once_cancelled() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let (cancel, cancelled) = watch::channel(false);
    let data = script(&format!(
        "INSERT INTO dbo.{} VALUES (1)\nGO\nWAITFOR DELAY '00:00:20'",
        table.name
    ));
    let stop = async {
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        cancel.send(true).unwrap();
    };

    // Act
    let (result, ()) = tokio::join!(table.owner.import(&data, cancelled), stop);

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(table.count().await, "0");
    table.drop_table().await;
}

async fn explain(
    session: &SqlServerSession,
    sql: &str,
) -> teiu_studio_lib::drivers::Result<serde_json::Value> {
    session.explain(sql, &mut |_| {}).await
}

#[tokio::test]
async fn measures_a_query() {
    need_server!();

    // Arrange
    let session = writable().await;

    // Act
    let plan = explain(&session, "SELECT * FROM dbo.customers")
        .await
        .unwrap();

    // Assert
    let xml = plan["sqlserver"]["xml"].as_str().unwrap();
    assert!(xml.contains("ActualRows="), "{xml}");
}

#[tokio::test]
async fn only_estimates_the_plan_of_a_write() {
    need_server!();

    // Arrange
    let session = writable().await;

    // Act
    let plan = explain(&session, "DELETE FROM dbo.orders").await.unwrap();

    // Assert
    assert_eq!(plan["sqlserver"]["estimated"], "write");
}

#[tokio::test]
async fn does_not_run_a_write_it_explains() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    run(
        &table.owner,
        &format!("INSERT INTO dbo.{} VALUES (1)", table.name),
    )
    .await;

    // Act
    explain(&table.owner, &format!("DELETE FROM dbo.{}", table.name))
        .await
        .unwrap();

    // Assert
    assert_eq!(table.count().await, "1");
    table.drop_table().await;
}

#[tokio::test]
async fn does_not_run_a_select_that_takes_a_sequence_number() {
    need_server!();

    // Arrange
    let session = writable().await;
    let name = unique("seq");
    run(
        &session,
        &format!("CREATE SEQUENCE dbo.{name} START WITH 1"),
    )
    .await;

    // Act
    explain(&session, &format!("SELECT NEXT VALUE FOR dbo.{name}"))
        .await
        .unwrap();

    // Assert
    let next = value(&session, &format!("SELECT NEXT VALUE FOR dbo.{name}")).await;
    assert_eq!(next, "1");
    run(&session, &format!("DROP SEQUENCE dbo.{name}")).await;
}

#[tokio::test]
async fn refuses_to_explain_two_statements() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let sql = format!("SELECT 1 FROM dbo.{0} DELETE FROM dbo.{0}", table.name);

    // Act
    let result = explain(&table.owner, &sql).await;

    // Assert
    assert!(result.is_err());
    table.drop_table().await;
}

#[tokio::test]
async fn explains_a_write_on_a_read_only_connection_without_running_it() {
    need_server!();

    // Arrange
    let session = read_only().await;

    // Act
    let result = explain(&session, "UPDATE dbo.orders SET total = 0").await;

    // Assert
    assert_eq!(result.unwrap()["sqlserver"]["estimated"], "write");
}

/// A login that may only read one database, made by `sa` and dropped by the test.
struct Limited {
    admin: SqlServerSession,
    name: String,
}

impl Limited {
    async fn new() -> Self {
        let admin = open(
            Profile {
                user: "sa".into(),
                ..profile()
            },
            "Teiu-studio-1",
        )
        .await;
        let name = unique("limited");
        run(
            &admin,
            &format!(
                "CREATE LOGIN {name} WITH PASSWORD = 'teiu', CHECK_POLICY = OFF;\n\
                 CREATE USER {name} FOR LOGIN {name};\n\
                 ALTER ROLE db_datareader ADD MEMBER {name}"
            ),
        )
        .await;
        Self { admin, name }
    }

    async fn connect(&self) -> SqlServerSession {
        let profile = Profile {
            user: self.name.clone(),
            ..profile()
        };
        open(profile, "teiu").await
    }

    async fn drop_login(self) {
        // The test's connections may still be closing.
        let name = &self.name;
        run(
            &self.admin,
            &format!(
                "DECLARE @kill nvarchar(max) = N'';\n\
                 SELECT @kill += N'KILL ' + CONVERT(nvarchar(10), session_id) + N';' \
                 FROM sys.dm_exec_sessions WHERE login_name = '{name}';\n\
                 BEGIN TRY EXEC(@kill) END TRY BEGIN CATCH END CATCH;\nDROP USER {name};\nDROP LOGIN {name}"
            ),
        )
        .await;
    }
}

#[tokio::test]
async fn says_that_showplan_permission_is_missing() {
    need_server!();

    // Arrange
    let user = Limited::new().await;
    let session = user.connect().await;

    // Act
    let result = explain(&session, "SELECT * FROM dbo.customers").await;

    // Assert
    let message = result.unwrap_err().message;
    assert!(message.contains("SHOWPLAN"), "{message}");
    drop(session);
    user.drop_login().await;
}

#[tokio::test]
async fn says_that_the_user_may_not_read_the_statistics() {
    need_server!();

    // Arrange
    let user = Limited::new().await;
    let session = user.connect().await;

    // Act
    let snapshot = session.statement_stats().await;

    // Assert
    assert!(
        matches!(snapshot, Ok(StatsSnapshot::NoPrivilege)),
        "{snapshot:?}"
    );
    drop(session);
    user.drop_login().await;
}

async fn found(session: &SqlServerSession, marker: &str) -> Vec<(i64, String)> {
    match session.statement_stats().await.unwrap() {
        StatsSnapshot::Ready { statements, .. } => statements
            .into_iter()
            .filter(|s| s.query.contains(marker))
            .map(|s| (s.calls, s.query))
            .collect(),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn counts_the_calls_of_a_statement() {
    need_server!();

    // Arrange
    let table = Scratch::new("n int").await;
    let sql = format!("SELECT n FROM dbo.{} WHERE n > 0 AND n < 9", table.name);
    run(&table.owner, &sql).await;
    run(&table.owner, &sql).await;

    // Act
    let statements = found(&table.owner, &table.name).await;

    // Assert
    let calls: i64 = statements
        .iter()
        .filter(|(_, query)| query.starts_with("SELECT"))
        .map(|(calls, _)| calls)
        .sum();
    assert_eq!(calls, 2, "{statements:?}");
    table.drop_table().await;
}

#[tokio::test]
async fn leaves_out_the_profiler_statements() {
    need_server!();

    // Arrange
    let session = writable().await;
    session.statement_stats().await.unwrap();

    // Act
    let statements = found(&session, "teiu_profiler").await;

    // Assert
    assert!(statements.is_empty(), "{statements:?}");
}
