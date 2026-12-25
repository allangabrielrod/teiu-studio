//! Needs the MySQL server from dev/docker-compose.yml:
//! `docker compose -f dev/docker-compose.yml up -d`

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    DiagramColumn, Engine, Environment, Profile, SchemaDiagram, Session, SslMode,
};

fn profile(read_only: bool) -> Profile {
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
        read_only,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

async fn connect(read_only: bool) -> MySqlSession {
    MySqlSession::connect(profile(read_only), "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn script(session: &MySqlSession, sql: &str) {
    session.execute(sql, 10, &mut |_| {}).await.unwrap();
}

/// The diagram of a database made by `setup` for one test alone, read by a
/// session opened as `read_only` says and dropped afterwards. `{db}` in `setup`
/// stands for its name, and `{db}_other` is a second database.
async fn diagram_of(db: &str, setup: &str, read_only: bool) -> SchemaDiagram {
    let writer = connect(false).await;
    let drop = format!("DROP DATABASE IF EXISTS {db}; DROP DATABASE IF EXISTS {db}_other");
    script(&writer, &drop).await;
    script(
        &writer,
        &format!(
            "CREATE DATABASE {db}; CREATE DATABASE {db}_other; USE {db}; {}",
            setup.replace("{db}", db)
        ),
    )
    .await;
    let reader = connect(read_only).await;
    let diagram = reader.schema_diagram(db, db).await;
    script(&writer, &drop).await;
    diagram.unwrap()
}

fn column<'a>(diagram: &'a SchemaDiagram, table: &str, column: &str) -> &'a DiagramColumn {
    let table = diagram.tables.iter().find(|t| t.name == table).unwrap();
    table.columns.iter().find(|c| c.name == column).unwrap()
}

#[tokio::test]
async fn columns_come_in_order_with_their_types() {
    // Act
    let diagram = diagram_of(
        "diagram_columns",
        "CREATE TABLE item (z INT, a VARCHAR(20))",
        false,
    )
    .await;

    // Assert
    let columns: Vec<(&str, &str)> = diagram.tables[0]
        .columns
        .iter()
        .map(|c| (c.name.as_str(), c.data_type.as_str()))
        .collect();
    assert_eq!(columns, [("z", "int"), ("a", "varchar(20)")]);
}

#[tokio::test]
async fn views_are_left_out() {
    // Act
    let diagram = diagram_of(
        "diagram_views",
        "CREATE TABLE item (n INT); CREATE VIEW item_view AS SELECT n FROM item",
        false,
    )
    .await;

    // Assert
    let names: Vec<&str> = diagram.tables.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["item"]);
}

#[tokio::test]
async fn every_column_of_the_primary_key_is_marked() {
    // Act
    let diagram = diagram_of(
        "diagram_primary",
        "CREATE TABLE item (a INT, b INT, c INT, PRIMARY KEY (b, a))",
        false,
    )
    .await;

    // Assert
    let marks = ["a", "b", "c"].map(|c| column(&diagram, "item", c).primary);
    assert_eq!(marks, [true, true, false]);
}

#[tokio::test]
async fn a_unique_column_is_not_taken_for_a_primary_key() {
    // Act
    let diagram = diagram_of(
        "diagram_unique",
        "CREATE TABLE item (code INT NOT NULL UNIQUE)",
        false,
    )
    .await;

    // Assert
    assert!(!column(&diagram, "item", "code").primary);
}

#[tokio::test]
async fn a_foreign_key_pairs_its_columns_in_order() {
    // Act
    let diagram = diagram_of(
        "diagram_pairs",
        "CREATE TABLE parent (x INT, y INT, PRIMARY KEY (x, y)); \
         CREATE TABLE child (p INT, q INT, FOREIGN KEY (q, p) REFERENCES parent (x, y))",
        false,
    )
    .await;

    // Assert
    let relations: Vec<_> = diagram
        .relations
        .iter()
        .map(|r| {
            (
                r.table.as_str(),
                r.columns.join(","),
                r.target.as_str(),
                r.target_columns.join(","),
            )
        })
        .collect();
    assert_eq!(
        relations,
        [("child", "q,p".to_owned(), "parent", "x,y".to_owned())]
    );
}

const ELSEWHERE: &str = "CREATE TABLE {db}_other.parent (id INT PRIMARY KEY); \
     CREATE TABLE parent (id INT PRIMARY KEY); \
     CREATE TABLE child (p INT, FOREIGN KEY (p) REFERENCES {db}_other.parent (id))";

#[tokio::test]
async fn a_key_to_another_database_has_no_line() {
    // Act
    let diagram = diagram_of("diagram_line", ELSEWHERE, false).await;

    // Assert
    assert!(diagram.relations.is_empty());
}

#[tokio::test]
async fn a_key_to_another_database_keeps_its_mark() {
    // Act
    let diagram = diagram_of("diagram_mark", ELSEWHERE, false).await;

    // Assert
    assert!(column(&diagram, "child", "p").foreign);
}

#[tokio::test]
async fn a_read_only_connection_reads_the_diagram() {
    // Act
    let diagram = diagram_of("diagram_read_only", "CREATE TABLE item (n INT)", true).await;

    // Assert
    assert_eq!(diagram.tables.len(), 1);
}
