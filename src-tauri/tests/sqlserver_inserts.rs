//! SQL inserts and the ER diagram against the SQL Server of
//! `dev/docker-compose.yml`.

use std::sync::Arc;

use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, Profile, QueryEvent, SchemaDiagram, Session, SslMode,
};
use teiu_studio_lib::export::{ExportOptions, ExportSource, Format, export};
use tokio::sync::watch;

async fn connect() -> Arc<SqlServerSession> {
    let profile = Profile {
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
    };
    Arc::new(
        SqlServerSession::connect(profile, "teiu".into())
            .await
            .expect("is the compose database up?"),
    )
}

async fn events(session: &SqlServerSession, sql: &str) -> Vec<QueryEvent> {
    let mut events = Vec::new();
    session
        .execute(sql, 5000, &mut |e| events.push(e))
        .await
        .unwrap_or_else(|e| panic!("{}: {sql:.2000}", e.message));
    events
}

async fn rows(session: &SqlServerSession, sql: &str) -> Vec<Vec<Option<String>>> {
    events(session, sql)
        .await
        .into_iter()
        .flat_map(|e| match e {
            QueryEvent::Rows { rows } => rows,
            _ => Vec::new(),
        })
        .collect()
}

/// A name no other run of the tests uses: the sample database is shared.
fn unique() -> String {
    format!("inserts_{}", uuid::Uuid::new_v4().simple())
}

async fn file_of(source: ExportSource, session: &Arc<SqlServerSession>) -> Result<String, DbError> {
    let path = std::env::temp_dir().join(format!("teiu-{}.sql", uuid::Uuid::new_v4()));
    let options = ExportOptions {
        format: Format::Sql,
        column_names: true,
        guard_formulas: true,
        engine: Engine::SqlServer,
    };
    let session = session.clone() as Arc<dyn Session>;
    let cancel = watch::channel(false).1;
    export(&path, source, options, Some(session), cancel).await?;
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    Ok(text)
}

fn table(name: &str) -> ExportSource {
    ExportSource::Table {
        schema: "dbo".into(),
        table: name.into(),
    }
}

/// Makes a table, exports it, replays the file into a second one like it and
/// returns how many rows differ between the two, byte for byte, either way.
async fn differences(columns: &str, insert: &str, compared: &str) -> String {
    let session = connect().await;
    let name = unique();
    let copy = format!("{name} ] copy");
    let quoted_copy = format!("[{}]", copy.replace(']', "]]"));
    events(
        &session,
        &format!(
            "CREATE TABLE {name} ({columns});\nCREATE TABLE {quoted_copy} ({columns});\n\
             SET DATEFORMAT ymd;\n{}",
            insert.replace("{t}", &name)
        ),
    )
    .await;

    let file = file_of(table(&name), &session).await;
    let found = match file {
        Ok(file) => {
            // The file must read the same in a language that writes the day first.
            let replay = file.replace(&format!("[dbo].[{name}]"), &quoted_copy);
            events(&session, &format!("SET LANGUAGE French;\n{replay}")).await;
            let side = |from: &str, other: &str| {
                format!("SELECT {compared} FROM {from} EXCEPT SELECT {compared} FROM {other}")
            };
            let sql = format!(
                "SELECT (SELECT COUNT(*) FROM ({}) a) + (SELECT COUNT(*) FROM ({}) b) \
                   + ABS((SELECT COUNT(*) FROM {name}) - (SELECT COUNT(*) FROM {quoted_copy}))",
                side(&name, &quoted_copy),
                side(&quoted_copy, &name),
            );
            rows(&session, &sql).await[0][0].clone().unwrap_or_default()
        }
        Err(error) => error.message,
    };
    events(
        &session,
        &format!("DROP TABLE {name}; DROP TABLE {quoted_copy}"),
    )
    .await;
    found
}

/// The bytes of a column, so that no collation or padding hides a difference.
fn bytes(columns: &[&str]) -> String {
    columns
        .iter()
        .enumerate()
        .map(|(at, c)| format!("CAST({c} AS varbinary(max)) c{at}"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[tokio::test]
async fn replays_hostile_text() {
    // Arrange
    let columns = "k int, a nvarchar(max), b varchar(200), c nchar(5), d ntext";
    let insert = "INSERT INTO {t} VALUES \
        (1, N'O''Brien''); DROP TABLE x; --', 'caf\u{e9} \\', N'a', N'\u{6f22}\u{1f98e}'), \
        (2, N'one' + NCHAR(13) + NCHAR(10) + N'GO' + NCHAR(10) + N'two', 'a' + CHAR(0) + 'b', \
            NCHAR(0), N'x' + NCHAR(9) + N'y'), \
        (3, N'end \\' + NCHAR(10) + N'next $(var) [x] ]] /* */', '', N'', N''), \
        (4, REPLICATE(CAST(N'x''y' AS nvarchar(max)), 5000) + NCHAR(10) + N'\u{2028}', NULL, NULL, NULL), \
        (5, REPLICATE(CAST(N'z''' AS nvarchar(max)), 5000), NULL, NULL, NULL)";

    // Act
    let found = differences(
        columns,
        insert,
        &format!("k, {}", bytes(&["a", "b", "c", "CAST(d AS nvarchar(max))"])),
    )
    .await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn replays_binary_values() {
    // Arrange
    let columns = "k int, a varbinary(max), b binary(4), c image";
    let insert = "INSERT INTO {t} VALUES (1, 0x00FF27, 0x01, 0xDEADBEEF), (2, 0x, NULL, 0x), \
        (3, CAST(REPLICATE(CAST('a' AS varchar(max)), 20000) AS varbinary(max)), NULL, NULL)";

    // Act
    let found = differences(columns, insert, "k, a, b, CAST(c AS varbinary(max)) c").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn replays_numbers_at_their_limits() {
    // Arrange
    let columns = "k int, a bit, b bigint, c decimal(38,18), d float, e real, f money, \
        g smallmoney, h tinyint, i numeric(38,0)";
    let insert = "INSERT INTO {t} VALUES \
        (1, 1, -9223372036854775808, -12345678901234567890.123456789012345678, \
            1.7976931348623157E308, 3.4E38, -922337203685477.5808, -214748.3648, 255, \
            99999999999999999999999999999999999999), \
        (2, 0, 9223372036854775807, 0.000000000000000001, 2.2250738585072014E-308, 1.18E-38, \
            -0.0001, 0.0001, 0, -1), \
        (3, NULL, NULL, NULL, 0.1, 0.1, NULL, NULL, NULL, NULL)";

    // Act
    let found = differences(columns, insert, "*").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn replays_dates_and_times() {
    // Arrange
    let columns = "k int, a datetime, b smalldatetime, c date, d time(7), e datetime2(7), \
        f datetimeoffset(7), g datetime2(0)";
    let insert = "INSERT INTO {t} VALUES \
        (1, '2024-02-13T23:59:59.997', '2024-02-13T23:59:00', '0001-01-01', \
            '23:59:59.9999999', '9999-12-31 23:59:59.9999999', \
            '2024-02-13 00:00:00.1234567 -03:30', '2024-02-13 10:00:00'), \
        (2, '1753-01-01T00:00:00', '1900-01-01T00:00:00', '9999-12-31', '00:00:00', \
            '0001-01-01 00:00:00', '0001-01-01 14:00:00 +14:00', NULL)";

    // Act
    let found = differences(columns, insert, "*").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn replays_guids_and_xml() {
    // Arrange
    let columns = "k int, a uniqueidentifier, b xml";
    let insert = "INSERT INTO {t} VALUES \
        (1, NEWID(), N'<a b=\"1&amp;2\">O''Brien &lt; \u{6f22}<b/></a>'), \
        (2, NULL, N'')";

    // Act
    let found = differences(columns, insert, "k, a, CAST(b AS nvarchar(max)) b").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn keeps_identity_values() {
    // Arrange
    let columns = "[id ]] x] int IDENTITY(1,1), a int";
    let insert = "SET IDENTITY_INSERT {t} ON; INSERT INTO {t} ([id ]] x], a) VALUES (7, 1), (100, 2); \
        SET IDENTITY_INSERT {t} OFF";

    // Act
    let found = differences(columns, insert, "*").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn leaves_the_server_to_compute_its_own_columns() {
    // Arrange
    let columns = "a int, twice AS a * 2, stored AS a * 3 PERSISTED, v rowversion";
    let insert = "INSERT INTO {t} (a) VALUES (1), (2)";

    // Act
    let found = differences(columns, insert, "a, twice, stored").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn replays_more_rows_than_one_batch_holds() {
    // Arrange
    let columns = "k int IDENTITY(1,1), a int";
    let insert = "INSERT INTO {t} (a) SELECT TOP 2500 1 FROM sys.all_columns a, sys.all_columns b";

    // Act
    let found = differences(columns, insert, "*").await;

    // Assert
    assert_eq!(found, "0");
}

#[tokio::test]
async fn refuses_a_table_with_a_sql_variant_column() {
    // Arrange
    let columns = "a sql_variant";
    let insert = "INSERT INTO {t} VALUES (1)";

    // Act
    let found = differences(columns, insert, "*").await;

    // Assert
    assert_eq!(
        found,
        "SQL inserts cannot keep the types of the sql_variant column {0}"
    );
}

#[tokio::test]
async fn replays_the_rows_of_a_result() {
    // Arrange
    let session = connect().await;
    let name = unique();
    events(
        &session,
        &format!("CREATE TABLE {name} (a varbinary(8), b nvarchar(20), c datetime)"),
    )
    .await;
    let found = events(
        &session,
        "SELECT CAST(0x0027 AS varbinary(8)) a, N'it''s' b, CAST('2024-02-13T10:00:00' AS datetime) c",
    )
    .await;
    let (mut columns, mut binary, mut values) = (Vec::new(), Vec::new(), Vec::new());
    for event in found {
        match event {
            QueryEvent::Columns { names } => columns = names,
            QueryEvent::BinaryColumns { columns } => binary = columns,
            QueryEvent::Rows { rows } => values = rows,
            QueryEvent::StatementEnd { .. } | QueryEvent::ColumnTypes { .. } => {}
        }
    }
    let source = ExportSource::Results {
        name: "q".into(),
        columns,
        rows: values,
        binary,
        types: Vec::new(),
    };

    // Act
    let file = file_of(source, &session).await.unwrap();
    events(
        &session,
        &file
            .replace("[exported_rows]", &name)
            .replace("exported_rows", &name),
    )
    .await;

    // Assert
    let same = rows(
        &session,
        &format!(
            "SELECT COUNT(*) FROM {name} WHERE a = 0x0027 AND b = N'it''s' \
             AND c = '2024-02-13T10:00:00'"
        ),
    )
    .await;
    events(&session, &format!("DROP TABLE {name}")).await;
    assert_eq!(same[0][0].as_deref(), Some("1"));
}

/// A schema of two tables with a composite foreign key, dropped before returning.
async fn diagram() -> SchemaDiagram {
    let session = connect().await;
    let schema = unique();
    events(&session, &format!("CREATE SCHEMA {schema}")).await;
    events(
        &session,
        &format!(
            "CREATE TABLE {schema}.parent (a int, b nvarchar(10), PRIMARY KEY (a, b));\n\
             CREATE TABLE {schema}.[child ]] x] (id int PRIMARY KEY, pa int, pb nvarchar(10), \
               FOREIGN KEY (pa, pb) REFERENCES {schema}.parent (a, b))"
        ),
    )
    .await;
    let found = session.schema_diagram("shop_dev", &schema).await;
    events(
        &session,
        &format!(
            "DROP TABLE {schema}.[child ]] x]; DROP TABLE {schema}.parent;\nGO\nDROP SCHEMA {schema}"
        ),
    )
    .await;
    found.unwrap()
}

#[tokio::test]
async fn draws_a_composite_foreign_key_as_one_relation() {
    // Act
    let diagram = diagram().await;

    // Assert
    let relations: Vec<_> = diagram
        .relations
        .iter()
        .map(|r| {
            (
                &*r.table,
                r.columns.clone(),
                &*r.target,
                r.target_columns.clone(),
            )
        })
        .collect();
    let names = |list: [&str; 2]| list.map(String::from).to_vec();
    assert_eq!(
        relations,
        [(
            "child ] x",
            names(["pa", "pb"]),
            "parent",
            names(["a", "b"])
        )]
    );
}

#[tokio::test]
async fn marks_the_keys_and_types_of_each_column() {
    // Act
    let diagram = diagram().await;

    // Assert
    let columns: Vec<_> = diagram
        .tables
        .iter()
        .flat_map(|t| &t.columns)
        .map(|c| (&*c.name, &*c.data_type, c.primary, c.foreign))
        .collect();
    assert_eq!(
        columns,
        [
            ("id", "int", true, false),
            ("pa", "int", false, true),
            ("pb", "nvarchar(10)", false, true),
            ("a", "int", true, false),
            ("b", "nvarchar(10)", true, false),
        ]
    );
}
