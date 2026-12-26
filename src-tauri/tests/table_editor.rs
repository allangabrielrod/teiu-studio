//! The table editor against the database from dev/docker-compose.yml. Each test
//! creates its own schema, because the database is shared.

use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{
    ALL_ROWS, Change, ColumnValue, DbError, Environment, ErrorKind, Profile, QueryEvent, Session,
    SslMode, TableData, TableRef,
};

fn profile() -> Profile {
    Profile {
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
    }
}

async fn connect(profile: Profile) -> PgSession {
    PgSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn execute(session: &PgSession, sql: &str) -> Vec<Vec<Option<String>>> {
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

/// A throwaway schema holding the table `items`.
struct Fixture {
    admin: PgSession,
    table: TableRef,
}

impl Fixture {
    async fn new(test: &str, definition: &str) -> Self {
        let admin = connect(profile()).await;
        let schema = format!("te_{}_{test}", std::process::id());
        let sql = format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; \
             CREATE TABLE {schema}.items {definition}"
        );
        execute(&admin, &sql).await;
        let table = TableRef {
            database: "shop_dev".into(),
            schema,
            name: "items".into(),
        };
        Self { admin, table }
    }

    async fn filled(test: &str) -> Self {
        let fixture = Self::new(test, "(id int PRIMARY KEY, name text NOT NULL)").await;
        fixture
            .sql("INSERT INTO {} VALUES (1, 'a'), (2, 'b')")
            .await;
        fixture
    }

    async fn sql(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        let name = format!("{}.items", self.table.schema);
        execute(&self.admin, &sql.replace("{}", &name)).await
    }

    async fn names(&self) -> Vec<String> {
        let rows = self.sql("SELECT name FROM {} ORDER BY id").await;
        rows.into_iter().filter_map(|mut r| r.remove(0)).collect()
    }

    async fn read(&self, filter: &str) -> Result<TableData, DbError> {
        self.admin.table_rows(&self.table, filter, 100).await
    }

    async fn drop(self) {
        let sql = format!("DROP SCHEMA {} CASCADE", self.table.schema);
        execute(&self.admin, &sql).await;
    }
}

fn value(column: &str, value: &str) -> ColumnValue {
    ColumnValue {
        column: column.into(),
        value: Some(value.into()),
    }
}

fn rename(id: &str, name: &str) -> Change {
    Change::Update {
        key: vec![value("id", id)],
        values: vec![value("name", name)],
        old: vec![],
    }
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
    let filter = format!(
        "true); COMMIT; DELETE FROM {}.items; SELECT (true",
        fixture.table.schema
    );

    // Act
    let _ = fixture.read(&filter).await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(names, ["a", "b"]);
}

#[tokio::test]
async fn does_not_let_a_function_in_the_filter_write() {
    // Arrange
    let fixture = Fixture::filled("read_only_filter").await;
    let sequence = format!("{}.counter", fixture.table.schema);
    execute(&fixture.admin, &format!("CREATE SEQUENCE {sequence}")).await;

    // Act
    let result = fixture.read(&format!("nextval('{sequence}') > 0")).await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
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
            old: vec![],
        },
    ];

    // Act
    fixture
        .admin
        .apply_changes(&fixture.table, &changes, &mut |_| {})
        .await
        .unwrap();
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
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[rename("1", "z"), duplicate], &mut |_| {})
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Sql);
    assert_eq!(names, ["a", "b"]);
}

#[tokio::test]
async fn rolls_back_when_a_row_is_no_longer_there() {
    // Arrange
    let fixture = Fixture::filled("missing_row").await;

    // Act
    let result = fixture
        .admin
        .apply_changes(
            &fixture.table,
            &[rename("1", "z"), rename("9", "z")],
            &mut |_| {},
        )
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names, ["a", "b"]);
}

#[tokio::test]
async fn rolls_back_when_a_statement_would_change_two_rows() {
    // Arrange
    let fixture = Fixture::filled("two_rows").await;
    let child = format!("{}.child", fixture.table.schema);
    let sql =
        format!("CREATE TABLE {child} () INHERITS ({{}}); INSERT INTO {child} VALUES (1, 'x')");
    fixture.sql(&sql).await;

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
        .await;
    let changed = fixture
        .sql("SELECT count(*) FROM {} WHERE name = 'z'")
        .await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
    assert_eq!(changed, [[Some("0".into())]]);
}

#[tokio::test]
async fn refuses_changes_to_a_table_without_a_primary_key() {
    // Arrange
    let fixture = Fixture::new("no_key", "(id int, name text)").await;
    let insert = Change::Insert {
        values: vec![value("id", "1")],
    };

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[insert], &mut |_| {})
        .await;
    let rows = fixture.sql("SELECT * FROM {}").await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
    assert!(rows.is_empty());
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
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[by_name], &mut |_| {})
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert!(result.is_err());
    assert_eq!(names, ["a", "b"]);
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
    let result = production
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(names, ["a", "b"]);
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
    production
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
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
        ssh: None,
        oracle: None,
        redis: None,
        ..profile()
    })
    .await;

    // Act
    let result = read_only
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
        .await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert_eq!(names, ["a", "b"]);
}

#[tokio::test]
async fn does_not_join_a_transaction_open_in_the_editor() {
    // Arrange
    let fixture = Fixture::filled("open_transaction").await;
    fixture.sql("BEGIN; INSERT INTO {} VALUES (3, 'c')").await;

    // Act
    fixture
        .admin
        .apply_changes(&fixture.table, &[rename("1", "z")], &mut |_| {})
        .await
        .unwrap();
    fixture.sql("ROLLBACK").await;
    let names = fixture.names().await;
    fixture.drop().await;

    // Assert
    assert_eq!(names, ["z", "b"]);
}

#[tokio::test]
async fn does_not_overwrite_a_value_changed_by_someone_else() {
    // Arrange
    let fixture = Fixture::filled("does_not_overwrite_a").await;
    let change = Change::Update {
        key: vec![value("id", "1")],
        values: vec![value("name", "mine")],
        old: vec![value("name", "a")],
    };
    fixture
        .sql("UPDATE {} SET name = 'theirs' WHERE id = 1")
        .await;

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[change], &mut |_| {})
        .await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["theirs".to_owned(), "b".to_owned()])
    );
}

#[tokio::test]
async fn does_not_delete_a_row_changed_by_someone_else() {
    // Arrange
    let fixture = Fixture::filled("does_not_delete_a_ro").await;
    let change = Change::Delete {
        key: vec![value("id", "1")],
        old: vec![value("name", "a")],
    };
    fixture
        .sql("UPDATE {} SET name = 'theirs' WHERE id = 1")
        .await;

    // Act
    let result = fixture
        .admin
        .apply_changes(&fixture.table, &[change], &mut |_| {})
        .await;

    // Assert
    let names = fixture.names().await;
    fixture.drop().await;
    assert_eq!(
        (result.is_err(), names),
        (true, vec!["theirs".to_owned(), "b".to_owned()])
    );
}

#[tokio::test]
async fn reads_every_row_with_the_largest_limit() {
    // Arrange
    let fixture = Fixture::new("all_rows", "(id int PRIMARY KEY)").await;
    fixture
        .sql("INSERT INTO {} SELECT generate_series(1, 1500)")
        .await;

    // Act
    let data = fixture.admin.table_rows(&fixture.table, "", ALL_ROWS).await;
    fixture.drop().await;

    // Assert
    assert_eq!(data.unwrap().rows.len(), 1500);
}
