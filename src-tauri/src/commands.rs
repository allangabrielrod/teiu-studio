use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{Mutex, oneshot, watch};

use crate::drivers::postgres::PgSession;
use crate::drivers::{
    Change, ColumnDefinition, DbError, ErrorKind, Node, NodeRef, Profile, QueryEvent, Result,
    SchemaDiagram, Session, TableColumns, TableData, TableRef, TableStructure,
};
use crate::export::{self, ExportOptions, ExportSource};
use crate::guard::{self, Risk, RiskKind};
use crate::history::{Entry, History};
use crate::saved::{Library, SavedQueries, SavedQuery};
use crate::store::{self, Store};

pub struct AppState {
    pub store: Store,
    history: History,
    sessions: Mutex<HashMap<String, Arc<dyn Session>>>,
    /// Stops the export that is writing a file, if there is one.
    export: Mutex<Option<watch::Sender<bool>>>,
}

impl AppState {
    pub fn new(store: Store, history: History) -> Self {
        Self {
            store,
            history,
            sessions: Default::default(),
            export: Default::default(),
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

/// The destructive statements of a script, to be confirmed before it runs.
async fn pending_risks(session: &dyn Session, sql: &str) -> Vec<PendingRisk> {
    let mut risks = Vec::new();
    for risk in guard::analyze(sql) {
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

/// `EXPLAIN ANALYZE` executes the statement, so it passes the same checks as Run.
async fn explain_checked(
    session: &dyn Session,
    sql: &str,
    confirmed: bool,
) -> Result<ExplainOutcome> {
    if guard::statement_count(sql).is_some_and(|count| count != 1) {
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
    let plan = session.explain(sql).await?;
    Ok(ExplainOutcome::Done { plan })
}

#[tauri::command]
pub async fn explain_query(
    state: State<'_, AppState>,
    id: String,
    sql: String,
    confirmed: bool,
) -> Result<ExplainOutcome> {
    let session = state.session(&id).await?;
    explain_checked(session.as_ref(), &sql, confirmed).await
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
        let risks = pending_risks(session.as_ref(), &sql).await;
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
    if let Ok(profile) = state.store.get(&query.connection_id) {
        query.connection_name = profile.name;
    }
    saved.save(query)
}

#[tauri::command]
pub fn create_folder(saved: State<'_, SavedQueries>, name: String) -> Result<()> {
    saved.create_folder(&name)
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
pub async fn cancel_query(state: State<'_, AppState>, id: String) -> Result<()> {
    state.session(&id).await?.cancel().await
}

#[tauri::command]
pub async fn set_writable(state: State<'_, AppState>, id: String, writable: bool) -> Result<()> {
    state.session(&id).await?.set_writable(writable).await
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
    options: ExportOptions,
    started: Channel<bool>,
) -> Result<Option<Exported>> {
    // Rows already on screen can be saved after the session is gone.
    let session = match source {
        ExportSource::Table { .. } => Some(state.session(&id).await?),
        ExportSource::Results { .. } => None,
    };
    let (chosen, choice) = oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(source.file_name(options.format))
        .add_filter(options.format.label(), &[options.format.extension()])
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

#[tauri::command]
pub async fn table_rows(
    state: State<'_, AppState>,
    id: String,
    table: TableRef,
    filter: String,
    limit: usize,
) -> Result<TableData> {
    let session = state.session(&id).await?;
    session
        .table_rows(&table, &filter, limit.clamp(1, 100_000))
        .await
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
    state
        .session(&id)
        .await?
        .apply_changes(&table, &changes)
        .await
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
    state.session(&id).await?.add_column(&table, &column).await
}

/// Needs the database from dev/docker-compose.yml.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{Environment, SslMode};

    /// A session with a temporary table of one row, gone when the session closes.
    async fn session_with_table() -> PgSession {
        let profile = Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: "127.0.0.1".into(),
            port: 55432,
            database: "shop_dev".into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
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

    #[tokio::test]
    async fn explaining_a_destructive_statement_asks_before_running_it() {
        // Arrange
        let session = session_with_table().await;

        // Act
        let outcome = explain_checked(&session, "DELETE FROM planned", false).await;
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
        let outcome = explain_checked(&session, sql, false).await;
        let left = rows_left(&session).await;

        // Assert
        assert!(matches!(
            outcome,
            Ok(ExplainOutcome::NeedsConfirmation { .. })
        ));
        assert_eq!(left, 1);
    }

    #[tokio::test]
    async fn a_confirmed_statement_is_executed() {
        // Arrange
        let session = session_with_table().await;

        // Act
        explain_checked(&session, "DELETE FROM planned", true)
            .await
            .unwrap();
        let left = rows_left(&session).await;

        // Assert
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn a_script_with_two_statements_is_refused_without_running() {
        // Arrange
        let session = session_with_table().await;

        // Act
        let outcome = explain_checked(&session, "SELECT 1; DELETE FROM planned", true).await;
        let left = rows_left(&session).await;

        // Assert
        assert!(outcome.is_err());
        assert_eq!(left, 1);
    }
}
