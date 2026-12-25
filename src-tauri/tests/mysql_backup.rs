//! Needs the MySQL server from dev/docker-compose.yml, whose own client tools are
//! run through dev/mysql-tools unless `TEIU_MYSQL_BIN` names a folder with others.
//! Each test works on databases of its own and drops them.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use teiu_studio_lib::backup::{
    self, Backup, Backups, Check, Contents, Job, Repeat, Restore, ScheduleSettings, Target,
};
use teiu_studio_lib::drivers::mysql::MySqlSession;
use teiu_studio_lib::drivers::{
    Engine, Environment, ErrorKind, Profile, QueryEvent, Result, Session, SslMode,
};
use teiu_studio_lib::ssh::SshAccess;
use tokio::sync::watch;

fn profile() -> Profile {
    Profile {
        id: "test".into(),
        name: "shop_dev".into(),
        engine: Engine::Mysql,
        host: "127.0.0.1".into(),
        port: 53306,
        database: String::new(),
        user: "root".into(),
        ssl: SslMode::Prefer,
        environment: Environment::Development,
        read_only: false,
        ssh: None,
        mongo: None,
        oracle: None,
        redis: None,
    }
}

fn tools() -> Vec<PathBuf> {
    let chosen = std::env::var_os("TEIU_MYSQL_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../dev/mysql-tools"));
    vec![chosen]
}

fn not_cancelled() -> watch::Receiver<bool> {
    watch::channel(false).1
}

async fn connect(profile: Profile, password: &str) -> MySqlSession {
    MySqlSession::connect(profile, password.into())
        .await
        .expect("is the compose database up?")
}

async fn values(session: &MySqlSession, sql: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut sink = |event| {
        if let QueryEvent::Rows { rows } = event {
            found.extend(rows.into_iter().map(|row| {
                row.into_iter()
                    .map(Option::unwrap_or_default)
                    .collect::<Vec<_>>()
                    .join("|")
            }));
        }
    };
    session.execute(sql, 100, &mut sink).await.unwrap();
    found
}

const ROWS: &str = "1|it's; \\ \"quoted\"\n-- not a comment|0x00FF27|é 🦎";

/// A database with a table, a view, a trigger and routines, and a folder for
/// backups. `drop_all` removes every database whose name starts with its own.
struct Sandbox {
    name: String,
    server: MySqlSession,
    backups: Backups,
    dir: PathBuf,
}

impl Sandbox {
    async fn new() -> Self {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let number = NUMBER.fetch_add(1, Ordering::SeqCst);
        let name = format!("mybk_{}_{number}", uuid::Uuid::new_v4().simple());
        let server = connect(profile(), "teiu").await;
        values(&server, &format!("CREATE DATABASE `{name}`")).await;
        let setup = format!(
            "USE `{name}`;
            CREATE TABLE kept (n int PRIMARY KEY, t text, b blob, u varchar(20));
            INSERT INTO kept VALUES
              (1, 'it''s; \\\\ \"quoted\"\\n-- not a comment', X'00FF27', 'é 🦎'), (2, NULL, NULL, NULL);
            CREATE VIEW seen AS SELECT n FROM kept;
            CREATE TRIGGER filled BEFORE INSERT ON kept FOR EACH ROW SET NEW.u = COALESCE(NEW.u, 'x');
            DELIMITER $$
            CREATE PROCEDURE p() BEGIN SELECT 1; SELECT n FROM kept; END$$
            CREATE FUNCTION f() RETURNS int DETERMINISTIC RETURN 1$$"
        );
        values(&server, &setup).await;
        let dir = std::env::temp_dir().join(format!("teiu-mybackup-{name}"));
        fs::create_dir_all(&dir).unwrap();
        let backups = Backups::new(dir.clone(), dir.join("backups"));
        Self {
            name,
            server,
            backups,
            dir,
        }
    }

    async fn back_up_as(
        &self,
        profile: &Profile,
        password: &str,
        contents: Contents,
        compress: bool,
        encryption: Option<&str>,
    ) -> Result<Backup> {
        let job = Job {
            profile,
            password,
            database: &self.name,
            contents,
            compress,
            encryption,
            scheduled: false,
        };
        backup::back_up(&self.backups, &self.server, job, &tools(), not_cancelled()).await
    }

    async fn back_up(&self, contents: Contents) -> Backup {
        self.back_up_as(&profile(), "teiu", contents, false, None)
            .await
            .unwrap()
    }

    async fn restore_with(
        &self,
        file: &str,
        encryption: Option<&str>,
        target: &Target,
    ) -> Result<()> {
        let profile = profile();
        let job = Restore {
            profile: &profile,
            password: "teiu",
            file: Path::new(file),
            encryption,
            target,
        };
        backup::restore(&self.server, job, &tools(), not_cancelled()).await
    }

    /// Restores a file written here.
    async fn restore_text(&self, sql: &str, target: &Target) -> Result<()> {
        let file = self.dir.join("written.sql");
        fs::write(&file, sql).unwrap();
        self.restore_with(file.to_str().unwrap(), None, target)
            .await
    }

    fn copy_name(&self) -> String {
        format!("{}_restored", self.name)
    }

    fn copy(&self) -> Target {
        Target::New {
            database: self.copy_name(),
        }
    }

    fn replace(&self) -> Target {
        Target::Replace {
            database: self.name.clone(),
            confirmation: Some("shop_dev".into()),
        }
    }

    async fn databases(&self) -> usize {
        let sql = format!("SHOW DATABASES LIKE '{}%'", self.name.replace('_', "\\_"));
        values(&self.server, &sql).await.len()
    }

    async fn first_row(&self, database: &str) -> String {
        let sql =
            format!("SELECT n, t, CONCAT('0x', HEX(b)), u FROM `{database}`.kept WHERE n = 1");
        values(&self.server, &sql).await.remove(0)
    }

    async fn count(&self) -> String {
        let sql = format!("SELECT count(*) FROM `{}`.kept", self.name);
        values(&self.server, &sql).await.remove(0)
    }

    async fn drop_all(&self) {
        let like = self.name.replace('_', "\\_");
        for database in values(&self.server, &format!("SHOW DATABASES LIKE '{like}%'")).await {
            values(&self.server, &format!("DROP DATABASE `{database}`")).await;
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn text_of(backup: &Backup) -> String {
    let mut text = String::new();
    fs::File::open(&backup.path)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[tokio::test]
async fn a_backup_that_can_be_read_back_to_its_end_is_verified() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let backup = sandbox.back_up(Contents::Full).await;

    // Assert
    assert_eq!(backup.check, Check::Verified);
    sandbox.drop_all().await;
}

#[tokio::test]
async fn an_encrypted_compressed_backup_restores_into_a_new_database() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox
        .back_up_as(&profile(), "teiu", Contents::Full, true, Some("pw"))
        .await
        .unwrap();

    // Act
    sandbox
        .restore_with(&backup.path, Some("pw"), &sandbox.copy())
        .await
        .unwrap();

    // Assert
    assert_eq!(sandbox.first_row(&sandbox.copy_name()).await, ROWS);
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_restore_brings_the_views_triggers_and_routines() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Contents::Full).await;

    // Act
    sandbox
        .restore_with(&backup.path, None, &sandbox.copy())
        .await
        .unwrap();

    // Assert
    let sql = format!(
        "SELECT (SELECT count(*) FROM information_schema.views WHERE table_schema = '{0}'),
                (SELECT count(*) FROM information_schema.triggers WHERE trigger_schema = '{0}'),
                (SELECT count(*) FROM information_schema.routines WHERE routine_schema = '{0}')",
        sandbox.copy_name()
    );
    assert_eq!(values(&sandbox.server, &sql).await, ["1|1|2"]);
    sandbox.drop_all().await;
}

#[tokio::test]
async fn replacing_brings_back_deleted_rows() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Contents::Full).await;
    values(
        &sandbox.server,
        &format!("DELETE FROM `{}`.kept", sandbox.name),
    )
    .await;

    // Act
    sandbox
        .restore_with(&backup.path, None, &sandbox.replace())
        .await
        .unwrap();

    // Assert
    assert_eq!(sandbox.count().await, "2");
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_backup_of_the_rows_alone_writes_them_back() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Contents::Data).await;
    values(
        &sandbox.server,
        &format!("DELETE FROM `{}`.kept", sandbox.name),
    )
    .await;

    // Act
    sandbox
        .restore_with(&backup.path, None, &sandbox.replace())
        .await
        .unwrap();

    // Assert
    assert_eq!(sandbox.count().await, "2");
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_failed_restore_of_rows_changes_nothing() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let result = sandbox
        .restore_text(
            "INSERT INTO kept (n) VALUES (3);\nINSERT INTO kept (n) VALUES (1);\n",
            &sandbox.replace(),
        )
        .await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "mysql could not restore the backup. Nothing was changed."
    );
    assert_eq!(sandbox.count().await, "2");
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_failed_replacement_of_the_schema_says_it_may_be_partly_done() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let result = sandbox
        .restore_text(
            "CREATE TABLE other (n int);\nCREATE TABLE kept (n int);\n",
            &sandbox.replace(),
        )
        .await;

    // Assert
    assert_eq!(
        result.unwrap_err().message,
        "mysql could not restore the backup. The database may be left partly restored."
    );
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_schema_backup_has_no_rows() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let backup = sandbox.back_up(Contents::Schema).await;

    // Assert
    assert!(!text_of(&backup).contains("INSERT INTO `kept`"));
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_failed_restore_removes_the_new_database() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let result = sandbox
        .restore_text("INSERT INTO missing VALUES (1);\n", &sandbox.copy())
        .await;

    // Assert
    assert!(result.is_err());
    assert_eq!(sandbox.databases().await, 1);
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_file_that_switches_database_changes_nothing() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let sql = format!("USE `{}`;\nDELETE FROM kept;\n", sandbox.name);

    // Act
    let result = sandbox.restore_text(&sql, &sandbox.copy()).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(
        (sandbox.databases().await, sandbox.count().await),
        (1, "2".to_owned())
    );
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_restore_does_not_touch_a_database_that_already_exists() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Contents::Full).await;
    let taken = Target::New {
        database: sandbox.name.clone(),
    };

    // Act
    let result = sandbox.restore_with(&backup.path, None, &taken).await;

    // Assert
    assert!(result.is_err());
    assert_eq!(sandbox.count().await, "2");
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_session_that_is_not_writing_restores_nothing() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let backup = sandbox.back_up(Contents::Full).await;
    sandbox.server.set_writable(false).await.unwrap();

    // Act
    let result = sandbox
        .restore_with(&backup.path, None, &sandbox.copy())
        .await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::ReadOnly);
    sandbox.server.set_writable(true).await.unwrap();
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_password_with_quotes_and_backslashes_signs_in() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let user = format!("u{}", &sandbox.name[5..25]);
    let password = r##"a"b\c #d'e;f"##;
    values(
        &sandbox.server,
        &format!(
            r##"CREATE USER `{user}` IDENTIFIED BY 'a"b\\c #d\'e;f';
            GRANT ALL ON *.* TO `{user}`"##
        ),
    )
    .await;
    let own = Profile {
        user: user.clone(),
        ..profile()
    };

    // Act
    let backup = sandbox
        .back_up_as(&own, password, Contents::Full, false, None)
        .await;

    // Assert
    assert_eq!(backup.map(|b| b.check).ok(), Some(Check::Verified));
    values(&sandbox.server, &format!("DROP USER `{user}`")).await;
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_failed_backup_is_listed_without_a_file_or_the_password() {
    // Arrange
    let sandbox = Sandbox::new().await;

    // Act
    let result = sandbox
        .back_up_as(&profile(), "not-the-password", Contents::Full, false, None)
        .await;

    // Assert
    let error = result.unwrap_err();
    assert!(!format!("{error:?}").contains("not-the-password"));
    assert_eq!(sandbox.backups.list().unwrap()[0].path, "");
    assert_eq!(
        fs::read_dir(sandbox.dir.join("backups")).unwrap().count(),
        0
    );
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_cancelled_backup_leaves_no_file() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let profile = profile();
    let job = Job {
        profile: &profile,
        password: "teiu",
        database: &sandbox.name,
        contents: Contents::Full,
        compress: false,
        encryption: None,
        scheduled: false,
    };
    let (_keep, cancelled) = watch::channel(true);

    // Act
    let result = backup::back_up(&sandbox.backups, &sandbox.server, job, &tools(), cancelled).await;

    // Assert
    assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
    assert_eq!(
        fs::read_dir(sandbox.dir.join("backups")).unwrap().count(),
        0
    );
    sandbox.drop_all().await;
}

#[tokio::test]
async fn an_unverifiable_server_certificate_fails_the_backup() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let strict = Profile {
        ssl: SslMode::VerifyFull,
        ..profile()
    };

    // Act
    let result = sandbox
        .back_up_as(&strict, "teiu", Contents::Full, false, None)
        .await;

    // Assert
    assert!(result.is_err());
    sandbox.drop_all().await;
}

#[tokio::test]
async fn a_scheduled_backup_is_verified() {
    // Arrange
    let sandbox = Sandbox::new().await;
    let settings = ScheduleSettings {
        database: sandbox.name.clone(),
        repeat: Repeat::Daily,
        keep: Some(1),
        compress: true,
    };
    sandbox
        .backups
        .set_schedule("test", Some(settings))
        .unwrap();
    let login = Ok(("teiu".to_owned(), SshAccess::default()));

    // Act
    let backup = backup::run_scheduled(
        &sandbox.backups,
        &profile(),
        login,
        &tools(),
        not_cancelled(),
    )
    .await;

    // Assert
    assert_eq!(backup.unwrap().check, Check::Verified);
    sandbox.drop_all().await;
}
