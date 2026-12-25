//! The structure view against the database from dev/docker-compose.yml. Each
//! test creates its own schema, because the database is shared.

use teiu_studio_lib::drivers::postgres::PgSession;
use teiu_studio_lib::drivers::{
    ColumnDefinition, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode,
    StructureColumn, TableRef,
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

async fn execute(session: &PgSession, sql: &str) {
    session
        .execute(sql, 100, &mut |_: QueryEvent| {})
        .await
        .unwrap();
}

/// A throwaway schema holding the tables `parents` and `items`.
struct Fixture {
    admin: PgSession,
    table: TableRef,
}

impl Fixture {
    async fn new(test: &str) -> Self {
        let admin = connect(profile()).await;
        let schema = format!("ts_{}_{test}", std::process::id());
        let sql = format!(
            "DROP SCHEMA IF EXISTS {schema} CASCADE; CREATE SCHEMA {schema}; \
             CREATE TABLE {schema}.parents (id int PRIMARY KEY); \
             CREATE TABLE {schema}.items (\
               id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, \
               parent_id int REFERENCES {schema}.parents, \
               code text NOT NULL UNIQUE, \
               status text DEFAULT 'new', \
               a int, b int, UNIQUE (a, b)); \
             CREATE INDEX items_lower ON {schema}.items (lower(status)); \
             INSERT INTO {schema}.items (code) VALUES ('x')"
        );
        execute(&admin, &sql).await;
        let table = TableRef {
            database: "shop_dev".into(),
            schema,
            name: "items".into(),
        };
        Self { admin, table }
    }

    async fn column(&self, name: &str) -> Option<StructureColumn> {
        let structure = self.admin.table_structure(&self.table).await.unwrap();
        structure.columns.into_iter().find(|c| c.name == name)
    }

    async fn drop(self) {
        let sql = format!("DROP SCHEMA {} CASCADE", self.table.schema);
        execute(&self.admin, &sql).await;
    }
}

fn note() -> ColumnDefinition {
    ColumnDefinition {
        name: "Note".into(),
        data_type: "varchar(20)".into(),
        nullable: false,
        default: Some("it's".into()),
    }
}

#[tokio::test]
async fn reads_type_nullability_and_default() {
    // Arrange
    let fixture = Fixture::new("basics").await;

    // Act
    let status = fixture.column("status").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(
        (
            status.data_type.as_str(),
            status.nullable,
            status.default.as_deref()
        ),
        ("text", true, Some("'new'::text"))
    );
}

#[tokio::test]
async fn marks_an_identity_column() {
    // Arrange
    let fixture = Fixture::new("identity").await;

    // Act
    let id = fixture.column("id").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(id.default.as_deref(), Some("identity"));
}

#[tokio::test]
async fn marks_the_primary_key() {
    // Arrange
    let fixture = Fixture::new("primary").await;

    // Act
    let id = fixture.column("id").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!((id.primary, id.unique), (true, false));
}

#[tokio::test]
async fn marks_a_column_that_is_unique_by_itself() {
    // Arrange
    let fixture = Fixture::new("unique").await;

    // Act
    let code = fixture.column("code").await.unwrap();
    fixture.drop().await;

    // Assert
    assert!(code.unique);
}

#[tokio::test]
async fn does_not_mark_a_column_of_a_composite_unique_as_unique() {
    // Arrange
    let fixture = Fixture::new("composite").await;

    // Act
    let a = fixture.column("a").await.unwrap();
    fixture.drop().await;

    // Assert
    assert!(!a.unique);
}

#[tokio::test]
async fn names_the_target_of_a_foreign_key() {
    // Arrange
    let fixture = Fixture::new("foreign").await;

    // Act
    let parent = fixture.column("parent_id").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(parent.references, ["parents.id"]);
}

#[tokio::test]
async fn lists_indexes_with_their_columns_and_uniqueness() {
    // Arrange
    let fixture = Fixture::new("indexes").await;

    // Act
    let structure = fixture.admin.table_structure(&fixture.table).await.unwrap();
    fixture.drop().await;

    // Assert
    let indexes: Vec<_> = structure
        .indexes
        .iter()
        .map(|i| (i.name.as_str(), i.columns.join(", "), i.unique))
        .collect();
    assert_eq!(
        indexes,
        [
            ("items_pkey", "id".into(), true),
            ("items_a_b_key", "a, b".into(), true),
            ("items_code_key", "code".into(), true),
            ("items_lower", "lower(status)".into(), false),
        ]
    );
}

#[tokio::test]
async fn adds_the_column_as_defined() {
    // Arrange
    let fixture = Fixture::new("add").await;

    // Act
    fixture
        .admin
        .add_column(&fixture.table, &note(), &mut |_| {})
        .await
        .unwrap();
    let added = fixture.column("Note").await.unwrap();
    fixture.drop().await;

    // Assert
    assert_eq!(
        (
            added.data_type.as_str(),
            added.nullable,
            added.default.as_deref()
        ),
        (
            "character varying(20)",
            false,
            Some("'it''s'::character varying")
        )
    );
}

#[tokio::test]
async fn blocks_adding_a_column_in_production_until_writing_is_enabled() {
    // Arrange
    let fixture = Fixture::new("production").await;
    let production = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;

    // Act
    let result = production
        .add_column(&fixture.table, &note(), &mut |_| {})
        .await;
    let added = fixture.column("Note").await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert!(added.is_none());
}

#[tokio::test]
async fn adds_a_column_in_production_once_writing_is_enabled() {
    // Arrange
    let fixture = Fixture::new("enabled").await;
    let production = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;
    production.set_writable(true).await.unwrap();

    // Act
    production
        .add_column(&fixture.table, &note(), &mut |_| {})
        .await
        .unwrap();
    let added = fixture.column("Note").await;
    fixture.drop().await;

    // Assert
    assert!(added.is_some());
}

#[tokio::test]
async fn never_adds_a_column_on_a_read_only_connection() {
    // Arrange
    let fixture = Fixture::new("read_only").await;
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
        .add_column(&fixture.table, &note(), &mut |_| {})
        .await;
    let added = fixture.column("Note").await;
    fixture.drop().await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    assert!(added.is_none());
}
