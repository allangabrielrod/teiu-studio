//! The MySQL table editor against the server from dev/docker-compose.yml. Each
//! test creates its own table, because the database is shared.

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    ALL_ROWS, Change, ColumnValue, DbError, Engine, Environment, ErrorKind, Profile, QueryEvent,
    Session, SslMode, TableData, TableRef,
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

async fn execute(session: &MySqlSession, sql: &str) -> Vec<Vec<Option<String>>> {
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
    admin: MySqlSession,
    table: TableRef,
}

impl Fixture {
    async fn new(test: &str, definition: &str) -> Self {
        let admin = connect(profile()).await;
        let table = TableRef {
            database: "shop_dev".into(),
            schema: "shop_dev".into(),
            name: format!("me_{}_{test}", std::process::id()),
        };
        let fixture = Self { admin, table };
        fixture.sql("DROP TABLE IF EXISTS {}").await;
        fixture
            .sql(&format!("CREATE TABLE {{}} {definition}"))
            .await;
        fixture
    }

    async fn filled(test: &str) -> Self {
        let fixture = Self::new(test, "(id int PRIMARY KEY, name varchar(40) NOT NULL)").await;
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
    async fn apply_on(&self, session: &MySqlSession, changes: &[Change]) -> Result<(), DbError> {
        session.table_rows(&self.table, "", 100).await?;
        session
            .apply_changes(&self.table, changes, &mut |_| {})
            .await
    }

    async fn apply(&self, changes: &[Change]) -> Result<(), DbError> {
        self.apply_on(&self.admin, changes).await
    }

    async fn drop(self) {
        self.sql("DROP TABLE {}").await;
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

fn rename(id: &str, name: &str) -> Change {
    update(id, "name", name, &[])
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

#[tokio::test]
async fn reads_columns_and_the_primary_key_in_key_order() {
    // Arrange
    let fixture = Fixture::new("key_order", "(a int, b int, PRIMARY KEY (b, a))").await;

    // Act
    let data = fixture.read("").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(data.primary_key, ["b", "a"]);
}

#[tokio::test]
async fn sorts_by_the_key_value_and_not_its_text() {
    // Arrange
    let fixture = Fixture::filled("sorting").await;
    fixture.sql("INSERT INTO {} VALUES (10, 'j')").await;

    // Act
    let data = fixture.read("").await.unwrap();
    fixture.drop().await;

    // Assert
    let ids: Vec<_> = data.rows.iter().map(|r| r[0].as_deref()).collect();
    assert_eq!(ids, [Some("1"), Some("2"), Some("10")]);
}

#[tokio::test]
async fn keeps_only_the_rows_matching_the_filter() {
    // Arrange
    let fixture = Fixture::filled("filtering").await;

    // Act
    let data = fixture.read("name = 'b' -- comment").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(data.rows, [[Some("2".into()), Some("b".into())]]);
}

#[tokio::test]
async fn does_not_run_a_second_statement_typed_in_the_filter() {
    // Arrange
    let fixture = Fixture::filled("injection").await;
    let filter = format!("1); COMMIT; DELETE FROM {}; SELECT (1", fixture.table.name);

    // Act
    let result = fixture.read(&filter).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn does_not_run_a_statement_hidden_in_an_executable_comment() {
    // Arrange
    let fixture = Fixture::filled("executable").await;
    let filter = format!("1) /*!; DELETE FROM {} */ -- ", fixture.table.name);

    // Act
    let result = fixture.read(&filter).await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_let_the_filter_write_a_file_on_the_server() {
    // Arrange
    let fixture = Fixture::filled("outfile").await;

    // Act
    let result = fixture.read("1) INTO OUTFILE '/tmp/teiu_filter' -- ").await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_let_a_function_in_the_filter_write() {
    // Arrange
    let fixture = Fixture::filled("function_filter").await;
    let function = format!("{}_write", fixture.table.name);
    let create = format!(
        "DROP FUNCTION IF EXISTS {function};\nDELIMITER $$\n\
         CREATE FUNCTION {function}() RETURNS INT MODIFIES SQL DATA \
         BEGIN UPDATE {} SET name = 'written'; RETURN 1; END$$",
        fixture.table.name
    );
    execute(&fixture.admin, &create).await;

    // Act
    let result = fixture.read(&format!("{function}() = 1")).await;
    let names = fixture.names().await;
    execute(&fixture.admin, &format!("DROP FUNCTION {function}")).await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, names),
        (ErrorKind::ReadOnly, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn applies_an_insert_an_update_and_a_delete() {
    // Arrange
    let fixture = Fixture::filled("apply").await;
    let changes = [
        Change::Insert {
            values: vec![value("id", "3"), value("name", "c")],
        },
        rename("1", "O'Brien \\ \"x\""),
        Change::Delete {
            key: vec![value("id", "2")],
            old: vec![value("name", "b")],
        },
    ];

    // Act
    fixture.apply(&changes).await.unwrap();
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(names, ["O'Brien \\ \"x\"", "c"]);
}

#[tokio::test]
async fn applies_nothing_when_a_later_statement_fails() {
    // Arrange
    let fixture = Fixture::filled("failure").await;
    let duplicate = Change::Insert {
        values: vec![value("id", "2"), value("name", "c")],
    };

    // Act
    let result = fixture.apply(&[rename("1", "z"), duplicate]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, names),
        (ErrorKind::Sql, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn refuses_a_value_that_does_not_fit_instead_of_cutting_it() {
    // Arrange
    let fixture = Fixture::filled("strict").await;

    // Act
    let result = fixture.apply(&[rename("1", &"x".repeat(41))]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn accepts_an_update_that_leaves_the_stored_value_as_it_was() {
    // Arrange
    let fixture = Fixture::new("same", "(id int PRIMARY KEY, total decimal(10, 2))").await;
    fixture.sql("INSERT INTO {} VALUES (1, 1.50)").await;

    // Act
    let result = fixture.apply(&[update("1", "total", "1.5", &[])]).await;
    fixture.drop().await;

    // Assert
    assert!(result.is_ok());
}

#[tokio::test]
async fn rolls_back_when_a_row_is_no_longer_there() {
    // Arrange
    let fixture = Fixture::filled("missing_row").await;

    // Act
    let result = fixture.apply(&[rename("1", "z"), rename("9", "z")]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn rolls_back_when_a_statement_would_change_two_rows() {
    // Arrange
    // Two different floats that the server writes as the same text.
    let fixture = Fixture::new("two_rows", "(id float PRIMARY KEY, name varchar(10))").await;
    fixture
        .sql("INSERT INTO {} VALUES (1.0000001, 'a'), (1.0000002, 'b')")
        .await;

    // Act
    let result = fixture.apply(&[rename("1", "z")]).await;
    let changed = fixture
        .column("SELECT COUNT(*) FROM {} WHERE name = 'z'")
        .await;
    fixture.drop().await;

    // Assert
    assert_eq!((result.is_err(), changed), (true, vec!["0".into()]));
}

#[tokio::test]
async fn does_not_overwrite_a_value_changed_by_someone_else() {
    // Arrange
    let fixture = Fixture::filled("overwrite").await;
    let change = update("1", "name", "mine", &[value("name", "a")]);
    fixture
        .sql("UPDATE {} SET name = 'theirs' WHERE id = 1")
        .await;

    // Act
    let result = fixture.apply(&[change]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["theirs".into(), "b".into()])
    );
}

#[tokio::test]
async fn sees_a_change_of_case_made_by_someone_else() {
    // Arrange
    let fixture = Fixture::filled("case").await;
    let change = update("1", "name", "mine", &[value("name", "a")]);
    fixture.sql("UPDATE {} SET name = 'A' WHERE id = 1").await;

    // Act
    let result = fixture.apply(&[change]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["A".into(), "b".into()])
    );
}

#[tokio::test]
async fn does_not_delete_a_row_changed_by_someone_else() {
    // Arrange
    let fixture = Fixture::filled("delete_changed").await;
    let change = Change::Delete {
        key: vec![value("id", "1")],
        old: vec![value("name", "a")],
    };
    fixture
        .sql("UPDATE {} SET name = 'theirs' WHERE id = 1")
        .await;

    // Act
    let result = fixture.apply(&[change]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["theirs".into(), "b".into()])
    );
}

const EVERY_TYPE: &str = "(id bigint PRIMARY KEY, u bigint unsigned, d decimal(30, 10), \
    f float, x double, b varbinary(8), l blob, fixed binary(4), j json, bits bit(12), \
    g point, e enum('one', 'two'), s set('a', 'b'), day date, at datetime(6), \
    stamp timestamp(3) NULL, t time, y year, latin varchar(20) CHARACTER SET latin1, \
    n varchar(10), made int AS (id % 10) STORED, note text)";

async fn every_type(test: &str) -> Fixture {
    let fixture = Fixture::new(test, EVERY_TYPE).await;
    fixture
        .sql(
            "INSERT INTO {} (id, u, d, f, x, b, l, fixed, j, bits, g, e, s, day, at, stamp, t, y, \
             latin, n, note) VALUES (9007199254740993, 18446744073709551615, \
             12345678901234567890.0123456789, 3.14159, 0.1, X'00FF27', X'', X'01', \
             '{\"b\": 1, \"a\": \"q\\\\\"uote\", \"n\": 18446744073709551615}', b'101000000001', \
             ST_GeomFromText('POINT(1 2)'), 'two', 'a,b', '2024-02-29', \
             '2024-01-02 03:04:05.123456', '2024-01-02 03:04:05.123', '-12:34:56', 2024, \
             'café', NULL, 'line\\nnext\\0end \\\\ ''q''')",
        )
        .await;
    fixture
}

#[tokio::test]
async fn deletes_a_row_of_every_type_that_nobody_changed() {
    // Arrange
    let fixture = every_type("delete_types").await;
    let row = first_row(&fixture.read("").await.unwrap());
    let change = Change::Delete {
        key: vec![row[0].clone()],
        old: row,
    };

    // Act
    let result = fixture.apply(&[change]).await;
    let left = fixture.column("SELECT COUNT(*) FROM {}").await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.map_err(|e| e.detail), left),
        (Ok(()), vec!["0".into()])
    );
}

#[tokio::test]
async fn writes_back_every_type_as_it_was_read() {
    // Arrange
    let fixture = every_type("write_types").await;
    let before = fixture.read("").await.unwrap();
    let row = first_row(&before);
    let values: Vec<_> = row
        .iter()
        .zip(&before.columns)
        .filter(|(v, c)| v.column != "id" && !c.generated)
        .map(|(v, _)| v.clone())
        .collect();
    let change = Change::Update {
        key: vec![row[0].clone()],
        old: values.clone(),
        values,
    };

    // Act
    let result = fixture.apply(&[change]).await;
    let after = fixture.read("").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.map_err(|e| e.detail), after.rows),
        (Ok(()), before.rows)
    );
}

#[tokio::test]
async fn shows_binary_and_bit_values_in_hexadecimal() {
    // Arrange
    let fixture = every_type("hex").await;

    // Act
    let row = first_row(&fixture.read("").await.unwrap());
    fixture.drop().await;

    // Assert
    let shown = |name: &str| row.iter().find(|v| v.column == name).unwrap().value.clone();
    assert_eq!(
        [shown("b"), shown("fixed"), shown("bits")],
        [
            Some("0x00FF27".into()),
            Some("0x01000000".into()),
            Some("0x0A01".into())
        ]
    );
}

#[tokio::test]
async fn flags_a_very_long_value_as_cut() {
    // Arrange
    let fixture = Fixture::new("long", "(id int PRIMARY KEY, t longtext, b longblob)").await;
    fixture
        .sql("INSERT INTO {} VALUES (1, REPEAT('x', 3000000), REPEAT('y', 3000000))")
        .await;

    // Act
    let data = fixture.read("").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(data.clipped, [(0, 1), (0, 2)]);
}

#[tokio::test]
async fn keeps_a_very_long_value_when_another_column_changes() {
    // Arrange
    let fixture = Fixture::new("keep_long", "(id int PRIMARY KEY, t longtext, n int)").await;
    fixture
        .sql("INSERT INTO {} VALUES (1, REPEAT('x', 3000000), 1)")
        .await;

    // Act
    fixture.apply(&[update("1", "n", "2", &[])]).await.unwrap();
    let length = fixture.column("SELECT LENGTH(t) FROM {}").await;
    fixture.drop().await;

    // Assert
    assert_eq!(length, ["3000000"]);
}

#[tokio::test]
async fn marks_only_computed_columns_as_generated() {
    // Arrange
    let fixture = Fixture::new(
        "generated",
        "(id int AUTO_INCREMENT PRIMARY KEY, at timestamp DEFAULT CURRENT_TIMESTAMP, \
         n int, made int AS (n + 1) VIRTUAL)",
    )
    .await;

    // Act
    let data = fixture.read("").await.unwrap();
    fixture.drop().await;

    // Assert
    let generated: Vec<_> = data.columns.iter().map(|c| c.generated).collect();
    assert_eq!(generated, [false, false, false, true]);
}

#[tokio::test]
async fn inserts_a_row_of_defaults() {
    // Arrange
    let fixture = Fixture::new(
        "defaults",
        "(id int AUTO_INCREMENT PRIMARY KEY, n int DEFAULT 7)",
    )
    .await;

    // Act
    fixture
        .apply(&[Change::Insert { values: vec![] }])
        .await
        .unwrap();
    let values = fixture.column("SELECT n FROM {}").await;
    fixture.drop().await;

    // Assert
    assert_eq!(values, ["7"]);
}

#[tokio::test]
async fn refuses_a_table_that_cannot_undo_changes() {
    // Arrange
    let fixture = Fixture::new("myisam", "(id int PRIMARY KEY, name text) ENGINE = MyISAM").await;
    let insert = Change::Insert {
        values: vec![value("id", "1")],
    };

    // Act
    let result = fixture.apply(&[insert]).await;
    let rows = fixture.sql("SELECT * FROM {}").await;
    fixture.drop().await;

    // Assert
    assert_eq!((result.is_err(), rows.len()), (true, 0));
}

#[tokio::test]
async fn refuses_changes_to_a_table_without_a_primary_key() {
    // Arrange
    let fixture = Fixture::new("no_key", "(id int, name text)").await;
    let insert = Change::Insert {
        values: vec![value("id", "1")],
    };

    // Act
    let result = fixture.apply(&[insert]).await;
    let rows = fixture.sql("SELECT * FROM {}").await;
    fixture.drop().await;

    // Assert
    assert_eq!((result.is_err(), rows.len()), (true, 0));
}

#[tokio::test]
async fn refuses_a_key_that_is_not_the_primary_key() {
    // Arrange
    let fixture = Fixture::filled("wrong_key").await;
    let by_name = Change::Delete {
        key: vec![value("name", "a")],
        old: vec![],
    };

    // Act
    let result = fixture.apply(&[by_name]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn refuses_to_apply_once_the_columns_changed() {
    // Arrange
    let fixture = Fixture::filled("altered").await;
    fixture.read("").await.unwrap();
    fixture.sql("ALTER TABLE {} ADD COLUMN more int").await;

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn runs_nothing_but_what_was_reviewed_after_a_reload() {
    // Arrange
    let fixture = Fixture::filled("reloaded").await;
    let changes = [rename("1", "z")];
    fixture.read("").await.unwrap();
    fixture
        .admin
        .change_statements(&fixture.table, &changes)
        .unwrap();
    fixture
        .sql("ALTER TABLE {} MODIFY name varbinary(40) NOT NULL")
        .await;
    fixture.read("").await.unwrap();

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &changes, &mut |_| {})
        .await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn refuses_a_table_of_another_database() {
    // Arrange
    let fixture = Fixture::filled("other_database").await;
    let other = TableRef {
        schema: "mysql".into(),
        name: "user".into(),
        ..fixture.table.clone()
    };

    // Act
    let result = fixture.admin.table_rows(&other, "", 10).await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
}

#[tokio::test]
async fn blocks_production_until_writing_is_enabled() {
    // Arrange
    let fixture = Fixture::filled("production").await;
    let production = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;

    // Act
    let result = fixture.apply_on(&production, &[rename("1", "z")]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, names),
        (ErrorKind::ReadOnly, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn writes_to_production_once_writing_is_enabled() {
    // Arrange
    let fixture = Fixture::filled("enabled").await;
    let production = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    production.set_writable(true).await.unwrap();

    // Act
    fixture
        .apply_on(&production, &[rename("1", "z")])
        .await
        .unwrap();
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(names, ["z", "b"]);
}

#[tokio::test]
async fn never_writes_on_a_read_only_connection() {
    // Arrange
    let fixture = Fixture::filled("read_only").await;
    let read_only = connect(Profile {
        read_only: true,
        ..profile()
    })
    .await;

    // Act
    let result = fixture.apply_on(&read_only, &[rename("1", "z")]).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(
        (result.unwrap_err().kind, names),
        (ErrorKind::ReadOnly, vec!["a".into(), "b".into()])
    );
}

#[tokio::test]
async fn does_not_join_a_transaction_open_in_the_editor() {
    // Arrange
    let fixture = Fixture::filled("open_transaction").await;
    fixture
        .sql("START TRANSACTION; INSERT INTO {} VALUES (3, 'c')")
        .await;

    // Act
    fixture.apply(&[rename("1", "z")]).await.unwrap();
    fixture.sql("ROLLBACK").await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(names, ["z", "b"]);
}

#[tokio::test]
async fn reads_every_row_with_the_largest_limit() {
    // Arrange
    let fixture = Fixture::new("all_rows", "(id int AUTO_INCREMENT PRIMARY KEY)").await;
    fixture.sql("INSERT INTO {} VALUES ()").await;
    // Each insert doubles the table: 2,048 rows.
    for _ in 0..11 {
        fixture.sql("INSERT INTO {} (id) SELECT NULL FROM {}").await;
    }

    // Act
    let data = fixture.admin.table_rows(&fixture.table, "", ALL_ROWS).await;
    fixture.drop().await;

    // Assert
    assert_eq!(data.unwrap().rows.len(), 2048);
}
