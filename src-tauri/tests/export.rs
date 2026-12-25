//! The table tests need the database from dev/docker-compose.yml.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{Engine, Environment, ErrorKind, Profile, Session, SslMode};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Exporter, Format, export};
use tokio::sync::watch;

fn options(format: Format) -> ExportOptions {
    ExportOptions {
        format,
        column_names: true,
        guard_formulas: true,
        engine: Default::default(),
    }
}

fn text(options: ExportOptions, columns: &[&str], rows: &[&[Option<&str>]]) -> String {
    let mut out = Vec::new();
    let mut exporter = Exporter::new(&mut out, options, "exported_rows".into());
    let columns: Vec<String> = columns.iter().map(|c| c.to_string()).collect();
    exporter.columns(&columns).unwrap();
    for row in rows {
        let row: Vec<_> = row.iter().map(|c| c.map(str::to_owned)).collect();
        exporter.row(&row).unwrap();
    }
    exporter.finish().unwrap();
    String::from_utf8(out).unwrap()
}

/// A directory of its own, removed when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("teiu-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn names(&self) -> Vec<String> {
        std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn session() -> Arc<PgSession> {
    let profile = Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: 55432,
        engine: Default::default(),
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    };
    Arc::new(
        PgSession::connect(profile, "teiu".into())
            .await
            .expect("is the compose database up?"),
    )
}

async fn execute(session: &PgSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    session
        .execute(sql, 100_000, &mut |event| {
            if let teiu_studio_lib::drivers::QueryEvent::Rows { rows: more } = event {
                rows.extend(more);
            }
        })
        .await
        .unwrap();
    rows
}

/// A name no other run of the tests uses: the sample database is shared.
fn unique(prefix: &str) -> String {
    format!("{prefix}_{}", uuid::Uuid::new_v4().simple())
}

fn table(name: &str) -> ExportSource {
    ExportSource::Table {
        schema: "public".into(),
        table: name.into(),
    }
}

fn results() -> ExportSource {
    ExportSource::Results {
        name: "query_1.sql".into(),
        columns: vec!["n".into()],
        rows: vec![vec![Some("1".into())]],
        binary: Vec::new(),
        types: Vec::new(),
    }
}

fn not_cancelled() -> watch::Receiver<bool> {
    watch::channel(false).1
}

#[test]
fn csv_keeps_null_apart_from_empty_text() {
    // Act
    let csv = text(options(Format::Csv), &["a", "b"], &[&[None, Some("")]]);

    // Assert
    assert_eq!(csv, "a,b\r\n,\"\"\r\n");
}

#[test]
fn csv_quotes_delimiters_quotes_and_line_breaks() {
    // Act
    let csv = text(
        options(Format::Csv),
        &["a", "b", "c"],
        &[&[Some("x,y"), Some("say \"hi\""), Some("one\ntwo")]],
    );

    // Assert
    assert_eq!(csv, "a,b,c\r\n\"x,y\",\"say \"\"hi\"\"\",\"one\ntwo\"\r\n");
}

#[test]
fn csv_marks_a_formula_as_text() {
    // Act
    let csv = text(options(Format::Csv), &["a"], &[&[Some("=1+1")]]);

    // Assert
    assert_eq!(csv, "a\r\n'=1+1\r\n");
}

#[test]
fn csv_leaves_a_negative_number_as_it_is() {
    // Act
    let csv = text(options(Format::Csv), &["a"], &[&[Some("-12.50")]]);

    // Assert
    assert_eq!(csv, "a\r\n-12.50\r\n");
}

#[test]
fn csv_keeps_a_formula_exact_when_the_guard_is_off() {
    // Arrange
    let options = ExportOptions {
        guard_formulas: false,
        ..options(Format::Csv)
    };

    // Act
    let csv = text(options, &["a"], &[&[Some("=1+1")]]);

    // Assert
    assert_eq!(csv, "a\r\n=1+1\r\n");
}

#[test]
fn csv_omits_the_header_without_column_names() {
    // Arrange
    let options = ExportOptions {
        column_names: false,
        ..options(Format::Csv)
    };

    // Act
    let csv = text(options, &["a"], &[&[Some("1")]]);

    // Assert
    assert_eq!(csv, "1\r\n");
}

#[test]
fn json_writes_objects_keeping_null_apart_from_empty_text() {
    // Act
    let json = text(options(Format::Json), &["a", "b"], &[&[None, Some("")]]);

    // Assert
    assert_eq!(json, "[\n  {\"a\": null, \"b\": \"\"}\n]\n");
}

#[test]
fn json_escapes_text() {
    // Act
    let json = text(options(Format::Json), &["a"], &[&[Some("\"\\\n")]]);

    // Assert
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed[0]["a"], "\"\\\n");
}

#[test]
fn json_numbers_repeated_column_names() {
    // Act
    let json = text(
        options(Format::Json),
        &["a", "a"],
        &[&[Some("1"), Some("2")]],
    );

    // Assert
    assert_eq!(json, "[\n  {\"a\": \"1\", \"a_2\": \"2\"}\n]\n");
}

#[test]
fn json_writes_arrays_without_column_names() {
    // Arrange
    let options = ExportOptions {
        column_names: false,
        ..options(Format::Json)
    };

    // Act
    let json = text(options, &["a", "b"], &[&[Some("1"), None]]);

    // Assert
    assert_eq!(json, "[\n  [\"1\", null]\n]\n");
}

#[test]
fn json_of_no_rows_is_an_empty_array() {
    // Act
    let json = text(options(Format::Json), &["a"], &[]);

    // Assert
    assert_eq!(json, "[\n]\n");
}

#[test]
fn sql_writes_quoted_identifiers_and_literals() {
    // Act
    let sql = text(
        options(Format::Sql),
        &["a\"b", "c", "d"],
        &[&[Some("it's"), None, Some("")]],
    );

    // Assert
    assert_eq!(
        sql,
        "INSERT INTO exported_rows (\"a\"\"b\", \"c\", \"d\") VALUES ('it''s', NULL, '');\n"
    );
}

#[test]
fn sql_omits_the_column_list_without_column_names() {
    // Arrange
    let options = ExportOptions {
        column_names: false,
        ..options(Format::Sql)
    };

    // Act
    let sql = text(options, &["a"], &[&[Some("1")]]);

    // Assert
    assert_eq!(sql, "INSERT INTO exported_rows VALUES ('1');\n");
}

#[test]
fn sql_refuses_repeated_column_names() {
    // Arrange
    let mut exporter = Exporter::new(Vec::new(), options(Format::Sql), "t".into());

    // Act
    let result = exporter.columns(&["a".into(), "a".into()]);

    // Assert
    assert!(result.is_err());
}

#[test]
fn names_the_file_after_the_query_tab() {
    // Act
    let name = results().file_name(Format::Json, Engine::Postgres);

    // Assert
    assert_eq!(name, "query_1.json");
}

#[tokio::test]
async fn writes_the_rows_of_a_result() {
    // Arrange
    let folder = Folder::new();
    let path = folder.0.join("out.csv");

    // Act
    export(
        &path,
        results(),
        options(Format::Csv),
        None,
        not_cancelled(),
    )
    .await
    .unwrap();

    // Assert
    assert_eq!(std::fs::read_to_string(path).unwrap(), "n\r\n1\r\n");
}

#[tokio::test]
async fn a_cancelled_export_keeps_the_file_it_would_replace() {
    // Arrange
    let folder = Folder::new();
    let path = folder.0.join("out.csv");
    std::fs::write(&path, "old").unwrap();
    let (_cancel, cancelled) = watch::channel(true);

    // Act
    let _ = export(&path, results(), options(Format::Csv), None, cancelled).await;

    // Assert
    assert_eq!(std::fs::read_to_string(path).unwrap(), "old");
}

#[tokio::test]
async fn a_failed_export_leaves_no_file() {
    // Arrange
    let folder = Folder::new();
    let session = session().await;

    // Act
    let _ = export(
        &folder.0.join("out.csv"),
        table("no_such_table"),
        options(Format::Csv),
        Some(session),
        not_cancelled(),
    )
    .await;

    // Assert
    assert!(folder.names().is_empty());
}

#[tokio::test]
async fn exports_every_row_of_a_table() {
    // Arrange
    let folder = Folder::new();
    let session = session().await;

    // Act
    let rows = export(
        &folder.0.join("orders.csv"),
        table("orders"),
        options(Format::Csv),
        Some(session),
        not_cancelled(),
    )
    .await
    .unwrap();

    // Assert
    assert_eq!(rows, 1048);
}

#[tokio::test]
async fn exports_long_values_whole() {
    // Arrange
    let folder = Folder::new();
    let path = folder.0.join("long.json");
    let session = session().await;
    let view = unique("export_long");
    execute(
        &session,
        &format!("CREATE VIEW {view} AS SELECT repeat('x', 20000) AS v"),
    )
    .await;

    // Act
    let result = export(
        &path,
        table(&view),
        options(Format::Json),
        Some(session.clone()),
        not_cancelled(),
    )
    .await;

    // Assert
    execute(&session, &format!("DROP VIEW {view}")).await;
    result.unwrap();
    assert!(
        std::fs::read_to_string(path)
            .unwrap()
            .contains(&"x".repeat(20000))
    );
}

#[tokio::test]
async fn exported_inserts_recreate_the_values() {
    // Arrange
    let folder = Folder::new();
    let path = folder.0.join("copy.sql");
    let session = session().await;
    let name = unique("export_copy");
    execute(
        &session,
        &format!(
            "CREATE TABLE {name} (a text, b text, c bytea, d int[]); \
             INSERT INTO {name} VALUES (E'it''s \\\\ here\\nthere', NULL, '\\x00ff', '{{1,NULL}}'), \
             ('', 'NULL', NULL, NULL)"
        ),
    )
    .await;
    let select = format!("SELECT * FROM {name}");
    let before = execute(&session, &select).await;

    // Act
    let result = export(
        &path,
        table(&name),
        options(Format::Sql),
        Some(session.clone()),
        not_cancelled(),
    )
    .await;

    // Assert
    let inserts = std::fs::read_to_string(path).unwrap_or_default();
    execute(&session, &format!("TRUNCATE {name}; {inserts}")).await;
    let after = execute(&session, &select).await;
    execute(&session, &format!("DROP TABLE {name}")).await;
    result.unwrap();
    assert_eq!(after, before);
}

#[tokio::test]
async fn reading_a_table_cannot_write() {
    // Arrange
    let folder = Folder::new();
    let session = session().await;
    let name = unique("export_writer");
    execute(
        &session,
        &format!(
            "CREATE TABLE {name}_log (n int); \
             CREATE FUNCTION {name}_write() RETURNS int LANGUAGE sql \
             AS 'INSERT INTO {name}_log VALUES (1) RETURNING n'; \
             CREATE VIEW {name} AS SELECT {name}_write()"
        ),
    )
    .await;

    // Act
    let result = export(
        &folder.0.join("out.csv"),
        table(&name),
        options(Format::Csv),
        Some(session.clone()),
        not_cancelled(),
    )
    .await;

    // Assert
    execute(
        &session,
        &format!("DROP VIEW {name}; DROP FUNCTION {name}_write; DROP TABLE {name}_log"),
    )
    .await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn cancelling_stops_a_slow_table_export() {
    // Arrange
    let folder = Folder::new();
    let session = session().await;
    let view = unique("export_slow");
    execute(
        &session,
        &format!("CREATE VIEW {view} AS SELECT 1 AS n FROM pg_sleep(30)"),
    )
    .await;
    let (cancel, cancelled) = watch::channel(false);
    let path = folder.0.join("slow.csv");
    let running = tokio::spawn({
        let (session, source) = (session.clone(), table(&view));
        async move {
            export(
                &path,
                source,
                options(Format::Csv),
                Some(session),
                cancelled,
            )
            .await
        }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Act
    cancel.send(true).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), running).await;

    // Assert
    execute(&session, &format!("DROP VIEW {view}")).await;
    let error = result.expect("cancel did not stop it").unwrap();
    assert_eq!(error.unwrap_err().kind, ErrorKind::Cancelled);
}
