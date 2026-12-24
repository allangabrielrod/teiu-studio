//! The tests that reach a server need the database from dev/docker-compose.yml.
//! Its own client tools are run through dev/pg-tools, unless `TEIU_PG_BIN` names
//! a folder with others.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::drivers::QueryEvent;
use crate::drivers::Ssh;
use crate::drivers::postgres::PgSession;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("teiu-backup-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        host: "127.0.0.1".into(),
        port: 55432,
        database: "shop_dev".into(),
        user: "teiu".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
    }
}

fn tunneled() -> Profile {
    Profile {
        ssh: Some(Ssh {
            host: "bastion".into(),
            port: 22,
            user: "deploy".into(),
            method: Default::default(),
            key_file: "~/.ssh/id_ed25519".into(),
        }),
        ..profile()
    }
}

fn production() -> Profile {
    Profile {
        environment: Environment::Production,
        ..profile()
    }
}

fn not_cancelled() -> watch::Receiver<bool> {
    watch::channel(false).1
}

fn container_tools() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TEIU_PG_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/pg-tools"));
    vec![chosen]
}

/// A script that stands for a client tool.
#[cfg(unix)]
fn fake_tool(dir: &Path, name: &str, script: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn versioned(dir: &Path, major: u32) {
    let script = format!("echo 'pg_dump (PostgreSQL) {major}.1'");
    fake_tool(dir, "pg_dump", &script);
}

fn tools(majors: &[u32]) -> Vec<Tool> {
    majors
        .iter()
        .map(|&major| Tool {
            path: PathBuf::from(format!("/pg/{major}/pg_dump")),
            major,
        })
        .collect()
}

#[test]
fn reads_the_major_version_of_a_packaged_tool() {
    // Act
    let major = major_version("pg_dump (PostgreSQL) 17.2 (Homebrew)");

    // Assert
    assert_eq!(major, Some(17));
}

#[test]
fn picks_the_closest_tool_that_is_not_older_than_the_server() {
    // Act
    let usable = usable("pg_dump", tools(&[14, 16, 18]), 15).unwrap();

    // Assert
    assert_eq!(usable[0].major, 16);
}

#[test]
fn says_when_every_tool_is_older_than_the_server() {
    // Act
    let error = usable("pg_dump", tools(&[14]), 17).unwrap_err();

    // Assert
    assert_eq!(error.message, "pg_dump is older than the server");
}

#[test]
fn says_when_the_tool_is_not_installed() {
    // Act
    let error = usable("pg_dump", Vec::new(), 17).unwrap_err();

    // Assert
    assert_eq!(error.message, "pg_dump was not found on this computer");
}

#[cfg(unix)]
#[test]
fn finds_a_versioned_install_that_is_not_in_the_path() {
    // Arrange
    let root = Temp::new();
    versioned(&root.0.join("opt/homebrew/opt/libpq/bin"), 17);
    let path = OsStr::new("/nowhere");

    // Act
    let found = find("pg_dump", &search_dirs(&root.0, Some(path), None));

    // Assert
    assert_eq!(found.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_chosen_folder_replaces_the_search() {
    // Arrange
    let root = Temp::new();
    versioned(&root.0.join("usr/bin"), 17);
    let chosen = root.0.join("mine");
    versioned(&chosen, 16);

    // Act
    let dirs = search_dirs(&root.0, None, Some(chosen.as_os_str()));
    let found = find("pg_dump", &dirs);

    // Assert
    assert_eq!(found.iter().map(|t| t.major).collect::<Vec<_>>(), [16]);
}

fn dump_command(profile: &Profile, password: &str) -> Command {
    let tool = tools(&[17]).remove(0);
    connecting(&tool, profile, password, "shop_dev").unwrap()
}

fn env_of(command: &Command, name: &str) -> Option<String> {
    command
        .get_envs()
        .find(|(key, _)| *key == OsStr::new(name))
        .and_then(|(_, value)| value)
        .map(|v| v.to_string_lossy().into_owned())
}

#[test]
fn keeps_the_password_out_of_the_arguments() {
    // Act
    let command = dump_command(&profile(), "s3cret-word");

    // Assert
    assert!(
        command
            .get_args()
            .all(|a| !a.to_string_lossy().contains("s3cret-word"))
    );
}

#[test]
fn gives_the_password_in_the_environment() {
    // Act
    let command = dump_command(&profile(), "s3cret-word");

    // Assert
    assert_eq!(
        env_of(&command, "PGPASSWORD").as_deref(),
        Some("s3cret-word")
    );
}

#[test]
fn verifies_the_certificate_against_the_system_when_asked_to() {
    // Arrange
    let profile = Profile {
        ssl: SslMode::VerifyFull,
        ..profile()
    };

    // Act
    let command = dump_command(&profile, "");

    // Assert
    assert_eq!(env_of(&command, "PGSSLROOTCERT").as_deref(), Some("system"));
}

#[test]
fn a_database_name_cannot_add_connection_settings() {
    // Act
    let argument = dbname("a' host='elsewhere");

    // Assert
    assert_eq!(argument, r"--dbname=dbname='a\' host=\'elsewhere'");
}

#[test]
fn names_files_with_the_date_and_time_in_utc() {
    // Act
    let stamp = stamp(1_798_034_701_000);

    // Assert
    assert_eq!(stamp, "20261223-140501");
}

fn replace(confirmation: Option<&str>) -> Target {
    Target::Replace {
        database: "shop_dev".into(),
        confirmation: confirmation.map(str::to_owned),
    }
}

#[test]
fn refuses_to_replace_without_a_confirmation() {
    // Act
    let result = check_restore(&profile(), true, &replace(None));

    // Assert
    assert!(result.is_err());
}

#[test]
fn refuses_to_replace_on_production_when_the_typed_name_is_wrong() {
    // Act
    let result = check_restore(&production(), true, &replace(Some("shop")));

    // Assert
    assert!(result.is_err());
}

#[test]
fn replaces_on_production_once_the_connection_name_is_typed() {
    // Act
    let result = check_restore(&production(), true, &replace(Some("shop_dev")));

    // Assert
    assert!(result.is_ok());
}

#[test]
fn refuses_any_restore_on_a_session_that_cannot_write() {
    // Arrange
    let target = Target::New {
        database: "copy".into(),
    };

    // Act
    let result = check_restore(&production(), false, &target);

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[test]
fn refuses_any_restore_on_a_read_only_connection() {
    // Arrange
    let profile = Profile {
        read_only: true,
        ..profile()
    };

    // Act
    let result = check_restore(&profile, true, &replace(Some("shop_dev")));

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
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

async fn connect(database: &str) -> PgSession {
    let profile = Profile {
        database: database.into(),
        ..profile()
    };
    PgSession::connect(profile, "teiu".into())
        .await
        .expect("is the compose database up?")
}

/// A database of its own with one table of two rows, and a folder for backups.
/// Everything whose name starts with its own is dropped by `drop_all`.
struct Sandbox {
    name: String,
    server: PgSession,
    backups: Backups,
    dir: Temp,
}

impl Sandbox {
    async fn new() -> Self {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Ordering::SeqCst);
        let name = format!("backup_{}_{number}", uuid::Uuid::new_v4().simple());
        let server = connect("shop_dev").await;
        server.create_database(&name).await.unwrap();
        let own = connect(&name).await;
        execute(&own, "CREATE TABLE kept (n int PRIMARY KEY)").await;
        execute(&own, "INSERT INTO kept VALUES (1), (2)").await;
        let dir = Temp::new();
        let backups = Backups::new(dir.0.clone(), dir.0.join("backups"));
        Self {
            name,
            server,
            backups,
            dir,
        }
    }

    async fn back_up(&self, encryption: Option<&str>) -> Result<Backup> {
        self.back_up_contents(Contents::Full, encryption).await
    }

    async fn back_up_contents(
        &self,
        contents: Contents,
        encryption: Option<&str>,
    ) -> Result<Backup> {
        let profile = profile();
        let job = Job {
            profile: &profile,
            password: "teiu",
            database: &self.name,
            contents,
            compress: true,
            encryption,
            scheduled: false,
        };
        let dirs = container_tools();
        back_up(&self.backups, &self.server, job, &dirs, not_cancelled()).await
    }

    async fn restore(&self, file: &str, encryption: Option<&str>, target: &Target) -> Result<()> {
        let profile = profile();
        let job = Restore {
            profile: &profile,
            password: "teiu",
            file: Path::new(file),
            encryption,
            target,
        };
        restore(&self.server, job, &container_tools(), not_cancelled()).await
    }

    fn copy(&self) -> Target {
        Target::New {
            database: format!("{}_restored", self.name),
        }
    }

    async fn rows(&self, database: &str) -> usize {
        let session = connect(database).await;
        execute(&session, "SELECT n FROM kept").await.len()
    }

    async fn databases(&self) -> usize {
        let sql = format!(
            "SELECT datname FROM pg_database WHERE starts_with(datname, '{}')",
            self.name
        );
        execute(&self.server, &sql).await.len()
    }

    async fn drop_all(&self) {
        let _ = self.server.drop_database(&self.name).await;
        let _ = self
            .server
            .drop_database(&format!("{}_restored", self.name))
            .await;
    }
}

#[tokio::test]
async fn a_backup_that_can_be_read_back_is_listed_as_verified() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    sandbox.back_up(None).await.unwrap();

    // Assert
    let listed = sandbox.backups.list().unwrap();
    sandbox.drop_all().await;
    assert_eq!(listed[0].check, Check::Verified);
}

#[tokio::test]
async fn an_encrypted_backup_is_not_readable_without_the_password() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let backup = sandbox.back_up(Some("open sesame")).await.unwrap();

    // Assert
    sandbox.drop_all().await;
    let bytes = fs::read(backup.path).unwrap();
    assert!(bytes.starts_with(AGE_HEADER));
}

#[tokio::test]
async fn a_failed_backup_is_listed_without_a_file() {
    // Arrange
    let mut sandbox = Sandbox::new().await;
    sandbox.drop_all().await;
    sandbox.name.push_str("_missing");

    // Act
    let result = sandbox.back_up(None).await;

    // Assert
    assert!(result.is_err());
    let listed = sandbox.backups.list().unwrap();
    assert_eq!(
        (listed[0].check, listed[0].path.as_str()),
        (Check::Failed, "")
    );
}

#[tokio::test]
async fn an_encrypted_backup_restores_into_a_new_database() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Some("open sesame")).await.unwrap();
    let target = sandbox.copy();

    // Act
    sandbox
        .restore(&backup.path, Some("open sesame"), &target)
        .await
        .unwrap();

    // Assert
    let rows = sandbox.rows(&format!("{}_restored", sandbox.name)).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn replacing_brings_back_deleted_rows() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(None).await.unwrap();
    execute(&connect(&sandbox.name).await, "DELETE FROM kept").await;
    let target = Target::Replace {
        database: sandbox.name.clone(),
        confirmation: Some(sandbox.name.clone()),
    };

    // Act
    sandbox.restore(&backup.path, None, &target).await.unwrap();

    // Assert
    let rows = sandbox.rows(&sandbox.name).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn a_backup_with_data_only_writes_the_rows_back() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox
        .back_up_contents(Contents::Data, None)
        .await
        .unwrap();
    execute(&connect(&sandbox.name).await, "DELETE FROM kept").await;
    let target = Target::Replace {
        database: sandbox.name.clone(),
        confirmation: Some(sandbox.name.clone()),
    };

    // Act
    sandbox.restore(&backup.path, None, &target).await.unwrap();

    // Assert
    let rows = sandbox.rows(&sandbox.name).await;
    sandbox.drop_all().await;
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn a_failed_replacement_changes_nothing() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(None).await.unwrap();
    let own = connect(&sandbox.name).await;
    execute(&own, "DELETE FROM kept WHERE n = 2").await;
    // Depends on the table, so it cannot be dropped to be restored.
    execute(&own, "CREATE VIEW later AS SELECT n FROM kept").await;
    let target = Target::Replace {
        database: sandbox.name.clone(),
        confirmation: Some(sandbox.name.clone()),
    };

    // Act
    let result = sandbox.restore(&backup.path, None, &target).await;

    // Assert
    let rows = sandbox.rows(&sandbox.name).await;
    sandbox.drop_all().await;
    assert!(result.is_err());
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn a_wrong_password_creates_no_database() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Some("open sesame")).await.unwrap();
    let target = sandbox.copy();

    // Act
    let result = sandbox
        .restore(&backup.path, Some("open says me"), &target)
        .await;

    // Assert
    let databases = sandbox.databases().await;
    sandbox.drop_all().await;
    assert!(result.is_err());
    assert_eq!(databases, 1);
}

#[tokio::test]
async fn a_failed_restore_removes_the_new_database() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(None).await.unwrap();
    let cut = sandbox.dir.0.join("cut.dump");
    let bytes = fs::read(&backup.path).unwrap();
    // The list of contents is whole, but the data is not.
    fs::write(&cut, &bytes[..bytes.len() - 20]).unwrap();
    let target = sandbox.copy();

    // Act
    let result = sandbox.restore(cut.to_str().unwrap(), None, &target).await;

    // Assert
    let databases = sandbox.databases().await;
    sandbox.drop_all().await;
    assert!(result.is_err());
    assert_eq!(databases, 1);
}

#[tokio::test]
async fn a_restore_does_not_touch_a_database_that_already_exists() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(None).await.unwrap();
    let target = Target::New {
        database: sandbox.name.clone(),
    };

    // Act
    let result = sandbox.restore(&backup.path, None, &target).await;

    // Assert
    let rows = sandbox.rows(&sandbox.name).await;
    sandbox.drop_all().await;
    assert!(result.is_err());
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn a_session_that_is_not_writing_creates_no_database() {
    // Arrange
    let session = PgSession::connect(production(), "teiu".into())
        .await
        .unwrap();

    // Act
    let result = session.create_database("never_created").await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
}

#[cfg(unix)]
#[tokio::test]
async fn a_cancelled_backup_leaves_no_file() {
    // Arrange
    let dir = Temp::new();
    let bin = dir.0.join("bin");
    fake_tool(
        &bin,
        "pg_dump",
        "[ \"$1\" = --version ] && echo 'pg_dump (PostgreSQL) 99.0' && exit\n\
         echo partial\nexec sleep 30",
    );
    let backups = Backups::new(dir.0.clone(), dir.0.join("backups"));
    let session = connect("shop_dev").await;
    let profile = profile();
    let job = Job {
        profile: &profile,
        password: "teiu",
        database: "shop_dev",
        contents: Contents::Full,
        compress: true,
        encryption: None,
        scheduled: false,
    };
    let (cancel, cancelled) = watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let _ = cancel.send(true);
    });

    // Act
    let result = back_up(&backups, &session, job, &[bin], cancelled).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(fs::read_dir(dir.0.join("backups")).unwrap().count(), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn a_password_that_a_tool_prints_is_hidden() {
    // Arrange
    let dir = Temp::new();
    fake_tool(&dir.0, "tool", "echo \"bad $PGPASSWORD\" >&2; exit 1");
    let mut command = command(&dir.0.join("tool"));
    command.env("PGPASSWORD", "s3cret-word");

    // Act
    let result = run(command, "s3cret-word", not_cancelled(), "Backup", |_| {
        Box::new(|_| Ok(()))
    })
    .await;

    // Assert
    assert_eq!(result.unwrap().1, "bad ***");
}

fn settings(database: &str, keep: Option<u32>) -> ScheduleSettings {
    ScheduleSettings {
        database: database.into(),
        repeat: schedule::Repeat::Daily,
        keep,
        compress: true,
    }
}

fn empty_backups(dir: &Temp) -> Backups {
    Backups::new(dir.0.clone(), dir.0.join("backups"))
}

/// Adds a backup of the database `shop` with its file, newer than those before.
fn listed(backups: &Backups, dir: &Temp, scheduled: bool, check: Check) -> PathBuf {
    let mut backup = entry("test", "shop", Contents::Full, false, scheduled);
    let path = dir.0.join(format!("{}.dump", backup.id));
    fs::write(&path, b"PGDMP").unwrap();
    backup.path = path.display().to_string();
    backup.size = Some(5);
    backup.check = check;
    backups.add(&backup).unwrap();
    path
}

#[test]
fn turning_a_schedule_off_removes_it() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    backups
        .set_schedule("test", Some(settings("shop", None)))
        .unwrap();

    // Act
    backups.set_schedule("test", None).unwrap();

    // Assert
    assert!(backups.schedules().unwrap().is_empty());
}

#[test]
fn changing_what_is_kept_does_not_start_the_schedule_over() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    backups
        .set_schedule("test", Some(settings("shop", None)))
        .unwrap();
    backups.ran("test").unwrap();

    // Act
    backups
        .set_schedule("test", Some(settings("shop", Some(7))))
        .unwrap();

    // Assert
    assert!(backups.schedules().unwrap()[0].last_run.is_some());
}

#[test]
fn scheduling_another_database_starts_over() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    backups
        .set_schedule("test", Some(settings("shop", None)))
        .unwrap();
    backups.ran("test").unwrap();

    // Act
    backups
        .set_schedule("test", Some(settings("catalog", None)))
        .unwrap();

    // Assert
    assert_eq!(backups.schedules().unwrap()[0].last_run, None);
}

#[test]
fn a_backup_listed_before_schedules_existed_counts_as_manual() {
    // Arrange
    let json = r#"{"id":"a","connectionId":"c","database":"shop","contents":"full",
        "createdAt":0,"path":"","size":null,"encrypted":false,"check":"failed"}"#;

    // Act
    let backup: Backup = serde_json::from_str(json).unwrap();

    // Assert
    assert!(!backup.scheduled);
}

#[test]
fn retention_removes_the_scheduled_backups_older_than_those_kept() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let old = listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert!(!old.exists());
}

#[test]
fn retention_takes_the_removed_backup_off_the_list() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert_eq!(backups.list().unwrap().len(), 1);
}

#[test]
fn retention_never_removes_a_manual_backup() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let manual = listed(&backups, &dir, false, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert!(manual.exists());
}

#[test]
fn retention_never_removes_a_file_it_does_not_list() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let foreign = dir.0.join("shop-foreign.dump");
    fs::write(&foreign, b"PGDMP").unwrap();
    listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert!(foreign.exists());
}

#[test]
fn retention_leaves_a_file_that_is_no_longer_the_one_written() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let replaced = listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);
    fs::write(&replaced, b"something else").unwrap();

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert!(replaced.exists());
}

#[test]
fn a_backup_that_failed_its_check_does_not_push_out_a_good_one() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let good = listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Failed);

    // Act
    backups.prune("test", "shop", 1).unwrap();

    // Assert
    assert!(good.exists());
}

#[test]
fn retention_leaves_the_backups_of_other_databases() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    let other = listed(&backups, &dir, true, Check::Verified);
    listed(&backups, &dir, true, Check::Verified);

    // Act
    backups.prune("test", "catalog", 1).unwrap();

    // Assert
    assert!(other.exists());
}

impl Sandbox {
    fn schedule(&self, keep: Option<u32>) {
        let settings = settings(&self.name, keep);
        self.backups.set_schedule("test", Some(settings)).unwrap();
    }

    async fn run_scheduled(&self, password: Result<String>) -> Result<Backup> {
        let dirs = container_tools();
        run_scheduled(&self.backups, &profile(), password, &dirs, not_cancelled()).await
    }
}

#[tokio::test]
async fn a_scheduled_backup_is_verified() {
    // Arrange
    let sandbox = Sandbox::new().await;
    sandbox.schedule(None);

    // Act
    let backup = sandbox.run_scheduled(Ok("teiu".into())).await;

    // Assert
    sandbox.drop_all().await;
    assert_eq!(backup.unwrap().check, Check::Verified);
}

#[tokio::test]
async fn a_scheduled_backup_records_when_it_ran() {
    // Arrange
    let sandbox = Sandbox::new().await;
    sandbox.schedule(None);

    // Act
    sandbox.run_scheduled(Ok("teiu".into())).await.unwrap();

    // Assert
    let schedules = sandbox.backups.schedules().unwrap();
    sandbox.drop_all().await;
    assert!(schedules[0].last_run.is_some());
}

#[tokio::test]
async fn a_scheduled_backup_applies_the_retention() {
    // Arrange
    let sandbox = Sandbox::new().await;
    sandbox.schedule(Some(1));
    let first = sandbox.run_scheduled(Ok("teiu".into())).await.unwrap();

    // Act
    sandbox.run_scheduled(Ok("teiu".into())).await.unwrap();

    // Assert
    sandbox.drop_all().await;
    assert!(!Path::new(&first.path).exists());
}

#[tokio::test]
async fn a_scheduled_backup_that_cannot_connect_is_listed_as_failed() {
    // Arrange
    let sandbox = Sandbox::new().await;
    sandbox.schedule(None);

    // Act
    let result = sandbox.run_scheduled(Ok("wrong".into())).await;

    // Assert
    let listed = sandbox.backups.list().unwrap();
    sandbox.drop_all().await;
    assert!(result.is_err() && listed[0].scheduled && listed[0].check == Check::Failed);
}

#[tokio::test]
async fn an_unreadable_stored_password_counts_as_an_attempt() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    backups
        .set_schedule("test", Some(settings("shop", None)))
        .unwrap();
    let password = Err(DbError::other("locked"));

    // Act
    let result = run_scheduled(&backups, &profile(), password, &[], not_cancelled()).await;

    // Assert
    assert!(result.is_err() && backups.schedules().unwrap()[0].last_run.is_some());
}

#[tokio::test]
async fn nothing_runs_for_a_connection_without_a_schedule() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);

    // Act
    let result = run_scheduled(
        &backups,
        &profile(),
        Ok("teiu".into()),
        &[],
        not_cancelled(),
    )
    .await;

    // Assert
    assert!(result.is_err() && backups.list().unwrap().is_empty());
}

#[test]
fn builds_no_tool_command_for_a_tunneled_connection() {
    // Arrange
    let tool = tools(&[17]).remove(0);

    // Act
    let command = connecting(&tool, &tunneled(), "secret", "shop_dev");

    // Assert
    assert!(command.is_err());
}

#[test]
fn says_that_a_tunneled_connection_cannot_be_backed_up_when_checking_tools() {
    // Act
    let result = check_tools(&tunneled(), 17, &[]);

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "Backup and restore are not available through an SSH tunnel"
    );
}

#[tokio::test]
async fn lists_no_backup_for_a_tunneled_connection() {
    // Arrange
    let session = connect("shop_dev").await;
    let dir = Temp::new();
    let backups = Backups::new(dir.0.clone(), dir.0.join("backups"));
    let profile = tunneled();
    let job = Job {
        profile: &profile,
        password: "teiu",
        database: "shop_dev",
        contents: Contents::Full,
        compress: true,
        encryption: None,
        scheduled: false,
    };

    // Act
    let result = back_up(&backups, &session, job, &container_tools(), not_cancelled()).await;

    // Assert
    assert_eq!((result.is_err(), backups.list().unwrap().len()), (true, 0));
}

#[tokio::test]
async fn restores_nothing_for_a_tunneled_connection() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(None).await.unwrap();
    let profile = tunneled();
    let target = sandbox.copy();
    let job = Restore {
        profile: &profile,
        password: "teiu",
        file: Path::new(&backup.path),
        encryption: None,
        target: &target,
    };

    // Act
    let result = restore(&sandbox.server, job, &container_tools(), not_cancelled()).await;

    // Assert
    let databases = sandbox.databases().await;
    sandbox.drop_all().await;
    assert_eq!((result.is_err(), databases), (true, 1));
}

#[tokio::test]
async fn a_scheduled_backup_of_a_tunneled_connection_is_refused_without_a_row() {
    // Arrange
    let dir = Temp::new();
    let backups = empty_backups(&dir);
    backups
        .set_schedule("test", Some(settings("shop", None)))
        .unwrap();
    let password = Ok("teiu".into());

    // Act
    let result = run_scheduled(&backups, &tunneled(), password, &[], not_cancelled()).await;

    // Assert
    assert_eq!(
        (
            result.unwrap_err().message.as_str(),
            backups.list().unwrap().len()
        ),
        (
            "Backup and restore are not available through an SSH tunnel",
            0
        )
    );
}
