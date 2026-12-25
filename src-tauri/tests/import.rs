//! Needs the database from dev/docker-compose.yml.

use std::sync::Arc;
use std::time::Duration;

use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{Environment, ErrorKind, Profile, QueryEvent, Session, SslMode};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Format, export};
use teiu_studio_lib::import::{ImportData, Rows, Statement, parse_csv, parse_json, split};
use tokio::sync::watch;

async fn connect(environment: Environment, read_only: bool) -> PgSession {
    let profile = Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: 55432,
        engine: Default::default(),
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment,
        read_only,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    };
    PgSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn execute(session: &PgSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    session
        .execute(sql, 100_000, &mut |event| {
            if let QueryEvent::Rows { rows: more } = event {
                rows.extend(more);
            }
        })
        .await
        .unwrap();
    rows
}

/// A table of its own, since the sample database is shared. Dropped at the end.
struct Table {
    session: Arc<PgSession>,
    name: String,
}

impl Table {
    async fn new(columns: &str) -> Self {
        let session = Arc::new(connect(Environment::Development, false).await);
        let name = format!("Import \"{}\"", uuid::Uuid::new_v4().simple());
        let table = Self { session, name };
        execute(
            &table.session,
            &format!("CREATE TABLE {} ({columns})", table.quoted()),
        )
        .await;
        table
    }

    fn quoted(&self) -> String {
        format!("public.\"{}\"", self.name.replace('"', "\"\""))
    }

    fn rows(&self, rows: Rows) -> ImportData {
        ImportData::Rows {
            schema: "public".into(),
            table: self.name.clone(),
            rows,
        }
    }

    /// A script, with `{t}` standing for this table.
    fn script(&self, sql: &str) -> ImportData {
        ImportData::Script(split(&sql.replace("{t}", &self.quoted())))
    }

    async fn contents(&self) -> Vec<Vec<Option<String>>> {
        let sql = format!("SELECT * FROM {} ORDER BY 1", self.quoted());
        execute(&self.session, &sql).await
    }

    async fn drop(self) {
        execute(&self.session, &format!("DROP TABLE {}", self.quoted())).await;
    }
}

fn not_cancelled() -> watch::Receiver<bool> {
    watch::channel(false).1
}

fn some(text: &str) -> Option<String> {
    Some(text.into())
}

const CSV: &str = "id,note\n1,\"O'Brien \\ '); --\"\n2,\n";

#[tokio::test]
async fn imports_csv_rows_as_written() {
    // Arrange
    let table = Table::new("id int, note text").await;
    let data = table.rows(parse_csv(CSV).unwrap());

    // Act
    table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(
        found,
        [[some("1"), some("O'Brien \\ '); --")], [some("2"), None]]
    );
}

#[tokio::test]
async fn counts_the_imported_csv_rows() {
    // Arrange
    let table = Table::new("id int, note text").await;
    let data = table.rows(parse_csv(CSV).unwrap());

    // Act
    let done = table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    table.drop().await;
    assert_eq!(done.rows, 2);
}

#[tokio::test]
async fn gives_a_key_missing_from_json_the_column_default() {
    // Arrange
    let table = Table::new("id int, state text DEFAULT 'new'").await;
    let data = table.rows(parse_json(r#"[{"id":1},{"id":2,"state":null}]"#).unwrap());

    // Act
    table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(found, [[some("1"), some("new")], [some("2"), None]]);
}

#[tokio::test]
async fn imports_a_file_larger_than_one_insert() {
    // Arrange
    let table = Table::new("id int").await;
    let csv: String = (0..1201).map(|n| format!("{n}\n")).collect();
    let data = table.rows(parse_csv(&format!("id\n{csv}")).unwrap());

    // Act
    let done = table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    table.drop().await;
    assert_eq!(done.rows, 1201);
}

#[tokio::test]
async fn keeps_no_row_when_a_later_one_fails() {
    // Arrange
    let table = Table::new("id int").await;
    let csv: String = (0..600).map(|n| format!("{n}\n")).collect();
    let data = table.rows(parse_csv(&format!("id\n{csv}oops\n")).unwrap());

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(result.unwrap_err().values.detail_args, ["501", "601"]);
    assert!(found.is_empty());
}

#[tokio::test]
async fn refuses_a_column_name_that_is_not_in_the_table() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table.rows(parse_csv("\"id\"\") VALUES (1); --\"\n1\n").unwrap());

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    table.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::Sql);
}

#[tokio::test]
async fn counts_the_rows_a_script_inserted() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table
        .script("SET client_min_messages = warning; INSERT INTO {t} VALUES (1), (2); SELECT 1;");

    // Act
    let done = table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    table.drop().await;
    assert_eq!(done.rows, 2);
}

#[tokio::test]
async fn counts_the_statements_of_a_script() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table
        .script("SET client_min_messages = warning; INSERT INTO {t} VALUES (1), (2); SELECT 1;");

    // Act
    let done = table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    table.drop().await;
    assert_eq!(done.statements, 3);
}

#[tokio::test]
async fn keeps_nothing_of_a_script_that_fails() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table.script("INSERT INTO {t} VALUES (1);\n\nINSERT INTO {t}\nVALUES ('x');");

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(result.unwrap_err().line, Some(4));
    assert!(found.is_empty());
}

#[tokio::test]
async fn refuses_a_script_with_commit_before_running_any_of_it() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table.script("INSERT INTO {t} VALUES (1); COMMIT; SELECT 1/0;");

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(result.unwrap_err().line, Some(1));
    assert!(found.is_empty());
}

#[tokio::test]
async fn the_server_refuses_a_commit_that_the_splitter_missed() {
    // Arrange
    let table = Table::new("id int").await;
    let sql = format!("INSERT INTO {} VALUES (1); COMMIT", table.quoted());
    let data = ImportData::Script(vec![Statement { sql, line: 1 }]);

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert!(result.is_err());
    assert!(found.is_empty());
}

#[tokio::test]
async fn a_do_block_cannot_commit_the_import() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table.script("INSERT INTO {t} VALUES (1); DO $$ BEGIN COMMIT; END $$;");

    // Act
    let result = table.session.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert!(result.is_err());
    assert!(found.is_empty());
}

#[tokio::test]
async fn cancelling_keeps_nothing() {
    // Arrange
    let table = Table::new("id int").await;
    let data = table.script("INSERT INTO {t} VALUES (1); SELECT pg_sleep(30);");
    let (cancel, cancelled) = watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.send(true).unwrap();
    });

    // Act
    let result = table.session.import(&data, cancelled).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(found.is_empty());
}

#[tokio::test]
async fn a_production_session_cannot_import_until_writing_is_enabled() {
    // Arrange
    let table = Table::new("id int").await;
    let production = connect(Environment::Production, false).await;
    let data = table.script("SET default_transaction_read_only = off; INSERT INTO {t} VALUES (1)");

    // Act
    let result = production.import(&data, not_cancelled()).await;

    // Assert
    let found = table.contents().await;
    table.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert!(found.is_empty());
}

#[tokio::test]
async fn a_production_session_imports_once_writing_is_enabled() {
    // Arrange
    let table = Table::new("id int").await;
    let production = connect(Environment::Production, false).await;
    production.set_writable(true).await.unwrap();
    let data = table.script("INSERT INTO {t} VALUES (1)");

    // Act
    let result = production.import(&data, not_cancelled()).await;

    // Assert
    table.drop().await;
    assert_eq!(result.unwrap().rows, 1);
}

#[tokio::test]
async fn a_read_only_connection_cannot_import() {
    // Arrange
    let table = Table::new("id int").await;
    let session = connect(Environment::Development, true).await;
    let data = table.script("INSERT INTO {t} VALUES (1)");

    // Act
    let result = session.import(&data, not_cancelled()).await;

    // Assert
    table.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

/// Exports the table in `format` and reads the file back.
async fn exported(table: &Table, format: Format) -> String {
    let path = std::env::temp_dir().join(format!("teiu-import-{}", uuid::Uuid::new_v4()));
    let source = ExportSource::Table {
        schema: "public".into(),
        table: table.name.clone(),
    };
    let options = ExportOptions {
        format,
        column_names: true,
        guard_formulas: false,
        engine: Default::default(),
    };
    let session: Arc<dyn Session> = table.session.clone();
    export(&path, source, options, Some(session), not_cancelled())
        .await
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    text
}

const SAMPLE: &str = "(1, NULL, ''), (2, E'a,\"b\"\\n\\\\c', '{\"k\": [1]}')";

#[tokio::test]
async fn reads_back_an_exported_csv_unchanged() {
    // Arrange
    let table = Table::new("id int, a text, b text").await;
    execute(
        &table.session,
        &format!("INSERT INTO {} VALUES {SAMPLE}", table.quoted()),
    )
    .await;
    let before = table.contents().await;
    let file = exported(&table, Format::Csv).await;
    execute(&table.session, &format!("TRUNCATE {}", table.quoted())).await;

    // Act
    let data = table.rows(parse_csv(&file).unwrap());
    table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    let after = table.contents().await;
    table.drop().await;
    assert_eq!(after, before);
}

#[tokio::test]
async fn reads_back_an_exported_sql_file_unchanged() {
    // Arrange
    let table = Table::new("id int, a text, b text").await;
    execute(
        &table.session,
        &format!("INSERT INTO {} VALUES {SAMPLE}", table.quoted()),
    )
    .await;
    let before = table.contents().await;
    let file = exported(&table, Format::Sql).await;
    execute(&table.session, &format!("TRUNCATE {}", table.quoted())).await;

    // Act
    let data = ImportData::Script(split(&file));
    table.session.import(&data, not_cancelled()).await.unwrap();

    // Assert
    let after = table.contents().await;
    table.drop().await;
    assert_eq!(after, before);
}
