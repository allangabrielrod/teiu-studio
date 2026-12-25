//! Listing, making and restoring backups, with the app's own backup code and in
//! its folder. An assistant never names a path: a restore takes a backup of its
//! connection's list, and runs from a private copy made before the user is
//! asked, so what is approved is what is restored.

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::files::{self, Pinned};
use super::text::readable;
use crate::backup::{self, Backup, Backups, Contents, Job, Restore, Target};
use crate::drivers::{Engine, Profile, Result, Session};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoArgs {}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupArgs {
    /// MongoDB: which database. Elsewhere the connection's own.
    pub database: Option<String>,
    /// `full`, `schema` or `data`.
    pub contents: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RestoreArgs {
    /// The id of a backup of `list_backups`.
    pub backup: String,
    /// Where to restore it.
    pub database: String,
    /// Over an existing database, instead of into a new one.
    pub replace: bool,
}

/// The list and the folder the app uses.
fn store(dir: &Path) -> Backups {
    let documents = dirs::document_dir()
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| dir.to_path_buf());
    Backups::new(
        dir.to_path_buf(),
        documents.join("Teiú Studio").join("backups"),
    )
}

fn file_name(path: &str) -> &str {
    // A SQL Server's path may be Windows's.
    path.rsplit(['/', '\\']).next().unwrap_or_default()
}

fn shown(backup: &Backup) -> Value {
    json!({
        "id": backup.id,
        "database": backup.database,
        "contents": backup.contents,
        "createdAt": backup.created_at,
        "sizeBytes": backup.size,
        "encrypted": backup.encrypted,
        "check": backup.check,
        "file": file_name(&backup.path),
    })
}

fn listed(dir: &Path, profile: &Profile) -> std::result::Result<Vec<Backup>, String> {
    let mut backups = store(dir)
        .list()
        .map_err(|_| "The list of backups could not be read".to_owned())?;
    backups.retain(|backup| backup.connection_id == profile.id);
    Ok(backups)
}

pub fn list(
    dir: &Path,
    profile: &Profile,
    rows: usize,
) -> std::result::Result<(Value, u64), String> {
    let backups = listed(dir, profile)?;
    let found: Vec<Value> = backups.iter().take(rows).map(shown).collect();
    let count = found.len() as u64;
    Ok((
        json!({ "backups": found, "truncated": backups.len() > found.len() }),
        count,
    ))
}

fn plain_database(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// MongoDB's own databases hold its users.
fn server_database(engine: Engine, name: &str) -> bool {
    engine == Engine::MongoDb
        && ["admin", "config", "local"]
            .iter()
            .any(|own| own.eq_ignore_ascii_case(name))
}

pub struct BackupPlan {
    pub database: String,
    contents: Contents,
}

impl BackupPlan {
    pub fn new(profile: &Profile, args: BackupArgs) -> std::result::Result<Self, String> {
        let database = args.database.unwrap_or_else(|| profile.database.clone());
        if profile.engine != Engine::MongoDb && database != profile.database {
            return Err("Only the database of this connection can be backed up".into());
        }
        if database.is_empty() || !readable(&database) || server_database(profile.engine, &database)
        {
            return Err("Name a database of your own to back up in `database`".into());
        }
        let contents = match args.contents.as_deref() {
            None | Some("full") => Contents::Full,
            Some("schema") if profile.engine != Engine::SqlServer => Contents::Schema,
            Some("data") if profile.engine != Engine::SqlServer => Contents::Data,
            _ => return Err("Give `contents` as full, schema or data".into()),
        };
        Ok(Self { database, contents })
    }

    pub fn statement(&self) -> String {
        format!(
            "back up the database {} ({}) into the backup folder",
            self.database,
            match self.contents {
                Contents::Full => "schema and data",
                Contents::Schema => "schema only",
                Contents::Data => "data only",
            }
        )
    }

    pub async fn run(
        &self,
        dir: &Path,
        profile: &Profile,
        password: &str,
        session: &dyn Session,
        tools: &[PathBuf],
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        let job = Job {
            profile,
            password,
            database: &self.database,
            contents: self.contents,
            compress: true,
            encryption: None,
            scheduled: false,
        };
        let made = backup::back_up(&store(dir), session, job, tools, cancel).await?;
        Ok(shown(&made))
    }
}

pub struct RestorePlan {
    file: Pinned,
    name: String,
    source: String,
    pub database: String,
    pub replace: bool,
}

impl RestorePlan {
    pub fn new(
        dir: &Path,
        profile: &Profile,
        args: RestoreArgs,
    ) -> std::result::Result<Self, String> {
        let backup = listed(dir, profile)?
            .into_iter()
            .find(|b| b.id == args.backup && !b.path.is_empty())
            .ok_or("There is no such backup of this connection: list_backups says which")?;
        if backup.encrypted {
            return Err("This backup is encrypted: restore it in Teiú Studio".into());
        }
        let database = args.database;
        if !plain_database(&database) || server_database(profile.engine, &database) {
            return Err("Name the database with letters, digits, `_` and `-`".into());
        }
        let own = profile.engine == Engine::MongoDb || database == profile.database;
        if args.replace && !(database == backup.database && own) {
            return Err(
                "A backup only replaces the database it was made of, and that of this \
                 connection. Otherwise restore it into a new one"
                    .into(),
            );
        }
        let file = files::pin(dir, Path::new(&backup.path))
            .map_err(|_| "The backup file could not be read".to_owned())?;
        Ok(Self {
            file,
            name: file_name(&backup.path).to_owned(),
            source: backup.database,
            database,
            replace: args.replace,
        })
    }

    pub fn statement(&self) -> String {
        let target = if self.replace {
            format!(
                "over the database {}, replacing what it holds",
                self.database
            )
        } else {
            format!("into a new database {}", self.database)
        };
        format!(
            "restore the backup {} ({} bytes, sha256 {}) of the database {} {target}",
            self.name, self.file.size, self.file.sha256, self.source
        )
    }

    pub async fn run(
        &self,
        profile: &Profile,
        password: &str,
        session: &dyn Session,
        tools: &[PathBuf],
        cancel: watch::Receiver<bool>,
    ) -> Result<Value> {
        let target = if self.replace {
            Target::Replace {
                database: self.database.clone(),
                // The user's approval of this very statement.
                confirmation: Some(profile.name.clone()),
            }
        } else {
            Target::New {
                database: self.database.clone(),
            }
        };
        let job = Restore {
            profile,
            password,
            file: &self.file.path,
            encryption: None,
            target: &target,
        };
        backup::restore(session, job, tools, cancel).await?;
        Ok(json!({ "restored": self.database }))
    }
}
