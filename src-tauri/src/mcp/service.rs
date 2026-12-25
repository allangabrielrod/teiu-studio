//! One tool call, from the permission to the log. Everything an assistant asks
//! goes through [`Service::call`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::activity::{self, Entry, Outcome};
use super::bridge::{self, Decision};
use super::config::{self, Access, Assistant, Grant, TOOLS, Tool};
use super::engines::{EngineTools, Failure, ReadArgs, SchemaArgs, Target, tools_for};
use super::hidden::Hidden;
use crate::drivers::{self, DbError, ErrorKind, Profile, Result, Session};
use crate::redact::redact_for;
use crate::ssh::{self, SshAccess};
use crate::store::{self, Store};

/// Not one of the permission's tools: it only says what the assistant was given.
pub const LIST_CONNECTIONS: &str = "list_connections";

/// Calls that may reach a database at the same time.
const AT_ONCE: usize = 4;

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

pub struct Service {
    /// The app's folder.
    dir: PathBuf,
    vault: Box<dyn Vault>,
    token: String,
    running: Semaphore,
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

/// The part of a call that is filled in as it goes, for the log.
#[derive(Default)]
struct Noted {
    assistant: String,
    connection: String,
    request: String,
}

/// Takes out of a server's message what would tell how the app connects.
fn scrub(message: &str, profile: &Profile) -> String {
    let mut text = message.to_owned();
    let ssh = profile.ssh.iter().flat_map(|s| [&s.host, &s.user]);
    let hosts = profile.host.split([',', '/']).map(str::trim);
    for secret in hosts.chain(ssh.map(String::as_str)) {
        if secret.len() >= 3 {
            text = text.replace(secret, "…");
        }
    }
    if !profile.user.is_empty() {
        for quote in ['\'', '"'] {
            text = text.replace(
                &format!("{quote}{}{quote}", profile.user),
                &format!("{quote}…{quote}"),
            );
        }
    }
    // MySQL names the client's address: `'user'@'10.0.0.1'`.
    while let Some(at) = text.find("@'") {
        let end = text[at + 2..].find('\'').map_or(text.len(), |n| at + n + 3);
        text.replace_range(at..end, "@…");
    }
    scrub_addresses(&text)
}

/// Replaces IPv4 addresses.
fn scrub_addresses(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let trimmed = run.trim_end_matches('.');
        let address = trimmed.split('.').count() == 4
            && trimmed.split('.').all(|part| part.parse::<u8>().is_ok());
        if address {
            out.push('…');
            out.push_str(&run[trimmed.len()..]);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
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
    failed(format!("{}{line}", scrub(&message, profile)), detail)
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
                    .filter(|t| t.implemented())
                    .filter(|&t| {
                        grant.access(t, profile.engine, profile.environment) != Access::Off
                    })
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
            .find(|t| t.name() == name && t.implemented())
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
        let access = grant.access(tool, profile.engine, profile.environment);
        if access == Access::Off {
            return Err(refused(format!(
                "{name} is off for this assistant on this connection"
            )));
        }
        let hidden = Hidden::new(&grant.limits.hidden_columns);
        let engine = tools_for(profile.engine);
        let arguments = Value::Object(arguments);
        let invalid = |e: serde_json::Error| refused(format!("The arguments are not valid: {e}"));
        let call = match tool {
            Tool::RunRead => {
                let args: ReadArgs = serde_json::from_value(arguments).map_err(invalid)?;
                // Logged even when refused.
                let asked = args
                    .query
                    .clone()
                    .or_else(|| args.find.as_ref().map(|f| format!("{f:?}")))
                    .unwrap_or_default();
                noted.request = redact_for(profile.engine, &asked);
                let statement = engine.check_read(&args, &hidden).map_err(refused)?;
                noted.request = redact_for(profile.engine, &statement);
                Call::Read(args, statement)
            }
            Tool::DescribeSchema => {
                let args: SchemaArgs =
                    serde_json::from_value(arguments.clone()).map_err(invalid)?;
                let statement = format!("describe_schema {arguments}");
                noted.request.clone_from(&statement);
                Call::Describe(args, statement)
            }
            _ => return Err(refused("There is no such tool")),
        };

        if access == Access::Ask {
            self.approve(&assistant, &profile, tool, &grant, call.statement())
                .await?;
        }

        let _turn = self
            .running
            .acquire()
            .await
            .map_err(|_| refused("Stopping"))?;
        let session = self.open(&profile).await?;
        let limit = Duration::from_secs(grant.limits.timeout_seconds.into());
        let target = Target {
            session: &*session,
            profile: &profile,
            hidden: &hidden,
        };
        session
            .set_query_timeout(Some(grant.limits.timeout_seconds.into()))
            .await
            .map_err(|e| database_error(e, &profile, &hidden))?;
        let work = run(&*engine, target, &call, grant.limits.rows.into());
        let done = tokio::time::timeout(limit, work).await;
        match done {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(failure)) => Err(stopped_by(failure, &profile, &hidden)),
            Err(_) => {
                // Stops it on the server too, where the engine can.
                let _ = session.cancel().await;
                Err(failed(
                    "The query took longer than its time limit",
                    "Timed out",
                ))
            }
        }
    }

    /// Asks the user, and then makes sure nothing changed while waiting.
    async fn approve(
        &self,
        assistant: &Assistant,
        profile: &Profile,
        tool: Tool,
        grant: &Grant,
        statement: &str,
    ) -> std::result::Result<(), Stopped> {
        let request = bridge::Request {
            assistant: assistant.name.clone(),
            connection: profile.name.clone(),
            database: profile.database.clone(),
            engine: profile.engine,
            environment: profile.environment,
            tool: tool.name().to_owned(),
            statement: statement.to_owned(),
            rows: None,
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

    async fn open(&self, profile: &Profile) -> std::result::Result<Arc<dyn Session>, Stopped> {
        let unreachable = || {
            failed(
                "Could not connect to this database. Open the connection in Teiú Studio to see why.",
                "Could not connect",
            )
        };
        let secrets = self.vault.secrets(profile).map_err(|_| unreachable())?;
        open_read_only(profile.clone(), secrets, &self.dir)
            .await
            .map_err(|_| unreachable())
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

enum Call {
    Read(ReadArgs, String),
    Describe(SchemaArgs, String),
}

impl Call {
    fn statement(&self) -> &str {
        match self {
            Self::Read(_, statement) | Self::Describe(_, statement) => statement,
        }
    }
}

async fn run(
    engine: &dyn EngineTools,
    target: Target<'_>,
    call: &Call,
    rows: usize,
) -> std::result::Result<(Value, Option<u64>), Failure> {
    match call {
        Call::Read(args, _) => {
            let reading = engine.run_read(target, args, rows).await?;
            Ok((reading.content, Some(reading.rows)))
        }
        Call::Describe(args, _) => Ok((engine.describe_schema(target, args).await?, None)),
    }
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
