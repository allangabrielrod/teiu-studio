//! SQL inserts for MySQL. Needs the server from dev/docker-compose.yml.

use std::sync::Arc;

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode,
};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Exporter, Format, export};
use tokio::sync::watch;

fn options(column_names: bool) -> ExportOptions {
    ExportOptions {
        format: Format::Sql,
        column_names,
        guard_formulas: true,
        engine: Engine::Mysql,
    }
}

async fn connect() -> Arc<MySqlSession> {
    let profile = Profile {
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
    };
    Arc::new(
        MySqlSession::connect(profile, "teiu".into())
            .await
            .expect("is the compose database up?"),
    )
}

async fn run(session: &MySqlSession, sql: &str) -> Vec<QueryEvent> {
    let mut events = Vec::new();
    session
        .execute(sql, 1000, &mut |e| events.push(e))
        .await
        .unwrap_or_else(|e| panic!("{}: {sql:.2000}", e.message));
    events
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

/// A name no other run of the tests uses: the sample database is shared.
fn unique() -> String {
    format!("sql_export_{}", uuid::Uuid::new_v4().simple())
}

async fn file_of(
    source: ExportSource,
    options: ExportOptions,
    session: Option<Arc<MySqlSession>>,
) -> Result<String, DbError> {
    let path = std::env::temp_dir().join(format!("teiu-{}.sql", uuid::Uuid::new_v4()));
    let session = session.map(|s| s as Arc<dyn Session>);
    let cancel = watch::channel(false).1;
    export(&path, source, options, session, cancel).await?;
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    Ok(text)
}

fn table(name: &str) -> ExportSource {
    ExportSource::Table {
        schema: "shop_dev".into(),
        table: name.into(),
    }
}

/// Makes a table, exports it, replays the file into a second one like it and
/// returns how many of the rows came back byte for byte. `compared` are the
/// expressions to compare, with `{}` standing for the table.
async fn round_trip(columns: &str, values: &str, compared: &[&str]) -> usize {
    let session = connect().await;
    let name = unique();
    let copy = format!("{name}_copy");
    run(
        &session,
        &format!(
            "CREATE TABLE {name} (k int PRIMARY KEY, {columns}); \
             SET @old = @@sql_mode; SET sql_mode = 'NO_AUTO_VALUE_ON_ZERO'; \
             INSERT INTO {name} {values}; SET sql_mode = @old; \
             CREATE TABLE {copy} LIKE {name}"
        ),
    )
    .await;

    let file = file_of(table(&name), options(true), Some(session.clone()))
        .await
        .unwrap();
    let replay = file.replace(
        &format!("INSERT INTO `shop_dev`.`{name}`"),
        &format!("INSERT INTO `shop_dev`.`{copy}`"),
    );
    run(&session, &replay).await;

    let same: Vec<_> = compared
        .iter()
        .map(|c| {
            format!(
                "CAST({} AS BINARY) <=> CAST({} AS BINARY)",
                c.replace("{}", "a"),
                c.replace("{}", "b")
            )
        })
        .collect();
    let count = rows(
        &run(
            &session,
            &format!(
                "SELECT COUNT(*) FROM {name} a JOIN {copy} b ON a.k = b.k WHERE {}",
                same.join(" AND ")
            ),
        )
        .await,
    );
    run(&session, &format!("DROP TABLE {name}, {copy}")).await;
    count[0][0].as_deref().unwrap().parse().unwrap()
}

#[tokio::test]
async fn replayed_text_is_the_same() {
    // Act
    let same = round_trip(
        "v text, l varchar(100) CHARACTER SET latin1",
        "VALUES (1, 'it''s \\\\ here\\nand\\r\\nthere\\t\\0\\Z', 'é'), \
         (2, '\\\\'' ; DROP TABLE no_such; -- ', '/*! x */ # `'), \
         (3, '', NULL), (4, 'NULL', '0x41'), (5, 'emoji 🦎 中文 \u{85}', 'DELIMITER //')",
        &["{}.v", "{}.l"],
    )
    .await;

    // Assert
    assert_eq!(same, 5);
}

#[tokio::test]
async fn replayed_binary_and_bit_values_are_the_same() {
    // Act
    let same = round_trip(
        "b blob, f binary(4), v varbinary(20), i bit(10), o bit(1)",
        "VALUES (1, x'00275C0A0DFF80', x'00', 'abc', b'1000000001', b'0'), \
         (2, '', x'DEADBEEF', '', b'0', b'1'), (3, NULL, NULL, NULL, NULL, NULL)",
        &["{}.b", "{}.f", "{}.v", "{}.i + 0", "{}.o + 0"],
    )
    .await;

    // Assert
    assert_eq!(same, 3);
}

#[tokio::test]
async fn replayed_numbers_are_the_same() {
    // Act
    let same = round_trip(
        "f float, d double, n decimal(38,10), u bigint unsigned, s bigint",
        "VALUES (1, 16777216, 0.1, 1234567890123456789012345678.0123456789, \
         18446744073709551615, -9223372036854775808), (2, 0.1, 1e308, -0.5, 0, 0), \
         (3, 3.14159274, 2.5e-308, 0, 1, -1)",
        &["{}.f + 0E0", "{}.d", "{}.n", "{}.u", "{}.s"],
    )
    .await;

    // Assert
    assert_eq!(same, 3);
}

#[tokio::test]
async fn replayed_dates_and_times_are_the_same() {
    // Act
    let same = round_trip(
        "d date, t time(6), dt datetime(6), ts timestamp(6) NULL, y year",
        "VALUES (1, '2024-02-29', '-838:59:59', '9999-12-31 23:59:59.999999', \
         '2024-06-01 12:00:00.000001', 2024), \
         (2, '0000-00-00', '00:00:00', '0000-00-00 00:00:00', NULL, 0)",
        &["{}.d", "{}.t", "{}.dt", "UNIX_TIMESTAMP({}.ts)", "{}.y"],
    )
    .await;

    // Assert
    assert_eq!(same, 2);
}

#[tokio::test]
async fn replayed_json_enum_set_and_geometry_values_are_the_same() {
    // Act
    let same = round_trip(
        "j json, e enum('a','b\\'c'), s set('x','y'), g geometry, p point SRID 4326",
        "VALUES (1, '{\"a\": \"line\\\\nbreak \\\\\\\\ \\\\\" \\'\", \"n\": 1.5}', 'b\\'c', 'x,y', \
         ST_GeomFromText('POLYGON((0 0,1 0,1 1,0 0))'), ST_GeomFromText('POINT(10 20)', 4326)), \
         (2, 'null', 'a', '', NULL, NULL)",
        &["{}.j", "{}.e", "{}.s", "{}.g", "{}.p"],
    )
    .await;

    // Assert
    assert_eq!(same, 2);
}

#[tokio::test]
async fn replayed_very_long_values_are_whole() {
    // Act
    let same = round_trip(
        "t longtext, b longblob",
        "VALUES (1, REPEAT('a\\\\''\\n', 100000), REPEAT(x'00FF', 100000))",
        &["{}.t", "{}.b"],
    )
    .await;

    // Assert
    assert_eq!(same, 1);
}

#[tokio::test]
async fn replay_leaves_generated_columns_to_the_server_and_fills_invisible_ones() {
    // Act
    let same = round_trip(
        "a int, g int AS (a * 2) STORED, h int INVISIBLE",
        "(k, a, h) VALUES (1, 21, 7)",
        &["{}.a", "{}.g", "{}.h"],
    )
    .await;

    // Assert
    assert_eq!(same, 1);
}

#[tokio::test]
async fn replay_keeps_a_zero_in_an_auto_increment_column() {
    // Act
    let same = round_trip(
        "n int NOT NULL AUTO_INCREMENT, KEY (n)",
        "VALUES (1, 0)",
        &["{}.n"],
    )
    .await;

    // Assert
    assert_eq!(same, 1);
}

#[tokio::test]
async fn refuses_a_table_with_generated_columns_without_column_names() {
    // Arrange
    let session = connect().await;
    let name = unique();
    run(
        &session,
        &format!("CREATE TABLE {name} (a int, g int AS (a) VIRTUAL)"),
    )
    .await;

    // Act
    let result = file_of(table(&name), options(false), Some(session.clone())).await;

    // Assert
    run(&session, &format!("DROP TABLE {name}")).await;
    assert!(
        result
            .unwrap_err()
            .message
            .starts_with("Include column names")
    );
}

#[tokio::test]
async fn replayed_results_are_the_same_without_backslash_escapes() {
    // Arrange
    let session = connect().await;
    let name = unique();
    run(
        &session,
        &format!("CREATE TABLE {name} (`a``b` text, b varbinary(10), i bit(9))"),
    )
    .await;
    run(
        &session,
        &format!("INSERT INTO {name} VALUES ('\\\\'' x \\\\\\\\ \\0', x'00275C', b'100000001')"),
    )
    .await;
    let select = format!("SELECT * FROM {name}");
    let events = run(&session, &select).await;
    let binary = events
        .iter()
        .find_map(|e| match e {
            QueryEvent::BinaryColumns { columns } => Some(columns.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let source = ExportSource::Results {
        name: "query".into(),
        columns: vec!["a`b".into(), "b".into(), "i".into()],
        rows: rows(&events),
        binary,
        types: Vec::new(),
    };

    // Act
    let file = file_of(source, options(true), None).await.unwrap();

    // Assert
    let replay = file.replace("INSERT INTO exported_rows", &format!("INSERT INTO {name}"));
    run(
        &session,
        &format!("TRUNCATE {name}; SET sql_mode = 'NO_BACKSLASH_ESCAPES'; {replay}"),
    )
    .await;
    let after = rows(&run(&session, &select).await);
    run(&session, &format!("DROP TABLE {name}")).await;
    assert_eq!(after, rows(&events));
}

#[tokio::test]
async fn refuses_a_binary_value_that_was_cut() {
    // Arrange
    let session = connect().await;
    let events = run(&session, "SELECT CAST(REPEAT('a', 20000) AS BINARY) AS b").await;
    let source = ExportSource::Results {
        name: "query".into(),
        columns: vec!["b".into()],
        rows: rows(&events),
        binary: vec![0],
        types: Vec::new(),
    };

    // Act
    let result = file_of(source, options(true), None).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Other);
}

#[test]
fn writes_backquoted_names_and_doubled_quotes() {
    // Arrange
    let mut out = Vec::new();
    let mut exporter = Exporter::new(&mut out, options(true), "exported_rows".into());

    // Act
    exporter.columns(&["a`b".into(), "c".into()]).unwrap();
    exporter.row(&[Some("it's".into()), None]).unwrap();
    exporter.finish().unwrap();

    // Assert
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "SET NAMES utf8mb4;\nINSERT INTO exported_rows (`a``b`, `c`) VALUES ('it''s', NULL);\n"
    );
}
