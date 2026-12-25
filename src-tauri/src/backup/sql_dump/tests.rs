//! The tests that run a script need the database from dev/docker-compose.yml.

use super::*;
use crate::drivers::postgres::PgSession;
use crate::drivers::{QueryEvent, SslMode};

fn listed() -> Vec<DumpTable> {
    ["customers", "orders"]
        .map(|name| DumpTable {
            schema: "public".into(),
            name: name.into(),
            rows: None,
        })
        .into()
}

fn selected(name: &str, structure: bool, data: bool) -> Selected {
    Selected {
        schema: "public".into(),
        name: name.into(),
        structure,
        data,
    }
}

fn everything() -> Vec<Selected> {
    vec![
        selected("customers", true, true),
        selected("orders", true, true),
    ]
}

fn options() -> DumpOptions {
    DumpOptions {
        format: DataFormat::Insert,
        rows_per_insert: 100,
        drop: true,
        create_database: false,
        owners: false,
        gzip: false,
    }
}

fn planned(tables: &[Selected], options: &DumpOptions) -> Plan {
    plan("shop", &listed(), tables, options).unwrap()
}

fn arguments(plan: &Plan) -> Vec<&str> {
    plan.passes
        .iter()
        .flat_map(|p| p.arguments.iter().map(String::as_str))
        .collect()
}

#[test]
fn everything_selected_is_dumped_without_naming_tables() {
    // Act
    let plan = planned(&everything(), &options());

    // Assert
    assert!(!arguments(&plan).iter().any(|a| a.starts_with("--table")));
}

#[test]
fn a_table_without_data_keeps_the_whole_database_and_excludes_its_rows() {
    // Arrange
    let tables = [
        selected("customers", true, true),
        selected("orders", true, false),
    ];

    // Act
    let plan = planned(&tables, &options());

    // Assert
    assert_eq!(
        arguments(&plan).last(),
        Some(&"--exclude-table-data=\"public\".\"orders\"")
    );
}

#[test]
fn a_part_of_the_tables_is_named_one_by_one() {
    // Act
    let plan = planned(&[selected("orders", true, true)], &options());

    // Assert
    assert!(arguments(&plan).contains(&"--table=\"public\".\"orders\""));
}

#[test]
fn rows_of_a_table_without_its_structure_take_a_pass_for_each_section() {
    // Arrange
    let tables = [
        selected("customers", true, true),
        selected("orders", false, true),
    ];
    let options = DumpOptions {
        drop: false,
        ..options()
    };

    // Act
    let plan = planned(&tables, &options);

    // Assert
    let sections: Vec<&str> = arguments(&plan)
        .into_iter()
        .filter(|a| a.starts_with("--section"))
        .collect();
    assert_eq!(
        sections,
        [
            "--section=pre-data",
            "--section=data",
            "--section=post-data"
        ]
    );
}

#[test]
fn creating_the_database_never_asks_pg_dump_to_create_it() {
    // Arrange
    let options = DumpOptions {
        create_database: true,
        ..options()
    };

    // Act
    let plan = planned(&everything(), &options);

    // Assert
    assert!(!arguments(&plan).contains(&"--create"));
}

#[test]
fn creating_the_database_is_written_by_the_app() {
    // Arrange
    let options = DumpOptions {
        create_database: true,
        ..options()
    };

    // Act
    let plan = planned(&everything(), &options);

    // Assert
    assert!(
        plan.header
            .contains("CREATE DATABASE \"shop\";\n\\connect ")
    );
}

#[test]
fn no_drop_statements_are_asked_for_when_not_wanted() {
    // Arrange
    let options = DumpOptions {
        drop: false,
        ..options()
    };

    // Act
    let plan = planned(&everything(), &options);

    // Assert
    assert!(!arguments(&plan).contains(&"--clean"));
}

#[test]
fn nothing_selected_is_refused() {
    // Act
    let error = plan(
        "shop",
        &listed(),
        &[selected("orders", false, false)],
        &options(),
    );

    // Assert
    assert_eq!(error.unwrap_err().message, "Select at least one table.");
}

#[test]
fn only_the_drops_of_a_clean_script_are_kept_with_restricted_mode_ended() {
    // Arrange
    let script = "\\restrict k\nDROP TABLE a;\n--\n-- Name: a; Type: TABLE\nCREATE TABLE a ();\n";
    let mut kept = Vec::new();

    // Act
    copy_drops(&mut script.as_bytes(), &mut kept).unwrap();

    // Assert
    assert_eq!(
        String::from_utf8(kept).unwrap(),
        "\\restrict k\nDROP TABLE a;\n--\n\\unrestrict k\n"
    );
}

fn profile(database: &str) -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: 55432,
        engine: Default::default(),
        database: database.into(),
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

async fn connect(database: &str) -> PgSession {
    PgSession::connect(profile(database), "teiu".into())
        .await
        .expect("is the compose database up?")
}

async fn execute(session: &PgSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut rows = Vec::new();
    let mut sink = |event| {
        if let QueryEvent::Rows { rows: more } = event {
            rows.extend(more);
        }
    };
    session.execute(sql, 100, &mut sink).await.unwrap();
    rows
}

/// A database with a table in another schema that refers to one in `public`,
/// and a database to run its script in.
struct Sandbox {
    name: String,
    server: PgSession,
    file: PathBuf,
}

impl Sandbox {
    async fn new() -> Self {
        let name = format!("dump_{}", uuid::Uuid::new_v4().simple());
        let server = connect("shop_dev").await;
        server.create_database(&name).await.unwrap();
        server
            .create_database(&format!("{name}_copy"))
            .await
            .unwrap();
        let own = connect(&name).await;
        for sql in [
            "CREATE TABLE parent (id serial PRIMARY KEY)",
            "INSERT INTO parent DEFAULT VALUES",
            "CREATE SCHEMA other",
            "CREATE TABLE other.child (id int REFERENCES public.parent)",
            "INSERT INTO other.child VALUES (1)",
        ] {
            execute(&own, sql).await;
        }
        let file = std::env::temp_dir().join(format!("{name}.sql"));
        Self { name, server, file }
    }

    async fn export(&self, tables: &[Selected], options: &DumpOptions) {
        let profile = profile(&self.name);
        let job = DumpJob {
            profile: &profile,
            password: "teiu",
            database: &self.name,
            tables,
            options,
        };
        let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/pg-tools");
        let cancel = watch::channel(false).1;
        export(&self.server, job, &self.file, &[tools], cancel)
            .await
            .unwrap();
    }

    /// Runs the script with the server's own `psql`, stopping at the first error.
    fn run_script(&self, database: &str) {
        let compose = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/docker-compose.yml");
        let output = Command::new("docker")
            .args(["compose", "-f"])
            .arg(compose)
            .args(["exec", "-T", "postgres", "psql", "-U", "teiu", "-q"])
            .args(["-v", "ON_ERROR_STOP=1", "-d", database])
            .stdin(File::open(&self.file).unwrap())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn copy(&self) -> String {
        format!("{}_copy", self.name)
    }

    async fn drop_all(&self) {
        let _ = fs::remove_file(&self.file);
        let _ = self.server.drop_database(&self.name).await;
        let _ = self.server.drop_database(&self.copy()).await;
    }
}

fn both(parent_structure: bool, child_structure: bool) -> Vec<Selected> {
    vec![
        Selected {
            schema: "other".into(),
            name: "child".into(),
            structure: child_structure,
            data: true,
        },
        selected("parent", parent_structure, true),
    ]
}

async fn child_rows(database: &str) -> usize {
    let session = connect(database).await;
    execute(&session, "SELECT id FROM other.child").await.len()
}

#[tokio::test]
async fn the_script_of_a_whole_database_runs_into_a_new_one() {
    // Arrange
    let sandbox = Sandbox::new().await;
    sandbox.export(&both(true, true), &options()).await;

    // Act
    sandbox.run_script(&sandbox.copy());

    // Assert
    let rows = child_rows(&sandbox.copy()).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn the_script_of_a_chosen_table_creates_its_schema() {
    // Arrange
    let sandbox = Sandbox::new().await;
    execute(
        &connect(&sandbox.copy()).await,
        "CREATE TABLE parent (id int PRIMARY KEY)",
    )
    .await;
    execute(
        &connect(&sandbox.copy()).await,
        "INSERT INTO parent VALUES (1)",
    )
    .await;
    let tables = [both(true, true).remove(0)];
    sandbox.export(&tables, &options()).await;

    // Act
    sandbox.run_script(&sandbox.copy());

    // Assert
    let rows = child_rows(&sandbox.copy()).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn the_script_with_rows_alone_for_a_table_runs_over_the_same_tables() {
    // Arrange: the copy has both tables, and only `child` is created again.
    let sandbox = Sandbox::new().await;
    sandbox.export(&both(true, true), &options()).await;
    sandbox.run_script(&sandbox.copy());
    execute(&connect(&sandbox.copy()).await, "TRUNCATE parent CASCADE").await;
    sandbox.export(&both(false, true), &options()).await;

    // Act
    sandbox.run_script(&sandbox.copy());

    // Assert
    let rows = child_rows(&sandbox.copy()).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn the_script_that_creates_the_database_fills_it() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let options = DumpOptions {
        create_database: true,
        ..options()
    };
    sandbox.export(&both(true, true), &options).await;
    sandbox.server.drop_database(&sandbox.name).await.unwrap();

    // Act
    sandbox.run_script("shop_dev");

    // Assert
    let rows = child_rows(&sandbox.name).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn a_compressed_script_is_a_gzip_file() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let options = DumpOptions {
        gzip: true,
        ..options()
    };

    // Act
    sandbox.export(&both(true, true), &options).await;

    // Assert
    let bytes = fs::read(&sandbox.file).unwrap();
    sandbox.drop_all().await;
    assert!(bytes.starts_with(&[0x1f, 0x8b]));
}

#[tokio::test]
async fn the_preview_starts_the_script_of_the_first_table() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let profile = profile(&sandbox.name);
    let tables = both(true, true);
    let job = DumpJob {
        profile: &profile,
        password: "teiu",
        database: &sandbox.name,
        tables: &tables,
        options: &options(),
    };
    let tools = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/pg-tools");

    // Act
    let text = preview(&sandbox.server, job, &[tools]).await;

    // Assert
    sandbox.drop_all().await;
    assert!(text.unwrap().contains("CREATE TABLE other.child"));
}
