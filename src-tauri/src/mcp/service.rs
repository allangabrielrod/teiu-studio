//! One tool call, from the permission to the log. Everything an assistant asks
//! goes through [`Service::call`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{Semaphore, watch};

use super::activity::{self, Entry, Outcome};
use super::backups::{self, BackupArgs, BackupPlan, NoArgs, RestoreArgs, RestorePlan};
use super::bridge::{self, Decision};
use super::config::{self, Access, Assistant, Destructive, Grant, TOOLS, Tool};
use super::engines::{
    EngineTools, ExportArgs, Failure, ImportArgs, Plan, ReadArgs, SampleArgs, SchemaArgs, Target,
    WriteArgs, tools_for,
};
use super::files;
use super::hidden::Hidden;
use super::library::{self, SearchArgs};
use super::text::scrub;
use crate::backup;
use crate::drivers::{self, DbError, Engine, ErrorKind, Profile, Result, Session};
use crate::export::Format;
use crate::redact::redact_for;
use crate::saved::SavedQuery;
use crate::ssh::{self, SshAccess};
use crate::store::{self, Store};

/// Not one of the permission's tools: it only says what the assistant was given.
pub const LIST_CONNECTIONS: &str = "list_connections";

/// Calls that may reach a database at the same time.
const AT_ONCE: usize = 4;
/// Time given to stop cleanly after the time limit: a query, and what has files
/// or a new database to remove.
const STOPPING: Duration = Duration::from_secs(5);
const CLEANING: Duration = Duration::from_secs(60);

/// The secrets a connection signs in with.
#[derive(Default)]
pub struct Secrets {
    pub password: String,
    pub passphrase: String,
    pub ssh_password: String,
}

/// Where the secrets are kept.
pub trait Vault: Send + Sync {
    fn secrets(&self, profile: &Profile) -> Result<Secrets>;
}

/// The system's password store.
pub struct Keyring;

impl Vault for Keyring {
    fn secrets(&self, profile: &Profile) -> Result<Secrets> {
        let (passphrase, ssh_password) = crate::commands::stored_tunnel_secrets(profile)?;
        Ok(Secrets {
            password: store::password(&profile.id)?,
            passphrase,
            ssh_password,
        })
    }
}

/// Stands for "no row limit". The queries ask for one row more, which still fits in the
/// `i32` some engines take.
const NO_ROW_LIMIT: usize = i32::MAX as usize - 1;
/// A day, in seconds.
const MONGO_NO_TIME_LIMIT: u32 = 24 * 60 * 60;

fn time_limit(grant: &Grant) -> Option<Duration> {
    let seconds = grant.limits.timeout_seconds?;
    Some(Duration::from_secs(seconds.into()))
}

/// What `work` gives, or `None` when it takes longer than `limit`.
async fn within<T>(limit: Option<Duration>, work: impl Future<Output = T>) -> Option<T> {
    match limit {
        Some(limit) => tokio::time::timeout(limit, work).await.ok(),
        None => Some(work.await),
    }
}

pub struct Service {
    /// The app's folder.
    dir: PathBuf,
    vault: Box<dyn Vault>,
    token: String,
    running: Semaphore,
    /// The folders of the backup tools, when not those of this computer.
    tools: Option<Vec<PathBuf>>,
}

/// Why a call was not answered, as the assistant and the log get it.
struct Stopped {
    outcome: Outcome,
    /// For the assistant.
    message: String,
    /// For the log: the app's own words only.
    detail: String,
}

fn refused(message: impl Into<String>) -> Stopped {
    let message = message.into();
    Stopped {
        outcome: Outcome::Refused,
        detail: message.clone(),
        message,
    }
}

fn failed(message: impl Into<String>, detail: &str) -> Stopped {
    Stopped {
        outcome: Outcome::Failed,
        message: message.into(),
        detail: detail.into(),
    }
}

const NOT_AVAILABLE: &str = "No connection with that id is available to you. \
    list_connections says which are.";
const OFF: &str = "The MCP server is off. It is turned on in Teiú Studio, under AI access.";
const UNKNOWN: &str = "This assistant is not known to Teiú Studio. Add it under AI access and \
    copy its configuration again.";
const READ_ONLY: &str = "This connection is read-only, so nothing is changed";
const WITH_HIDDEN: &str = "is not available while this connection has hidden columns, since what \
    it gives cannot be cleaned of them";
const BLOCKED: &str = "This could delete, drop or truncate data, which is blocked for this \
    assistant on this connection. Only a plain INSERT, or an UPDATE with a WHERE, and their \
    equivalents, are known to remove nothing";

/// The part of a call that is filled in as it goes, for the log.
#[derive(Default)]
struct Noted {
    assistant: String,
    connection: String,
    request: String,
}

/// What the assistant is told when the database answers with an error.
fn database_error(error: DbError, profile: &Profile, hidden: &Hidden) -> Stopped {
    let detail = "The database answered with an error";
    let line = error
        .line
        .map(|line| format!(" (line {line})"))
        .unwrap_or_default();
    if matches!(error.kind, ErrorKind::Connection | ErrorKind::Ssh) {
        return failed("The connection to the database failed", detail);
    }
    if error.kind == ErrorKind::Cancelled {
        return failed("The query took longer than its time limit", detail);
    }
    if !hidden.is_empty() {
        // A server's message can quote a value.
        return failed(
            format!(
                "The database refused the query{line}. Its message is not shown, because this \
                 connection has hidden columns."
            ),
            detail,
        );
    }
    let mut message = error.message;
    for (at, value) in error.values.args.iter().enumerate() {
        message = message.replace(&format!("{{{at}}}"), value);
    }
    let partial = if error.values.partial {
        ". Part of it may have been written"
    } else {
        ""
    };
    failed(
        format!("{}{line}{partial}", scrub(&message, profile)),
        detail,
    )
}

fn stopped_by(failure: Failure, profile: &Profile, hidden: &Hidden) -> Stopped {
    match failure {
        Failure::Refused(why) => refused(why),
        Failure::Database(error) => database_error(error, profile, hidden),
    }
}

impl Service {
    pub fn new(dir: PathBuf, vault: Box<dyn Vault>, token: String) -> Arc<Self> {
        Arc::new(Self {
            dir,
            vault,
            token,
            running: Semaphore::new(AT_ONCE),
            tools: None,
        })
    }

    /// As [`Service::new`], with the backup tools of the given folders.
    pub fn with_tools(
        dir: PathBuf,
        vault: Box<dyn Vault>,
        token: String,
        tools: Vec<PathBuf>,
    ) -> Arc<Self> {
        Arc::new(Self {
            dir,
            vault,
            token,
            running: Semaphore::new(AT_ONCE),
            tools: Some(tools),
        })
    }

    /// Answers a call, or says why not. Either way it is logged.
    pub async fn call(&self, tool: &str, arguments: Value) -> std::result::Result<Value, String> {
        let mut noted = Noted::default();
        let answer = self.answer(tool, arguments, &mut noted).await;
        let (outcome, detail, rows) = match &answer {
            Ok((_, rows)) => (Outcome::Done, None, *rows),
            Err(stopped) => (stopped.outcome, Some(stopped.detail.clone()), None),
        };
        // A log that cannot be written stops nothing that already happened.
        let _ = activity::record(
            &self.dir,
            Entry {
                at: config::now_millis(),
                assistant: noted.assistant,
                connection: noted.connection,
                tool: tool.chars().take(40).collect(),
                request: noted.request,
                outcome,
                detail,
                rows,
            },
        );
        answer
            .map(|(value, _)| value)
            .map_err(|stopped| stopped.message)
    }

    /// The assistant behind the token, while the server is on.
    fn assistant(&self) -> std::result::Result<Assistant, Stopped> {
        let config = config::load(&self.dir)
            .map_err(|_| refused("The permissions could not be read, so nothing is allowed"))?;
        let assistant = config.authenticate(&self.token).cloned();
        if !config.enabled {
            return Err(refused(OFF));
        }
        assistant.ok_or_else(|| refused(UNKNOWN))
    }

    fn profiles(&self) -> std::result::Result<Vec<Profile>, Stopped> {
        Store::new(self.dir.clone())
            .list()
            .map_err(|_| refused("The connections could not be read"))
    }

    /// The connection a call names, by id or by a name only it has, among
    /// those the assistant was given.
    fn connection(
        &self,
        assistant: &Assistant,
        named: &str,
    ) -> std::result::Result<(Profile, Grant), Stopped> {
        let mut allowed = self.profiles()?.into_iter().filter_map(|profile| {
            let grant = assistant.grants.get(&profile.id).filter(|g| g.allowed)?;
            (profile.id == named || profile.name == named).then(|| (profile, grant.clone()))
        });
        match (allowed.next(), allowed.next()) {
            (Some(found), None) => Ok(found),
            _ => Err(refused(NOT_AVAILABLE)),
        }
    }

    fn list_connections(&self, assistant: &Assistant) -> std::result::Result<Value, Stopped> {
        let connections: Vec<Value> = self
            .profiles()?
            .into_iter()
            .filter_map(|profile| {
                let grant = assistant.grants.get(&profile.id)?;
                let tools: Vec<&str> = TOOLS
                    .into_iter()
                    .filter(|&t| access(grant, t, &profile).is_ok())
                    .map(Tool::name)
                    .collect();
                // Nothing of how to reach it: its name, what it is, what may be done.
                (!tools.is_empty()).then(|| {
                    json!({
                        "connection": profile.id,
                        "name": profile.name,
                        "engine": profile.engine,
                        "environment": profile.environment,
                        "tools": tools,
                        "rowLimit": grant.limits.rows,
                        "hasHiddenColumns": !grant.limits.hidden_columns.is_empty(),
                    })
                })
            })
            .collect();
        Ok(json!({ "connections": connections }))
    }

    async fn answer(
        &self,
        name: &str,
        arguments: Value,
        noted: &mut Noted,
    ) -> std::result::Result<(Value, Option<u64>), Stopped> {
        let assistant = self.assistant()?;
        noted.assistant.clone_from(&assistant.name);
        if name == LIST_CONNECTIONS {
            return Ok((self.list_connections(&assistant)?, None));
        }
        let tool = TOOLS
            .into_iter()
            .find(|t| t.name() == name)
            .ok_or_else(|| refused("There is no such tool"))?;
        let Value::Object(mut arguments) = arguments else {
            return Err(refused("The arguments must be an object"));
        };
        let named = arguments
            .remove("connection")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| refused("Name the connection in `connection`"))?;
        let (profile, grant) = self.connection(&assistant, &named)?;
        noted.connection.clone_from(&profile.name);
        let access = access(&grant, tool, &profile)?;
        let hidden = Hidden::new(&grant.limits.hidden_columns);
        let engine = tools_for(profile.engine);
        let call = self
            .prepare(
                &*engine,
                &assistant,
                &profile,
                &grant,
                &hidden,
                tool,
                Value::Object(arguments),
                noted,
            )
            .await?;

        // A statement that removes data is asked about unless the limit allows it,
        // even by a tool that otherwise runs on its own.
        let removes = call.destructive && grant.limits.destructive != Destructive::Allow;
        if access == Access::Ask || removes {
            self.approve(
                &assistant,
                &profile,
                tool,
                &grant,
                &call.statement,
                call.rows,
            )
            .await?;
        }

        let _turn = self
            .running
            .acquire()
            .await
            .map_err(|_| refused("Stopping"))?;
        self.perform(&*engine, &profile, &grant, &hidden, tool, call.action)
            .await
    }

    /// Reads the arguments and refuses what can be refused before anyone is
    /// asked, and gives what the user will be shown.
    #[allow(clippy::too_many_arguments)]
    async fn prepare(
        &self,
        engine: &dyn EngineTools,
        assistant: &Assistant,
        profile: &Profile,
        grant: &Grant,
        hidden: &Hidden,
        tool: Tool,
        arguments: Value,
        noted: &mut Noted,
    ) -> std::result::Result<Call, Stopped> {
        let shown = format!("{} {arguments}", tool.name());
        noted.request = redact_for(profile.engine, &shown);
        let blocked = |destructive: bool| {
            if destructive && grant.limits.destructive == Destructive::Block {
                Err(refused(BLOCKED))
            } else {
                Ok(())
            }
        };
        let mut rows = None;
        let mut destructive = false;
        let (action, statement) = match tool {
            Tool::RunRead | Tool::Explain => {
                let args: ReadArgs = parsed(arguments)?;
                // Logged even when refused.
                let asked = args
                    .query
                    .clone()
                    .or_else(|| args.find.as_ref().map(|f| format!("{f:?}")))
                    .unwrap_or_default();
                noted.request = redact_for(profile.engine, &asked);
                let statement = engine.check_read(&args, hidden).map_err(refused)?;
                noted.request = redact_for(profile.engine, &statement);
                match tool {
                    Tool::RunRead => (Action::Read(args), statement),
                    _ => (Action::Explain(args), format!("explain {statement}")),
                }
            }
            Tool::DescribeSchema => (Action::Describe(parsed(arguments)?), shown),
            Tool::SampleRows => (Action::Sample(parsed(arguments)?), shown),
            Tool::ErDiagram => (Action::Diagram(parsed(arguments)?), shown),
            Tool::Profile => {
                let args: SchemaArgs = parsed(arguments)?;
                (Action::Profile(args.database), shown)
            }
            Tool::History => (Action::History(parsed(arguments)?), shown),
            Tool::SavedQueries => (Action::Saved(parsed(arguments)?), shown),
            Tool::SaveQuery => {
                let (query, statement) =
                    library::draft(profile, parsed(arguments)?).map_err(refused)?;
                noted.request = redact_for(profile.engine, &query.sql);
                (Action::Save(query), statement)
            }
            Tool::RunWrite => {
                let args: WriteArgs = parsed(arguments)?;
                if let Some(query) = &args.query {
                    noted.request = redact_for(profile.engine, query);
                }
                let write = engine.check_write(&args, hidden).map_err(refused)?;
                noted.request = redact_for(profile.engine, &write.statement);
                destructive = write.destructive;
                blocked(destructive)?;
                rows = write.rows;
                (Action::Write(args), write.statement)
            }
            Tool::Export => {
                let args: ExportArgs = parsed(arguments)?;
                engine.check_export(&args, hidden).map_err(refused)?;
                let folder =
                    files::folder(&self.dir, &assistant.id, &profile.id).map_err(refused)?;
                let extension = match args.format.as_str() {
                    "csv" => Format::Csv,
                    "sql" => Format::Sql,
                    _ => Format::Json,
                }
                .extension(profile.engine);
                if !args.file.ends_with(&format!(".{extension}")) {
                    return Err(refused(format!("Name the file so it ends in .{extension}")));
                }
                let path = files::new_file(&folder, &args.file).map_err(refused)?;
                (Action::Export(args, path), shown)
            }
            Tool::Import => {
                let args: ImportArgs = parsed(arguments)?;
                let folder =
                    files::folder(&self.dir, &assistant.id, &profile.id).map_err(refused)?;
                let file = files::read(&folder, &args.file).map_err(refused)?;
                // What the file would do depends on what is there.
                let session = self.open(profile, false).await?;
                let target = Target {
                    session: &*session,
                    profile,
                    hidden,
                };
                let planning = engine.plan_import(target, &args, &file);
                let plan = within(time_limit(grant), planning)
                    .await
                    .ok_or_else(|| failed("Reading took longer than the time limit", "Timed out"))?
                    .map_err(|failure| stopped_by(failure, profile, hidden))?;
                let statement = format!(
                    "import the file {} ({} bytes, sha256 {}): {}",
                    file.name,
                    file.bytes.len(),
                    file.sha256,
                    plan.summary
                );
                noted.request = redact_for(profile.engine, &statement);
                destructive = plan.destructive;
                blocked(destructive)?;
                rows = plan.rows;
                (Action::Import(plan), statement)
            }
            Tool::ListBackups => {
                let NoArgs {} = parsed(arguments)?;
                (Action::ListBackups, shown)
            }
            Tool::Backup => {
                let args: BackupArgs = parsed(arguments)?;
                let plan = BackupPlan::new(profile, args).map_err(refused)?;
                let statement = plan.statement();
                (Action::Backup(plan), statement)
            }
            Tool::Restore => {
                let args: RestoreArgs = parsed(arguments)?;
                let plan = RestorePlan::new(&self.dir, profile, args).map_err(refused)?;
                let statement = plan.statement();
                noted.request.clone_from(&statement);
                destructive = plan.replace;
                blocked(destructive)?;
                (Action::Restore(plan), statement)
            }
        };
        Ok(Call {
            action,
            statement,
            rows,
            destructive,
        })
    }

    /// Does what was asked, within the time limit.
    async fn perform(
        &self,
        engine: &dyn EngineTools,
        profile: &Profile,
        grant: &Grant,
        hidden: &Hidden,
        tool: Tool,
        action: Action,
    ) -> std::result::Result<(Value, Option<u64>), Stopped> {
        let rows = grant.limits.rows.map_or(NO_ROW_LIMIT, usize::from);
        let listed = |found: std::result::Result<(Value, u64), String>| {
            found
                .map(|(value, count)| (value, Some(count)))
                .map_err(refused)
        };
        // What needs no database.
        let action = match action {
            Action::History(args) => {
                return listed(library::history(&self.dir, profile, hidden, &args, rows));
            }
            Action::Saved(args) => {
                return listed(library::saved_queries(
                    &self.dir, profile, hidden, &args, rows,
                ));
            }
            Action::ListBackups => return listed(backups::list(&self.dir, profile, rows)),
            Action::Save(query) => {
                return library::save(&self.dir, profile.engine, query)
                    .map(|value| (value, None))
                    .map_err(refused);
            }
            action => action,
        };

        let session = self.open(profile, tool.changes_data()).await?;
        let seconds = grant.limits.timeout_seconds.map(u32::from);
        // Without one, MongoDB would apply the app's own minute.
        let mongo = (profile.engine == Engine::MongoDb).then_some(MONGO_NO_TIME_LIMIT);
        session
            .set_query_timeout(seconds.or(mongo))
            .await
            .map_err(|e| database_error(e, profile, hidden))?;
        let target = Target {
            session: &*session,
            profile,
            hidden,
        };
        let grace = match action {
            Action::Backup(_) | Action::Restore(_) | Action::Import(_) => CLEANING,
            _ => STOPPING,
        };
        let (stop, cancel) = watch::channel(false);
        let work = self.run(engine, target, action, rows, cancel);
        tokio::pin!(work);
        let done = match within(time_limit(grant), &mut work).await {
            Some(done) => Some(done),
            None => {
                // Stops it on the server too, where the engine can.
                let _ = stop.send(true);
                let _ = session.cancel().await;
                // It may have finished before it could be stopped.
                tokio::time::timeout(grace, &mut work)
                    .await
                    .ok()
                    .filter(|done| done.is_ok())
            }
        };
        match done {
            Some(Ok(answer)) => Ok(answer),
            Some(Err(failure)) => Err(stopped_by(failure, profile, hidden)),
            None if tool.changes_data() => Err(failed(
                "It took longer than the time limit and was stopped. It may or may not have \
                 been applied",
                "Timed out",
            )),
            None => Err(failed(
                "The query took longer than its time limit",
                "Timed out",
            )),
        }
    }

    async fn run(
        &self,
        engine: &dyn EngineTools,
        target: Target<'_>,
        action: Action,
        rows: usize,
        cancel: watch::Receiver<bool>,
    ) -> std::result::Result<(Value, Option<u64>), Failure> {
        let profile = target.profile;
        let session = target.session;
        let tools = || {
            self.tools
                .clone()
                .unwrap_or_else(|| backup::system_dirs(profile.engine))
        };
        let password = || {
            self.vault
                .secrets(profile)
                .map(|secrets| secrets.password)
                .map_err(|_| Failure::Refused("The password could not be read".into()))
        };
        let counted = |reading: super::engines::Reading| (reading.content, Some(reading.rows));
        Ok(match action {
            Action::Read(args) => counted(engine.run_read(target, &args, rows).await?),
            Action::Sample(args) => counted(engine.sample_rows(target, &args, rows).await?),
            Action::Describe(args) => (engine.describe_schema(target, &args).await?, None),
            Action::Diagram(args) => (engine.er_diagram(target, &args).await?, None),
            Action::Explain(args) => (engine.explain(target, &args).await?, None),
            Action::Profile(database) => (
                engine.profile(target, database.as_deref(), rows).await?,
                None,
            ),
            Action::Write(args) => (engine.run_write(target, &args).await?, None),
            Action::Export(args, path) => {
                // Still not there, after what may have been a wait for the user.
                if std::fs::symlink_metadata(&path).is_ok() {
                    return Err(Failure::Refused("There is already such a file".into()));
                }
                let done = engine.export(target, &args, rows, &path, cancel).await?;
                (
                    json!({
                        "file": args.file,
                        "folder": path.parent().map(|f| f.display().to_string()),
                        "rows": done.rows,
                        "truncated": done.truncated,
                    }),
                    Some(done.rows),
                )
            }
            Action::Import(plan) => (engine.import(target, plan.load, cancel).await?, plan.rows),
            Action::Backup(plan) => {
                let password = password()?;
                let made = plan
                    .run(&self.dir, profile, &password, session, &tools(), cancel)
                    .await?;
                (made, None)
            }
            Action::Restore(plan) => {
                let password = password()?;
                let done = plan
                    .run(profile, &password, session, &tools(), cancel)
                    .await?;
                (done, None)
            }
            Action::History(_) | Action::Saved(_) | Action::Save(_) | Action::ListBackups => {
                return Err(Failure::Refused("There is no such tool".into()));
            }
        })
    }

    /// Asks the user, and then makes sure nothing changed while waiting.
    async fn approve(
        &self,
        assistant: &Assistant,
        profile: &Profile,
        tool: Tool,
        grant: &Grant,
        statement: &str,
        rows: Option<u64>,
    ) -> std::result::Result<(), Stopped> {
        let request = bridge::Request {
            assistant: assistant.name.clone(),
            connection: profile.name.clone(),
            database: profile.database.clone(),
            engine: profile.engine,
            environment: profile.environment,
            tool: tool.name().to_owned(),
            statement: statement.to_owned(),
            rows,
        };
        let why = match bridge::ask(&self.dir, &request).await {
            Decision::Allow => None,
            Decision::Deny => Some("The user denied the request"),
            Decision::Timeout => Some("Nobody answered the request within 60 seconds"),
            Decision::Unavailable => Some(
                "This needs the user's approval, and Teiú Studio is not open and visible to ask",
            ),
        };
        if let Some(why) = why {
            return Err(Stopped {
                outcome: Outcome::Denied,
                message: why.into(),
                detail: why.into(),
            });
        }
        let changed = || refused("The permission changed while the request waited");
        let now = self.assistant()?;
        let (again, permission) = self.connection(&now, &profile.id)?;
        let same = serde_json::to_value(&again).ok() == serde_json::to_value(profile).ok();
        if now.id != assistant.id || permission != *grant || !same {
            return Err(changed());
        }
        Ok(())
    }

    async fn open(
        &self,
        profile: &Profile,
        writing: bool,
    ) -> std::result::Result<Arc<dyn Session>, Stopped> {
        let unreachable = || {
            failed(
                "Could not connect to this database. Open the connection in Teiú Studio to see why.",
                "Could not connect",
            )
        };
        let secrets = self.vault.secrets(profile).map_err(|_| unreachable())?;
        if !writing {
            return open_read_only(profile.clone(), secrets, &self.dir)
                .await
                .map_err(|_| unreachable());
        }
        // The grant was checked before this; a read-only connection never writes.
        if profile.read_only {
            return Err(refused(READ_ONLY));
        }
        let session = open_session(profile.clone(), secrets, &self.dir)
            .await
            .map_err(|_| unreachable())?;
        // Production opens without write access, which the grant confirmed.
        if profile.opens_read_only() {
            session
                .set_writable(true)
                .await
                .map_err(|_| unreachable())?;
        }
        Ok(session)
    }
}

/// A session of its own that cannot write: the driver then uses the engine's
/// read-only transaction or session, or its list of what only reads, and
/// refuses to enable writing.
pub async fn open_read_only(
    mut profile: Profile,
    secrets: Secrets,
    dir: &std::path::Path,
) -> Result<Arc<dyn Session>> {
    profile.read_only = true;
    open_session(profile, secrets, dir).await
}

/// A session of its own, that writes where the profile does.
async fn open_session(
    profile: Profile,
    secrets: Secrets,
    dir: &std::path::Path,
) -> Result<Arc<dyn Session>> {
    let user = std::env::home_dir().map(|home| home.join(".ssh").join("known_hosts"));
    let access = SshAccess {
        passphrase: secrets.passphrase,
        password: secrets.ssh_password,
        agent: ssh::default_agent(),
        known_hosts: std::iter::once(dir.join("known_hosts"))
            .chain(user)
            .collect(),
    };
    drivers::connect(profile, secrets.password, &access).await
}

/// A call that was checked: what to do, and what the user is told of it.
struct Call {
    action: Action,
    statement: String,
    /// Rows it would change, when that is known.
    rows: Option<u64>,
    /// Whether it deletes, drops or truncates, or might.
    destructive: bool,
}

enum Action {
    Read(ReadArgs),
    Describe(SchemaArgs),
    Sample(SampleArgs),
    Diagram(SchemaArgs),
    Explain(ReadArgs),
    Profile(Option<String>),
    Write(WriteArgs),
    History(SearchArgs),
    Saved(SearchArgs),
    Save(SavedQuery),
    Export(ExportArgs, PathBuf),
    Import(Plan),
    ListBackups,
    Backup(BackupPlan),
    Restore(RestorePlan),
}

fn parsed<T: DeserializeOwned>(arguments: Value) -> std::result::Result<T, Stopped> {
    serde_json::from_value(arguments)
        .map_err(|e| refused(format!("The arguments are not valid: {e}")))
}

/// What a grant gives for a tool on a connection as it is now, or why nothing.
fn access(grant: &Grant, tool: Tool, profile: &Profile) -> std::result::Result<Access, Stopped> {
    let name = tool.name();
    let access = grant.access(tool, profile.engine, profile.environment);
    if access == Access::Off {
        return Err(refused(format!(
            "{name} is off for this assistant on this connection"
        )));
    }
    if tool.changes_data() && profile.read_only {
        return Err(refused(READ_ONLY));
    }
    if tool.refuses_hidden_columns() && !grant.limits.hidden_columns.is_empty() {
        return Err(refused(format!("{name} {WITH_HIDDEN}")));
    }
    Ok(access)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{Engine, Environment, SslMode};

    fn profile() -> Profile {
        Profile {
            id: "a".into(),
            name: "shop".into(),
            engine: Engine::Mysql,
            host: "db.internal.example".into(),
            port: 3306,
            database: "shop".into(),
            user: "reporting".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    #[tokio::test]
    async fn waits_for_the_work_when_there_is_no_time_limit() {
        // Arrange
        let grant = Grant {
            limits: config::Limits {
                timeout_seconds: None,
                ..Default::default()
            },
            ..Default::default()
        };

        // Act
        let done = within(time_limit(&grant), async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            "done"
        })
        .await;

        // Assert
        assert_eq!(done, Some("done"));
    }

    #[test]
    fn takes_hosts_users_and_addresses_out_of_an_error() {
        // Arrange
        let message = "SELECT denied to user 'reporting'@'10.1.2.3' on db.internal.example \
                       (192.168.0.9).";

        // Act
        let shown = scrub(message, &profile());

        // Assert
        assert_eq!(shown, "SELECT denied to user '…'@… on … (…).");
    }

    #[test]
    fn hides_the_server_s_message_while_columns_are_hidden() {
        // Arrange
        let error = DbError::new(ErrorKind::Sql, "invalid input: \"s3cret\"");
        let hidden = Hidden::new(&["*.password_hash".into()]);

        // Act
        let stopped = database_error(error, &profile(), &hidden);

        // Assert
        assert!(!stopped.message.contains("s3cret"), "{}", stopped.message);
    }
}
