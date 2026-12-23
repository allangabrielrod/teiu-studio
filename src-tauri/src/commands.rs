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
use crate::drivers::postgres::PgSession;
use crate::drivers::{
    Change, ColumnDefinition, DbError, ErrorKind, Node, NodeRef, Profile, QueryEvent, Result,
    SchemaDiagram, Session, StatsSnapshot, TableColumns, TableData, TableRef, TableStructure,
};
use crate::export::{self, ExportOptions, ExportSource};
use crate::guard::{self, Risk, RiskKind};
use crate::history::{Entry, History};
use crate::import::{self, Format, ImportData, Imported};
use crate::saved::{Library, SavedQueries, SavedQuery};
use crate::store::{self, Store};

pub struct AppState {
    pub store: Store,
    history: History,
    sessions: Mutex<HashMap<String, Arc<dyn Session>>>,
    /// Stops the export that is writing a file, if there is one.
    export: Mutex<Option<watch::Sender<bool>>>,
    /// The files chosen or dropped to be imported, by the token the interface has.
    files: std::sync::Mutex<HashMap<String, Picked>>,
    /// Stops the import that is running, if there is one.
    import: Mutex<Option<watch::Sender<bool>>>,
}

impl AppState {
    pub fn new(store: Store, history: History) -> Self {
        Self {
            store,
            history,
            sessions: Default::default(),
            export: Default::default(),
            files: Default::default(),
            import: Default::default(),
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

    pub(crate) async fn session(&self, id: &str) -> Result<Arc<dyn Session>> {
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
pub async fn delete_connection(
    state: State<'_, AppState>,
    backups: State<'_, BackupState>,
    id: String,
) -> Result<()> {
    backups.forget(&id)?;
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

/// Returns whether the connection was closed.
#[tauri::command]
pub async fn disconnect_if_idle(state: State<'_, AppState>, id: String) -> Result<bool> {
    Ok(state.close_if_idle(&id).await)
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
    with_rows(session, guard::analyze(sql)).await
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
    timeout: Option<u32>,
) -> Result<ExplainOutcome> {
    let session = state.session(&id).await?;
    session.set_query_timeout(timeout).await?;
    explain_checked(session.as_ref(), &sql, confirmed).await
}

#[tauri::command]
pub async fn run_query(
    state: State<'_, AppState>,
    id: String,
    sql: String,
    limit: usize,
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

struct Picked {
    path: PathBuf,
    /// The script that is waiting for confirmation, and the session it was
    /// checked for. What was checked is what runs, even if the file changes.
    review: Option<(Arc<dyn Session>, String)>,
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
        .add_filter("CSV, JSON, SQL", &["csv", "json", "sql"])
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
}

const LISTED_RISKS: usize = 20;
const LISTED_CHARS: usize = 20_000;

/// The same check as Run makes, on each statement of the file.
async fn script_risks(
    session: &dyn Session,
    statements: &[import::Statement],
) -> Option<ImportRisks> {
    let mut risky = Vec::new();
    let mut found = Vec::new();
    for statement in statements {
        let risks = guard::analyze(&statement.sql);
        if !risks.is_empty() {
            risky.push(format!("{};", statement.sql));
            found.extend(risks);
        }
    }
    if found.is_empty() {
        return None;
    }
    let more = found.len().saturating_sub(LISTED_RISKS);
    found.truncate(LISTED_RISKS);
    let risks = with_rows(session, found).await;
    let mut sql = risky.join("\n");
    if let Some((end, _)) = sql.char_indices().nth(LISTED_CHARS) {
        sql.truncate(end);
        sql.push('…');
    }
    Some(ImportRisks { risks, more, sql })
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
    let (path, review) = {
        let mut files = state.files.lock().unwrap_or_else(|e| e.into_inner());
        let picked = files
            .get_mut(token)
            .ok_or_else(|| DbError::other("Choose the file again"))?;
        (picked.path.clone(), picked.review.take())
    };
    let reviewed = review
        .filter(|(on, _)| confirmed && Arc::ptr_eq(on, &session))
        .map(|(_, text)| text);
    let confirmed = reviewed.is_some();
    let text = match reviewed {
        Some(text) => text,
        None => import::read_text(&path)?,
    };
    let format = Format::of(&path);
    let data = if format == Some(Format::Sql) {
        let statements = import::split(&text);
        import::refuse(&statements)?;
        if !confirmed && let Some(risks) = script_risks(session.as_ref(), &statements).await {
            let mut files = state.files.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(picked) = files.get_mut(token) {
                picked.review = Some((session, text));
            }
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
    use crate::history::History;
    use crate::store::Store;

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
            let state = AppState::new(Store::new(dir.clone()), History::new(dir.clone()));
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

    /// A state holding `session` as the connection `a`.
    async fn connected(session: PgSession) -> AppState {
        let dir = std::env::temp_dir();
        let state = AppState::new(Store::new(dir.clone()), History::new(dir));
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
}
