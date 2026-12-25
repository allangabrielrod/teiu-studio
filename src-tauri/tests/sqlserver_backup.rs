//! Backup and restore of SQL Server, against the server of
//! `dev/docker-compose.yml`. The files stay on that server's disk.

use std::path::{Path, PathBuf};

use teiu_studio_lib::backup::{
    Backup, Backups, Check, Contents, Job, Repeat, Restore, ScheduleSettings, Target, back_up,
    restore, run_scheduled,
};
use teiu_studio_lib::drivers::sqlserver::SqlServerSession;
use teiu_studio_lib::drivers::{
    Engine, Environment, ErrorKind, Profile, QueryEvent, Result, Session, SslMode,
};
use teiu_studio_lib::ssh::SshAccess;
use tokio::sync::watch;

mod sqlserver_server;

/// Passes the test without running it when there is no server.
macro_rules! need_server {
    () => {
        if !sqlserver_server::available() {
            return;
        }
    };
}

fn profile(database: &str) -> Profile {
    Profile {
        id: "s".into(),
        name: "shop".into(),
        engine: Engine::SqlServer,
        host: "127.0.0.1".into(),
        port: 51433,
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

async fn open(profile: Profile) -> SqlServerSession {
    SqlServerSession::connect(profile, "teiu".into())
        .await
        .unwrap()
}

async fn run(session: &SqlServerSession, sql: &str) -> Vec<Vec<Option<String>>> {
    let mut found = Vec::new();
    session
        .execute(sql, 1000, &mut |event| {
            if let QueryEvent::Rows { rows } = event {
                found.extend(rows);
            }
        })
        .await
        .unwrap();
    found
}

async fn value(session: &SqlServerSession, sql: &str) -> String {
    run(session, sql).await[0][0].clone().unwrap_or_default()
}

/// A database of its own for one test, holding one table with one row.
struct Scratch {
    name: String,
    session: SqlServerSession,
    config: PathBuf,
    backups: Backups,
}

impl Scratch {
    async fn new() -> Self {
        let name = format!("zz_backup_{}", uuid::Uuid::new_v4().simple());
        let session = open(profile("master")).await;
        run(&session, &format!("CREATE DATABASE {name}")).await;
        run(
            &session,
            &format!("CREATE TABLE {name}.dbo.t (a int); INSERT {name}.dbo.t VALUES (1)"),
        )
        .await;
        let config = std::env::temp_dir().join(&name);
        std::fs::create_dir_all(&config).unwrap();
        let backups = Backups::new(config.clone(), config.clone());
        Self {
            name,
            session,
            config,
            backups,
        }
    }

    async fn back_up_with(
        &self,
        contents: Contents,
        encryption: Option<&str>,
        cancelled: bool,
    ) -> Result<Backup> {
        let profile = profile("master");
        let job = Job {
            profile: &profile,
            password: "teiu",
            database: &self.name,
            contents,
            compress: true,
            encryption,
            scheduled: false,
        };
        let (_cancel, signal) = watch::channel(cancelled);
        back_up(&self.backups, &self.session, job, &[], signal).await
    }

    async fn back_up(&self) -> Backup {
        self.back_up_with(Contents::Full, None, false)
            .await
            .unwrap()
    }

    async fn restore_as(
        &self,
        profile: &Profile,
        path: &str,
        target: Target,
        cancelled: bool,
    ) -> Result<()> {
        let job = Restore {
            profile,
            password: "teiu",
            file: Path::new(path),
            encryption: None,
            target: &target,
        };
        let (_cancel, signal) = watch::channel(cancelled);
        restore(&self.session, job, &[], signal).await
    }

    async fn restore(&self, path: &str, target: Target) -> Result<()> {
        self.restore_as(&profile("master"), path, target, false)
            .await
    }

    fn replacement(&self) -> Target {
        Target::Replace {
            database: self.name.clone(),
            confirmation: Some("shop".into()),
        }
    }

    async fn count(&self, database: &str) -> String {
        value(
            &self.session,
            &format!("SELECT COUNT(*) FROM {database}.dbo.t"),
        )
        .await
    }

    /// How many databases carry the name of this test.
    async fn databases(&self) -> String {
        let sql = format!(
            "SELECT COUNT(*) FROM sys.databases WHERE name LIKE '{}%'",
            self.name
        );
        value(&self.session, &sql).await
    }

    /// The files of the backups stay on the server, which has no statement to
    /// remove them.
    async fn drop(self) {
        let session = open(profile("master")).await;
        let sql = format!(
            "SELECT name FROM sys.databases WHERE name LIKE '{}%'",
            self.name
        );
        for row in run(&session, &sql).await {
            let database = row[0].clone().unwrap_or_default();
            run(
                &session,
                &format!("ALTER DATABASE [{database}] SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE [{database}]"),
            )
            .await;
        }
        std::fs::remove_dir_all(self.config).unwrap();
    }
}

#[tokio::test]
async fn lists_a_backup_the_server_has_checked() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let backup = scratch.back_up().await;

    // Assert
    assert_eq!(backup.check, Check::Verified);
    scratch.drop().await;
}

#[tokio::test]
async fn lists_the_path_of_the_file_on_the_server() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let backup = scratch.back_up().await;

    // Assert
    assert!(
        backup.path.starts_with("/var/opt/mssql/") && backup.path.ends_with(".bak"),
        "{}",
        backup.path
    );
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_to_back_up_the_rows_alone() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let result = scratch.back_up_with(Contents::Data, None, false).await;

    // Assert
    assert!(result.is_err());
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_to_write_a_backup_it_cannot_encrypt() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let result = scratch
        .back_up_with(Contents::Full, Some("secret"), false)
        .await;

    // Assert
    assert!(result.is_err());
    scratch.drop().await;
}

#[tokio::test]
async fn lists_nothing_for_a_cancelled_backup() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let _ = scratch.back_up_with(Contents::Full, None, true).await;

    // Assert
    assert!(scratch.backups.list().unwrap().is_empty());
    scratch.drop().await;
}

#[tokio::test]
async fn restores_into_a_new_database() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;
    let copy = format!("{}_restored", scratch.name);

    // Act
    let target = Target::New {
        database: copy.clone(),
    };
    scratch.restore(&backup.path, target).await.unwrap();

    // Assert
    assert_eq!(scratch.count(&copy).await, "1");
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_a_new_database_that_already_exists() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;
    run(
        &scratch.session,
        &format!("INSERT {}.dbo.t VALUES (2)", scratch.name),
    )
    .await;

    // Act
    let target = Target::New {
        database: scratch.name.clone(),
    };
    let result = scratch.restore(&backup.path, target).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(scratch.count(&scratch.name).await, "2");
    scratch.drop().await;
}

#[tokio::test]
async fn replaces_a_database_with_all_the_backup_holds() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;
    run(
        &scratch.session,
        &format!(
            "DELETE {0}.dbo.t; CREATE TABLE {0}.dbo.later (a int)",
            scratch.name
        ),
    )
    .await;

    // Act
    let target = scratch.replacement();
    scratch.restore(&backup.path, target).await.unwrap();

    // Assert
    let found = format!(
        "SELECT CONCAT((SELECT COUNT(*) FROM {0}.dbo.t), ' ', ISNULL(OBJECT_ID('{0}.dbo.later'), 0))",
        scratch.name
    );
    assert_eq!(value(&scratch.session, &found).await, "1 0");
    scratch.drop().await;
}

#[tokio::test]
async fn leaves_no_temporary_database_after_replacing() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;

    // Act
    let target = scratch.replacement();
    scratch.restore(&backup.path, target).await.unwrap();

    // Assert
    assert_eq!(scratch.databases().await, "1");
    scratch.drop().await;
}

#[tokio::test]
async fn keeps_the_session_usable_after_replacing_its_database() {
    need_server!();
    // Arrange
    let mut scratch = Scratch::new().await;
    let backup = scratch.back_up().await;
    scratch.session = open(profile(&scratch.name)).await;
    run(&scratch.session, "SELECT 1").await;

    // Act
    let target = scratch.replacement();
    scratch.restore(&backup.path, target).await.unwrap();

    // Assert
    assert_eq!(
        value(&scratch.session, "SELECT COUNT(*) FROM dbo.t").await,
        "1"
    );
    scratch.drop().await;
}

#[tokio::test]
async fn keeps_the_database_when_the_file_is_missing() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;

    // Act
    let target = scratch.replacement();
    let result = scratch.restore("zz_missing.bak", target).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Sql);
    assert_eq!(scratch.count(&scratch.name).await, "1");
    scratch.drop().await;
}

#[tokio::test]
async fn keeps_the_database_when_a_replacement_is_cancelled() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;

    // Act
    let target = scratch.replacement();
    let result = scratch
        .restore_as(&profile("master"), &backup.path, target, true)
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_to_restore_on_a_read_only_connection() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let read_only = Profile {
        read_only: true,
        ..profile("master")
    };

    // Act
    let target = scratch.replacement();
    let result = scratch
        .restore_as(&read_only, "zz_missing.bak", target, false)
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_to_replace_a_system_database() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let backup = scratch.back_up().await;

    // Act
    let target = Target::Replace {
        database: "msdb".into(),
        confirmation: Some("shop".into()),
    };
    let result = scratch.restore(&backup.path, target).await;

    // Assert
    assert_eq!(result.unwrap_err().values.args, ["msdb", "SQL Server"]);
    scratch.drop().await;
}

#[tokio::test]
async fn refuses_a_file_that_holds_two_backups() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let file = format!("{}_two.bak", scratch.name);
    for _ in 0..2 {
        run(
            &scratch.session,
            &format!("BACKUP DATABASE {} TO DISK = '{file}'", scratch.name),
        )
        .await;
    }

    // Act
    let target = scratch.replacement();
    let result = scratch.restore(&file, target).await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "This file does not hold exactly one full database backup"
    );
    scratch.drop().await;
}

#[tokio::test]
async fn keeps_every_scheduled_backup() {
    need_server!();
    // Arrange
    let scratch = Scratch::new().await;
    let settings = ScheduleSettings {
        database: scratch.name.clone(),
        repeat: Repeat::Daily,
        keep: Some(1),
        compress: false,
    };
    scratch.backups.set_schedule("s", Some(settings)).unwrap();
    let scheduled = async || {
        let (_cancel, signal) = watch::channel(false);
        let login = Ok(("teiu".to_owned(), SshAccess::default()));
        run_scheduled(&scratch.backups, &profile("master"), login, &[], signal)
            .await
            .unwrap()
    };
    scheduled().await;

    // Act
    scheduled().await;

    // Assert
    assert_eq!(scratch.backups.list().unwrap().len(), 2);
    scratch.drop().await;
}
