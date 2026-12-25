//! Import against the sample database of `dev/docker-compose.yml`.

use std::sync::Arc;

use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::mysql_import::statements;
use teiu_studio_lib::drivers::{
    DbError, Engine, Environment, ErrorKind, Profile, QueryEvent, Session, SslMode,
};
use teiu_studio_lib::import::{ImportData, Imported, parse_csv, parse_json};
use tokio::sync::watch;

fn profile(environment: Environment) -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        environment,
        engine: Engine::Mysql,
        host: "127.0.0.1".into(),
        port: 53306,
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

/// A session and a table of its own, whose name is `{t}` in the scripts.
struct Table {
    session: Arc<MySqlSession>,
    name: String,
}

impl Table {
    async fn new(columns: &str) -> Self {
        let session = MySqlSession::connect(profile(Environment::Development), "teiu".into())
            .await
            .expect("is the compose database up?");
        let table = Table {
            session: Arc::new(session),
            name: format!("import_{}", uuid::Uuid::new_v4().simple()),
        };
        table.run(&format!("CREATE TABLE {{t}} {columns}")).await;
        table
    }

    fn sql(&self, sql: &str) -> String {
        sql.replace("{t}", &self.name)
    }

    async fn run(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        let mut found = Vec::new();
        let mut sink = |event| {
            if let QueryEvent::Rows { rows } = event {
                found.extend(rows);
            }
        };
        self.session
            .execute(&self.sql(sql), 100, &mut sink)
            .await
            .unwrap();
        found
    }

    async fn import(&self, data: &ImportData) -> Result<Imported, DbError> {
        let (_keep, cancel) = watch::channel(false);
        self.session.import(data, cancel).await
    }

    fn rows(&self, rows: teiu_studio_lib::import::Rows) -> ImportData {
        ImportData::Rows {
            schema: "shop_dev".into(),
            table: self.name.clone(),
            rows,
        }
    }

    fn script(&self, sql: &str) -> ImportData {
        ImportData::Script(statements(&self.sql(sql)).unwrap())
    }

    async fn count(&self) -> String {
        self.run("SELECT COUNT(*) FROM {t}").await[0][0]
            .clone()
            .unwrap()
    }

    async fn drop_it(&self) {
        self.run("DROP TABLE IF EXISTS {t}").await;
    }
}

#[tokio::test]
async fn imports_csv_values_by_the_type_of_each_column() {
    // Arrange
    let table = Table::new("(id int AUTO_INCREMENT PRIMARY KEY, b varbinary(4), t text)").await;
    let data = table.rows(parse_csv("ID,b,t\n0,0x00ff,\"a'\\b\"\n2,,\n").unwrap());

    // Act
    let done = table.import(&data).await;

    // Assert
    let found = table.run("SELECT id, HEX(b), t FROM {t} ORDER BY id").await;
    table.drop_it().await;
    assert_eq!(done.unwrap().rows, 2);
    let text = |v: &str| Some(v.to_owned());
    assert_eq!(
        found,
        [
            [text("0"), text("00FF"), text("a'\\b")],
            [text("2"), None, None]
        ]
    );
}

#[tokio::test]
async fn imports_json_booleans_and_leaves_missing_keys_to_the_default() {
    // Arrange
    let table = Table::new("(a boolean, b int DEFAULT 7)").await;
    let data = table.rows(parse_json(r#"[{"a": true}, {"a": false, "b": 1}]"#).unwrap());

    // Act
    table.import(&data).await.unwrap();

    // Assert
    let found = table.run("SELECT a, b FROM {t} ORDER BY a").await;
    table.drop_it().await;
    let text = |v: &str| Some(v.to_owned());
    assert_eq!(found, [[text("0"), text("1")], [text("1"), text("7")]]);
}

#[tokio::test]
async fn keeps_no_row_when_a_later_one_is_refused() {
    // Arrange
    let table = Table::new("(n tinyint)").await;
    let csv = format!("n\n{}999\n", "1\n".repeat(600));
    let data = table.rows(parse_csv(&csv).unwrap());

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    let error = result.unwrap_err();
    assert_eq!(error.values.detail_args, ["501", "601"]);
    assert!(!error.values.partial);
    assert_eq!(count, "0");
}

#[tokio::test]
async fn refuses_to_import_rows_into_a_table_that_cannot_roll_back() {
    // Arrange
    let table = Table::new("(n int) ENGINE=MyISAM").await;
    let data = table.rows(parse_csv("n\n1\n").unwrap());

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    assert!(result.is_err());
    assert_eq!(count, "0");
}

#[tokio::test]
async fn keeps_nothing_of_a_script_of_row_changes_that_fails() {
    // Arrange
    let table = Table::new("(n int)").await;
    let data = table.script("INSERT INTO {t} VALUES (1);\nINSERT INTO {t} VALUES ('x')");

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    let error = result.unwrap_err();
    assert_eq!((error.line, error.values.partial), (Some(2), false));
    assert_eq!(count, "0");
}

#[tokio::test]
async fn says_what_stayed_when_a_script_fails_after_a_statement_that_commits() {
    // Arrange
    let table = Table::new("(n int)").await;
    let data = table.script(
        "INSERT INTO {t} VALUES (1); ALTER TABLE {t} ADD m int; \
         INSERT INTO {t} VALUES (2, 2); INSERT INTO nowhere VALUES (1)",
    );

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    let error = result.unwrap_err();
    assert!(error.values.partial);
    assert_eq!(error.values.detail_args, ["2"]);
    assert_eq!(count, "1");
}

#[tokio::test]
async fn says_what_stayed_when_the_statement_that_commits_fails() {
    // Arrange
    let table = Table::new("(n int)").await;
    let data = table.script("INSERT INTO {t} VALUES (1); CREATE TABLE {t} (n int)");

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    assert_eq!(result.unwrap_err().values.detail_args, ["1"]);
    assert_eq!(count, "1");
}

#[tokio::test]
async fn says_what_stayed_when_a_procedure_commits_and_starts_again() {
    // Arrange
    let table = Table::new("(n int)").await;
    let procedure = format!("{}_p", table.name);
    table
        .run(&format!(
            "DELIMITER $$\nCREATE PROCEDURE {procedure}() BEGIN COMMIT; START TRANSACTION; END$$"
        ))
        .await;
    let data = table.script(&format!(
        "INSERT INTO {{t}} VALUES (1); CALL {procedure}(); INSERT INTO nowhere VALUES (1)"
    ));

    // Act
    let result = table.import(&data).await;

    // Assert
    table.run(&format!("DROP PROCEDURE {procedure}")).await;
    table.drop_it().await;
    assert_eq!(result.unwrap_err().values.detail_args, ["2"]);
}

#[tokio::test]
async fn says_that_changes_to_a_table_without_rollback_stayed() {
    // Arrange
    let table = Table::new("(n int) ENGINE=MyISAM").await;
    let data = table.script("INSERT INTO {t} VALUES (1); INSERT INTO nowhere VALUES (1)");

    // Act
    let result = table.import(&data).await;

    // Assert
    table.drop_it().await;
    assert!(result.unwrap_err().values.partial);
}

#[tokio::test]
async fn runs_a_script_with_routines_and_commands_that_cannot_be_prepared() {
    // Arrange
    let table = Table::new("(n int)").await;
    let trigger = format!("{}_t", table.name);
    let data = table.script(&format!(
        "LOCK TABLES {{t}} WRITE; INSERT INTO {{t}} VALUES (1), (2); UNLOCK TABLES;\n\
         DELIMITER $$\nCREATE TRIGGER {trigger} BEFORE INSERT ON {{t}} FOR EACH ROW \
         BEGIN SET NEW.n = NEW.n + 1; END$$\nDELIMITER ;\nINSERT INTO {{t}} VALUES (5);"
    ));

    // Act
    let done = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    assert_eq!(done.unwrap().rows, 3);
    assert_eq!(count, "3");
}

#[tokio::test]
async fn refuses_two_commands_sent_as_one_statement() {
    // Arrange
    let table = Table::new("(n int)").await;
    let data = ImportData::Script(vec![teiu_studio_lib::import::Statement {
        sql: table.sql("INSERT INTO {t} VALUES (1); COMMIT"),
        line: 1,
    }]);

    // Act
    let result = table.import(&data).await;

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    assert!(result.is_err());
    assert_eq!(count, "0");
}

#[tokio::test]
async fn keeps_nothing_when_the_import_is_cancelled_while_a_statement_runs() {
    // Arrange
    let table = Table::new("(n int)").await;
    let data = table.script("INSERT INTO {t} VALUES (1); DO SLEEP(30)");
    let (ask, cancel) = watch::channel(false);
    let asking = async {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        ask.send(true).unwrap();
    };

    // Act
    let (result, ()) = tokio::join!(table.session.import(&data, cancel), asking);

    // Assert
    let count = table.count().await;
    table.drop_it().await;
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(count, "0");
}

#[tokio::test]
async fn refuses_to_import_on_a_production_connection_that_cannot_write() {
    // Arrange
    let session = MySqlSession::connect(profile(Environment::Production), "teiu".into())
        .await
        .expect("is the compose database up?");
    let data = ImportData::Script(statements("SELECT 1").unwrap());
    let (_keep, cancel) = watch::channel(false);

    // Act
    let result = session.import(&data, cancel).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[tokio::test]
async fn warns_about_a_write_to_a_table_that_cannot_roll_back() {
    // Arrange
    let table = Table::new("(n int) ENGINE=MyISAM").await;
    let script = statements(&table.sql("SELECT 1; INSERT INTO {t} VALUES (1)")).unwrap();

    // Act
    let found = table.session.irreversible(&script).await;

    // Assert
    table.drop_it().await;
    assert_eq!(found.unwrap(), [1]);
}
