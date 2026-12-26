//! The SQL Server table editor against the server of `dev/docker-compose.yml`.
//! Each test creates its own table, because the database is shared.

use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    ALL_ROWS, Change, ColumnValue, DbError, Engine, Environment, ErrorKind, Profile, QueryEvent,
    Session, SslMode, TableData, TableRef,
};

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
        id: "test".into(),
        name: "shop_dev".into(),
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

async fn connect(profile: Profile) -> SqlServerSession {
    SqlServerSession::connect(profile, "teiu".into())
        .await
        .unwrap()
}

async fn execute(session: &SqlServerSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    session
        .execute(sql, 100, &mut |event| {
            if let QueryEvent::Rows { rows: more } = event {
                rows.extend(more);
            }
        })
        .await
        .unwrap();
    rows
}

/// A throwaway table. `{}` in a statement stands for its name.
struct Fixture {
    admin: SqlServerSession,
    table: TableRef,
}

impl Fixture {
    async fn new(definition: &str) -> Self {
        let admin = connect(profile()).await;
        let table = TableRef {
            database: "shop_dev".into(),
            schema: "dbo".into(),
            name: format!("te_{}", uuid::Uuid::new_v4().simple()),
        };
        let fixture = Self { admin, table };
        fixture
            .sql(&format!("CREATE TABLE {{}} {definition}"))
            .await;
        fixture
    }

    async fn filled() -> Self {
        let fixture = Self::new("(id int PRIMARY KEY, name nvarchar(40) NOT NULL)").await;
        fixture
            .sql("INSERT INTO {} VALUES (1, 'a'), (2, 'b')")
            .await;
        fixture
    }

    async fn sql(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        execute(&self.admin, &sql.replace("{}", &self.table.name)).await
    }

    async fn column(&self, sql: &str) -> Vec<String> {
        let rows = self.sql(sql).await;
        rows.into_iter()
            .map(|mut r| r.remove(0).unwrap_or_else(|| "NULL".into()))
            .collect()
    }

    async fn names(&self) -> Vec<String> {
        self.column("SELECT name FROM {} ORDER BY id").await
    }

    async fn read(&self, filter: &str) -> Result<TableData, DbError> {
        self.admin.table_rows(&self.table, filter, 100).await
    }

    /// Loads the table, as the editor does before any change, and applies.
    async fn apply_on(
        &self,
        session: &SqlServerSession,
        changes: &[Change],
    ) -> Result<(), DbError> {
        session.table_rows(&self.table, "", 100).await?;
        session
            .apply_changes(&self.table, changes, &mut |_| {})
            .await
    }

    async fn apply(&self, changes: &[Change]) -> Result<(), DbError> {
        self.apply_on(&self.admin, changes).await
    }

    async fn drop(self) {
        self.sql("DROP TABLE IF EXISTS {}").await;
    }
}

fn value(column: &str, value: &str) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        value: Some(value.into()),
    }
}

fn update(id: &str, column: &str, new: &str, old: &[ColumnValue]) -> Change {
    Change::Update {
        key: vec![value("id", id)],
        values: vec![value(column, new)],
        old: old.to_vec(),
    }
}

/// Every value of the first row, by column.
fn first_row(data: &TableData) -> Vec<ColumnValue> {
    data.columns
        .iter()
        .zip(&data.rows[0])
        .map(|(column, value)| ColumnValue {
            column: column.name.clone(),
            value: value.clone(),
        })
        .collect()
}

fn delete_first(data: &TableData) -> Change {
    Change::Delete {
        key: vec![value("id", "1")],
        old: first_row(data),
    }
}

#[tokio::test]
async fn reads_the_primary_key_in_key_order() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(a int, b int, PRIMARY KEY (b, a))").await;

    // Act
    let data = fixture.read("").await.unwrap();

    // Assert
    fixture.drop().await;
    assert_eq!(data.primary_key, ["b", "a"]);
}

#[tokio::test]
async fn marks_identity_and_computed_columns_as_generated() {
    need_server!();
    // Arrange
    let fixture =
        Fixture::new("(id int IDENTITY PRIMARY KEY, n int, twice AS n * 2, v rowversion)").await;

    // Act
    let data = fixture.read("").await.unwrap();

    // Assert
    fixture.drop().await;
    let generated: Vec<bool> = data.columns.iter().map(|c| c.generated).collect();
    assert_eq!(generated, [true, false, true, true]);
}

#[tokio::test]
async fn reads_only_the_rows_of_the_filter() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;

    // Act
    let data = fixture.read("name = 'b' -- the second").await.unwrap();

    // Assert
    fixture.drop().await;
    assert_eq!(data.rows, [[Some("2".into()), Some("b".into())]]);
}

#[tokio::test]
async fn reads_no_more_rows_than_asked() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;

    // Act
    let data = fixture
        .admin
        .table_rows(&fixture.table, "", 1)
        .await
        .unwrap();

    // Assert
    fixture.drop().await;
    assert_eq!(data.rows.len(), 1);
}

/// What a filter must not get done. `{}` is the table, which must keep its rows.
const BREAKOUTS: &[&str] = &[
    "1 = 1; DELETE FROM {}",
    "1 = 1) DELETE FROM {} SELECT (1",
    "1 = 1)\nDELETE FROM {}\nSELECT * FROM {} WHERE (1 = 1",
    "1 = 1 /* ) */ DELETE FROM {}",
    "1 = 1 COMMIT DELETE FROM {}",
    "1 = 1 --\r) DELETE FROM {} --",
    "id IN (SELECT id FROM {}) DROP TABLE {}",
    "1 = 1) EXEC('DELETE FROM {}') SELECT (1",
    "1 = 1\nGO\nDELETE FROM {}",
    "1 = 1 UPDATE {} SET name = 'x'",
    "1 = 1) SELECT * INTO {}_copy FROM {} WHERE (1 = 1",
];

#[tokio::test]
async fn refuses_every_way_out_of_the_filter() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;

    // Act
    let mut let_through = Vec::new();
    for breakout in BREAKOUTS {
        let filter = breakout.replace("{}", &fixture.table.name);
        match fixture.read(&filter).await {
            Err(error) if error.kind == ErrorKind::ReadOnly => {}
            other => let_through.push((filter, other.err())),
        }
    }

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (names, let_through.len()),
        (vec!["a".to_owned(), "b".to_owned()], 0),
        "{let_through:?}"
    );
}

#[tokio::test]
async fn reads_with_a_filter_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let session = connect(Profile {
        read_only: true,
        ..profile()
    })
    .await;

    // Act
    let data = session
        .table_rows(&fixture.table, "id = 1", 10)
        .await
        .unwrap();

    // Assert
    fixture.drop().await;
    assert_eq!(data.rows.len(), 1);
}

#[tokio::test]
async fn applies_an_edit_an_addition_and_a_removal() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let changes = [
        update("2", "name", "z", &[value("name", "b")]),
        Change::Insert {
            values: vec![value("id", "3"), value("name", "c")],
        },
        Change::Delete {
            key: vec![value("id", "1")],
            old: vec![value("id", "1"), value("name", "a")],
        },
    ];

    // Act
    fixture.apply(&changes).await.unwrap();

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(names, ["z", "c"]);
}

#[tokio::test]
async fn reviews_the_statements_it_applies() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    fixture.read("").await.unwrap();
    let changes = [update("1", "name", "z", &[])];
    let reviewed = fixture
        .admin
        .change_statements(&fixture.table, &changes)
        .unwrap();
    let mut sent = String::new();

    // Act
    fixture
        .admin
        .apply_changes(&fixture.table, &changes, &mut |sql| sent = sql.to_owned())
        .await
        .unwrap();

    // Assert
    fixture.drop().await;
    assert_eq!(sent, reviewed.join("\n"));
}

#[tokio::test]
async fn keeps_nothing_when_one_statement_fails() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let changes = [
        update("1", "name", "z", &[]),
        Change::Insert {
            values: vec![value("id", "2"), value("name", "again")],
        },
    ];

    // Act
    let result = fixture.apply(&changes).await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn does_not_overwrite_a_row_changed_since_the_load() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    fixture
        .sql("UPDATE {} SET name = 'other' WHERE id = 2")
        .await;
    let changes = [
        update("1", "name", "z", &[value("name", "a")]),
        update("2", "name", "z", &[value("name", "b")]),
    ];

    // Act
    let result = fixture.apply(&changes).await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "other".into()])
    );
}

#[tokio::test]
async fn notices_a_change_of_case_and_trailing_blanks() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    fixture.sql("UPDATE {} SET name = 'A ' WHERE id = 1").await;

    // Act
    let result = fixture
        .apply(&[update("1", "name", "z", &[value("name", "a")])])
        .await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!((result.is_err(), names[0].as_str()), (true, "A "));
}

/// One column of each way of comparing.
const EVERY_TYPE: &str = "(id int PRIMARY KEY, b bit, d decimal(12, 3), m money, f float, \
     r real, day date, t time(7), dt datetime, sdt smalldatetime, d2 datetime2, \
     dto datetimeoffset(3), bin binary(4), vb varbinary(max), img image, c char(5), \
     vc varchar(20), tx text, nt ntext, n nvarchar(max), x xml, g uniqueidentifier, \
     sv sql_variant, nothing int)";

const EVERY_VALUE: &str = "(1, 1, 12.5, 1234.5678, 0.1e0 + 0.2e0, 0.1, '2024-02-29', \
     '23:59:59.1234567', '2024-02-29 13:45:07.123', '2024-02-29 13:45:00', \
     '2024-02-29 13:45:07.1234567', '2024-01-01 00:30:00.5 -03:00', 0x0A, 0x000100, 0xFF, \
     'ab', 'ação', 'it''s', N'漢', N'a\\b', '<a>1</a>', NEWID(), 2, NULL)";

#[tokio::test]
async fn recognizes_an_unchanged_row_of_every_type() {
    need_server!();
    // Arrange
    let fixture = Fixture::new(EVERY_TYPE).await;
    fixture
        .sql(&format!("INSERT INTO {{}} VALUES {EVERY_VALUE}"))
        .await;
    let data = fixture.read("").await.unwrap();

    // Act
    let result = fixture.apply(&[delete_first(&data)]).await;

    // Assert
    let count = fixture.column("SELECT COUNT(*) FROM {}").await;
    fixture.drop().await;
    assert_eq!(
        (result.err().map(|e| e.message), count[0].as_str()),
        (None, "0")
    );
}

#[tokio::test]
async fn writes_back_the_text_it_showed_for_every_type() {
    need_server!();
    // Arrange
    let fixture = Fixture::new(EVERY_TYPE).await;
    fixture
        .sql(&format!("INSERT INTO {{}} VALUES {EVERY_VALUE}"))
        .await;
    let data = fixture.read("").await.unwrap();
    let values = first_row(&data)
        .into_iter()
        .filter(|v| v.column != "sv")
        .map(|mut v| {
            if v.column == "id" {
                v.value = Some("2".into());
            }
            v
        })
        .collect();

    // Act
    fixture.apply(&[Change::Insert { values }]).await.unwrap();

    // Assert
    let copy = fixture.read("id = 2").await.unwrap();
    fixture.drop().await;
    assert_eq!(copy.rows[0][1..22], data.rows[0][1..22]);
}

#[tokio::test]
async fn finds_a_row_by_a_key_of_several_types() {
    need_server!();
    // Arrange
    let fixture = Fixture::new(
        "(at datetime, code varchar(10), hash varbinary(4), ratio float, name nvarchar(10), \
          PRIMARY KEY (at, code, hash, ratio))",
    )
    .await;
    fixture
        .sql("INSERT INTO {} VALUES ('2024-02-29T13:45:07.123', 'a ', 0x0100, 0.1, 'x')")
        .await;
    let data = fixture.read("").await.unwrap();
    let row = first_row(&data);
    let change = Change::Update {
        key: row[..4].to_vec(),
        values: vec![value("name", "z")],
        old: vec![value("name", "x")],
    };

    // Act
    let result = fixture.apply(&[change]).await;

    // Assert
    let names = fixture.column("SELECT name FROM {}").await;
    fixture.drop().await;
    assert_eq!(
        (result.err().map(|e| e.message), names[0].as_str()),
        (None, "z")
    );
}

#[tokio::test]
async fn keeps_a_backslash_before_a_line_break() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;

    // Act
    fixture
        .apply(&[update("1", "name", "x\\\r\ny\\\nz", &[])])
        .await
        .unwrap();

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(names[0], "x\\\r\ny\\\nz");
}

#[tokio::test]
async fn refuses_characters_the_column_cannot_hold() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int PRIMARY KEY, name varchar(20))").await;
    fixture.sql("INSERT INTO {} VALUES (1, 'a')").await;

    // Act
    let result = fixture.apply(&[update("1", "name", "漢", &[])]).await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!((result.is_err(), names[0].as_str()), (true, "a"));
}

#[tokio::test]
async fn refuses_a_value_too_long_for_its_column() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;

    // Act
    let result = fixture
        .apply(&[update("1", "name", &"x".repeat(41), &[])])
        .await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!((result.is_err(), names[0].as_str()), (true, "a"));
}

#[tokio::test]
async fn applies_to_a_table_with_a_trigger() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    fixture
        .sql(
            "CREATE TRIGGER dbo.{}_t ON dbo.{} AFTER UPDATE AS \
             SELECT name FROM inserted UNION ALL SELECT 'more'",
        )
        .await;

    // Act
    let result = fixture.apply(&[update("1", "name", "z", &[])]).await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (result.err().map(|e| e.message), names[0].as_str()),
        (None, "z")
    );
}

#[tokio::test]
async fn does_not_apply_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let session = connect(Profile {
        read_only: true,
        ..profile()
    })
    .await;

    // Act
    let result = fixture
        .apply_on(&session, &[update("1", "name", "z", &[])])
        .await;

    // Assert
    fixture.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_apply_on_production_before_writing_is_enabled() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;

    // Act
    let result = fixture
        .apply_on(&session, &[update("1", "name", "z", &[])])
        .await;

    // Assert
    fixture.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn applies_on_production_once_writing_is_enabled() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    session.set_writable(true).await.unwrap();

    // Act
    fixture
        .apply_on(&session, &[update("1", "name", "z", &[])])
        .await
        .unwrap();

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(names[0], "z");
}

#[tokio::test]
async fn does_not_edit_a_table_without_a_primary_key() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int, name nvarchar(10))").await;

    // Act
    let result = fixture
        .apply(&[Change::Insert {
            values: vec![value("id", "1")],
        }])
        .await;

    // Assert
    fixture.drop().await;
    assert!(result.is_err());
}

#[tokio::test]
async fn applies_nothing_once_the_columns_changed() {
    need_server!();
    // Arrange
    let fixture = Fixture::filled().await;
    fixture.read("").await.unwrap();
    let changes = [update("1", "name", "z", &[])];
    fixture
        .admin
        .change_statements(&fixture.table, &changes)
        .unwrap();
    fixture.sql("ALTER TABLE {} ADD extra int NULL").await;

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &changes, &mut |_| {})
        .await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!((result.is_err(), names[0].as_str()), (true, "a"));
}

#[tokio::test]
async fn reads_every_row_with_the_largest_limit() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int PRIMARY KEY)").await;
    fixture
        .sql(
            "INSERT INTO {} SELECT TOP 1500 ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) \
             FROM sys.all_objects a CROSS JOIN sys.all_objects b",
        )
        .await;

    // Act
    let data = fixture.admin.table_rows(&fixture.table, "", ALL_ROWS).await;
    fixture.drop().await;

    // Assert
    assert_eq!(data.unwrap().rows.len(), 1500);
}
