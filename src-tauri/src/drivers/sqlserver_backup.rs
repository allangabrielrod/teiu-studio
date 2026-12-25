//! SQL Server's own `BACKUP DATABASE` and `RESTORE DATABASE`.
//!
//! The server reads and writes these files on its own disk, so no path here is
//! one of this computer, and no client tool or password is involved.

use std::pin::pin;

use async_trait::async_trait;
use mssql_tds::core::CancelHandle;
use tokio::sync::watch;

use super::sqlserver::{Link, SqlServerSession, db_error, literal, quote, stream};
use super::{DbError, Engine, ErrorKind, Result};

/// The editions that keep backups in files of the server's disk: Personal,
/// Standard, Enterprise, Express and Azure SQL Edge. Azure SQL Database, Synapse
/// and Managed Instance do not.
const EDITIONS_WITH_FILES: [&str; 5] = ["1", "2", "3", "4", "9"];
/// Express cannot write a compressed backup.
const EXPRESS: &str = "4";

/// A backup file on the server.
pub struct ServerFile {
    pub path: String,
    /// Unknown when the user cannot read the backup history.
    pub size: Option<u64>,
}

/// Backups that the server itself writes and reads.
#[async_trait]
pub trait ServerBackups: Send + Sync {
    /// Fails when the server cannot back up to files of its own.
    async fn check(&self) -> Result<()>;
    /// Writes a full copy of `database` to `file_name` in the server's backup
    /// folder. It leaves the server's own chain of backups as it was.
    async fn back_up(
        &self,
        database: &str,
        file_name: &str,
        compress: bool,
        cancel: watch::Receiver<bool>,
    ) -> Result<ServerFile>;
    /// Has the server read the whole file back and check it, restoring nothing.
    async fn verify(&self, path: &str, cancel: watch::Receiver<bool>) -> Result<()>;
    /// Restores into a database that does not exist yet.
    async fn restore_new(
        &self,
        path: &str,
        database: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<()>;
    /// Replaces a database. The backup is restored under another name first, so
    /// the database is left as it was unless all of it could be restored.
    async fn replace(
        &self,
        path: &str,
        database: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<()>;
}

/// One of the files a backup holds.
struct DataFile {
    logical: String,
    /// `D` for data, `L` for the log, `S` for a folder of FILESTREAM.
    kind: String,
    id: String,
}

fn cell(row: &[Option<String>], at: usize) -> &str {
    row.get(at).and_then(Option::as_deref).unwrap_or_default()
}

async fn rows(link: &mut Link, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    link.rows(sql).await.map_err(db_error)
}

async fn property(link: &mut Link, name: &str) -> Result<String> {
    let sql = format!(
        "SELECT CONVERT(nvarchar(4000), SERVERPROPERTY({}))",
        literal(name)
    );
    let found = rows(link, &sql).await?;
    Ok(found.first().map_or("", |row| cell(row, 0)).to_owned())
}

/// Runs a statement that may take long, stopping it when `cancel` becomes true.
async fn cancellable(
    link: &mut Link,
    sql: &str,
    mut cancel: watch::Receiver<bool>,
    on_cancel: &str,
) -> Result<()> {
    let cancelled = || DbError::new(ErrorKind::Cancelled, on_cancel);
    if *cancel.borrow() {
        return Err(cancelled());
    }
    let handle = CancelHandle::new();
    let running = handle.child_handle();
    let mut sink = |_| {};
    let mut work = pin!(stream(link, sql, 0, &running, &mut sink));
    let stopped = async {
        // Nobody left to ask is not a request to stop.
        if cancel.wait_for(|stop| *stop).await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        result = &mut work => result.map_err(db_error),
        () = stopped => {
            handle.cancel();
            // Some cancelled statements end as if complete.
            let _ = work.await;
            Err(cancelled())
        }
    }
}

/// The only backup a file holds, which must be a full one of a database.
async fn check_single_backup(link: &mut Link, path: &str) -> Result<()> {
    let sql = format!("RESTORE HEADERONLY FROM DISK = {}", literal(path));
    let sets = rows(link, &sql).await?;
    // The third column is the type of the backup; 1 is a full database.
    match sets.as_slice() {
        [set] if cell(set, 2) == "1" => Ok(()),
        _ => Err(DbError::other(
            "This file does not hold exactly one full database backup",
        )),
    }
}

async fn verify_file(
    link: &mut Link,
    path: &str,
    checksum: bool,
    cancel: watch::Receiver<bool>,
    on_cancel: &str,
) -> Result<()> {
    // Without the option the server still checks the checksums a file has.
    let option = if checksum { " WITH CHECKSUM" } else { "" };
    let sql = format!("RESTORE VERIFYONLY FROM DISK = {}{option}", literal(path));
    cancellable(link, &sql, cancel, on_cancel).await
}

async fn files_of(link: &mut Link, path: &str) -> Result<Vec<DataFile>> {
    let sql = format!("RESTORE FILELISTONLY FROM DISK = {}", literal(path));
    Ok(rows(link, &sql)
        .await?
        .iter()
        .map(|row| DataFile {
            logical: cell(row, 0).to_owned(),
            kind: cell(row, 2).to_owned(),
            id: cell(row, 6).to_owned(),
        })
        .collect())
}

async fn exists(link: &mut Link, database: &str) -> Result<bool> {
    let sql = format!("SELECT DB_ID({})", literal(database));
    let found = rows(link, &sql).await?;
    Ok(found.first().is_some_and(|row| !cell(row, 0).is_empty()))
}

/// Drops the database this restore made, if it got as far as making it. Its files
/// carry `mark`, so a database of the same name made by someone else stays.
async fn drop_restored(link: &mut Link, database: &str, mark: &str) -> Result<()> {
    let ours = format!(
        "SELECT COUNT(*) FROM sys.master_files \
         WHERE database_id = DB_ID({}) AND CHARINDEX({}, physical_name) > 0",
        literal(database),
        literal(mark),
    );
    if rows(link, &ours).await?.first().map(|row| cell(row, 0)) == Some("0") {
        return Ok(());
    }
    link.run(&format!("DROP DATABASE {}", quote(database)))
        .await
}

/// Restores `path` into `database`, which must not exist, in files of its own.
/// Nothing is left of it if that fails or is cancelled.
async fn restore_copy(
    link: &mut Link,
    path: &str,
    database: &str,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    if exists(link, database).await? {
        return Err(DbError::other("A database named {0} already exists").arg(database));
    }
    let data = property(link, "InstanceDefaultDataPath").await?;
    let log = property(link, "InstanceDefaultLogPath").await?;
    let mark = uuid::Uuid::new_v4().simple().to_string();
    let stem = database.replace(|c: char| !c.is_alphanumeric() && c != '_', "_");
    let stem: String = stem.chars().take(60).collect();
    let moves: Vec<String> = files_of(link, path)
        .await?
        .into_iter()
        .map(|file| {
            let (folder, extension) = match file.kind.as_str() {
                "L" => (&log, ".ldf"),
                "S" => (&data, ""),
                _ => (&data, ".mdf"),
            };
            let target = format!("{folder}{stem}_{mark}_{}{extension}", file.id);
            format!("MOVE {} TO {}", literal(&file.logical), literal(&target))
        })
        .collect();
    let sql = format!(
        "RESTORE DATABASE {} FROM DISK = {} WITH RECOVERY, {}",
        quote(database),
        literal(path),
        moves.join(", ")
    );
    let restored = cancellable(link, &sql, cancel, "Restore cancelled").await;
    if let Err(error) = restored {
        // A cancelled statement leaves the connection unsure of itself.
        if link.client.is_connection_dead() {
            return Err(left_behind(database, error.message));
        }
        return match drop_restored(link, database, &mark).await {
            Ok(()) => Err(error),
            Err(left) => Err(left_behind(database, left.message)),
        };
    }
    Ok(())
}

fn left_behind(database: &str, reason: String) -> DbError {
    let mut error = DbError::other("The database {0} could not be removed").arg(database);
    error.detail = Some(reason);
    error
}

/// A name for a database that exists only while another is being replaced.
fn aside(database: &str, role: &str, id: &str) -> String {
    let start: String = database.chars().take(80).collect();
    format!("{start}_teiu_{role}_{}", &id[..8])
}

/// Gives `database` the name `to`, closing the sessions on it.
fn rename(database: &str, to: &str) -> String {
    format!(
        "ALTER DATABASE {from} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; \
         ALTER DATABASE {from} MODIFY NAME = {to}",
        from = quote(database),
        to = quote(to),
    )
}

/// Lets everyone back into a database that may have been left single-user.
async fn reopen(link: &mut Link, database: &str) {
    let _ = link
        .run(&format!(
            "ALTER DATABASE {} SET MULTI_USER",
            quote(database)
        ))
        .await;
}

/// Puts `copy` where `database` is, and removes what was there.
async fn swap(link: &mut Link, database: &str, copy: &str, old: &str) -> Result<()> {
    if let Err(error) = link.run(&rename(database, old)).await {
        reopen(link, database).await;
        return Err(error);
    }
    if let Err(error) = link.run(&rename(copy, database)).await {
        if link.run(&rename(old, database)).await.is_err() {
            let mut left = DbError::other("The old database was left under the name {0}").arg(old);
            left.detail = Some(error.message);
            return Err(left);
        }
        reopen(link, database).await;
        return Err(error);
    }
    reopen(link, database).await;
    link.run(&format!(
        "ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE; DROP DATABASE {name}",
        name = quote(old)
    ))
    .await
    .map_err(|error| {
        let mut left = DbError::other(
            "The database was replaced, but the old one could not be removed. It is named {0}",
        )
        .arg(old);
        left.detail = Some(error.message);
        left
    })
}

#[async_trait]
impl ServerBackups for SqlServerSession {
    async fn check(&self) -> Result<()> {
        let mut link = self.open_master().await?;
        let edition = property(&mut link, "EngineEdition").await?;
        if EDITIONS_WITH_FILES.contains(&edition.as_str()) {
            return Ok(());
        }
        let mut error = DbError::other("This server does not back up to its own disk");
        error.hint = Some(
            "Azure SQL Database and Managed Instance make their own backups. Use the Azure tools."
                .to_owned(),
        );
        Err(error)
    }

    async fn back_up(
        &self,
        database: &str,
        file_name: &str,
        compress: bool,
        cancel: watch::Receiver<bool>,
    ) -> Result<ServerFile> {
        self.check().await?;
        let mut link = self.open_master().await?;
        let compress = compress && property(&mut link, "EngineEdition").await? != EXPRESS;
        let folder = property(&mut link, "InstanceDefaultBackupPath").await?;
        // A bare name goes to the default folder of a server too old to name it.
        let separator = if folder.contains('\\') { '\\' } else { '/' };
        let path = match folder.trim_end_matches(['/', '\\']) {
            "" => file_name.to_owned(),
            folder => format!("{folder}{separator}{file_name}"),
        };
        let compression = if compress {
            "COMPRESSION"
        } else {
            "NO_COMPRESSION"
        };
        // `COPY_ONLY` keeps the differential backups of the server's own plan
        // based on its own full ones.
        let sql = format!(
            "BACKUP DATABASE {} TO DISK = {} WITH COPY_ONLY, CHECKSUM, {compression}",
            quote(database),
            literal(&path)
        );
        cancellable(&mut link, &sql, cancel, "Backup cancelled").await?;
        // The history says where the file went and how large it is, to those
        // who may read it.
        let history = format!(
            "SELECT TOP 1 f.physical_device_name, \
               CONVERT(bigint, ISNULL(s.compressed_backup_size, s.backup_size)) \
             FROM msdb.dbo.backupset s \
             JOIN msdb.dbo.backupmediafamily f ON f.media_set_id = s.media_set_id \
             WHERE CHARINDEX({}, f.physical_device_name) > 0 \
             ORDER BY s.backup_set_id DESC",
            literal(file_name)
        );
        let found = link.rows(&history).await.unwrap_or_default();
        Ok(match found.first() {
            Some(row) => ServerFile {
                path: cell(row, 0).to_owned(),
                size: cell(row, 1).parse().ok(),
            },
            None => ServerFile { path, size: None },
        })
    }

    async fn verify(&self, path: &str, cancel: watch::Receiver<bool>) -> Result<()> {
        let mut link = self.open_master().await?;
        verify_file(&mut link, path, true, cancel, "Backup cancelled").await
    }

    async fn restore_new(
        &self,
        path: &str,
        database: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.open_master().await?;
        check_single_backup(&mut link, path).await?;
        verify_file(&mut link, path, false, cancel.clone(), "Restore cancelled").await?;
        restore_copy(&mut link, path, database, cancel).await
    }

    async fn replace(
        &self,
        path: &str,
        database: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let mut link = self.open_master().await?;
        let user_database = format!(
            "SELECT database_id FROM sys.databases WHERE name = {} AND database_id > 4",
            literal(database)
        );
        if rows(&mut link, &user_database).await?.is_empty() {
            return Err(DbError::other("{0} is not a database that {1} can replace")
                .arg(database)
                .arg(Engine::SqlServer.name()));
        }
        check_single_backup(&mut link, path).await?;
        verify_file(&mut link, path, false, cancel.clone(), "Restore cancelled").await?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let copy = aside(database, "new", &id);
        restore_copy(&mut link, path, &copy, cancel).await?;
        let swapped = swap(&mut link, database, &copy, &aside(database, "old", &id)).await;
        if swapped.is_err() && exists(&mut link, &copy).await.unwrap_or(false) {
            let _ = link.run(&format!("DROP DATABASE {}", quote(&copy))).await;
        }
        // The sessions on the database were closed, ours among them.
        self.renew(database).await;
        swapped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_temporary_name_within_the_limit() {
        // Act
        let name = aside(&"x".repeat(128), "new", &"0".repeat(32));

        // Assert
        assert!(name.chars().count() <= 128);
    }

    #[test]
    fn quotes_both_names_of_a_rename() {
        // Act
        let sql = rename("a]b", "c");

        // Assert
        assert!(sql.ends_with("ALTER DATABASE [a]]b] MODIFY NAME = [c]"));
    }
}
