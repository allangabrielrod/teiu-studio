//! Backup and restore with SQL Server's own statements, run by the session.
//!
//! The files are on the server's disk: they are listed here with their path
//! there, and are never read, encrypted or removed by this computer.

use super::*;
use crate::drivers::sqlserver_backup::ServerBackups;

fn server(session: &dyn Session) -> Result<&dyn ServerBackups> {
    session.server_backups().ok_or_else(|| {
        DbError::other("This is not available for {0} yet").arg(session.engine().name())
    })
}

pub(super) async fn back_up(
    backups: &Backups,
    session: &dyn Session,
    job: Job<'_>,
    cancel: watch::Receiver<bool>,
) -> Result<Backup> {
    // Never a file that holds more, or is less protected, than was asked for.
    if job.contents != Contents::Full {
        return Err(DbError::other(
            "SQL Server backups hold the schema and the data",
        ));
    }
    if job.encryption.is_some() {
        return Err(DbError::other(
            "SQL Server backups cannot be encrypted with a password",
        ));
    }
    let server = server(session)?;
    let mut backup = entry(
        &job.profile.id,
        job.database,
        job.contents,
        false,
        job.scheduled,
    );
    let name = format!(
        "{}-{}-{}.bak",
        file_stem(job.database),
        stamp(backup.created_at),
        &backup.id[..6]
    );
    let file = match server
        .back_up(job.database, &name, job.compress, cancel.clone())
        .await
    {
        Ok(file) => file,
        Err(error) => {
            if error.kind != ErrorKind::Cancelled {
                backups.add(&backup)?;
            }
            return Err(error);
        }
    };
    backup.check = match server.verify(&file.path, cancel).await {
        Ok(()) => Check::Verified,
        // 262 is a permission the user lacks, which says nothing of the file.
        Err(error) if error.kind == ErrorKind::Sql && !error.message.starts_with("ERROR 262 ") => {
            Check::Failed
        }
        Err(_) => Check::NotVerified,
    };
    backup.path = file.path;
    backup.size = file.size;
    backups.add(&backup)?;
    Ok(backup)
}

pub(super) async fn restore(
    session: &dyn Session,
    job: Restore<'_>,
    cancel: watch::Receiver<bool>,
) -> Result<()> {
    check_restore(job.profile, session.writable(), job.target)?;
    let server = server(session)?;
    server.check().await?;
    let path = job.file.to_string_lossy();
    match job.target {
        Target::New { database } => server.restore_new(&path, database, cancel).await,
        Target::Replace { database, .. } => server.replace(&path, database, cancel).await,
    }
}
