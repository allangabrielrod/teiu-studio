use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::State;
use tauri::ipc::Channel;
use tokio::sync::Mutex;

use crate::drivers::postgres::PgSession;
use crate::drivers::{
    DbError, ErrorKind, Node, NodeRef, Profile, QueryEvent, Result, Session, TableColumns,
};
use crate::guard::{self, Risk, RiskKind};
use crate::history::{Entry, History};
use crate::store::{self, Store};

pub struct AppState {
    pub store: Store,
    history: History,
    sessions: Mutex<HashMap<String, Arc<dyn Session>>>,
}

impl AppState {
    pub fn new(store: Store, history: History) -> Self {
        Self {
            store,
            history,
            sessions: Default::default(),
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

/// The password to use for `profile`: the typed one, or the stored one. A stored
/// password is only reused for the server and user it was saved for.
fn password_for(state: &AppState, profile: &Profile, typed: Option<String>) -> Result<String> {
    if let Some(password) = typed {
        return Ok(password);
    }
    if profile.id.is_empty() {
        return Ok(String::new());
    }
    let saved = state.store.get(&profile.id)?;
    if saved.host != profile.host || saved.port != profile.port || saved.user != profile.user {
        return Ok(String::new());
    }
    store::password(&profile.id)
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
) -> Result<()> {
    let password = password_for(&state, &profile, password)?;
    PgSession::connect(profile, password).await.map(drop)
}

/// `password: None` keeps the stored password; an empty string removes it.
#[tauri::command]
pub async fn save_connection(
    state: State<'_, AppState>,
    profile: Profile,
    password: Option<String>,
) -> Result<Profile> {
    // Moving a connection to another server or user forgets its old password.
    let password = match password {
        Some(typed) => Some(typed),
        None if profile.id.is_empty() => None,
        None => {
            let old = state.store.get(&profile.id)?;
            let moved =
                old.host != profile.host || old.port != profile.port || old.user != profile.user;
            moved.then(String::new)
        }
    };
    let saved = state.store.save(profile)?;
    if let Some(password) = password {
        store::set_password(&saved.id, &password)?;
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
    Ok(saved)
}

#[tauri::command]
pub async fn delete_connection(state: State<'_, AppState>, id: String) -> Result<()> {
    state.sessions.lock().await.remove(&id);
    store::set_password(&id, "")?;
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
    let session = PgSession::connect(profile, store::password(&id)?).await?;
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
    let connection_name = state.store.get(&id)?.name;
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let clock = Instant::now();
    let result = session
        .execute(&sql, limit.clamp(1, 100_000), &mut sink)
        .await;
    let entry = Entry {
        id: String::new(),
        connection_id: id,
        connection_name,
        sql,
        started_at,
        duration_ms: clock.elapsed().as_millis() as u64,
    };
    // The query has already run: failing to remember it must not hide its outcome.
    let _ = state.history.record_run(entry, &result);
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
pub async fn cancel_query(state: State<'_, AppState>, id: String) -> Result<()> {
    state.session(&id).await?.cancel().await
}

#[tauri::command]
pub async fn set_writable(state: State<'_, AppState>, id: String, writable: bool) -> Result<()> {
    state.session(&id).await?.set_writable(writable).await
}
