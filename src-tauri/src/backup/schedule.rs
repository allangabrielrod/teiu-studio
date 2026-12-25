//! Backups that repeat, and the removal of the old ones.
//!
//! The interface decides when one is due, since it knows the local time. What runs
//! and what is removed is decided here, from the saved schedule.

use super::*;
use crate::drivers;
use crate::ssh::SshAccess;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Repeat {
    Daily,
    Weekly,
}

/// What the user chooses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSettings {
    pub database: String,
    pub repeat: Repeat,
    /// How many scheduled backups are kept; `None` keeps all.
    pub keep: Option<u32>,
    pub compress: bool,
}

/// The schedule of one connection. A connection without one has none saved.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub connection_id: String,
    #[serde(flatten)]
    pub settings: ScheduleSettings,
    /// When it was turned on, in milliseconds since the Unix epoch.
    pub since: u64,
    /// When its last backup ended, whether or not it worked.
    pub last_run: Option<u64>,
}

impl Backups {
    pub fn schedules(&self) -> Result<Vec<Schedule>> {
        let _guard = self.locked();
        json_file::read(&self.schedules)
    }

    fn update_schedules(&self, change: impl FnOnce(&mut Vec<Schedule>)) -> Result<()> {
        let _guard = self.locked();
        let mut schedules = json_file::read(&self.schedules)?;
        change(&mut schedules);
        json_file::write(&self.schedules, &schedules)
    }

    /// `None` turns the schedule off. It starts over when it is turned on or
    /// points at another database.
    pub fn set_schedule(
        &self,
        connection_id: &str,
        settings: Option<ScheduleSettings>,
    ) -> Result<()> {
        self.update_schedules(|schedules| {
            let old = schedules
                .iter()
                .position(|s| s.connection_id == connection_id)
                .map(|at| schedules.remove(at));
            let Some(settings) = settings else {
                return;
            };
            let same = old.filter(|o| o.settings.database == settings.database);
            schedules.push(Schedule {
                connection_id: connection_id.to_owned(),
                since: same.as_ref().map_or_else(now, |o| o.since),
                last_run: same.and_then(|o| o.last_run),
                settings,
            });
        })
    }

    pub(super) fn ran(&self, connection_id: &str) -> Result<()> {
        self.update_schedules(|schedules| {
            for schedule in schedules {
                if schedule.connection_id == connection_id {
                    schedule.last_run = Some(now());
                }
            }
        })
    }

    /// Removes the scheduled backups of a database that are older than its `keep`
    /// newest good ones. Manual backups, and files that are not the ones written,
    /// are never touched.
    pub(super) fn prune(&self, connection_id: &str, database: &str, keep: u32) -> Result<()> {
        let _guard = self.locked();
        let backups: Vec<Backup> = json_file::read(&self.list)?;
        let mut good = 0;
        let kept: Vec<Backup> = backups
            .into_iter()
            .filter(|b| {
                if !b.scheduled || b.connection_id != connection_id || b.database != database {
                    return true;
                }
                if good >= keep.max(1) {
                    return !remove_file_of(b);
                }
                if !b.path.is_empty() && b.check != Check::Failed {
                    good += 1;
                }
                true
            })
            .collect();
        json_file::write(&self.list, &kept)
    }
}

/// Whether nothing is left of the file of `backup`.
fn remove_file_of(backup: &Backup) -> bool {
    if backup.path.is_empty() {
        return true;
    }
    match fs::symlink_metadata(&backup.path) {
        // Something else put at its path is not ours to remove.
        Ok(found) if found.is_file() && Some(found.len()) == backup.size => {
            fs::remove_file(&backup.path).is_ok()
        }
        Ok(_) => false,
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

/// Makes the backup of the schedule of `profile`, then removes the old ones if the
/// new one is good. It opens a session of its own, so the connection need not be
/// open. `login` is the stored database password and what opens the tunnel, or why
/// they could not be read. Nobody is asked anything: an SSH host key that is not
/// already trusted fails the backup.
pub async fn run_scheduled(
    backups: &Backups,
    profile: &Profile,
    login: Result<(String, SshAccess)>,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<Backup> {
    let settings = backups
        .schedules()?
        .into_iter()
        .find(|s| s.connection_id == profile.id)
        .ok_or_else(|| DbError::other("This connection has no scheduled backup"))?
        .settings;
    let result = scheduled(backups, profile, login, &settings, dirs, cancel).await;
    // Recorded after the attempt, so one cut short by closing the app runs again.
    backups.ran(&profile.id)?;
    let backup = result?;
    // The files of SQL Server are on the server's disk, where nothing here can
    // remove them, so their rows stay too.
    if let Some(keep) = settings.keep
        && profile.engine != drivers::Engine::SqlServer
        && backup.check != Check::Failed
    {
        backups.prune(&profile.id, &settings.database, keep)?;
    }
    Ok(backup)
}

async fn scheduled(
    backups: &Backups,
    profile: &Profile,
    login: Result<(String, SshAccess)>,
    settings: &ScheduleSettings,
    dirs: &[PathBuf],
    cancel: watch::Receiver<bool>,
) -> Result<Backup> {
    let mut target = profile.clone();
    // MongoDB's `database` is where it signs in, not what it backs up.
    if profile.engine != Engine::MongoDb {
        target.database.clone_from(&settings.database);
    }
    let connected = match login {
        Ok((password, access)) => drivers::connect(target, password.clone(), &access)
            .await
            .map(|session| (session, password)),
        Err(error) => Err(error),
    };
    let (session, password) = match connected {
        Ok(connected) => connected,
        Err(error) => {
            let failed = entry(&profile.id, &settings.database, Contents::Full, false, true);
            backups.add(&failed)?;
            return Err(error);
        }
    };
    let job = Job {
        profile,
        password: &password,
        database: &settings.database,
        contents: Contents::Full,
        compress: settings.compress,
        // The app keeps no backup password.
        encryption: None,
        scheduled: true,
    };
    back_up(backups, session.as_ref(), job, dirs, cancel).await
}
