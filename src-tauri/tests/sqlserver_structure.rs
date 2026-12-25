//! The SQL Server table structure against the server of `dev/docker-compose.yml`.
//! Each test creates its own table, because the database is shared.

use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    ColumnDefinition, DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session,
    SslMode, TableRef, TableStructure,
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
            name: format!("st_{}", uuid::Uuid::new_v4().simple()),
        };
        let fixture = Self { admin, table };
        fixture
            .sql(&format!("CREATE TABLE {{}} {definition}"))
            .await;
        fixture
    }

    async fn sql(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        let mut rows = Vec::new();
        self.admin
            .execute(&sql.replace("{}", &self.table.name), 100, &mut |event| {
                if let QueryEvent::Rows { rows: more } = event {
                    rows.extend(more);
                }
            })
            .await
            .unwrap();
        rows
    }

    async fn structure(&self) -> TableStructure {
        self.admin.table_structure(&self.table).await.unwrap()
    }

    async fn add(&self, column: &ColumnDefinition) -> Result<(), DbError> {
        self.admin
            .add_column(&self.table, column, &mut |_| {})
            .await
    }

    async fn drop(self) {
        self.sql("DROP TABLE {}").await;
    }
}

fn column(data_type: &str, default: Option<&str>) -> ColumnDefinition {
    ColumnDefinition {
        name: "added".into(),
        data_type: data_type.into(),
        nullable: true,
        default: default.map(str::to_owned),
    }
}

#[tokio::test]
async fn reads_the_columns_with_their_types_defaults_and_keys() {
    need_server!();
    // Arrange
    let fixture = Fixture::new(
        "(id int IDENTITY PRIMARY KEY, code nvarchar(10) NOT NULL UNIQUE, \
          status varchar(10) DEFAULT 'new', customer int REFERENCES dbo.customers (id))",
    )
    .await;

    // Act
    let structure = fixture.structure().await;

    // Assert
    fixture.drop().await;
    let found: Vec<_> = structure
        .columns
        .iter()
        .map(|c| {
            (
                c.data_type.as_str(),
                c.nullable,
                c.default.as_deref(),
                c.primary,
                c.unique,
                c.references.clone(),
            )
        })
        .collect();
    assert_eq!(
        found,
        [
            ("int", false, Some("identity"), true, false, vec![]),
            ("nvarchar(10)", false, None, false, true, vec![]),
            ("varchar(10)", true, Some("('new')"), false, false, vec![]),
            (
                "int",
                true,
                None,
                false,
                false,
                vec!["customers.id".to_owned()]
            ),
        ]
    );
}

#[tokio::test]
async fn lists_the_primary_key_first_and_each_index_with_its_columns() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(a int, b int, PRIMARY KEY (b, a))").await;
    fixture
        .sql("CREATE INDEX a_index ON {} (a) INCLUDE (b)")
        .await;

    // Act
    let structure = fixture.structure().await;

    // Assert
    fixture.drop().await;
    let found: Vec<_> = structure
        .indexes
        .iter()
        .map(|i| (i.columns.clone(), i.unique))
        .collect();
    assert_eq!(
        found,
        [
            (vec!["b".to_owned(), "a".to_owned()], true),
            (vec!["a".to_owned()], false)
        ]
    );
}

#[tokio::test]
async fn adds_a_column_that_fills_the_rows_already_there() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int)").await;
    fixture.sql("INSERT INTO {} VALUES (1)").await;

    // Act
    fixture
        .add(&column("nvarchar(20)", Some("it's new")))
        .await
        .unwrap();

    // Assert
    let found = fixture.sql("SELECT added FROM {}").await;
    fixture.drop().await;
    assert_eq!(found[0][0].as_deref(), Some("it's new"));
}

#[tokio::test]
async fn refuses_a_default_that_is_not_of_the_type() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int)").await;

    // Act
    let result = fixture.add(&column("int", Some("abc"))).await;

    // Assert
    let columns = fixture.structure().await.columns.len();
    fixture.drop().await;
    assert_eq!((result.is_err(), columns), (true, 1));
}

#[tokio::test]
async fn refuses_a_default_too_long_for_the_type() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int)").await;

    // Act
    let result = fixture.add(&column("varchar(2)", Some("abc"))).await;

    // Assert
    let columns = fixture.structure().await.columns.len();
    fixture.drop().await;
    assert_eq!((result.is_err(), columns), (true, 1));
}

#[tokio::test]
async fn does_not_add_a_column_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int)").await;
    let session = connect(Profile {
        read_only: true,
        ..profile()
    })
    .await;

    // Act
    let result = session
        .add_column(&fixture.table, &column("int", None), &mut |_| {})
        .await;

    // Assert
    fixture.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn does_not_add_a_column_on_production_before_writing_is_enabled() {
    need_server!();
    // Arrange
    let fixture = Fixture::new("(id int)").await;
    let session = connect(Profile {
        environment: Environment::Production,
        ..profile()
    })
    .await;

    // Act
    let result = session
        .add_column(&fixture.table, &column("int", None), &mut |_| {})
        .await;

    // Assert
    fixture.drop().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}
