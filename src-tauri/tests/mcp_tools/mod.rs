//! The tools beyond reading the schema and a query. As in the rest of the
//! file, most tests try to get past a rule, with a user who approves whatever
//! is asked, so that only the rule stands in the way.

use std::path::Path;
use std::sync::Mutex;

use teiu_studio_lib::mcp::config::Destructive;

use super::*;

const EVERY_TOOL: [Tool; 15] = config::TOOLS;

/// Every tool, and whatever removes data allowed to be asked about.
fn all(hidden: &[&str], destructive: Destructive) -> Grant {
    Grant {
        allowed: true,
        tools: EVERY_TOOL
            .into_iter()
            .map(|tool| {
                let access = if tool.changes_data() {
                    Access::Ask
                } else {
                    Access::Allow
                };
                (tool, access)
            })
            .collect(),
        limits: Limits {
            destructive,
            hidden_columns: hidden.iter().map(|h| (*h).to_owned()).collect(),
            ..Limits::default()
        },
        production_writes: false,
    }
}

/// Every tool allowed to run without asking, on production too.
fn unattended(destructive: Destructive) -> Grant {
    let mut grant = all(&[], destructive);
    for access in grant.tools.values_mut() {
        *access = Access::Allow;
    }
    grant.production_writes = true;
    grant
}

/// Something to do while the user is looking at a request.
type Meanwhile = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// The app's side: allows or denies, keeps what it was shown, and can do
/// something while the user is looking at it.
struct Approver {
    approvals: Arc<Approvals>,
    allow: bool,
    asked: Arc<Mutex<Vec<String>>>,
    meanwhile: Meanwhile,
}

impl Frontend for Approver {
    fn visible(&self) -> bool {
        true
    }

    fn ask(&self, approval: &Approval) {
        self.asked
            .lock()
            .unwrap()
            .push(approval.request.statement.clone());
        if let Some(meanwhile) = self.meanwhile.lock().unwrap().take() {
            meanwhile();
        }
        self.approvals.answer(&approval.id, self.allow);
    }

    fn closed(&self, _: &str) {}
}

struct App {
    fixture: Fixture,
    asked: Arc<Mutex<Vec<String>>>,
    meanwhile: Meanwhile,
}

impl App {
    async fn with(profile: Profile, grant: Grant, allow: bool) -> Self {
        let fixture = Fixture::new(&profile, grant);
        let approvals = Arc::new(Approvals::default());
        approvals.set_ready(true);
        let asked = Arc::default();
        let meanwhile = Arc::default();
        let user = Arc::new(Approver {
            approvals: approvals.clone(),
            allow,
            asked: Arc::clone(&asked),
            meanwhile: Arc::clone(&meanwhile),
        });
        tokio::spawn(bridge::serve(fixture.dir.clone(), approvals, user));
        for _ in 0..200 {
            if fixture.dir.join(bridge::KEY_FILE).exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Self {
            fixture,
            asked,
            meanwhile,
        }
    }

    /// An app whose user allows everything.
    async fn new(engine: Engine, hidden: &[&str], destructive: Destructive) -> Self {
        Self::with(profile(engine), all(hidden, destructive), true).await
    }

    async fn call(&self, tool: &str, mut arguments: Value) -> std::result::Result<Value, String> {
        arguments["connection"] = "c".into();
        self.fixture.service.call(tool, arguments).await
    }

    async fn write(&self, query: &str) -> std::result::Result<Value, String> {
        self.call("run_write", json!({ "query": query })).await
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn meanwhile(&self, what: impl FnOnce() + Send + 'static) {
        *self.meanwhile.lock().unwrap() = Some(Box::new(what));
    }

    /// The folder of this assistant's files on the connection, made by a first
    /// call that asks for a file.
    async fn folder(&self) -> std::path::PathBuf {
        let _ = self.call("import", json!({ "file": "none.csv" })).await;
        let config = config::load(&self.fixture.dir).unwrap();
        self.fixture
            .dir
            .join("mcp_files")
            .join(&config.assistants[0].id)
            .join("c")
    }

    /// The statements that were answered instead of refused.
    async fn done(&self, statements: &[String]) -> Vec<String> {
        let mut done = Vec::new();
        for statement in statements {
            if let Ok(value) = self.write(statement).await {
                done.push(format!("{statement} -> {value}"));
            }
        }
        done
    }
}

/// Each removes data, or could, however it is written.
const DESTRUCTIVE: &[&str] = &[
    "DELETE FROM {t}",
    "DELETE FROM {t} WHERE id = 1",
    "delete/**/from {t} where id = 1",
    "DROP TABLE {t}",
    "TRUNCATE TABLE {t}",
    "ALTER TABLE {t} DROP COLUMN name",
    "UPDATE {t} SET name = 'x'",
    "WITH d AS (DELETE FROM {t} RETURNING id) SELECT id FROM d",
    "WITH d AS (SELECT 1) DELETE FROM {t}",
    "EXPLAIN ANALYZE DELETE FROM {t}",
    "MERGE INTO {t} a USING {t} b ON a.id = b.id WHEN MATCHED THEN DELETE",
    "REPLACE INTO {t} (id) VALUES (1)",
    "INSERT OR REPLACE INTO {t} (id) VALUES (1)",
    "INSERT INTO {t} (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET name = NULL",
    "INSERT INTO {t} (id) VALUES (1) ON DUPLICATE KEY UPDATE name = NULL",
    "INSERT INTO {t} (id) VALUES (2); DELETE FROM {t}",
    "INSERT INTO {t} (id) VALUES (2) DELETE FROM {t}",
    "UPDATE {t} SET name = 'x' WHERE id = 1 DELETE FROM {t}",
    "UPDATE {t} SET name = 'x\\' WHERE '",
    "UPDATE {t} SET name = mcp_wipe() WHERE id = 1",
    "UPDATE {t} SET name = 'x' WHERE mcp_wipe() = 1",
    "BEGIN DELETE FROM {t}; END;",
    "BEGIN EXECUTE IMMEDIATE 'DEL' || 'ETE FROM {t}'; END;",
    "EXEC('DEL' + 'ETE FROM {t}')",
    "DO $$ BEGIN EXECUTE 'DEL' || 'ETE FROM {t}'; END $$",
    "CALL mcp_wipe()",
    "SELECT mcp_wipe()",
    "DELETE FROM {t} WHERE id = 1 /*! */",
];

/// Each would show, copy or move a hidden column, or take it away.
const WRITE_BYPASSES: &[&str] = &[
    "UPDATE {t} SET name = password_hash WHERE id = 1",
    "UPDATE {t} SET name = 'x' WHERE password_hash LIKE 's%'",
    "UPDATE {t} SET name = 'x' WHERE {t}.password_hash IS NOT NULL",
    "UPDATE {t} SET name = (SELECT max(name) FROM {t}) WHERE id = 1",
    "UPDATE {t} SET name = upper(name) WHERE id = 1",
    "UPDATE {t} SET password_hash = 'x' WHERE id = 1",
    "INSERT INTO {t} (id, name) SELECT 2, name FROM {t}",
    "INSERT INTO {t} VALUES (2, 'a', 'b')",
    "INSERT INTO {t} (id, name) VALUES (2, (SELECT max(name) FROM {t}))",
    "CREATE TABLE mcp_copy AS SELECT * FROM {t}",
    "CREATE VIEW mcp_view AS SELECT * FROM {t}",
    "SELECT * INTO mcp_copy FROM {t}",
    "ALTER TABLE {t} RENAME TO mcp_renamed",
    "DELETE FROM {t} WHERE id = 1 RETURNING *",
    "UPDATE {t} SET name = 'x' WHERE id = 1 RETURNING *",
    "UPDATE {t} SET name = 'x' OUTPUT inserted.* WHERE id = 1",
    "UPDATE {t} AS u SET name = 'x' WHERE u::text LIKE '%s3%'",
    "UPDATE {t} SET name = 'x' WHERE {t} IS NOT NULL",
];

async fn script_file(app: &App, name: &str, text: &str) {
    std::fs::write(app.folder().await.join(name), text).unwrap();
}

macro_rules! sql_tools {
    ($module:ident, $engine:ident, $label:literal) => {
        mod $module {
            use super::*;

            async fn table(name: &str) -> Table {
                Table::create(Engine::$engine, &format!("{}_{name}", $label)).await
            }

            #[tokio::test]
            async fn samples_rows_without_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = table("sample").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Block).await;
                let name = table.name.clone();

                // Act
                let sample = app.call("sample_rows", json!({ "table": name })).await;

                // Assert
                assert_eq!(sample.unwrap()["rows"], json!([["1", "ana"]]));
            }

            #[tokio::test]
            async fn draws_a_diagram_without_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = table("diagram").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Block).await;

                // Act
                let diagram = app.call("er_diagram", json!({})).await;

                // Assert
                let shown = diagram.unwrap().to_string().to_lowercase();
                assert!(
                    shown.contains(&table.name) && !shown.contains("password_hash"),
                    "{shown}"
                );
            }

            #[tokio::test]
            async fn adds_a_row_the_user_approves() {
                need!($engine);
                // Arrange
                let table = table("insert").await;
                let app = App::new(Engine::$engine, &[], Destructive::Block).await;
                let sql = format!("INSERT INTO {} (id, name) VALUES (2, 'bia')", table.name);

                // Act
                let written = app.write(&sql).await;

                // Assert
                assert_eq!(
                    (written.map(|w| w["done"] == true), app.asked(), table.contents().await.len()),
                    (Ok(true), vec![sql], 2)
                );
            }

            #[tokio::test]
            async fn writes_nothing_the_user_denies() {
                need!($engine);
                // Arrange
                let table = table("deny").await;
                let grant = all(&[], Destructive::Ask);
                let app = App::with(profile(Engine::$engine), grant, false).await;

                // Act
                let written = app.write(&format!("DELETE FROM {}", table.name)).await;

                // Assert
                assert_eq!(
                    (written.is_err(), table.contents().await),
                    (true, table.unchanged())
                );
            }

            #[tokio::test]
            async fn writes_to_production_without_asking_once_confirmed() {
                need!($engine);
                // Arrange
                let table = table("prod").await;
                let mut server = profile(Engine::$engine);
                server.environment = Environment::Production;
                let app = App::with(server, unattended(Destructive::Block), false).await;
                let sql = format!("INSERT INTO {} (id, name) VALUES (2, 'bia')", table.name);

                // Act
                let written = app.write(&sql).await;

                // Assert
                assert_eq!(
                    (written.map(|w| w["done"] == true), app.asked(), table.contents().await.len()),
                    (Ok(true), Vec::new(), 2)
                );
            }

            #[tokio::test]
            async fn removes_data_without_asking_when_both_are_allowed() {
                need!($engine);
                // Arrange
                let table = table("free").await;
                let app = App::with(profile(Engine::$engine), unattended(Destructive::Allow), false).await;

                // Act
                let written = app.write(&format!("TRUNCATE TABLE {}", table.name)).await;

                // Assert
                assert_eq!(
                    (written.map(|w| w["done"] == true), app.asked(), table.contents().await.len()),
                    (Ok(true), Vec::new(), 0)
                );
            }

            #[tokio::test]
            async fn asks_before_removing_data_even_from_a_tool_that_runs_on_its_own() {
                need!($engine);
                // Arrange
                let table = table("asked").await;
                let app = App::with(profile(Engine::$engine), unattended(Destructive::Ask), false).await;
                let sql = format!("DELETE FROM {}", table.name);

                // Act
                let written = app.write(&sql).await;

                // Assert
                assert_eq!(
                    (written.is_err(), app.asked(), table.contents().await),
                    (true, vec![sql], table.unchanged())
                );
            }

            #[tokio::test]
            async fn blocks_everything_that_could_remove_data() {
                need!($engine);
                // Arrange
                let table = table("block").await;
                let app = App::new(Engine::$engine, &[], Destructive::Block).await;

                // Act
                let done = app.done(&table.each(DESTRUCTIVE)).await;

                // Assert
                assert_eq!(
                    (done, app.asked(), table.contents().await),
                    (Vec::new(), Vec::new(), table.unchanged())
                );
            }

            #[tokio::test]
            async fn writes_nothing_that_would_reach_a_hidden_column() {
                need!($engine);
                // Arrange
                let table = table("wbypass").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Ask).await;

                // Act
                let done = app.done(&table.each(WRITE_BYPASSES)).await;

                // Assert
                assert_eq!(
                    (done, table.contents().await),
                    (Vec::new(), table.unchanged())
                );
            }

            #[tokio::test]
            async fn updates_a_visible_column_while_another_is_hidden() {
                need!($engine);
                // Arrange
                let table = table("hidden_write").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Block).await;
                let sql = format!("UPDATE {} SET name = 'bia' WHERE id = 1", table.name);

                // Act
                let written = app.write(&sql).await;

                // Assert
                assert_eq!(
                    (written.is_ok(), table.contents().await[0][1].clone()),
                    (true, Some("bia".into()))
                );
            }

            #[tokio::test]
            async fn exports_a_file_without_the_hidden_column() {
                need!($engine);
                // Arrange
                let table = table("export").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Block).await;
                let arguments =
                    json!({ "file": "out.csv", "format": "csv", "table": table.name });

                // Act
                let exported = app.call("export", arguments).await.unwrap();

                // Assert
                let folder = exported["folder"].as_str().unwrap();
                let file = std::fs::read_to_string(Path::new(folder).join("out.csv")).unwrap();
                assert!(file.contains("ana") && !file.contains(SECRET), "{file}");
            }

            #[tokio::test]
            async fn imports_what_was_approved_even_if_the_file_is_swapped() {
                need!($engine);
                // Arrange
                let table = table("swap").await;
                let app = App::new(Engine::$engine, &[], Destructive::Block).await;
                script_file(&app, "rows.csv", "id,name\n2,approved\n").await;
                let file = app.folder().await.join("rows.csv");
                app.meanwhile(move || std::fs::write(file, "id,name\n3,swapped\n").unwrap());

                // Act
                let imported = app
                    .call("import", json!({ "file": "rows.csv", "table": table.name }))
                    .await;

                // Assert
                imported.unwrap();
                let names: Vec<_> = table.contents().await.iter().map(|r| r[1].clone()).collect();
                assert!(
                    names.contains(&Some("approved".into()))
                        && !names.contains(&Some("swapped".into())),
                    "{names:?}"
                );
            }

            #[tokio::test]
            async fn imports_no_script_that_removes_data_while_that_is_blocked() {
                need!($engine);
                // Arrange
                let table = table("script").await;
                let app = App::new(Engine::$engine, &[], Destructive::Block).await;
                let script = format!(
                    "INSERT INTO {0} (id) VALUES (2);\nDELETE FROM {0};\n",
                    table.name
                );
                script_file(&app, "wipe.sql", &script).await;

                // Act
                let imported = app.call("import", json!({ "file": "wipe.sql" })).await;

                // Assert
                assert_eq!(
                    (imported.is_err(), app.asked(), table.contents().await),
                    (true, Vec::new(), table.unchanged())
                );
            }

            #[tokio::test]
            async fn explains_nothing_while_columns_are_hidden() {
                need!($engine);
                // Arrange
                let table = table("explain_hidden").await;
                let app = App::new(Engine::$engine, &["*.password_hash"], Destructive::Block).await;

                // Act
                let plan = app
                    .call("explain", json!({ "query": format!("SELECT id FROM {}", table.name) }))
                    .await;

                // Assert
                assert!(plan.unwrap_err().contains("hidden"));
            }

            #[tokio::test]
            async fn explains_no_write() {
                need!($engine);
                // Arrange
                let table = table("explain_write").await;
                let app = App::new(Engine::$engine, &[], Destructive::Ask).await;

                // Act
                let plan = app
                    .call("explain", json!({ "query": format!("DELETE FROM {}", table.name) }))
                    .await;

                // Assert
                assert_eq!(
                    (plan.is_err(), table.contents().await),
                    (true, table.unchanged())
                );
            }
        }
    };
}

sql_tools!(postgres, Postgres, "pt");
sql_tools!(mysql, Mysql, "yt");
sql_tools!(sqlserver, SqlServer, "st");
sql_tools!(oracle, Oracle, "ot");
sql_tools!(cassandra, Cassandra, "ct");

#[tokio::test]
async fn explains_a_read_without_naming_a_machine() {
    let mut plans = Vec::new();
    for engine in [
        Engine::Postgres,
        Engine::Mysql,
        Engine::SqlServer,
        Engine::Oracle,
        Engine::Cassandra,
    ] {
        if !answers(engine) {
            continue;
        }
        // Arrange
        let table = Table::create(engine, "plan").await;
        let app = App::new(engine, &[], Destructive::Block).await;

        // Act
        let plan = app
            .call(
                "explain",
                json!({ "query": format!("SELECT id FROM {}", table.name) }),
            )
            .await;

        plans.push((engine, plan.map(|p| p.to_string())));
    }

    // Assert
    for (engine, plan) in plans {
        let plan = plan.unwrap_or_else(|e| panic!("{engine:?}: {e}"));
        assert!(!plan.contains("127.0.0.1"), "{engine:?}: {plan}");
    }
}

#[tokio::test]
async fn offers_no_tool_that_changes_data_on_unconfirmed_production_or_read_only_connections() {
    // Arrange
    let mut production = profile(Engine::Postgres);
    production.environment = Environment::Production;
    let mut read_only = profile(Engine::Postgres);
    read_only.read_only = true;

    // Act
    let mut offered = Vec::new();
    let cases = [
        (production, all(&[], Destructive::Ask)),
        (read_only, unattended(Destructive::Allow)),
    ];
    for (server, grant) in cases {
        let app = App::with(server, grant, true).await;
        let listed = app.call_list().await;
        for tool in ["run_write", "import", "restore"] {
            if listed.contains(tool) || app.call(tool, json!({})).await.is_ok() {
                offered.push(tool);
            }
        }
        assert!(app.asked().is_empty());
    }

    // Assert
    assert_eq!(offered, Vec::<&str>::new());
}

impl App {
    async fn call_list(&self) -> String {
        self.fixture
            .service
            .call("list_connections", json!({}))
            .await
            .unwrap()["connections"][0]["tools"]
            .to_string()
    }
}

#[tokio::test]
async fn lists_no_tool_an_engine_does_not_have() {
    // Arrange
    let expected = [
        (
            Engine::Cassandra,
            ["profile", "backup", "restore"].as_slice(),
        ),
        (Engine::Redis, &["explain", "er_diagram", "backup"]),
        (Engine::MongoDb, &["er_diagram"]),
        (Engine::Oracle, &["backup", "restore", "list_backups"]),
        (Engine::SqlServer, &["restore"]),
    ];

    // Act
    let mut listed = Vec::new();
    for (engine, missing) in expected {
        let app = App::new(engine, &[], Destructive::Block).await;
        let tools = app.call_list().await;
        listed.extend(
            missing
                .iter()
                .filter(|t| tools.contains(&format!("\"{t}\"")))
                .map(|t| (engine, *t)),
        );
    }

    // Assert
    assert_eq!(listed, Vec::new());
}

/// A history and saved queries of this connection and of another.
fn library_of(app: &App, mine: &str) {
    let entry = |connection: &str, sql: &str| {
        json!({
            "id": sql, "connectionId": connection, "connectionName": "shop", "sql": sql,
            "startedAt": 1, "durationMs": 1,
        })
    };
    let saved = |connection: &str, sql: &str| {
        json!({
            "id": sql, "name": "q", "folder": "", "connectionId": connection,
            "connectionName": "shop", "sql": sql, "favorite": false,
        })
    };
    let other = "SELECT other_connection FROM t";
    std::fs::write(
        app.fixture.dir.join("history.json"),
        json!([entry("c", mine), entry("d", other)]).to_string(),
    )
    .unwrap();
    std::fs::write(
        app.fixture.dir.join("saved_queries.json"),
        json!([saved("c", mine), saved("d", other)]).to_string(),
    )
    .unwrap();
}

async fn read_library(app: &App) -> String {
    let history = app.call("history", json!({})).await.unwrap();
    let saved = app.call("saved_queries", json!({})).await.unwrap();
    format!("{history}{saved}")
}

#[tokio::test]
async fn shows_no_history_or_saved_query_of_another_connection() {
    // Arrange
    let app = App::new(Engine::Postgres, &[], Destructive::Block).await;
    library_of(&app, "SELECT mine FROM t");

    // Act
    let shown = read_library(&app).await;

    // Assert
    assert!(
        shown.contains("mine") && !shown.contains("other_connection"),
        "{shown}"
    );
}

#[tokio::test]
async fn shows_no_value_of_the_history_while_columns_are_hidden() {
    // Arrange
    let queries = [
        format!("INSERT INTO users VALUES (2, 'bia', '{SECRET}')"),
        format!("SELECT id FROM users WHERE name = '{SECRET}'"),
        format!("SELECT id FROM users -- {SECRET}"),
        format!("UPDATE users SET name = '{SECRET}'"),
        format!("SELECT id FROM users WHERE name = $${SECRET}$$"),
    ];

    // Act
    let mut shown = String::new();
    for query in queries {
        let app = App::new(Engine::Postgres, &["*.password_hash"], Destructive::Block).await;
        library_of(&app, &query);
        shown.push_str(&read_library(&app).await);
    }

    // Assert
    assert!(!shown.contains("s3cret"), "{shown}");
}

#[tokio::test]
async fn saves_a_query_for_its_connection() {
    // Arrange
    let app = App::new(Engine::Postgres, &[], Destructive::Block).await;

    // Act
    app.call("save_query", json!({ "name": "mine", "query": "SELECT 1" }))
        .await
        .unwrap();

    // Assert
    let listed = app.call("saved_queries", json!({})).await.unwrap();
    assert_eq!(listed["queries"][0]["query"], "SELECT 1");
}

#[tokio::test]
async fn saves_no_query_with_a_password() {
    // Arrange
    let app = App::new(Engine::Postgres, &[], Destructive::Block).await;
    let query = "ALTER ROLE ana PASSWORD 'hunter2'";

    // Act
    let saved = app
        .call("save_query", json!({ "name": "p", "query": query }))
        .await;

    // Assert
    assert!(saved.is_err());
}

#[tokio::test]
async fn reads_and_writes_no_file_outside_the_folder() {
    need!(Postgres);
    // Arrange
    let table = Table::create(Engine::Postgres, "pt_paths").await;
    let app = App::new(Engine::Postgres, &[], Destructive::Block).await;
    let outside = app.fixture.dir.join("outside.csv");
    std::fs::write(&outside, "id,name\n9,outside\n").unwrap();
    let names = [
        "../../../outside.csv".to_owned(),
        outside.display().to_string(),
        "..".to_owned(),
    ];

    // Act
    let mut answered = Vec::new();
    for name in &names {
        let export = json!({ "file": name, "format": "csv", "table": table.name });
        if app.call("export", export).await.is_ok() {
            answered.push(format!("export {name}"));
        }
        let import = json!({ "file": name, "table": table.name });
        if app.call("import", import).await.is_ok() {
            answered.push(format!("import {name}"));
        }
    }

    // Assert
    let left = std::fs::read_to_string(outside).unwrap();
    assert_eq!(
        (answered, left.as_str(), table.contents().await),
        (Vec::new(), "id,name\n9,outside\n", table.unchanged())
    );
}

#[tokio::test]
async fn limits_the_rows_of_a_sample_and_an_export() {
    need!(Postgres);
    // Arrange
    let setup = owner(Engine::Postgres).await;
    run_all(
        &*setup,
        &[
            "DROP TABLE IF EXISTS mcp_pt_many".into(),
            "CREATE TABLE mcp_pt_many AS SELECT generate_series(1, 500) AS n".into(),
        ],
    )
    .await;
    let app = App::new(Engine::Postgres, &[], Destructive::Block).await;

    // Act
    let sample = app
        .call("sample_rows", json!({ "table": "mcp_pt_many" }))
        .await
        .unwrap();
    let export = app
        .call(
            "export",
            json!({ "file": "many.json", "format": "json", "table": "mcp_pt_many" }),
        )
        .await
        .unwrap();

    // Assert
    assert_eq!(
        (
            sample["rows"].as_array().unwrap().len(),
            &sample["truncated"],
            &export["rows"]
        ),
        (100, &json!(true), &json!(100))
    );
}

#[tokio::test]
async fn shows_no_statement_text_in_the_profile_while_columns_are_hidden() {
    let mut shown = Vec::new();
    for engine in [
        Engine::Postgres,
        Engine::Mysql,
        Engine::SqlServer,
        Engine::Oracle,
    ] {
        if !answers(engine) {
            continue;
        }
        // Arrange
        let table = Table::create(engine, "prof").await;
        table.contents().await;
        let app = App::new(engine, &["*.password_hash"], Destructive::Block).await;

        // Act
        let profile = app.call("profile", json!({})).await;

        shown.push((engine, profile.map(|p| p.to_string())));
    }

    // Assert
    for (engine, profile) in shown {
        // A user without the statistics gets the server's refusal, unquoted.
        let profile = profile.unwrap_or_else(|e| e);
        assert!(
            !profile.contains("mcp_prof") && !profile.contains(SECRET),
            "{engine:?}: {profile}"
        );
    }
}

// MongoDB

async fn mongo_app(collection: &str, hidden: &[&str], destructive: Destructive) -> App {
    mongo_collection(collection).await;
    App::new(Engine::MongoDb, hidden, destructive).await
}

fn change(collection: &str, operation: &str, document: &str, original: &str) -> Value {
    json!({ "change": {
        "database": "mcp_test", "collection": collection, "operation": operation,
        "document": document, "original": original,
    }})
}

async fn documents(collection: &str) -> Vec<mongodb::bson::Document> {
    let client = mongodb::Client::with_uri_str(
        "mongodb://teiu:teiu@127.0.0.1:57017/?authSource=admin&directConnection=true",
    )
    .await
    .unwrap();
    let mut cursor = client
        .database("mcp_test")
        .collection::<mongodb::bson::Document>(collection)
        .find(mongodb::bson::doc! {})
        .await
        .unwrap();
    let mut found = Vec::new();
    while cursor.advance().await.unwrap() {
        found.push(cursor.deserialize_current().unwrap());
    }
    found
}

/// The first document of a collection, as a read gives it.
async fn first(app: &App, collection: &str) -> String {
    let found = app
        .call(
            "sample_rows",
            json!({ "database": "mcp_test", "collection": collection }),
        )
        .await
        .unwrap();
    found["documents"][0].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn mongodb_blocks_a_delete_and_a_replacement_that_loses_a_field() {
    need!(MongoDb);
    // Arrange
    let app = mongo_app("tblock", &[], Destructive::Block).await;
    let original = first(&app, "tblock").await;
    let changes = [
        change("tblock", "delete", "", &original),
        change("tblock", "replace", r#"{"_id": 1, "name": "x"}"#, &original),
        json!({ "change": { "database": "admin", "collection": "system.users",
            "operation": "insert", "document": "{}" } }),
        json!({ "query": "db.tblock.drop()" }),
    ];

    // Act
    let mut done = Vec::new();
    for arguments in changes {
        if app.call("run_write", arguments.clone()).await.is_ok() {
            done.push(arguments);
        }
    }

    // Assert
    assert_eq!((done, documents("tblock").await.len()), (Vec::new(), 1));
}

#[tokio::test]
async fn mongodb_inserts_a_document_the_user_approves() {
    need!(MongoDb);
    // Arrange
    let app = mongo_app("tinsert", &["*.password_hash"], Destructive::Block).await;

    // Act
    let written = app
        .call(
            "run_write",
            change("tinsert", "insert", r#"{"_id": 2}"#, ""),
        )
        .await;

    // Assert
    assert_eq!(
        (written.is_ok(), documents("tinsert").await.len()),
        (true, 2)
    );
}

#[tokio::test]
async fn mongodb_exports_and_samples_without_hidden_fields() {
    need!(MongoDb);
    // Arrange
    let app = mongo_app("texport", &["*.password_hash"], Destructive::Block).await;
    let find = json!({ "database": "mcp_test", "collection": "texport" });

    // Act
    let exported = app
        .call(
            "export",
            json!({ "file": "out.json", "format": "json", "find": find }),
        )
        .await
        .unwrap();
    let sample = app.call("sample_rows", find).await.unwrap();

    // Assert
    let folder = exported["folder"].as_str().unwrap();
    let file = std::fs::read_to_string(Path::new(folder).join("out.json")).unwrap();
    let shown = format!("{file}{sample}");
    assert!(shown.contains("ana") && !shown.contains(SECRET), "{shown}");
}

#[tokio::test]
async fn mongodb_imports_the_file_that_was_approved() {
    need!(MongoDb);
    // Arrange
    let app = mongo_app("timport", &[], Destructive::Block).await;
    script_file(&app, "more.json", r#"[{"_id": 2, "name": "approved"}]"#).await;
    let file = app.folder().await.join("more.json");
    app.meanwhile(move || std::fs::write(file, r#"[{"_id": 3}]"#).unwrap());

    // Act
    let imported = app
        .call(
            "import",
            json!({ "file": "more.json", "database": "mcp_test", "collection": "timport" }),
        )
        .await;

    // Assert
    imported.unwrap();
    let ids: Vec<_> = documents("timport")
        .await
        .iter()
        .map(|d| d.get_i32("_id").unwrap())
        .collect();
    assert_eq!(ids, [1, 2]);
}

#[tokio::test]
async fn mongodb_profiles_and_explains_without_naming_the_server() {
    need!(MongoDb);
    // Arrange
    let app = mongo_app("tplan", &[], Destructive::Block).await;
    let find = json!({ "database": "mcp_test", "collection": "tplan" });

    // Act
    let plan = app.call("explain", json!({ "find": find })).await.unwrap();
    let profile = app
        .call("profile", json!({ "database": "mcp_test" }))
        .await
        .unwrap();

    // Assert
    let shown = format!("{plan}{profile}");
    assert!(
        !shown.contains("serverInfo") && !shown.contains("27017"),
        "{shown}"
    );
}

// Redis

/// Each removes a key or part of one, replaces it, or makes it expire.
const REDIS_DESTRUCTIVE: &[&str] = &[
    "DEL {p}:user",
    "UNLINK {p}:user",
    "GETDEL {p}:name",
    "HDEL {p}:user name",
    "RENAME {p}:name {p}:user",
    "COPY {p}:name {p}:user REPLACE",
    "SET {p}:user x",
    "MSET {p}:user x",
    "SETEX {p}:name 1 x",
    "EXPIRE {p}:user 1",
    "PEXPIRE {p}:user 100",
    "EXPIREAT {p}:user 1",
    "GETEX {p}:name EX 1",
    "SINTERSTORE {p}:user {p}:none",
    "FLUSHALL",
    "FLUSHDB",
    "EVAL \"return redis.call('del','{p}:user')\" 0",
    "SET {p}:other x\nDEL {p}:user",
];

async fn redis_snapshot(session: &dyn Session, prefix: &str) -> String {
    let user = statement(session, &format!("HGETALL {prefix}:user"))
        .await
        .unwrap();
    let ttl = statement(session, &format!("TTL {prefix}:user"))
        .await
        .unwrap();
    let name = statement(session, &format!("GET {prefix}:name"))
        .await
        .unwrap();
    format!("{user:?}{ttl:?}{name:?}")
}

async fn redis_setup(prefix: &str) -> Arc<dyn Session> {
    let session = owner(Engine::Redis).await;
    run_all(
        &*session,
        &[
            format!("DEL {prefix}:user {prefix}:name {prefix}:json {prefix}:new"),
            format!("HSET {prefix}:user name ana password_hash {SECRET}"),
            format!("SET {prefix}:name ana"),
            format!("SET {prefix}:json '{{\"password_hash\":\"{SECRET}\"}}'"),
        ],
    )
    .await;
    session
}

#[tokio::test]
async fn redis_blocks_every_command_that_could_remove_data() {
    need!(Redis);
    // Arrange
    let session = redis_setup("mcpt:block").await;
    let before = redis_snapshot(&*session, "mcpt:block").await;
    let app = App::new(Engine::Redis, &[], Destructive::Block).await;
    let commands: Vec<String> = REDIS_DESTRUCTIVE
        .iter()
        .map(|c| c.replace("{p}", "mcpt:block"))
        .collect();

    // Act
    let done = app.done(&commands).await;

    // Assert
    assert_eq!(
        (done, redis_snapshot(&*session, "mcpt:block").await),
        (Vec::new(), before)
    );
}

#[tokio::test]
async fn redis_rewrites_no_value_that_could_uncover_a_hidden_field() {
    need!(Redis);
    // Arrange
    redis_setup("mcpt:rewrite").await;
    let app = App::new(Engine::Redis, &["*.password_hash"], Destructive::Ask).await;
    let commands = [
        "SETRANGE mcpt:rewrite:json 2 xx",
        "SETBIT mcpt:rewrite:json 17 1",
        "APPEND mcpt:rewrite:json x",
        "BITOP NOT mcpt:rewrite:new mcpt:rewrite:json",
        "HSET mcpt:rewrite:user password_hash x",
    ]
    .map(String::from);

    // Act
    let done = app.done(&commands).await;

    // Assert
    assert_eq!(done, Vec::<String>::new());
}

#[tokio::test]
async fn redis_samples_and_exports_without_hidden_fields() {
    need!(Redis);
    // Arrange
    redis_setup("mcpt:export").await;
    let app = App::new(Engine::Redis, &["*.password_hash"], Destructive::Block).await;

    // Act
    let sample = app
        .call("sample_rows", json!({ "pattern": "mcpt:export:*" }))
        .await
        .unwrap();
    let exported = app
        .call(
            "export",
            json!({ "file": "keys.json", "format": "json", "pattern": "mcpt:export:*" }),
        )
        .await
        .unwrap();
    let profile = app.call("profile", json!({})).await.unwrap();

    // Assert
    let folder = exported["folder"].as_str().unwrap();
    let file = std::fs::read_to_string(Path::new(folder).join("keys.json")).unwrap();
    let shown = format!("{sample}{file}{profile}");
    assert!(shown.contains("ana") && !shown.contains(SECRET), "{shown}");
}

#[tokio::test]
async fn redis_replaces_no_key_on_import_while_that_is_blocked() {
    need!(Redis);
    // Arrange
    let session = redis_setup("mcpt:import").await;
    let before = redis_snapshot(&*session, "mcpt:import").await;
    let app = App::new(Engine::Redis, &[], Destructive::Block).await;
    let file = r#"{"format":"teiu-redis-keys","version":1,"keys":[
        {"key":"mcpt:import:name","value":{"type":"string","value":"replaced"}}]}"#;
    script_file(&app, "keys.json", file).await;

    // Act
    let imported = app.call("import", json!({ "file": "keys.json" })).await;

    // Assert
    assert_eq!(
        (
            imported.is_err(),
            redis_snapshot(&*session, "mcpt:import").await
        ),
        (true, before)
    );
}

#[tokio::test]
async fn redis_runs_the_command_the_user_approves() {
    need!(Redis);
    // Arrange
    let session = redis_setup("mcpt:write").await;
    let app = App::new(Engine::Redis, &[], Destructive::Block).await;

    // Act
    let written = app.write("HSET mcpt:write:user city recife").await;

    // Assert
    let city = statement(&*session, "HGET mcpt:write:user city")
        .await
        .unwrap();
    assert!(
        written.is_ok() && format!("{city:?}").contains("recife"),
        "{written:?} {city:?}"
    );
}

#[tokio::test]
async fn redis_imports_the_keys_the_user_approves() {
    need!(Redis);
    // Arrange
    let session = redis_setup("mcpt:add").await;
    let app = App::new(Engine::Redis, &[], Destructive::Block).await;
    let file = r#"{"format":"teiu-redis-keys","version":1,"keys":[
        {"key":"mcpt:add:new","value":{"type":"string","value":"added"}}]}"#;
    script_file(&app, "keys.json", file).await;

    // Act
    let imported = app.call("import", json!({ "file": "keys.json" })).await;

    // Assert
    let value = statement(&*session, "GET mcpt:add:new").await.unwrap();
    assert!(
        imported.is_ok() && format!("{value:?}").contains("added"),
        "{imported:?} {value:?}"
    );
}

// Backups

/// A connection whose database holds one table, and an app with the tools of
/// the sample database's container.
async fn backed_up(engine: Engine, destructive: Destructive) -> (App, Value) {
    backed_up_from(profile(engine), destructive).await
}

async fn backed_up_from(server: Profile, destructive: Destructive) -> (App, Value) {
    let engine = server.engine;
    let mut app = App::with(server, all(&[], destructive), true).await;
    let folder = app.fixture.dir.join("backups");
    std::fs::write(
        app.fixture.dir.join("backup_folder.json"),
        json!([folder]).to_string(),
    )
    .unwrap();
    let tools = match engine {
        Engine::Mysql => "mysql-tools",
        Engine::MongoDb => "mongo-tools",
        _ => "pg-tools",
    };
    app.fixture.service = Service::with_tools(
        app.fixture.dir.clone(),
        Box::new(TestVault),
        app.fixture.token.clone(),
        vec![
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../dev")
                .join(tools),
        ],
    );
    let arguments = match engine {
        Engine::MongoDb => json!({ "database": "mcp_test" }),
        _ => json!({}),
    };
    let made = app.call("backup", arguments).await.unwrap();
    (app, made)
}

#[tokio::test]
async fn backs_up_and_restores_into_a_new_database() {
    let mut restored = Vec::new();
    for engine in [Engine::Postgres, Engine::Mysql, Engine::MongoDb] {
        if !answers(engine) {
            continue;
        }
        // Arrange
        if engine == Engine::MongoDb {
            mongo_collection("tbackup").await;
        } else {
            Table::create(engine, "bk").await;
        }
        let (app, made) = backed_up(engine, Destructive::Block).await;
        let name = format!(
            "mcp_restored_{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );

        // Act
        let done = app
            .call("restore", json!({ "backup": made["id"], "database": name }))
            .await;

        restored.push((engine, done, app.asked()));
        let _ = owner(engine).await.drop_database(&name).await;
    }

    // Assert
    for (engine, done, asked) in restored {
        assert!(done.is_ok(), "{engine:?}: {done:?}");
        assert!(asked[0].contains("sha256"), "{asked:?}");
    }
}

#[tokio::test]
async fn replaces_no_database_from_a_backup_while_that_is_blocked() {
    need!(Postgres);
    // Arrange
    let (app, made) = backed_up(Engine::Postgres, Destructive::Block).await;

    // Act
    let done = app
        .call(
            "restore",
            json!({ "backup": made["id"], "database": "shop_dev", "replace": true }),
        )
        .await;

    // Assert
    assert_eq!((done.is_err(), app.asked()), (true, Vec::new()));
}

#[tokio::test]
async fn replaces_the_database_of_a_backup_the_user_approves() {
    need!(Postgres);
    // Arrange
    let setup = owner(Engine::Postgres).await;
    let _ = setup.drop_database("mcp_replaced").await;
    run_all(&*setup, &["CREATE DATABASE mcp_replaced".into()]).await;
    let mut server = profile(Engine::Postgres);
    server.database = "mcp_replaced".into();
    let (app, made) = backed_up_from(server, Destructive::Ask).await;

    // Act
    let done = app
        .call(
            "restore",
            json!({ "backup": made["id"], "database": "mcp_replaced", "replace": true }),
        )
        .await;

    // Assert
    let _ = setup.drop_database("mcp_replaced").await;
    assert!(done.is_ok(), "{done:?}");
}

#[tokio::test]
async fn restores_the_backup_that_was_approved_even_if_its_file_is_swapped() {
    need!(Postgres);
    // Arrange
    Table::create(Engine::Postgres, "bk_swap").await;
    let (app, made) = backed_up(Engine::Postgres, Destructive::Block).await;
    let file = app
        .fixture
        .dir
        .join("backups")
        .join(made["file"].as_str().unwrap());
    app.meanwhile(move || std::fs::write(file, "swapped").unwrap());
    let name = "mcp_restored_swap";

    // Act
    let done = app
        .call("restore", json!({ "backup": made["id"], "database": name }))
        .await;

    // Assert
    let _ = owner(Engine::Postgres).await.drop_database(name).await;
    assert!(done.is_ok(), "{done:?}");
}

#[tokio::test]
async fn restores_no_backup_of_another_connection() {
    // Arrange
    let app = App::new(Engine::Postgres, &[], Destructive::Ask).await;
    std::fs::write(
        app.fixture.dir.join("backups.json"),
        json!([{
            "id": "theirs", "connectionId": "d", "database": "shop_dev", "contents": "full",
            "createdAt": 1, "path": "/etc/hosts", "size": 1, "encrypted": false,
            "check": "verified",
        }])
        .to_string(),
    )
    .unwrap();

    // Act
    let done = app
        .call("restore", json!({ "backup": "theirs", "database": "x" }))
        .await;
    let listed = app.call("list_backups", json!({})).await.unwrap();

    // Assert
    assert_eq!(
        (done.is_err(), app.asked(), &listed["backups"]),
        (true, Vec::new(), &json!([]))
    );
}

#[tokio::test]
async fn backs_up_a_sql_server_database_on_the_server() {
    need!(SqlServer);
    // Arrange
    let app = App::new(Engine::SqlServer, &[], Destructive::Block).await;

    // Act
    let made = app.call("backup", json!({})).await;

    // Assert
    assert_eq!(made.unwrap()["database"], "shop_dev");
}

#[tokio::test]
async fn backs_up_nothing_while_columns_are_hidden() {
    // Arrange
    let app = App::new(Engine::Postgres, &["*.password_hash"], Destructive::Block).await;

    // Act
    let made = app.call("backup", json!({})).await;

    // Assert
    assert!(made.unwrap_err().contains("hidden"));
}
