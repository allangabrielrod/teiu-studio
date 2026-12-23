use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;
use tokio::sync::Mutex;

use crate::drivers::postgres::PgSession;
use crate::drivers::{
    DbError, ErrorKind, HostKey, Node, NodeRef, Profile, QueryEvent, Result, Session, TableColumns,
};
use crate::guard::{self, Risk, RiskKind};
use crate::ssh::{self, SshAccess};
use crate::store::{self, Store};

pub struct AppState {
    pub store: Store,
    /// Host keys the user trusted here, besides the ones in `~/.ssh`.
    known_hosts: PathBuf,
    sessions: Mutex<HashMap<String, Arc<dyn Session>>>,
}

impl AppState {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            known_hosts: dir.join("known_hosts"),
            store: Store::new(dir),
            sessions: Default::default(),
        }
    }

    fn trusted_hosts(&self) -> Vec<PathBuf> {
        let user = std::env::home_dir().map(|home| home.join(".ssh").join("known_hosts"));
        std::iter::once(self.known_hosts.clone())
            .chain(user)
            .collect()
    }

    fn access(&self, passphrase: String) -> SshAccess {
        SshAccess {
            passphrase,
            known_hosts: self.trusted_hosts(),
        }
    }

    async fn session(&self, id: &str) -> Result<Arc<dyn Session>> {
        self.sessions
            .lock()
            .await
            .get(id)
            .cloned()
            .ok_or_else(|| DbError::new(ErrorKind::Connection, "Not connected"))
    }
}

/// Whether a password saved for `saved` may be sent where `next` points: same
/// server, user and tunnel. The tunnel decides which machine `host` names.
fn same_destination(saved: &Profile, next: &Profile) -> bool {
    let tunnel = |p: &Profile| {
        p.ssh
            .as_ref()
            .map(|s| (s.host.clone(), s.port, s.user.clone()))
    };
    saved.host == next.host
        && saved.port == next.port
        && saved.user == next.user
        && tunnel(saved) == tunnel(next)
}

/// A passphrase belongs to its key file and is never sent anywhere.
fn same_key(saved: &Profile, next: &Profile) -> bool {
    matches!((&saved.ssh, &next.ssh), (Some(a), Some(b)) if a.key_file == b.key_file)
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
    if profile.ssh.is_none() {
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
) -> Result<()> {
    let password = password_for(&state, &profile, password)?;
    let access = state.access(passphrase_for(&state, &profile, passphrase)?);
    PgSession::connect_with(profile, password, &access)
        .await
        .map(drop)
}

/// Records an SSH host key whose fingerprint the user confirmed.
#[tauri::command]
pub fn trust_host_key(state: State<'_, AppState>, host_key: HostKey) -> Result<()> {
    ssh::trust(&host_key, &state.known_hosts, &state.trusted_hosts())
}

/// `None` keeps the stored password or passphrase; an empty string removes it.
#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    profile: Profile,
    password: Option<String>,
    passphrase: Option<String>,
) -> Result<Profile> {
    let old = match profile.id.as_str() {
        "" => None,
        id => Some(state.store.get(id)?),
    };
    // Moving a connection to another server, user or tunnel forgets its password.
    let password = password.or_else(|| {
        let moved = old.as_ref().is_some_and(|o| !same_destination(o, &profile));
        moved.then(String::new)
    });
    let had_tunnel = old.as_ref().is_some_and(|o| o.ssh.is_some());
    let passphrase = match passphrase {
        _ if profile.ssh.is_none() => had_tunnel.then(String::new),
        Some(typed) => Some(typed),
        None => {
            let replaced = had_tunnel && !old.as_ref().is_some_and(|o| same_key(o, &profile));
            replaced.then(String::new)
        }
    };
    let saved = state.store.save(profile)?;
    if let Some(password) = password {
        store::set_password(&saved.id, &password)?;
    }
    if let Some(passphrase) = passphrase {
        store::set_passphrase(&saved.id, &passphrase)?;
    }
    state.sessions.lock().await.remove(&saved.id);
    Ok(saved)
}

#[tauri::command]
pub async fn duplicate_connection(state: State<'_, AppState>, id: String) -> Result<Profile> {
    let mut profile = state.store.get(&id)?;
    profile.id = String::new();
    profile.name = format!("{} copy", profile.name);
    let saved = state.store.save(profile)?;
    store::set_password(&saved.id, &store::password(&id)?)?;
    if saved.ssh.is_some() {
        store::set_passphrase(&saved.id, &store::passphrase(&id)?)?;
    }
    Ok(saved)
}

#[tauri::command]
pub async fn delete_connection(state: State<'_, AppState>, id: String) -> Result<()> {
    state.sessions.lock().await.remove(&id);
    store::set_password(&id, "")?;
    store::set_passphrase(&id, "")?;
    state.store.remove(&id)
}

#[tauri::command]
/// `database` opens the session on another database of the same server. It
/// replaces the current session only if it connects.
pub async fn connect(
    state: State<'_, AppState>,
    id: String,
    database: Option<String>,
) -> Result<()> {
    let mut profile = state.store.get(&id)?;
    if let Some(database) = database {
        profile.database = database;
    }
    let passphrase = match profile.ssh {
        Some(_) => store::passphrase(&id)?,
        None => String::new(),
    };
    let access = state.access(passphrase);
    let session = PgSession::connect_with(profile, store::password(&id)?, &access).await?;
    state.sessions.lock().await.insert(id, Arc::new(session));
    Ok(())
}

#[tauri::command]
pub async fn disconnect(state: State<'_, AppState>, id: String) -> Result<()> {
    if let Some(session) = state.sessions.lock().await.remove(&id) {
        // Stop a running query; there is nothing to report if none is.
        let _ = session.cancel().await;
    }
    Ok(())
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
pub async fn completion(state: State<'_, AppState>, id: String) -> Result<Vec<TableColumns>> {
    state.session(&id).await?.completion().await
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

#[tauri::command]
pub async fn run_query(
    state: State<'_, AppState>,
    id: String,
    sql: String,
    limit: usize,
    confirmed: bool,
    events: Channel<QueryEvent>,
) -> Result<RunOutcome> {
    let session = state.session(&id).await?;
    if !confirmed {
        let mut risks = Vec::new();
        for risk in guard::analyze(&sql) {
            let rows = match (&risk.kind, &risk.object) {
                (RiskKind::DeleteAll | RiskKind::UpdateAll | RiskKind::Truncate, Some(table)) => {
                    session.estimate_rows(table).await.unwrap_or(None)
                }
                _ => None,
            };
            risks.push(PendingRisk { risk, rows });
        }
        if !risks.is_empty() {
            return Ok(RunOutcome::NeedsConfirmation { risks });
        }
    }
    let mut sink = |event| {
        // Fails only if the window is gone, when there is no one left to tell.
        let _ = events.send(event);
    };
    session
        .execute(&sql, limit.clamp(1, 100_000), &mut sink)
        .await?;
    Ok(RunOutcome::Done)
}

#[tauri::command]
pub async fn cancel_query(state: State<'_, AppState>, id: String) -> Result<()> {
    state.session(&id).await?.cancel().await
}

#[tauri::command]
pub async fn set_writable(state: State<'_, AppState>, id: String, writable: bool) -> Result<()> {
    state.session(&id).await?.set_writable(writable).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{Environment, Ssh, SslMode};

    fn tunneled() -> Profile {
        Profile {
            id: "a".into(),
            name: "shop".into(),
            host: "db.internal".into(),
            port: 5432,
            database: "shop".into(),
            user: "app".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: Some(Ssh {
                host: "bastion".into(),
                port: 22,
                user: "deploy".into(),
                key_file: "~/.ssh/id_ed25519".into(),
            }),
        }
    }

    fn with_ssh(change: impl FnOnce(&mut Ssh)) -> Profile {
        let mut profile = tunneled();
        change(profile.ssh.as_mut().unwrap());
        profile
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
    fn drops_the_password_when_the_tunnel_is_removed() {
        // Arrange
        let next = Profile {
            ssh: None,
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
}
