//! Needs the MySQL server from dev/docker-compose.yml:
//! `docker compose -f dev/docker-compose.yml up -d`

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    ColumnDefinition, DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session,
    SslMode, TableRef, TableStructure,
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

fn read_only() -> Profile {
    Profile {
        read_only: true,
        ..profile()
    }
}

fn production() -> Profile {
    Profile {
        environment: Environment::Production,
        ..profile()
    }
}

async fn connect(profile: Profile) -> MySqlSession {
    MySqlSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn script(session: &MySqlSession, sql: &str) -> Vec<Vec<Option<String>>> {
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

fn table(name: &str) -> TableRef {
    TableRef {
        database: "shop_dev".into(),
        schema: "shop_dev".into(),
        name: name.into(),
    }
}

/// A writable session and a table with one row, for one test alone.
async fn one_row(name: &str) -> MySqlSession {
    let session = connect(profile()).await;
    let sql = format!(
        "DROP TABLE IF EXISTS {name}; CREATE TABLE {name} (n INT PRIMARY KEY); \
         INSERT INTO {name} VALUES (1)"
    );
    script(&session, &sql).await;
    session
}

async fn drop_table(session: &MySqlSession, name: &str) {
    script(session, &format!("DROP TABLE {name}")).await;
}

fn column(name: &str, data_type: &str, default: Option<&str>) -> ColumnDefinition {
    ColumnDefinition {
        name: name.into(),
        data_type: data_type.into(),
        nullable: true,
        default: default.map(Into::into),
    }
}

async fn add(
    session: &MySqlSession,
    name: &str,
    column: &ColumnDefinition,
) -> (Result<(), DbError>, Option<String>) {
    let mut sent = None;
    let result = session
        .add_column(&table(name), column, &mut |sql| sent = Some(sql.to_owned()))
        .await;
    (result, sent)
}

async fn structure(session: &MySqlSession, name: &str) -> TableStructure {
    session.table_structure(&table(name)).await.unwrap()
}

/// How an attempt to add a column on `profile` ended, what was sent, and the
/// number of columns left.
async fn attempt(name: &str, profile: Profile) -> (Option<ErrorKind>, Option<String>, usize) {
    let writer = one_row(name).await;
    let other = connect(profile).await;
    let (result, sent) = add(&other, name, &column("note", "int", None)).await;
    let columns = structure(&writer, name).await.columns.len();
    drop_table(&writer, name).await;
    (result.err().map(|e| e.kind), sent, columns)
}

#[tokio::test]
async fn a_read_only_connection_adds_no_column() {
    // Act
    let outcome = attempt("structure_read_only", read_only()).await;

    // Assert
    assert_eq!(outcome, (Some(ErrorKind::ReadOnly), None, 1));
}

#[tokio::test]
async fn production_adds_no_column_until_writing_is_enabled() {
    // Act
    let outcome = attempt("structure_production", production()).await;

    // Assert
    assert_eq!(outcome, (Some(ErrorKind::ReadOnly), None, 1));
}

#[tokio::test]
async fn production_adds_a_column_once_writing_is_enabled() {
    // Arrange
    let name = "structure_enabled";
    let writer = one_row(name).await;
    let session = connect(production()).await;
    session.set_writable(true).await.unwrap();

    // Act
    let (result, _) = add(&session, name, &column("note", "int", None)).await;

    // Assert
    let columns = structure(&writer, name).await.columns.len();
    drop_table(&writer, name).await;
    result.unwrap();
    assert_eq!(columns, 2);
}

#[tokio::test]
async fn sends_the_statement_it_showed() {
    // Arrange
    let name = "structure_shown";
    let session = one_row(name).await;
    let note = column("note", "varchar(10)", Some("a"));
    let shown = session.add_column_statement(&table(name), &note).unwrap();

    // Act
    let (result, sent) = add(&session, name, &note).await;

    // Assert
    drop_table(&session, name).await;
    result.unwrap();
    assert_eq!(sent, Some(shown));
}

#[tokio::test]
async fn keeps_a_default_and_a_name_with_quotes_as_typed() {
    // Arrange
    let name = "structure_quotes";
    let session = one_row(name).await;
    let value = r"a'b\c\'; DROP TABLE x; --";

    // Act
    let (result, _) = add(&session, name, &column("it`s", "varchar(40)", Some(value))).await;

    // Assert
    let stored = script(&session, &format!("SELECT `it``s` FROM {name}")).await;
    drop_table(&session, name).await;
    result.unwrap();
    assert_eq!(stored, [[Some(value.to_owned())]]);
}

#[tokio::test]
async fn adds_a_text_column_with_a_default() {
    // Arrange
    let name = "structure_text";
    let session = one_row(name).await;

    // Act
    let (result, _) = add(&session, name, &column("note", "text", Some("a"))).await;

    // Assert
    drop_table(&session, name).await;
    result.unwrap();
}

#[tokio::test]
async fn an_open_transaction_stays_open_when_another_table_gets_a_column() {
    // Arrange
    let (name, other) = ("structure_open", "structure_open_other");
    let session = one_row(name).await;
    one_row(other).await;
    script(&session, &format!("BEGIN; INSERT INTO {name} VALUES (2)")).await;

    // Act
    let (result, _) = add(&session, other, &column("note", "int", None)).await;

    // Assert
    script(&session, "ROLLBACK").await;
    let count = script(&session, &format!("SELECT COUNT(*) FROM {name}")).await;
    drop_table(&session, name).await;
    drop_table(&session, other).await;
    result.unwrap();
    assert_eq!(count, [[Some("1".to_owned())]]);
}

/// Every kind of key and default the view shows, read once from a table of its own.
async fn sample(name: &str) -> TableStructure {
    let session = connect(profile()).await;
    let parent = format!("{name}_parent");
    let sql = format!(
        "DROP TABLE IF EXISTS {name}, {parent}; \
         CREATE TABLE {parent} (id INT PRIMARY KEY); \
         CREATE TABLE {name} (a INT AUTO_INCREMENT, b INT NOT NULL, \
           code VARCHAR(20) DEFAULT 'x' UNIQUE, parent INT, \
           at DATETIME DEFAULT CURRENT_TIMESTAMP, twice INT AS (b * 2) STORED, \
           PRIMARY KEY (a, b), FOREIGN KEY (parent) REFERENCES {parent} (id), \
           KEY mixed (code(3), (b + 1)))"
    );
    script(&session, &sql).await;
    let read = structure(&session, name).await;
    script(&session, &format!("DROP TABLE {name}, {parent}")).await;
    read
}

#[tokio::test]
async fn reads_the_types_and_defaults_of_the_columns() {
    // Act
    let read = sample("structure_columns").await;

    // Assert
    let columns: Vec<_> = read
        .columns
        .iter()
        .map(|c| (c.data_type.as_str(), c.nullable, c.default.as_deref()))
        .collect();
    assert_eq!(
        columns,
        [
            ("int", false, Some("auto_increment")),
            ("int", false, None),
            ("varchar(20)", true, Some("'x'")),
            ("int", true, None),
            ("datetime", true, Some("CURRENT_TIMESTAMP")),
            ("int", true, Some("GENERATED ALWAYS AS ((`b` * 2))")),
        ]
    );
}

#[tokio::test]
async fn reads_the_keys_of_the_columns() {
    // Act
    let read = sample("structure_keys").await;

    // Assert
    let keys: Vec<_> = read
        .columns
        .iter()
        .map(|c| (c.primary, c.unique, c.references.clone()))
        .collect();
    let none = Vec::<String>::new();
    assert_eq!(
        keys,
        [
            (true, false, none.clone()),
            (true, false, none.clone()),
            (false, true, none.clone()),
            (false, false, vec!["structure_keys_parent.id".to_owned()]),
            (false, false, none.clone()),
            (false, false, none),
        ]
    );
}

#[tokio::test]
async fn reads_the_indexes_with_the_primary_key_first() {
    // Act
    let read = sample("structure_indexes").await;

    // Assert
    let indexes: Vec<_> = read
        .indexes
        .iter()
        .map(|i| (i.name.as_str(), i.columns.join(", "), i.unique))
        .collect();
    assert_eq!(
        indexes,
        [
            ("PRIMARY", "a, b".to_owned(), true),
            ("code", "code".to_owned(), true),
            ("mixed", "code(3), ((`b` + 1))".to_owned(), false),
            ("parent", "parent".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn says_that_a_missing_table_was_not_found() {
    // Arrange
    let session = connect(profile()).await;

    // Act
    let result = session.table_structure(&table("structure_missing")).await;

    // Assert
    assert_eq!(result.unwrap_err().message, "Table not found");
}
