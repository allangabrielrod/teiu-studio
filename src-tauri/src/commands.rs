use crate::versions::{self, ServerInfo};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter, Manager, State, Window};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{Mutex, oneshot, watch};

use crate::backup_commands::BackupState;
use crate::drivers;
use crate::drivers::cassandra;
use crate::drivers::documents::CollectionRef;
use crate::drivers::keys::{KeyDetails, KeyPage, KeyStore, KeyValue, SaveOutcome};
use crate::drivers::mysql_import;
use crate::drivers::oracle_import;
use crate::drivers::sqlserver_import;
use crate::drivers::{
    ALL_ROWS, Change, ColumnDefinition, ConnectBy, DbError, Engine, ErrorKind, HostKey, Node,
    NodeRef, Profile, QueryEvent, Result, SchemaDiagram, ScriptSink, Session, Ssh, SshMethod,
    StatsSnapshot, TableColumns, TableData, TableKeys, TableRef, TableStructure,
};
use crate::export::{self, ExportOptions, ExportSource};
use crate::guard::{self, Risk, RiskKind};
use crate::history::{Entry, History};
use crate::import::{self, Format, ImportData, Imported};
use crate::mcp_commands::McpState;
use crate::redact;
use crate::saved::{Library, SavedQueries, SavedQuery};
use crate::ssh::{self, SshAccess};
use crate::store::{self, Store};

pub struct AppState {
    pub store: Store,
    /// Host keys the user trusted here, besides the ones in `~/.ssh`.
    known_hosts: PathBuf,
    history: History,
    sessions: Mutex<HashMap<String, Arc<dyn Session>>>,
    /// Stops the export that is writing a file, if there is one.
    pub(crate) export: Mutex<Option<watch::Sender<bool>>>,
    /// The files chosen or dropped to be imported, by the token the interface has.
    files: std::sync::Mutex<HashMap<String, Picked>>,
    /// Stops the import that is running, if there is one.
    pub(crate) import: Mutex<Option<watch::Sender<bool>>>,
}

impl AppState {
    pub fn new(store: Store, history: History, known_hosts: PathBuf) -> Self {
        Self {
            store,
            history,
            known_hosts,
            sessions: Default::default(),
            export: Default::default(),
            files: Default::default(),
            import: Default::default(),
        }
    }

    fn trusted_hosts(&self) -> Vec<PathBuf> {
        let user = std::env::home_dir().map(|home| home.join(".ssh").join("known_hosts"));
        std::iter::once(self.known_hosts.clone())
            .chain(user)
            .collect()
    }

    pub(crate) fn access(&self, passphrase: String, password: String) -> SshAccess {
        SshAccess {
            passphrase,
            password,
            agent: ssh::default_agent(),
            known_hosts: self.trusted_hosts(),
        }
    }

    /// Drops a connection's session only if that loses no work.
    async fn close_if_idle(&self, id: &str) -> bool {
        if self.export.lock().await.is_some() || self.import.lock().await.is_some() {
            return false;
        }
        // Held while asking, so no command starts on the session meanwhile.
        let mut sessions = self.sessions.lock().await;
        let Some(session) = sessions.get(id) else {
            return true;
        };
        // A server that does not answer keeps the session.
        let idle = tokio::time::timeout(Duration::from_secs(5), session.can_close())
            .await
            .unwrap_or(false);
        if idle {
            sessions.remove(id);
        }
        idle
    }

    /// Whether closing every session now could lose work: an open transaction, or
    /// a session that is busy or does not answer.
    async fn may_lose_work(&self) -> bool {
        let sessions: Vec<_> = self.sessions.lock().await.values().cloned().collect();
        let asked = sessions.iter().map(|session| async move {
            tokio::time::timeout(Duration::from_secs(2), session.can_close())
                .await
                .unwrap_or(false)
        });
        futures_util::future::join_all(asked).await.contains(&false)
    }

    pub(crate) async fn session(&self, id: &str) -> Result<Arc<dyn Session>> {
        self.sessions
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| DbError::new(ErrorKind::Connection, "Not connected"))
    }
}

/// An Oracle TNS name, and the folder it is looked up in, decide the server in
/// place of the host and the port.
fn tns_target(profile: &Profile) -> Option<(&str, &str)> {
    profile
        .oracle
        .as_ref()
        .filter(|o| o.connect_by == ConnectBy::Tns)
        .map(|o| (profile.database.as_str(), o.wallet.as_str()))
}

/// Whether a password saved for `saved` may be sent where `next` points: same
/// server, user, tunnel and way of signing in to it, with encryption no weaker.
/// The tunnel decides which machine `host` names.
fn same_destination(saved: &Profile, next: &Profile) -> bool {
    let tunnel = |p: &Profile| {
        p.ssh
            .as_ref()
            .map(|s| (s.host.clone(), s.port, s.user.clone(), s.method))
    };
    saved.host == next.host
        && saved.port == next.port
        && saved.user == next.user
        // A password is not a connection string, nor the reverse.
        && saved.uses_connection_string() == next.uses_connection_string()
        && tunnel(saved) == tunnel(next)
        && tns_target(saved) == tns_target(next)
        // The mode and the master decide which server a Redis password goes to.
        // A profile saved without the options is a standalone one.
        && saved.redis.clone().unwrap_or_default() == next.redis.clone().unwrap_or_default()
        && next.ssl >= saved.ssl
}

/// The SSH settings of a profile that signs in with `method`.
fn signing_in_with(profile: &Profile, method: SshMethod) -> Option<&Ssh> {
    profile.ssh.as_ref().filter(|s| s.method == method)
}

/// A passphrase belongs to its key file and is never sent anywhere.
fn same_key(saved: &Profile, next: &Profile) -> bool {
    let key = |p| signing_in_with(p, SshMethod::Key).map(|s| &s.key_file);
    key(saved).is_some() && key(saved) == key(next)
}

/// Whether the SSH password saved for `saved` belongs to the login of `next`.
fn same_login(saved: &Profile, next: &Profile) -> bool {
    let login = |p| {
        signing_in_with(p, SshMethod::Password).map(|s| (s.host.clone(), s.port, s.user.clone()))
    };
    login(saved).is_some() && login(saved) == login(next)
}

/// One value for each secret a connection can have.
#[derive(Debug, Default, PartialEq)]
struct Secrets {
    password: Option<String>,
    passphrase: Option<String>,
    ssh_password: Option<String>,
}

/// What saving `next` over `old` does to each stored secret: `None` keeps it,
/// an empty string removes it. A secret that was saved for another destination,
/// key or way of signing in is removed.
fn secret_changes(old: Option<&Profile>, next: &Profile, typed: Secrets) -> Secrets {
    let tunnel = |typed: Option<String>, method, same: fn(&Profile, &Profile) -> bool| {
        let had = old.is_some_and(|o| signing_in_with(o, method).is_some());
        if signing_in_with(next, method).is_none() {
            return had.then(String::new);
        }
        typed.or_else(|| old.is_some_and(|o| !same(o, next)).then(String::new))
    };
    Secrets {
        password: typed.password.or_else(|| {
            old.is_some_and(|o| !same_destination(o, next))
                .then(String::new)
        }),
        passphrase: tunnel(typed.passphrase, SshMethod::Key, same_key),
        ssh_password: tunnel(typed.ssh_password, SshMethod::Password, same_login),
    }
}

/// The password to use for `profile`: the typed one, or the stored one.
fn password_for(state: &AppState, profile: &Profile, typed: Option<String>) -> Result<String> {
    if let Some(password) = typed {
        return Ok(password);
    }
    if profile.id.is_empty() || !same_destination(&state.store.get(&profile.id)?, profile) {
        return Ok(String::new());
    }
    store::password(&profile.id)
}

fn passphrase_for(state: &AppState, profile: &Profile, typed: Option<String>) -> Result<String> {
    if signing_in_with(profile, SshMethod::Key).is_none() {
        return Ok(String::new());
    }
    if let Some(passphrase) = typed {
        return Ok(passphrase);
    }
    if profile.id.is_empty() || !same_key(&state.store.get(&profile.id)?, profile) {
        return Ok(String::new());
    }
    store::passphrase(&profile.id)
}

fn ssh_password_for(state: &AppState, profile: &Profile, typed: Option<String>) -> Result<String> {
    if signing_in_with(profile, SshMethod::Password).is_none() {
        return Ok(String::new());
    }
    if let Some(password) = typed {
        return Ok(password);
    }
    if profile.id.is_empty() || !same_login(&state.store.get(&profile.id)?, profile) {
        return Ok(String::new());
    }
    store::ssh_password(&profile.id)
}

/// The tunnel secrets stored for a saved connection, only those it signs in with.
pub(crate) fn stored_tunnel_secrets(profile: &Profile) -> Result<(String, String)> {
    let read = |method, secret: fn(&str) -> Result<String>| match signing_in_with(profile, method) {
        Some(_) => secret(&profile.id),
        None => Ok(String::new()),
    };
    Ok((
        read(SshMethod::Key, store::passphrase)?,
        read(SshMethod::Password, store::ssh_password)?,
    ))
}

/// Asks for a private key file; `None` if the dialog was dismissed.
#[tauri::command]
pub async fn pick_key_file(app: AppHandle) -> Result<Option<String>> {
    let (chosen, choice) = oneshot::channel();
    let mut dialog = app.dialog().file();
    // Keys usually live in a hidden folder, which dialogs do not show.
    if let Some(folder) = std::env::home_dir().map(|h| h.join(".ssh"))
        && folder.is_dir()
    {
        dialog = dialog.set_directory(folder);
    }
    dialog.pick_file(move |path| {
        let _ = chosen.send(path);
    });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
pub fn list_connections(state: State<'_, AppState>) -> Result<Vec<Profile>> {
    state.store.list()
}

#[tauri::command]
pub async fn test_connection(
    state: State<'_, AppState>,
    profile: Profile,
    password: Option<String>,
    passphrase: Option<String>,
    ssh_password: Option<String>,
) -> Result<()> {
    let password = password_for(&state, &profile, password)?;
    let access = state.access(
        passphrase_for(&state, &profile, passphrase)?,
        ssh_password_for(&state, &profile, ssh_password)?,
    );
    drivers::connect(profile, password, &access).await.map(drop)
}

/// Records an SSH host key whose fingerprint the user confirmed.
#[tauri::command]
pub fn trust_host_key(state: State<'_, AppState>, host_key: HostKey) -> Result<()> {
    ssh::trust(&host_key, &state.known_hosts, &state.trusted_hosts())
}

/// A connection's engine is chosen once: its secrets, history and saved queries
/// belong to that kind of server.
fn keeps_engine(old: Option<&Profile>, new: &Profile) -> Result<()> {
    match old {
        Some(old) if old.engine != new.engine => Err(DbError::other(
            "The database type of a saved connection cannot change",
        )),
        _ => Ok(()),
    }
}

/// `None` keeps a stored secret; an empty string removes it.
#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    mcp: State<'_, McpState>,
    profile: Profile,
    password: Option<String>,
    passphrase: Option<String>,
    ssh_password: Option<String>,
) -> Result<Profile> {
    let old = match profile.id.as_str() {
        "" => None,
        id => Some(state.store.get(id)?),
    };
    keeps_engine(old.as_ref(), &profile)?;
    let mut profile = profile;
    // The list of connections shows the hosts; the string itself stays secret.
    if profile.uses_connection_string()
        && let Some(typed) = password.as_deref().filter(|p| !p.is_empty())
    {
        profile.host = drivers::mongo::hosts_of(typed)?;
    }
    let typed = Secrets {
        password,
        passphrase,
        ssh_password,
    };
    let changes = secret_changes(old.as_ref(), &profile, typed);
    type Set = fn(&str, &str) -> Result<()>;
    let changes: [(Set, Option<String>); 3] = [
        (store::set_password, changes.password),
        (store::set_passphrase, changes.passphrase),
        (store::set_ssh_password, changes.ssh_password),
    ];
    // What assistants were given was given for where it led until now.
    if let Some(old) = &old
        && (!same_destination(old, &profile) || old.database != profile.database)
    {
        mcp.forget_connection(&old.id)?;
    }
    // Old secrets go first, so a failure never leaves one with a new destination.
    if let Some(old) = &old {
        for (set, _) in changes.iter().filter(|(_, value)| value.is_some()) {
            set(&old.id, "")?;
        }
    }
    let saved = state.store.save(profile)?;
    for (set, value) in changes {
        if let Some(value) = value {
            set(&saved.id, &value)?;
        }
    }
    state.sessions.lock().await.remove(&saved.id);
    Ok(saved)
}

#[tauri::command]
pub async fn duplicate_connection(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<Profile> {
    let mut profile = state.store.get(&id)?;
    profile.id = String::new();
    // Named by the interface, in its language.
    profile.name = name;
    let saved = state.store.save(profile)?;
    store::set_password(&saved.id, &store::password(&id)?)?;
    if signing_in_with(&saved, SshMethod::Key).is_some() {
        store::set_passphrase(&saved.id, &store::passphrase(&id)?)?;
    }
    if signing_in_with(&saved, SshMethod::Password).is_some() {
        store::set_ssh_password(&saved.id, &store::ssh_password(&id)?)?;
    }
    Ok(saved)
}

#[tauri::command]
pub async fn delete_connection(
    state: State<'_, AppState>,
    backups: State<'_, BackupState>,
    mcp: State<'_, McpState>,
    id: String,
) -> Result<()> {
    mcp.forget_connection(&id)?;
    backups.forget(&id)?;
    state.sessions.lock().await.remove(&id);
    store::forget_secrets(&id)?;
    state.store.remove(&id)
}

#[tauri::command]
/// `database` opens the session on another database of the same server. It
/// replaces the current session only if it connects.
pub async fn connect(
    state: State<'_, AppState>,
    id: String,
    database: Option<String>,
) -> Result<Option<ServerInfo>> {
    let mut profile = state.store.get(&id)?;
    if let Some(database) = database {
        profile.database = database;
    }
    let (passphrase, ssh_password) = stored_tunnel_secrets(&profile)?;
    let access = state.access(passphrase, ssh_password);
    let session = drivers::connect(profile, store::password(&id)?, &access).await?;
    // A server that does not say its version is still connected to.
    let server = session
        .release()
        .await
        .ok()
        .map(|release| versions::server_info(session.engine(), release));
    state.sessions.lock().await.insert(id, session);
    Ok(server)
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, id: String) -> Result<()> {
    if let Some(session) = state.sessions.lock().await.remove(&id) {
        // Stop a running query; there is nothing to report if none is.
        let _ = session.cancel().await;
    }
    Ok(())
}

/// Returns whether the connection was closed.
#[tauri::command]
pub async fn disconnect_if_idle(state: State<'_, AppState>, id: String) -> Result<bool> {
    Ok(state.close_if_idle(&id).await)
}

/// Whether ending the app now would roll back or cut short work on a server.
#[tauri::command]
pub async fn uncommitted_work(state: State<'_, AppState>) -> Result<bool> {
    Ok(state.may_lose_work().await)
}

#[tauri::command]
pub async fn tree_children(
    state: State<'_, AppState>,
    id: String,
    node: NodeRef,
) -> Result<Vec<Node>> {
    state.session(&id).await?.children(&node).await
}

#[tauri::command]
pub async fn object_definition(
    state: State<'_, AppState>,
    id: String,
    object: NodeRef,
) -> Result<String> {
    state.session(&id).await?.object_definition(&object).await
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum DropOutcome {
    Done,
    /// Nothing ran: this is the statement to confirm.
    NeedsConfirmation {
        statement: String,
    },
}

/// Drops an object of the tree. `confirmed` is the statement the user accepted,
/// which has to be the one that would run.
#[tauri::command]
pub async fn drop_object(
    state: State<'_, AppState>,
    id: String,
    object: NodeRef,
    confirmed: Option<String>,
) -> Result<DropOutcome> {
    drop_recorded(&state, &id, &object, confirmed.as_deref()).await
}

async fn drop_recorded(
    state: &AppState,
    id: &str,
    object: &NodeRef,
    confirmed: Option<&str>,
) -> Result<DropOutcome> {
    let session = state.session(id).await?;
    // Refused before asking, so a read-only connection is never asked to confirm.
    if !session.writable() {
        return Err(DbError::new(
            ErrorKind::ReadOnly,
            "This connection is read-only",
        ));
    }
    let statement = session.drop_statement(object).await?;
    if confirmed != Some(statement.as_str()) {
        return Ok(DropOutcome::NeedsConfirmation { statement });
    }
    let name = state.store.get(id)?.name;
    let mut sent = None;
    let result = session
        .drop_object(object, &statement, &mut |script| {
            sent = Some(Sent::now(script));
        })
        .await;
    state.remember(id, name, sent, &result);
    result.map(|()| DropOutcome::Done)
}

#[tauri::command]
pub async fn completion(state: State<'_, AppState>, id: String) -> Result<Vec<TableColumns>> {
    state.session(&id).await?.completion().await
}

/// The keys of the table a script reads, or `None` if there is none to show.
#[tauri::command]
pub async fn table_keys(
    state: State<'_, AppState>,
    id: String,
    sql: String,
) -> Result<Option<TableKeys>> {
    state.session(&id).await?.table_keys(&sql).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRisk {
    #[serde(flatten)]
    risk: Risk,
    /// Estimated rows a DELETE or UPDATE without WHERE would touch.
    rows: Option<i64>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RunOutcome {
    Done,
    NeedsConfirmation { risks: Vec<PendingRisk> },
}

/// The destructive statements of a script, to be confirmed before it runs.
async fn pending_risks(session: &dyn Session, sql: &str) -> Vec<PendingRisk> {
    with_rows(session, guard::analyze(session.engine(), sql)).await
}

/// Adds the estimate of the rows each statement would touch.
async fn with_rows(session: &dyn Session, found: Vec<Risk>) -> Vec<PendingRisk> {
    let mut risks = Vec::new();
    for risk in found {
        let rows = match (&risk.kind, &risk.object) {
            (RiskKind::DeleteAll | RiskKind::UpdateAll | RiskKind::Truncate, Some(table)) => {
                session.estimate_rows(table).await.unwrap_or(None)
            }
            _ => None,
        };
        risks.push(PendingRisk { risk, rows });
    }
    risks
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ExplainOutcome {
    Done { plan: serde_json::Value },
    NeedsConfirmation { risks: Vec<PendingRisk> },
}

/// A script on its way to the server, timed for the history.
pub(crate) struct Sent {
    sql: String,
    started_at: u64,
    clock: Instant,
}

impl Sent {
    /// Keeps when it started, for a script that did not run to its end.
    pub(crate) fn only(&mut self, sql: &str) {
        self.sql = sql.to_owned();
    }

    pub(crate) fn now(sql: &str) -> Self {
        Self {
            sql: sql.to_owned(),
            started_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64,
            clock: Instant::now(),
        }
    }
}

impl AppState {
    /// Records what was sent to the server, if anything was, once it has ended.
    pub(crate) fn remember<T>(
        &self,
        id: &str,
        name: String,
        sent: Option<Sent>,
        outcome: &Result<T>,
    ) {
        let Some(sent) = sent else {
            return;
        };
        let engine = self.store.get(id).map(|p| p.engine).ok();
        // Its connection was deleted while it ran, so what to mask is not known.
        if engine.is_none() && redact::may_hold_secret(None, &sent.sql) {
            return;
        }
        let entry = Entry {
            id: String::new(),
            connection_id: id.to_owned(),
            connection_name: name,
            sql: sent.sql,
            started_at: sent.started_at,
            duration_ms: sent.clock.elapsed().as_millis() as u64,
            engine: engine.unwrap_or_default(),
        };
        // The script has already run: failing to remember it must not hide its outcome.
        let _ = self.history.record_run(entry, outcome);
    }
}

/// `EXPLAIN ANALYZE` executes the statement, so it passes the same checks as Run.
async fn explain_checked(
    session: &dyn Session,
    sql: &str,
    confirmed: bool,
    sent: ScriptSink<'_>,
) -> Result<ExplainOutcome> {
    if guard::statement_count(session.engine(), sql).is_some_and(|count| count != 1) {
        return Err(DbError::new(
            ErrorKind::Sql,
            "The planner explains one statement at a time. Select the one to explain.",
        ));
    }
    if !confirmed {
        let risks = pending_risks(session, sql).await;
        if !risks.is_empty() {
            return Ok(ExplainOutcome::NeedsConfirmation { risks });
        }
    }
    let plan = session.explain(sql, sent).await?;
    Ok(ExplainOutcome::Done { plan })
}

#[tauri::command]
pub async fn explain_query(
    state: State<'_, AppState>,
    id: String,
    sql: String,
    confirmed: bool,
    timeout: Option<u32>,
) -> Result<ExplainOutcome> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    explain_recorded(&state, &id, &sql, confirmed).await
}

async fn explain_recorded(
    state: &AppState,
    id: &str,
    sql: &str,
    confirmed: bool,
) -> Result<ExplainOutcome> {
    let session = state.session(id).await?;
    let name = state.store.get(id)?.name;
    let mut sent = None;
    let result = explain_checked(session.as_ref(), sql, confirmed, &mut |script| {
        sent = Some(Sent::now(script));
    })
    .await;
    state.remember(id, name, sent, &result);
    result
}

#[tauri::command]
pub async fn run_query(
    state: State<'_, AppState>,
    id: String,
    sql: String,
    confirmed: bool,
    timeout: Option<u32>,
    events: Channel<QueryEvent>,
) -> Result<RunOutcome> {
    let session = state.session(&id).await?;
    if !confirmed {
        let risks = pending_risks(session.as_ref(), &sql).await;
        if !risks.is_empty() {
            return Ok(RunOutcome::NeedsConfirmation { risks });
        }
    }
    session.set_query_timeout(timeout).await?;
    let mut sink = |event| {
        // Fails only if the window is gone, when there is no one left to tell.
        let _ = events.send(event);
    };
    let name = state.store.get(&id)?.name;
    let sent = Sent::now(&sql);
    let result = session.execute(&sql, ALL_ROWS, &mut sink).await;
    state.remember(&id, name, Some(sent), &result);
    result?;
    Ok(RunOutcome::Done)
}

#[tauri::command]
pub fn list_history(state: State<'_, AppState>) -> Result<Vec<Entry>> {
    state.history.list()
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) -> Result<()> {
    state.history.clear()
}

#[tauri::command]
pub fn list_saved(saved: State<'_, SavedQueries>) -> Result<Library> {
    saved.list()
}

#[tauri::command]
pub fn save_query(
    state: State<'_, AppState>,
    saved: State<'_, SavedQueries>,
    mut query: SavedQuery,
) -> Result<SavedQuery> {
    // A deleted connection keeps the name it was saved with.
    let mut engine = None;
    if let Ok(profile) = state.store.get(&query.connection_id) {
        query.connection_name = profile.name;
        engine = Some(profile.engine);
    }
    // A MongoDB find stays one when its connection is gone, and is masked as one.
    if query.sql.starts_with("find ") {
        engine = Some(Engine::MongoDb);
    }
    saved.save_for(engine, query)
}

#[tauri::command]
pub fn create_folder(saved: State<'_, SavedQueries>, name: String) -> Result<()> {
    saved.create_folder(&name)
}

#[tauri::command]
pub fn delete_saved(saved: State<'_, SavedQueries>, id: String) -> Result<()> {
    saved.delete(&id)
}

#[tauri::command]
pub fn rename_folder(saved: State<'_, SavedQueries>, from: String, to: String) -> Result<()> {
    saved.rename_folder(&from, &to)
}

#[tauri::command]
pub fn delete_folder(saved: State<'_, SavedQueries>, name: String) -> Result<()> {
    saved.delete_folder(&name)
}

#[tauri::command]
pub fn mark_saved_run(saved: State<'_, SavedQueries>, id: String) -> Result<()> {
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    saved.mark_run(&id, at)
}

#[tauri::command]
pub async fn profile_snapshot(state: State<'_, AppState>, id: String) -> Result<StatsSnapshot> {
    state.session(&id).await?.statement_stats().await
}

#[tauri::command]
pub async fn cancel_query(state: State<'_, AppState>, id: String) -> Result<()> {
    state.session(&id).await?.cancel().await
}

#[tauri::command]
pub async fn set_writable(state: State<'_, AppState>, id: String, writable: bool) -> Result<()> {
    state.session(&id).await?.set_writable(writable).await
}

/// The session's key operations, which only a key-value engine has.
pub(crate) fn keys_of(session: &dyn Session) -> Result<&dyn KeyStore> {
    session.keys().ok_or_else(|| {
        DbError::other("This is not available for {0} yet").arg(session.engine().name())
    })
}

#[tauri::command]
pub async fn scan_keys(
    state: State<'_, AppState>,
    id: String,
    pattern: String,
    cursor: Option<String>,
) -> Result<KeyPage> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?
        .scan(&pattern, cursor.as_deref())
        .await
}

#[tauri::command]
pub async fn read_key(state: State<'_, AppState>, id: String, key: String) -> Result<KeyDetails> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?.read(&key).await
}

#[tauri::command]
pub async fn set_key_expiry(
    state: State<'_, AppState>,
    id: String,
    key: String,
    seconds: Option<u32>,
) -> Result<()> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?.set_expiry(&key, seconds).await
}

#[tauri::command]
pub async fn save_key(
    state: State<'_, AppState>,
    id: String,
    key: String,
    old: KeyValue,
    new: KeyValue,
    confirmed: bool,
) -> Result<SaveOutcome> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?
        .save(&key, &old, &new, confirmed)
        .await
}

/// Writes a new key, and nothing if one with that name exists.
#[tauri::command]
pub async fn create_key(
    state: State<'_, AppState>,
    id: String,
    key: String,
    value: KeyValue,
    seconds: Option<u32>,
) -> Result<()> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?
        .create(&key, value, seconds)
        .await
}

#[tauri::command]
pub async fn delete_key(
    state: State<'_, AppState>,
    id: String,
    key: String,
    confirmed: bool,
) -> Result<()> {
    let session = state.session(&id).await?;
    keys_of(session.as_ref())?.delete(&key, confirmed).await
}

#[derive(Serialize)]
pub struct Exported {
    path: String,
    rows: u64,
}

/// Asks where to save and writes the file there; `None` if the dialog was
/// dismissed. The path never comes from the interface. `started` is told when
/// the dialog has closed and writing begins.
#[tauri::command]
pub async fn export_data(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    source: ExportSource,
    mut options: ExportOptions,
    started: Channel<bool>,
) -> Result<Option<Exported>> {
    options.engine = state.store.get(&id)?.engine;
    // Rows already on screen can be saved after the session is gone.
    let session = match source {
        ExportSource::Table { .. } | ExportSource::Documents { .. } => {
            Some(state.session(&id).await?)
        }
        ExportSource::Results { .. } => None,
    };
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(source.file_name(options.format, options.engine))
        .add_filter(
            options.format.label(options.engine),
            &[options.format.extension(options.engine)],
        )
        .save_file(move |path| {
            let _ = chosen.send(path);
        });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;

    let (cancel, cancelled) = watch::channel(false);
    {
        let mut running = state.export.lock().await;
        if running.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "An export is already running",
            ));
        }
        *running = Some(cancel);
    }
    // Fails only if the window is gone.
    let _ = started.send(true);
    let result = export::export(&path, source, options, session, cancelled).await;
    state.export.lock().await.take();
    Ok(Some(Exported {
        rows: result?,
        path: path.display().to_string(),
    }))
}

#[tauri::command]
pub async fn cancel_export(state: State<'_, AppState>) -> Result<()> {
    if let Some(cancel) = state.export.lock().await.as_ref() {
        let _ = cancel.send(true);
    }
    Ok(())
}

struct Picked {
    path: PathBuf,
    /// The script that is waiting for confirmation, and the session it was
    /// checked for. What was checked is what runs, even if the file changes.
    review: Option<Review>,
}

/// What was shown for confirmation.
pub(crate) struct Review {
    session: Arc<dyn Session>,
    pub(crate) text: String,
    /// The keys an import of Redis keys was said to replace.
    pub(crate) replace: Vec<String>,
}

impl Review {
    pub(crate) fn is_for(&self, session: &Arc<dyn Session>) -> bool {
        Arc::ptr_eq(&self.session, session)
    }
}

/// What the interface learns about a file to import: never its path.
#[derive(Clone, Serialize)]
pub struct PickedFile {
    token: String,
    name: String,
    format: Format,
}

impl AppState {
    fn pick(&self, path: &Path) -> Result<PickedFile> {
        let format = Format::of(path)
            .ok_or_else(|| DbError::other("Only CSV, JSON and SQL files can be imported"))?;
        let token = uuid::Uuid::new_v4().to_string();
        let picked = Picked {
            path: path.to_owned(),
            review: None,
        };
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        files.insert(token.clone(), picked);
        Ok(PickedFile {
            token,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            format,
        })
    }
}

impl AppState {
    /// The file behind a token, and what was confirmed about it, which is used
    /// only once.
    pub(crate) fn picked(&self, token: &str) -> Result<(PathBuf, Option<Review>)> {
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let picked = files
            .get_mut(token)
            .ok_or_else(|| DbError::other("Choose the file again"))?;
        Ok((picked.path.clone(), picked.review.take()))
    }

    pub(crate) fn keep_review(
        &self,
        token: &str,
        session: &Arc<dyn Session>,
        text: String,
        replace: Vec<String>,
    ) {
        let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(picked) = files.get_mut(token) {
            picked.review = Some(Review {
                session: session.clone(),
                text,
                replace,
            });
        }
    }
}

/// Tells the interface about a file dropped on the window.
pub fn file_dropped(window: &Window, paths: &[PathBuf]) {
    let picked = match paths {
        [path] => window.state::<AppState>().pick(path),
        _ => Err(DbError::other("Drop one file at a time")),
    };
    // Fails only if the window is gone.
    let _ = match picked {
        Ok(file) => window.emit("import-file", file),
        Err(error) => window.emit("import-file-error", error),
    };
}

/// Asks for a file to import; `None` if the dialog was dismissed.
#[tauri::command]
pub async fn choose_import_file(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<PickedFile>> {
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .add_filter("CSV, JSON, SQL, CQL", &["csv", "json", "sql", "cql"])
        .pick_file(move |path| {
            let _ = chosen.send(path);
        });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    state
        .pick(&path.into_path().map_err(DbError::other)?)
        .map(Some)
}

/// The table that the rows of a CSV or JSON file go into.
#[derive(Deserialize)]
pub struct Target {
    schema: String,
    table: String,
}

/// The destructive statements of a script file.
#[derive(Serialize)]
pub struct ImportRisks {
    /// The first of them; `more` counts the ones left out.
    risks: Vec<PendingRisk>,
    more: usize,
    /// The statements themselves, cut when very long.
    sql: String,
    /// Some of them stay done if the import fails after them.
    irreversible: bool,
}

const LISTED_RISKS: usize = 20;
const LISTED_CHARS: usize = 20_000;

/// The same check as Run makes, on each statement of the file, and what the
/// engine says it could not undo.
async fn script_risks(
    session: &dyn Session,
    statements: &[import::Statement],
) -> Result<Option<ImportRisks>> {
    let irreversible = session.irreversible(statements).await?;
    let mut risky = Vec::new();
    let mut found = Vec::new();
    for (at, statement) in statements.iter().enumerate() {
        let risks = guard::analyze(session.engine(), &statement.sql);
        if !risks.is_empty() || irreversible.contains(&at) {
            risky.push(format!("{};", statement.sql));
            found.extend(risks);
        }
    }
    if risky.is_empty() {
        return Ok(None);
    }
    let more = found.len().saturating_sub(LISTED_RISKS);
    found.truncate(LISTED_RISKS);
    let risks = with_rows(session, found).await;
    let mut sql = risky.join("\n");
    if let Some((end, _)) = sql.char_indices().nth(LISTED_CHARS) {
        sql.truncate(end);
        sql.push('…');
    }
    Ok(Some(ImportRisks {
        risks,
        more,
        sql,
        irreversible: !irreversible.is_empty(),
    }))
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ImportOutcome {
    Done {
        rows: u64,
        statements: u64,
    },
    NeedsConfirmation {
        #[serde(flatten)]
        risks: ImportRisks,
    },
}

/// Reads the picked file and imports it. A script with destructive statements
/// runs only when `confirmed` follows the confirmation this asked for.
async fn import_picked(
    state: &AppState,
    session: Arc<dyn Session>,
    token: &str,
    target: Option<Target>,
    confirmed: bool,
    cancel: watch::Receiver<bool>,
) -> Result<ImportOutcome> {
    let (path, review) = state.picked(token)?;
    let reviewed = review
        .filter(|review| confirmed && review.is_for(&session))
        .map(|review| review.text);
    let confirmed = reviewed.is_some();
    let text = match reviewed {
        Some(text) => text,
        None => import::read_text(&path)?,
    };
    let format = Format::of(&path);
    if let Some(documents) = session.documents() {
        let Target { schema, table } =
            target.ok_or_else(|| DbError::other("Choose a table to import into"))?;
        let collection = CollectionRef {
            database: schema,
            name: table,
        };
        let format = format.ok_or_else(|| DbError::other("Choose the file again"))?;
        let Imported { rows, statements } = documents
            .add_from_file(&collection, format, &text, cancel)
            .await?;
        return Ok(ImportOutcome::Done { rows, statements });
    }
    let data = if format == Some(Format::Sql) {
        let statements = if session.engine() == Engine::Mysql {
            mysql_import::statements(&text)?
        } else if session.engine() == Engine::SqlServer {
            sqlserver_import::statements(&text)?
        } else if session.engine() == Engine::Cassandra {
            cassandra::import::statements(&text)?
        } else if session.engine() == Engine::Oracle {
            oracle_import::statements(&text)?
        } else {
            let statements = import::split(&text);
            import::refuse(&statements)?;
            statements
        };
        if !confirmed && let Some(risks) = script_risks(session.as_ref(), &statements).await? {
            state.keep_review(token, &session, text, Vec::new());
            return Ok(ImportOutcome::NeedsConfirmation { risks });
        }
        ImportData::Script(statements)
    } else {
        let Target { schema, table } =
            target.ok_or_else(|| DbError::other("Choose a table to import into"))?;
        let rows = if format == Some(Format::Csv) {
            import::parse_csv(&text)?
        } else {
            import::parse_json(&text)?
        };
        ImportData::Rows {
            schema,
            table,
            rows,
        }
    };
    let Imported { rows, statements } = session.import(&data, cancel).await?;
    Ok(ImportOutcome::Done { rows, statements })
}

#[tauri::command]
pub async fn import_file(
    state: State<'_, AppState>,
    id: String,
    token: String,
    target: Option<Target>,
    confirmed: bool,
) -> Result<ImportOutcome> {
    let session = state.session(&id).await?;
    let (cancel, cancelled) = watch::channel(false);
    {
        let mut running = state.import.lock().await;
        if running.is_some() {
            return Err(DbError::new(
                ErrorKind::Busy,
                "An import is already running",
            ));
        }
        *running = Some(cancel);
    }
    let result = import_picked(&state, session, &token, target, confirmed, cancelled).await;
    state.import.lock().await.take();
    result
}

#[tauri::command]
pub async fn cancel_import(state: State<'_, AppState>) -> Result<()> {
    if let Some(cancel) = state.import.lock().await.as_ref() {
        let _ = cancel.send(true);
    }
    Ok(())
}

#[tauri::command]
pub async fn table_rows(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    filter: String,
) -> Result<TableData> {
    let session = state.session(&id).await?;
    session.table_rows(&table, &filter, ALL_ROWS).await
}

#[tauri::command]
pub async fn preview_changes(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    changes: Vec<Change>,
) -> Result<Vec<String>> {
    state
        .session(&id)
        .await?
        .change_statements(&table, &changes)
}

#[tauri::command]
pub async fn apply_changes(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    changes: Vec<Change>,
) -> Result<()> {
    apply_recorded(&state, &id, &table, &changes).await
}

async fn apply_recorded(
    state: &AppState,
    id: &str,
    table: &TableRef,
    changes: &[Change],
) -> Result<()> {
    let session = state.session(id).await?;
    let name = state.store.get(id)?.name;
    let mut sent = None;
    let result = session
        .apply_changes(table, changes, &mut |script| {
            sent = Some(Sent::now(script));
        })
        .await;
    state.remember(id, name, sent, &result);
    result
}

#[tauri::command]
pub async fn table_structure(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
) -> Result<TableStructure> {
    state.session(&id).await?.table_structure(&table).await
}

#[tauri::command]
pub async fn schema_diagram(
    state: State<'_, AppState>,
    id: String,
    database: String,
    schema: String,
) -> Result<SchemaDiagram> {
    state
        .session(&id)
        .await?
        .schema_diagram(&database, &schema)
        .await
}

/// Asks where to save a picture of the diagram and writes it there; `None` if
/// the dialog was dismissed. The path never comes from the interface.
#[tauri::command]
pub async fn export_diagram(app: AppHandle, name: String, png: Vec<u8>) -> Result<Option<String>> {
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(export::png_file_name(&name))
        .add_filter("PNG", &["png"])
        .save_file(move |path| {
            let _ = chosen.send(path);
        });
    let Some(path) = choice.await.map_err(DbError::other)? else {
        return Ok(None);
    };
    let path = path.into_path().map_err(DbError::other)?;
    export::write_png(&path, &png)?;
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
pub async fn preview_add_column(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    column: ColumnDefinition,
) -> Result<String> {
    state
        .session(&id)
        .await?
        .add_column_statement(&table, &column)
}

#[tauri::command]
pub async fn add_column(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    column: ColumnDefinition,
) -> Result<()> {
    add_column_recorded(&state, &id, &table, &column).await
}

async fn add_column_recorded(
    state: &AppState,
    id: &str,
    table: &TableRef,
    column: &ColumnDefinition,
) -> Result<()> {
    let session = state.session(id).await?;
    let name = state.store.get(id)?.name;
    let mut sent = None;
    let result = session
        .add_column(table, column, &mut |script| {
            sent = Some(Sent::now(script));
        })
        .await;
    state.remember(id, name, sent, &result);
    result
}

/// Needs the database from dev/docker-compose.yml.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::postgres::PgSession;
    use crate::drivers::{ColumnValue, Environment, SslMode};
    use crate::history::History;
    use crate::store::Store;

    /// A session with a temporary table of one row, gone when the session closes.
    async fn session_with_table() -> PgSession {
        let profile = Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: "127.0.0.1".into(),
            port: 55432,
            engine: Default::default(),
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        };
        let session = PgSession::connect(profile, "teiu".into())
            .await
            .expect("is the compose database up?");
        let setup = "CREATE TEMP TABLE planned (n int); INSERT INTO planned VALUES (1)";
        session.execute(setup, 1, &mut |_| {}).await.unwrap();
        session
    }

    async fn rows_left(session: &PgSession) -> usize {
        let mut count = 0;
        let mut sink = |event| {
            if let QueryEvent::Rows { rows } = event {
                count += rows.len();
            }
        };
        session
            .execute("SELECT n FROM planned", 10, &mut sink)
            .await
            .unwrap();
        count
    }

    /// A writable session, and a state where a script file has been picked.
    struct Picking {
        state: AppState,
        session: Arc<dyn Session>,
        token: String,
        dir: PathBuf,
    }

    impl Picking {
        /// `sql` sees `{t}` as a new table of one row.
        async fn new(sql: &str) -> (Self, String) {
            let session = session_with_table().await;
            let table = format!("imported_{}", uuid::Uuid::new_v4().simple());
            let setup = format!("CREATE TABLE {table} (n int); INSERT INTO {table} VALUES (1)");
            session.execute(&setup, 1, &mut |_| {}).await.unwrap();
            let dir = std::env::temp_dir().join(format!("teiu-{table}"));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("script.sql");
            std::fs::write(&path, sql.replace("{t}", &table)).unwrap();
            let state = AppState::new(
                Store::new(dir.clone()),
                History::new(dir.clone()),
                dir.join("known_hosts"),
            );
            let token = state.pick(&path).unwrap().token;
            let picking = Self {
                state,
                session: Arc::new(session),
                token,
                dir,
            };
            (picking, table)
        }

        async fn import(&self, confirmed: bool) -> Result<ImportOutcome> {
            let cancel = watch::channel(false).1;
            let session = self.session.clone();
            import_picked(&self.state, session, &self.token, None, confirmed, cancel).await
        }

        /// The rows left in `table`, which is then dropped.
        async fn finish(self, table: &str) -> usize {
            let mut count = 0;
            let mut sink = |event| {
                if let QueryEvent::Rows { rows } = event {
                    count += rows.len();
                }
            };
            let select = format!("SELECT n FROM {table}");
            self.session.execute(&select, 10, &mut sink).await.unwrap();
            let drop = format!("DROP TABLE {table}");
            self.session.execute(&drop, 1, &mut |_| {}).await.unwrap();
            std::fs::remove_dir_all(&self.dir).unwrap();
            count
        }
    }

    #[tokio::test]
    async fn importing_a_mysql_script_that_commits_asks_before_running_it() {
        // Arrange
        let (mut picking, table) = Picking::new("CREATE TABLE never_made (n int);").await;
        let pg = picking.session.clone();
        let profile = profile_of_a_mysql_test();
        picking.session = drivers::connect(profile, "teiu".into(), &SshAccess::default())
            .await
            .unwrap();

        // Act
        let outcome = picking.import(false).await;

        // Assert
        picking.session = pg;
        picking.finish(&table).await;
        assert!(matches!(
            outcome,
            Ok(ImportOutcome::NeedsConfirmation { risks }) if risks.irreversible
        ));
    }

    fn profile_of_a_mysql_test() -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            environment: drivers::Environment::Development,
            engine: Engine::Mysql,
            host: "127.0.0.1".into(),
            port: 53306,
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: drivers::SslMode::Prefer,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    #[tokio::test]
    async fn importing_a_destructive_script_asks_before_running_it() {
        // Arrange
        let (picking, table) = Picking::new("DELETE FROM {t};").await;

        // Act
        let outcome = picking.import(false).await;

        // Assert
        let left = picking.finish(&table).await;
        assert!(matches!(
            outcome,
            Ok(ImportOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn confirming_a_script_runs_what_was_checked_even_if_the_file_changed() {
        // Arrange
        let (picking, table) = Picking::new("DELETE FROM {t};").await;
        picking.import(false).await.unwrap();
        std::fs::write(picking.dir.join("script.sql"), "SELECT 1;").unwrap();

        // Act
        picking.import(true).await.unwrap();

        // Assert
        assert_eq!(picking.finish(&table).await, 0);
    }

    #[tokio::test]
    async fn a_confirmation_that_was_never_asked_for_is_not_honoured() {
        // Arrange
        let (picking, table) = Picking::new("DELETE FROM {t};").await;

        // Act
        let outcome = picking.import(true).await;

        // Assert
        let left = picking.finish(&table).await;
        assert!(matches!(
            outcome,
            Ok(ImportOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn a_confirmation_does_not_carry_over_to_another_session() {
        // Arrange
        let (mut picking, table) = Picking::new("DELETE FROM {t};").await;
        picking.import(false).await.unwrap();
        picking.session = Arc::new(session_with_table().await);

        // Act
        let outcome = picking.import(true).await;

        // Assert
        let left = picking.finish(&table).await;
        assert!(matches!(
            outcome,
            Ok(ImportOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn explaining_a_destructive_statement_asks_before_running_it() {
        // Arrange
        let session = session_with_table().await;

        // Act
        let outcome = explain_checked(&session, "DELETE FROM planned", false, &mut |_| {}).await;
        let left = rows_left(&session).await;

        // Assert
        assert!(matches!(
            outcome,
            Ok(ExplainOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn explaining_a_delete_hidden_in_a_cte_asks_before_running_it() {
        // Arrange
        let session = session_with_table().await;
        let sql = "WITH gone AS (DELETE FROM planned RETURNING *) SELECT * FROM gone";

        // Act
        let outcome = explain_checked(&session, sql, false, &mut |_| {}).await;
        let left = rows_left(&session).await;

        // Assert
        assert!(matches!(
            outcome,
            Ok(ExplainOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn a_confirmed_statement_is_measured() {
        // Arrange
        let session = session_with_table().await;

        // Act
        let outcome = explain_checked(&session, "DELETE FROM planned", true, &mut |_| {}).await;

        // Assert
        assert!(matches!(outcome, Ok(ExplainOutcome::Done { .. })));
    }

    #[tokio::test]
    async fn a_confirmed_statement_leaves_the_data_as_it_was() {
        // Arrange
        let session = session_with_table().await;
        explain_checked(&session, "DELETE FROM planned", true, &mut |_| {})
            .await
            .unwrap();

        // Act
        let left = rows_left(&session).await;

        // Assert
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn a_script_with_two_statements_is_refused_without_running() {
        // Arrange
        let session = session_with_table().await;

        // Act
        let outcome =
            explain_checked(&session, "SELECT 1; DELETE FROM planned", true, &mut |_| {}).await;
        let left = rows_left(&session).await;

        // Assert
        assert!(outcome.is_err());
        assert_eq!(left, 1);
    }

    /// A state holding `session` as the connection `a`.
    async fn connected(session: PgSession) -> AppState {
        let dir = std::env::temp_dir();
        let known_hosts = dir.join("known_hosts");
        let state = AppState::new(Store::new(dir.clone()), History::new(dir), known_hosts);
        let mut sessions = state.sessions.lock().await;
        sessions.insert("a".into(), Arc::new(session));
        drop(sessions);
        state
    }

    #[tokio::test]
    async fn closing_an_idle_connection_drops_its_session() {
        // Arrange
        let state = connected(session_with_table().await).await;

        // Act
        state.close_if_idle("a").await;

        // Assert
        assert!(state.session("a").await.is_err());
    }

    #[tokio::test]
    async fn an_idle_close_keeps_a_session_with_an_open_transaction() {
        // Arrange
        let session = session_with_table().await;
        session.execute("BEGIN", 1, &mut |_| {}).await.unwrap();
        let state = connected(session).await;

        // Act
        state.close_if_idle("a").await;

        // Assert
        assert!(state.session("a").await.is_ok());
    }

    #[tokio::test]
    async fn an_open_transaction_may_be_lost() {
        // Arrange
        let session = session_with_table().await;
        session.execute("BEGIN", 1, &mut |_| {}).await.unwrap();
        let state = connected(session).await;

        // Act
        let lost = state.may_lose_work().await;

        // Assert
        assert!(lost);
    }

    #[tokio::test]
    async fn an_idle_session_has_nothing_to_lose() {
        // Arrange
        let state = connected(session_with_table().await).await;

        // Act
        let lost = state.may_lose_work().await;

        // Assert
        assert!(!lost);
    }

    #[test]
    fn a_password_run_on_a_deleted_connection_is_not_recorded() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("teiu-gone-{}", uuid::Uuid::new_v4()));
        let known_hosts = dir.join("known_hosts");
        let state = AppState::new(
            Store::new(dir.clone()),
            History::new(dir.clone()),
            known_hosts,
        );
        let sent = Some(Sent::now("ALTER USER bob IDENTIFIED BY s3cret"));

        // Act
        state.remember("gone", "shop".into(), sent, &Ok(()));

        // Assert
        let entries = state.history.list().unwrap();
        let _ = std::fs::remove_dir_all(dir);
        assert!(entries.is_empty());
    }

    #[tokio::test]
    async fn an_idle_close_waits_for_a_running_export() {
        // Arrange
        let state = connected(session_with_table().await).await;
        *state.export.lock().await = Some(watch::channel(false).0);

        // Act
        let closed = state.close_if_idle("a").await;

        // Assert
        assert!(!closed);
    }

    #[tokio::test]
    async fn an_idle_close_waits_for_a_running_import() {
        // Arrange
        let state = connected(session_with_table().await).await;
        *state.import.lock().await = Some(watch::channel(false).0);

        // Act
        let closed = state.close_if_idle("a").await;

        // Assert
        assert!(!closed);
    }

    /// A state with a saved connection, a history of its own and a new table
    /// holding the row `(1, 'a')`, all removed by `finish`.
    struct Recording {
        state: AppState,
        id: String,
        table: TableRef,
        dir: PathBuf,
    }

    impl Recording {
        async fn new(writable: bool) -> Self {
            let session = session_with_table().await;
            let table = TableRef {
                database: "shop_dev".into(),
                schema: "public".into(),
                name: format!("recorded_{}", uuid::Uuid::new_v4().simple()),
            };
            let setup = format!(
                "CREATE TABLE {t} (id int PRIMARY KEY, password text); \
                 INSERT INTO {t} VALUES (1, 'a')",
                t = table.name
            );
            session.execute(&setup, 1, &mut |_| {}).await.unwrap();
            if !writable {
                session.set_writable(false).await.unwrap();
            }
            let dir = std::env::temp_dir().join(format!("teiu-{}", table.name));
            let store = Store::new(dir.clone());
            let profile = Profile {
                id: String::new(),
                name: "shop_dev".into(),
                host: "127.0.0.1".into(),
                port: 55432,
                engine: Default::default(),
                database: "shop_dev".into(),
                user: "teiu".into(),
                ssl: SslMode::Prefer,
                environment: Environment::Development,
                read_only: false,
                ssh: None,
                mongo: None,
                oracle: None,
                redis: None,
            };
            let id = store.save(profile).unwrap().id;
            let state = AppState::new(store, History::new(dir.clone()), dir.join("known_hosts"));
            state
                .sessions
                .lock()
                .await
                .insert(id.clone(), Arc::new(session));
            Self {
                state,
                id,
                table,
                dir,
            }
        }

        /// Sets the password of the row `id`.
        async fn apply(&self, id: &str, password: &str) -> Result<()> {
            let value = |column: &str, value: &str| ColumnValue {
                column: column.into(),
                value: Some(value.into()),
            };
            let change = Change::Update {
                key: vec![value("id", id)],
                values: vec![value("password", password)],
                old: vec![],
            };
            apply_recorded(&self.state, &self.id, &self.table, &[change]).await
        }

        async fn add_column(&self, name: &str) -> Result<()> {
            let column = ColumnDefinition {
                name: name.into(),
                data_type: "text".into(),
                nullable: true,
                default: None,
            };
            add_column_recorded(&self.state, &self.id, &self.table, &column).await
        }

        /// The recorded scripts, newest first.
        async fn finish(self) -> Vec<String> {
            let entries = self.state.history.list().unwrap();
            let session = self.state.session(&self.id).await.unwrap();
            session.set_writable(true).await.unwrap();
            let drop = format!("DROP TABLE {}", self.table.name);
            session.execute(&drop, 1, &mut |_| {}).await.unwrap();
            std::fs::remove_dir_all(&self.dir).unwrap();
            entries.into_iter().map(|e| e.sql).collect()
        }
    }

    /// The table of a recording, as a node of the tree.
    fn node(recording: &Recording) -> NodeRef {
        NodeRef {
            kind: "table".into(),
            database: Some(recording.table.database.clone()),
            schema: Some(recording.table.schema.clone()),
            name: Some(recording.table.name.clone()),
        }
    }

    async fn drop_node(recording: &Recording, confirmed: Option<&str>) -> Result<DropOutcome> {
        drop_recorded(&recording.state, &recording.id, &node(recording), confirmed).await
    }

    async fn exists(recording: &Recording) -> bool {
        let session = recording.state.session(&recording.id).await.unwrap();
        session
            .table_structure(&recording.table)
            .await
            .is_ok_and(|s| !s.columns.is_empty())
    }

    /// Like `finish`, for a recording whose table was dropped.
    fn finish_dropped(recording: Recording) -> Vec<String> {
        let entries = recording.state.history.list().unwrap();
        std::fs::remove_dir_all(&recording.dir).unwrap();
        entries.into_iter().map(|e| e.sql).collect()
    }

    fn statement(recording: &Recording) -> String {
        format!("DROP TABLE public.{};", recording.table.name)
    }

    #[tokio::test]
    async fn a_drop_is_not_run_before_it_is_confirmed() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        let outcome = drop_node(&recording, None).await.unwrap();

        // Assert
        assert!(matches!(outcome, DropOutcome::NeedsConfirmation { .. }));
        assert!(exists(&recording).await);
        recording.finish().await;
    }

    #[tokio::test]
    async fn a_drop_confirmed_for_another_statement_is_not_run() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        let outcome = drop_node(&recording, Some("DROP TABLE public.other;"))
            .await
            .unwrap();

        // Assert
        assert!(matches!(outcome, DropOutcome::NeedsConfirmation { .. }));
        recording.finish().await;
    }

    #[tokio::test]
    async fn a_confirmed_drop_is_recorded_in_the_history() {
        // Arrange
        let recording = Recording::new(true).await;
        let sql = statement(&recording);

        // Act
        drop_node(&recording, Some(&sql)).await.unwrap();

        // Assert
        assert_eq!(finish_dropped(recording), [sql]);
    }

    #[tokio::test]
    async fn a_read_only_session_refuses_a_drop() {
        // Arrange
        let recording = Recording::new(false).await;
        let sql = statement(&recording);

        // Act
        let outcome = drop_node(&recording, Some(&sql)).await;

        // Assert
        assert_eq!(outcome.unwrap_err().kind, ErrorKind::ReadOnly);
        recording.finish().await;
    }

    #[tokio::test]
    async fn an_explained_statement_is_recorded_as_it_was_sent() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        explain_recorded(&recording.state, &recording.id, "SELECT 1", false)
            .await
            .unwrap();

        // Assert
        assert_eq!(
            recording.finish().await,
            ["EXPLAIN (ANALYZE, VERBOSE, FORMAT JSON) SELECT 1"]
        );
    }

    #[tokio::test]
    async fn an_explain_that_the_server_rejects_is_recorded() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        let outcome = explain_recorded(&recording.state, &recording.id, "SELEC 1", true).await;

        // Assert
        assert!(outcome.is_err());
        assert_eq!(recording.finish().await.len(), 1);
    }

    #[tokio::test]
    async fn an_explain_waiting_for_confirmation_is_not_recorded() {
        // Arrange
        let recording = Recording::new(true).await;
        let sql = format!("DELETE FROM {}", recording.table.name);

        // Act
        explain_recorded(&recording.state, &recording.id, &sql, false)
            .await
            .unwrap();

        // Assert
        assert!(recording.finish().await.is_empty());
    }

    #[tokio::test]
    async fn applied_changes_are_recorded_with_secrets_masked() {
        // Arrange
        let recording = Recording::new(true).await;
        let table = recording.table.name.clone();

        // Act
        recording.apply("1", "hunter2").await.unwrap();

        // Assert
        assert_eq!(
            recording.finish().await,
            [format!(
                "UPDATE \"public\".\"{table}\" SET \"password\" = <redacted> \
                 WHERE \"id\" = <redacted>;"
            )]
        );
    }

    #[tokio::test]
    async fn an_apply_that_fails_is_recorded() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        let outcome = recording.apply("2", "b").await;

        // Assert
        assert!(outcome.is_err());
        assert_eq!(recording.finish().await.len(), 1);
    }

    #[tokio::test]
    async fn an_apply_refused_by_a_read_only_session_is_not_recorded() {
        // Arrange
        let recording = Recording::new(false).await;

        // Act
        let outcome = recording.apply("1", "b").await;

        // Assert
        assert!(outcome.is_err());
        assert!(recording.finish().await.is_empty());
    }

    #[tokio::test]
    async fn an_added_column_is_recorded() {
        // Arrange
        let recording = Recording::new(true).await;
        let table = recording.table.name.clone();

        // Act
        recording.add_column("note").await.unwrap();

        // Assert
        assert_eq!(
            recording.finish().await,
            [format!(
                "ALTER TABLE \"public\".\"{table}\" ADD COLUMN \"note\" text;"
            )]
        );
    }

    #[tokio::test]
    async fn a_column_that_the_server_rejects_is_recorded() {
        // Arrange
        let recording = Recording::new(true).await;

        // Act
        let outcome = recording.add_column("id").await;

        // Assert
        assert!(outcome.is_err());
        assert_eq!(recording.finish().await.len(), 1);
    }
}

#[cfg(test)]
mod destination_tests {
    use super::*;
    use crate::drivers::{Environment, OracleOptions, RedisMode, RedisOptions, SslMode};

    fn tunneled() -> Profile {
        Profile {
            id: "a".into(),
            name: "shop".into(),
            host: "db.internal".into(),
            port: 5432,
            engine: Default::default(),
            database: "shop".into(),
            user: "app".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: Some(Ssh {
                host: "bastion".into(),
                port: 22,
                user: "deploy".into(),
                method: SshMethod::Key,
                key_file: "~/.ssh/id_ed25519".into(),
            }),
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    fn with_ssh(change: impl FnOnce(&mut Ssh)) -> Profile {
        let mut profile = tunneled();
        change(profile.ssh.as_mut().unwrap());
        profile
    }

    #[test]
    fn keeps_the_password_of_a_redis_profile_saved_without_a_mode() {
        // Arrange
        let saved = tunneled();
        let next = Profile {
            redis: Some(Default::default()),
            ..saved.clone()
        };

        // Act
        let same = same_destination(&saved, &next);

        // Assert
        assert!(same);
    }

    #[test]
    fn drops_the_password_when_the_redis_mode_changes() {
        // Arrange
        let saved = tunneled();
        let next = Profile {
            redis: Some(RedisOptions {
                mode: RedisMode::Sentinel,
                master: "mymaster".into(),
            }),
            ..saved.clone()
        };

        // Act
        let same = same_destination(&saved, &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn drops_the_password_when_the_tns_name_changes() {
        // Arrange
        let mut old = tunneled();
        old.oracle = Some(OracleOptions {
            connect_by: ConnectBy::Tns,
            ..Default::default()
        });
        let next = Profile {
            database: "elsewhere".into(),
            ..old.clone()
        };

        // Act
        let changes = secret_changes(Some(&old), &next, Secrets::default());

        // Assert
        assert_eq!(changes.password, Some(String::new()));
    }

    #[test]
    fn keeps_the_password_when_only_the_key_file_changes() {
        // Arrange
        let next = with_ssh(|s| s.key_file = "other".into());

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(same);
    }

    #[test]
    fn drops_the_password_when_the_ssh_host_changes() {
        // Arrange
        let next = with_ssh(|s| s.host = "elsewhere".into());

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn drops_the_password_when_the_ssh_port_changes() {
        // Arrange
        let next = with_ssh(|s| s.port = 2222);

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn drops_the_password_when_the_ssh_user_changes() {
        // Arrange
        let next = with_ssh(|s| s.user = "root".into());

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn a_saved_password_is_not_reused_over_weaker_encryption() {
        // Arrange
        let mut saved = tunneled();
        saved.ssl = SslMode::VerifyFull;
        let mut next = saved.clone();
        next.ssl = SslMode::Off;

        // Act
        let same = same_destination(&saved, &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn a_saved_password_is_reused_over_stronger_encryption() {
        // Arrange
        let mut next = tunneled();
        next.ssl = SslMode::VerifyFull;

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(same);
    }

    #[test]
    fn drops_the_password_when_the_tunnel_is_removed() {
        // Arrange
        let next = Profile {
            ssh: None,
            oracle: None,
            redis: None,
            ..tunneled()
        };

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn drops_the_passphrase_when_the_key_file_changes() {
        // Arrange
        let next = with_ssh(|s| s.key_file = "other".into());

        // Act
        let same = same_key(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    fn signing_in(method: SshMethod) -> Profile {
        with_ssh(|s| s.method = method)
    }

    #[test]
    fn drops_the_password_when_the_sign_in_method_changes() {
        // Arrange
        let next = signing_in(SshMethod::Agent);

        // Act
        let same = same_destination(&tunneled(), &next);

        // Assert
        assert!(!same);
    }

    #[test]
    fn removes_the_passphrase_when_signing_in_another_way() {
        // Arrange
        let next = signing_in(SshMethod::Password);

        // Act
        let changes = secret_changes(Some(&tunneled()), &next, Secrets::default());

        // Assert
        assert_eq!(changes.passphrase, Some(String::new()));
    }

    #[test]
    fn removes_the_ssh_password_when_signing_in_another_way() {
        // Arrange
        let saved = signing_in(SshMethod::Password);

        // Act
        let changes = secret_changes(Some(&saved), &tunneled(), Secrets::default());

        // Assert
        assert_eq!(changes.ssh_password, Some(String::new()));
    }

    #[test]
    fn keeps_the_ssh_password_of_the_same_login() {
        // Arrange
        let saved = signing_in(SshMethod::Password);
        let next = Profile {
            host: "other.internal".into(),
            ..saved.clone()
        };

        // Act
        let changes = secret_changes(Some(&saved), &next, Secrets::default());

        // Assert
        assert_eq!(changes.ssh_password, None);
    }

    #[test]
    fn removes_the_ssh_password_when_the_ssh_server_changes() {
        // Arrange
        let saved = signing_in(SshMethod::Password);
        let mut next = saved.clone();
        next.ssh.as_mut().unwrap().host = "elsewhere".into();

        // Act
        let changes = secret_changes(Some(&saved), &next, Secrets::default());

        // Assert
        assert_eq!(changes.ssh_password, Some(String::new()));
    }

    #[test]
    fn stores_a_typed_ssh_password_of_a_new_connection() {
        // Arrange
        let typed = Secrets {
            ssh_password: Some("secret".into()),
            ..Default::default()
        };

        // Act
        let changes = secret_changes(None, &signing_in(SshMethod::Password), typed);

        // Assert
        assert_eq!(changes.ssh_password, Some("secret".into()));
    }

    #[test]
    fn ignores_a_typed_passphrase_when_signing_in_with_the_agent() {
        // Arrange
        let typed = Secrets {
            passphrase: Some("secret".into()),
            ..Default::default()
        };

        // Act
        let changes = secret_changes(None, &signing_in(SshMethod::Agent), typed);

        // Assert
        assert_eq!(changes.passphrase, None);
    }
}

#[cfg(test)]
mod engine_tests {
    use super::keeps_engine;
    use crate::drivers::{Engine, Profile};

    fn profile(engine: Engine) -> Profile {
        let saved = r#"{"name":"shop","host":"localhost","port":5432,"database":"shop",
            "user":"teiu","ssl":"off","environment":"development","readOnly":false}"#;
        let mut profile: Profile = serde_json::from_str(saved).unwrap();
        profile.engine = engine;
        profile
    }

    #[test]
    fn refuses_to_change_the_engine_of_a_saved_connection() {
        // Arrange
        let old = profile(Engine::Postgres);

        // Act
        let result = keeps_engine(Some(&old), &profile(Engine::Mysql));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn lets_a_new_connection_choose_its_engine() {
        // Act
        let result = keeps_engine(None, &profile(Engine::Mysql));

        // Assert
        assert!(result.is_ok());
    }
}
