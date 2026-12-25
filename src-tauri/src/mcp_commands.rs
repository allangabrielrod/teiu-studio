//! What the AI access screen and the approval dialog call. The permissions live
//! in `mcp.json`; this is the only writer of it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::commands::AppState;
use crate::drivers::{Engine, Result};
use crate::mcp::activity::{self, Entry};
use crate::mcp::bridge::{self, Approval, Approvals, Frontend};
use crate::mcp::config::{
    self, Access, Assistant, Config, ENGINES, Grant, Preset, TOKEN_VARIABLE, TOOLS, Tool,
};

const APPROVAL: &str = "mcp://approval";
const CLOSED: &str = "mcp://approval-closed";
/// Entries of the log sent at once.
const MAX_ENTRIES: usize = 1_000;

pub struct McpState {
    dir: PathBuf,
    /// Two changes at once must not lose one.
    writing: Mutex<()>,
    approvals: Arc<Approvals>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantInfo {
    id: String,
    name: String,
    created_at: u64,
    /// By connection id.
    grants: BTreeMap<String, Grant>,
}

/// The hash of the token stays on this side.
impl From<Assistant> for AssistantInfo {
    fn from(assistant: Assistant) -> Self {
        Self {
            id: assistant.id,
            name: assistant.name,
            created_at: assistant.created_at,
            grants: assistant.grants,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    tool: Tool,
    changes_data: bool,
    /// Whether assistants can call it yet.
    available: bool,
    engines: Vec<Engine>,
}

/// What keeps a read from writing.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadGuard {
    /// The database's read-only session.
    Session,
    /// The app's list of what only reads: a user that cannot write is advised.
    App,
    /// The session from Oracle 23, the app's list before.
    Depends,
}

fn read_guard(engine: Engine) -> ReadGuard {
    match engine {
        Engine::Postgres | Engine::Mysql => ReadGuard::Session,
        Engine::Oracle => ReadGuard::Depends,
        Engine::SqlServer | Engine::MongoDb | Engine::Redis | Engine::Cassandra => ReadGuard::App,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    enabled: bool,
    assistants: Vec<AssistantInfo>,
    tools: Vec<ToolInfo>,
    /// Keyed by the engine as the interface names it, such as `postgres`.
    read_guards: BTreeMap<Engine, ReadGuard>,
}

/// An assistant and what to paste into it. The token is in the text and nowhere
/// else: it cannot be shown again.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NewToken {
    assistant: AssistantInfo,
    config: String,
}

/// The entry for the assistant's list of MCP servers.
fn snippet(program: &str, token: &str) -> String {
    let server = serde_json::json!({ "mcpServers": { "teiu": {
        "command": program,
        "args": ["mcp"],
        "env": { TOKEN_VARIABLE: token },
    }}});
    format!("{server:#}")
}

/// The file an assistant starts.
fn program() -> String {
    // An AppImage runs from a mount that is gone once it closes.
    std::env::var("APPIMAGE").ok().unwrap_or_else(|| {
        std::env::current_exe()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_else(|_| "teiu-studio".into())
    })
}

fn new_token((assistant, token): (Assistant, String)) -> NewToken {
    NewToken {
        assistant: assistant.into(),
        config: snippet(&program(), &token),
    }
}

impl McpState {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            writing: Mutex::new(()),
            approvals: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.writing.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Config) -> Result<T>) -> Result<T> {
        let _writing = self.lock();
        let mut config = config::load(&self.dir)?;
        let result = change(&mut config)?;
        config::save(&self.dir, &config)?;
        Ok(result)
    }

    fn overview(&self) -> Result<Overview> {
        let config = config::load(&self.dir)?;
        Ok(Overview {
            enabled: config.enabled,
            assistants: config.assistants.into_iter().map(Into::into).collect(),
            tools: TOOLS
                .into_iter()
                .map(|tool| ToolInfo {
                    tool,
                    changes_data: tool.changes_data(),
                    available: true,
                    engines: ENGINES
                        .into_iter()
                        .filter(|&e| tool.applies_to(e))
                        .collect(),
                })
                .collect(),
            read_guards: ENGINES.into_iter().map(|e| (e, read_guard(e))).collect(),
        })
    }

    /// Takes away what every assistant may do on a connection, since it is gone
    /// or now leads somewhere else.
    pub fn forget_connection(&self, connection: &str) -> Result<()> {
        let _writing = self.lock();
        let mut config = config::load(&self.dir)?;
        if config.forget_connection(connection) {
            config::save(&self.dir, &config)?;
        }
        Ok(())
    }

    fn set_grant(
        &self,
        assistant: &str,
        connection: &str,
        engine: Engine,
        environment: crate::drivers::Environment,
        grant: Grant,
    ) -> Result<Grant> {
        let grant = grant.checked(engine, environment)?;
        self.change(|config| {
            config
                .assistant_mut(assistant)?
                .grants
                .insert(connection.to_owned(), grant.clone());
            Ok(grant)
        })
    }
}

#[tauri::command]
pub fn mcp_state(state: State<'_, McpState>) -> Result<Overview> {
    state.overview()
}

#[tauri::command]
pub fn set_mcp_enabled(state: State<'_, McpState>, enabled: bool) -> Result<()> {
    state.change(|config| {
        config.enabled = enabled;
        Ok(())
    })
}

#[tauri::command]
pub fn create_assistant(state: State<'_, McpState>, name: String) -> Result<NewToken> {
    state
        .change(|config| config.add_assistant(&name))
        .map(new_token)
}

/// The token in use stops working.
#[tauri::command]
pub fn rotate_assistant_token(state: State<'_, McpState>, id: String) -> Result<NewToken> {
    state
        .change(|config| config.rotate_token(&id))
        .map(new_token)
}

#[tauri::command]
pub fn delete_assistant(state: State<'_, McpState>, id: String) -> Result<()> {
    state.change(|config| {
        config.assistants.retain(|a| a.id != id);
        Ok(())
    })
}

/// Takes every database away from an assistant, which stays in the list.
#[tauri::command]
pub fn revoke_assistant(state: State<'_, McpState>, id: String) -> Result<()> {
    state.change(|config| {
        config.assistant_mut(&id)?.grants.clear();
        Ok(())
    })
}

/// Returns the grant as saved: what a tool may not be is lowered.
#[tauri::command]
pub fn set_grant(
    state: State<'_, McpState>,
    app: State<'_, AppState>,
    assistant_id: String,
    connection_id: String,
    grant: Grant,
) -> Result<Grant> {
    let profile = app.store.get(&connection_id)?;
    state.set_grant(
        &assistant_id,
        &connection_id,
        profile.engine,
        profile.environment,
        grant,
    )
}

/// The tools of a preset for this connection.
#[tauri::command]
pub fn mcp_preset(
    app: State<'_, AppState>,
    connection_id: String,
    preset: Preset,
) -> Result<BTreeMap<Tool, Access>> {
    let profile = app.store.get(&connection_id)?;
    config::preset(preset, profile.engine, profile.environment)
}

/// The newest first.
#[tauri::command]
pub fn mcp_activity(state: State<'_, McpState>) -> Result<Vec<Entry>> {
    activity::list(&state.dir, MAX_ENTRIES)
}

#[tauri::command]
pub fn clear_mcp_activity(state: State<'_, McpState>) -> Result<()> {
    activity::clear(&state.dir)
}

/// The dialog says it is listening, or no longer. Until it does, everything
/// that asks is denied.
#[tauri::command]
pub fn mcp_approvals_ready(state: State<'_, McpState>, ready: bool) {
    state.approvals.set_ready(ready);
}

#[tauri::command]
pub fn mcp_pending_approvals(state: State<'_, McpState>) -> Vec<Approval> {
    state.approvals.waiting()
}

/// `false` when the request no longer waits, and so did not run by this answer.
#[tauri::command]
pub fn mcp_answer_approval(state: State<'_, McpState>, id: String, allow: bool) -> bool {
    state.approvals.answer(&id, allow)
}

struct Window(AppHandle);

impl Frontend for Window {
    fn visible(&self) -> bool {
        self.0.get_webview_window("main").is_some_and(|window| {
            window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true)
        })
    }

    fn ask(&self, approval: &Approval) {
        // Unheard, the request is denied when its time ends.
        let _ = self.0.emit_to("main", APPROVAL, approval);
    }

    fn closed(&self, id: &str) {
        let _ = self
            .0
            .emit_to("main", CLOSED, serde_json::json!({ "id": id }));
    }
}

/// Sets up the state and listens for the assistants' requests to ask the user.
pub fn start(app: &AppHandle, dir: &Path) {
    let state = McpState::new(dir.to_owned());
    let approvals = state.approvals.clone();
    let window = Arc::new(Window(app.clone()));
    let dir = dir.to_owned();
    app.manage(state);
    tauri::async_runtime::spawn(async move {
        // Without the bridge nothing that asks can run, which is the safe way.
        if let Err(error) = bridge::serve(dir, approvals, window).await {
            eprintln!("teiu-studio: assistants cannot ask for approval: {error}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::Environment;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn state() -> (Folder, McpState, String) {
        let dir = std::env::temp_dir().join(format!("tc-{}", uuid::Uuid::new_v4().simple()));
        let state = McpState::new(dir.clone());
        let id = state
            .change(|config| config.add_assistant("Helper"))
            .unwrap()
            .0
            .id;
        (Folder(dir), state, id)
    }

    fn writes() -> Grant {
        Grant {
            allowed: true,
            tools: BTreeMap::from([(Tool::RunWrite, Access::Allow)]),
            ..Grant::default()
        }
    }

    #[test]
    fn sends_the_interface_no_token_hash() {
        // Arrange
        let (_folder, state, _) = state();

        // Act
        let sent = serde_json::to_string(&state.overview().unwrap()).unwrap();

        // Assert
        assert!(!sent.contains("tokenHash"), "{sent}");
    }

    #[test]
    fn puts_the_token_in_the_environment_of_the_snippet() {
        // Act
        let text = snippet("/Applications/teiu-studio", "teiu_abc");

        // Assert
        let parsed: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            parsed["mcpServers"]["teiu"],
            serde_json::json!({
                "command": "/Applications/teiu-studio",
                "args": ["mcp"],
                "env": { "TEIU_MCP_TOKEN": "teiu_abc" },
            })
        );
    }

    #[test]
    fn saves_a_write_tool_allowed_without_asking_as_ask() {
        // Arrange
        let (_folder, state, id) = state();

        // Act
        let saved = state
            .set_grant(
                &id,
                "c",
                Engine::Postgres,
                Environment::Development,
                writes(),
            )
            .unwrap();

        // Assert
        assert_eq!(saved.tools[&Tool::RunWrite], Access::Ask);
    }

    #[test]
    fn takes_a_forgotten_connection_from_every_assistant() {
        // Arrange
        let (_folder, state, id) = state();
        state
            .set_grant(
                &id,
                "c",
                Engine::Postgres,
                Environment::Development,
                writes(),
            )
            .unwrap();

        // Act
        state.forget_connection("c").unwrap();

        // Assert
        assert!(state.overview().unwrap().assistants[0].grants.is_empty());
    }

    #[test]
    fn says_sql_server_reads_are_guarded_by_the_app() {
        // Act
        let guard = read_guard(Engine::SqlServer);

        // Assert
        assert_eq!(guard, ReadGuard::App);
    }

    #[test]
    fn names_the_read_guards_as_the_interface_names_the_engines() {
        // Arrange
        let (_folder, state, _id) = state();

        // Act
        let overview = serde_json::to_value(state.overview().unwrap()).unwrap();

        // Assert
        assert_eq!(overview["readGuards"]["postgres"], "session");
    }
}
