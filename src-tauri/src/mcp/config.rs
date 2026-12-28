//! Which assistant may do what, and where that is kept: `mcp.json` in the app's
//! folder. Everything is off and denied until the user says otherwise. Only the
//! app writes the file; `teiu-studio mcp` reads it again on every call, so a
//! change or a revocation applies at once.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::drivers::{DbError, Engine, Environment, Result};
use crate::json_file;

/// The environment variable that carries an assistant's token.
pub const TOKEN_VARIABLE: &str = "TEIU_MCP_TOKEN";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    DescribeSchema,
    SampleRows,
    ErDiagram,
    RunRead,
    RunWrite,
    SavedQueries,
    SaveQuery,
    History,
    Explain,
    Profile,
    Export,
    Import,
    ListBackups,
    Backup,
    Restore,
}

pub const TOOLS: [Tool; 15] = [
    Tool::DescribeSchema,
    Tool::SampleRows,
    Tool::ErDiagram,
    Tool::RunRead,
    Tool::RunWrite,
    Tool::SavedQueries,
    Tool::SaveQuery,
    Tool::History,
    Tool::Explain,
    Tool::Profile,
    Tool::Export,
    Tool::Import,
    Tool::ListBackups,
    Tool::Backup,
    Tool::Restore,
];

pub const ENGINES: [Engine; 7] = [
    Engine::Postgres,
    Engine::Mysql,
    Engine::SqlServer,
    Engine::Oracle,
    Engine::MongoDb,
    Engine::Redis,
    Engine::Cassandra,
];

impl Tool {
    /// The name assistants call it by.
    pub fn name(self) -> &'static str {
        match self {
            Self::DescribeSchema => "describe_schema",
            Self::SampleRows => "sample_rows",
            Self::ErDiagram => "er_diagram",
            Self::RunRead => "run_read",
            Self::RunWrite => "run_write",
            Self::SavedQueries => "saved_queries",
            Self::SaveQuery => "save_query",
            Self::History => "history",
            Self::Explain => "explain",
            Self::Profile => "profile",
            Self::Export => "export",
            Self::Import => "import",
            Self::ListBackups => "list_backups",
            Self::Backup => "backup",
            Self::Restore => "restore",
        }
    }

    /// Whether it changes data: on production it is given only once confirmed.
    pub fn changes_data(self) -> bool {
        matches!(self, Self::RunWrite | Self::Import | Self::Restore)
    }

    /// Whether the tool means anything for an engine: whether the app does the
    /// same there. SQL Server's backups are files of the server's own disk,
    /// which cannot be kept from changing after an approval, so they are not
    /// restored by an assistant.
    pub fn applies_to(self, engine: Engine) -> bool {
        use Engine::*;
        match self {
            Self::ErDiagram => !matches!(engine, MongoDb | Redis),
            Self::Explain => engine != Redis,
            Self::Profile => engine != Cassandra,
            Self::ListBackups | Self::Backup => {
                matches!(engine, Postgres | Mysql | SqlServer | MongoDb)
            }
            Self::Restore => matches!(engine, Postgres | Mysql | MongoDb),
            _ => true,
        }
    }

    /// Why hidden columns take the tool away: what it gives cannot be cleaned.
    pub fn refuses_hidden_columns(self) -> bool {
        matches!(self, Self::Explain | Self::Backup | Self::Restore)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    #[default]
    Off,
    Ask,
    Allow,
}

/// What happens to `DELETE`, `DROP` and `TRUNCATE`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Destructive {
    #[default]
    Block,
    Ask,
    /// Runs like any other statement, as the tool's own level says.
    Allow,
}

pub const ROW_LIMITS: [u16; 3] = [100, 500, 1000];
pub const TIMEOUTS: [u16; 3] = [30, 10, 60];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Limits {
    pub destructive: Destructive,
    /// Rows of one result: 100, 500 or 1000. `None` sets no limit.
    pub rows: Option<u16>,
    /// 30, 10 or 60. `None` sets no limit.
    pub timeout_seconds: Option<u16>,
    /// `table.column` or `*.column`.
    pub hidden_columns: Vec<String>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            destructive: Destructive::Block,
            rows: Some(ROW_LIMITS[0]),
            timeout_seconds: Some(TIMEOUTS[0]),
            hidden_columns: Vec::new(),
        }
    }
}

/// What one assistant may do on one connection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Grant {
    /// The connection's switch. Off keeps the rest, unused.
    pub allowed: bool,
    pub tools: BTreeMap<Tool, Access>,
    pub limits: Limits,
    /// The user typed the connection's name to let this assistant change data
    /// on production. Without it a tool that writes is off there, so a
    /// connection moved to production does not keep what it had.
    pub production_writes: bool,
}

impl Grant {
    /// What the grant really gives for a tool on this connection.
    pub fn access(&self, tool: Tool, engine: Engine, environment: Environment) -> Access {
        if !self.allowed || !tool.applies_to(engine) {
            return Access::Off;
        }
        if self.withholds(tool, environment) {
            return Access::Off;
        }
        self.tools.get(&tool).copied().unwrap_or_default()
    }

    /// Whether the tool would change production without that being confirmed.
    fn withholds(&self, tool: Tool, environment: Environment) -> bool {
        tool.changes_data() && environment == Environment::Production && !self.production_writes
    }

    /// The grant as it may be saved for a connection, or why it may not.
    pub fn checked(mut self, engine: Engine, environment: Environment) -> Result<Self> {
        if self
            .limits
            .rows
            .is_some_and(|rows| !ROW_LIMITS.contains(&rows))
        {
            return Err(DbError::other("The row limit must be 100, 500 or 1000"));
        }
        if self
            .limits
            .timeout_seconds
            .is_some_and(|seconds| !TIMEOUTS.contains(&seconds))
        {
            return Err(DbError::other("The timeout must be 10, 30 or 60 seconds"));
        }
        let mut hidden = Vec::new();
        for pattern in &self.limits.hidden_columns {
            let pattern = pattern.trim();
            if pattern.is_empty() {
                continue;
            }
            hidden.push(hidden_pattern(pattern)?);
        }
        hidden.sort();
        hidden.dedup();
        self.limits.hidden_columns = hidden;
        self.production_writes &= environment == Environment::Production;
        // Removing without asking is confirmed together with writing.
        if environment == Environment::Production
            && !self.production_writes
            && self.limits.destructive == Destructive::Allow
        {
            self.limits.destructive = Destructive::Ask;
        }
        let withheld: Vec<Tool> = self
            .tools
            .keys()
            .copied()
            .filter(|&tool| !tool.applies_to(engine) || self.withholds(tool, environment))
            .collect();
        for tool in withheld {
            self.tools.insert(tool, Access::Off);
        }
        Ok(self)
    }
}

/// `column`, `*.column` or `table.column`, written as the last two.
fn hidden_pattern(pattern: &str) -> Result<String> {
    let (table, column) = pattern.rsplit_once('.').unwrap_or(("*", pattern));
    let plain =
        |part: &str| !part.is_empty() && !part.contains(['*', '.', ' ', '\'', '"', '`', '[', ']']);
    if (table == "*" || plain(table)) && plain(column) {
        Ok(format!("{table}.{column}"))
    } else {
        Err(
            DbError::other("Write a hidden column as table.column or *.column, not {0}")
                .arg(pattern),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    None,
    Schema,
    Read,
    Write,
}

/// The tools a preset sets on a connection of this engine.
pub fn preset(preset: Preset, engine: Engine) -> BTreeMap<Tool, Access> {
    use Tool::*;
    let schema: &[Tool] = &[DescribeSchema, ErDiagram];
    let read: &[Tool] = &[SampleRows, RunRead, SavedQueries, Explain, ListBackups];
    let write: &[Tool] = &[RunWrite, SaveQuery];
    let (allowed, asked): (Vec<Tool>, &[Tool]) = match preset {
        Preset::None => (Vec::new(), &[]),
        Preset::Schema => (schema.to_vec(), &[]),
        Preset::Read => ([schema, read].concat(), &[]),
        Preset::Write => ([schema, read].concat(), write),
    };
    TOOLS
        .into_iter()
        .map(|tool| {
            let access = if !tool.applies_to(engine) {
                Access::Off
            } else if allowed.contains(&tool) {
                Access::Allow
            } else if asked.contains(&tool) {
                Access::Ask
            } else {
                Access::Off
            };
            (tool, access)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Assistant {
    pub id: String,
    pub name: String,
    /// SHA-256 of its token. The token itself is not kept.
    pub token_hash: String,
    /// Milliseconds since the Unix epoch.
    pub created_at: u64,
    /// By connection id.
    #[serde(default)]
    pub grants: BTreeMap<String, Grant>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// The server's switch.
    pub enabled: bool,
    pub assistants: Vec<Assistant>,
}

pub fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 244 random bits from the system.
pub fn random_secret() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

impl Config {
    /// The assistant a token belongs to.
    pub fn authenticate(&self, token: &str) -> Option<&Assistant> {
        if token.is_empty() {
            return None;
        }
        let hash = hash(token);
        self.assistants.iter().find(|a| a.token_hash == hash)
    }

    /// Adds an assistant and returns it with its token, which is not kept.
    pub fn add_assistant(&mut self, name: &str) -> Result<(Assistant, String)> {
        let name = name.trim();
        if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
            return Err(DbError::other(
                "Give the assistant a name of up to 80 characters",
            ));
        }
        if self.assistants.iter().any(|a| a.name == name) {
            return Err(DbError::other(
                "There is already an assistant with this name",
            ));
        }
        let token = format!("teiu_{}", random_secret());
        let assistant = Assistant {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_owned(),
            token_hash: hash(&token),
            created_at: now_millis(),
            grants: BTreeMap::new(),
        };
        self.assistants.push(assistant.clone());
        Ok((assistant, token))
    }

    pub fn assistant_mut(&mut self, id: &str) -> Result<&mut Assistant> {
        self.assistants
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| DbError::other("Unknown assistant"))
    }

    /// Replaces an assistant's token; the old one stops working.
    pub fn rotate_token(&mut self, id: &str) -> Result<(Assistant, String)> {
        let token = format!("teiu_{}", random_secret());
        let assistant = self.assistant_mut(id)?;
        assistant.token_hash = hash(&token);
        Ok((assistant.clone(), token))
    }

    /// Takes away what every assistant was given on a connection.
    pub fn forget_connection(&mut self, connection: &str) -> bool {
        let mut changed = false;
        for assistant in &mut self.assistants {
            changed |= assistant.grants.remove(connection).is_some();
        }
        changed
    }
}

/// The app's folder, the one Tauri calls the configuration folder.
pub fn app_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|dir| dir.join("studio.teiu.app"))
}

fn path(dir: &Path) -> PathBuf {
    dir.join("mcp.json")
}

/// A file that does not exist yet is the closed default. One that cannot be
/// read is an error, and nothing is allowed.
pub fn load(dir: &Path) -> Result<Config> {
    Ok(json_file::read::<Config>(&path(dir))?
        .into_iter()
        .next()
        .unwrap_or_default())
}

pub fn save(dir: &Path, config: &Config) -> Result<()> {
    json_file::write(&path(dir), std::slice::from_ref(config))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(tool: Tool, access: Access) -> Grant {
        Grant {
            allowed: true,
            tools: BTreeMap::from([(tool, access)]),
            limits: Limits::default(),
            production_writes: false,
        }
    }

    #[test]
    fn starts_with_the_server_off_and_no_assistant() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("teiu-mcp-{}", uuid::Uuid::new_v4()));

        // Act
        let config = load(&dir).unwrap();

        // Assert
        assert_eq!(config, Config::default());
    }

    #[test]
    fn offers_to_restore_only_what_can_be_restored_from_a_private_copy() {
        // Act
        let engines: Vec<Engine> = [
            Engine::Postgres,
            Engine::Mysql,
            Engine::SqlServer,
            Engine::Oracle,
            Engine::MongoDb,
            Engine::Redis,
            Engine::Cassandra,
        ]
        .into_iter()
        .filter(|&engine| Tool::Restore.applies_to(engine))
        .collect();

        // Assert
        assert_eq!(engines, [Engine::Postgres, Engine::Mysql, Engine::MongoDb]);
    }

    #[test]
    fn gives_nothing_for_a_tool_that_was_not_set() {
        // Arrange
        let grant = Grant {
            allowed: true,
            ..Grant::default()
        };

        // Act
        let access = grant.access(Tool::RunRead, Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(access, Access::Off);
    }

    #[test]
    fn gives_nothing_while_the_connection_is_not_allowed() {
        // Arrange
        let grant = Grant {
            allowed: false,
            ..grant(Tool::RunRead, Access::Allow)
        };

        // Act
        let access = grant.access(Tool::RunRead, Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(access, Access::Off);
    }

    #[test]
    fn allows_a_write_tool_without_asking() {
        // Arrange
        let grant = grant(Tool::RunWrite, Access::Allow);

        // Act
        let access = grant.access(Tool::RunWrite, Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(access, Access::Allow);
    }

    #[test]
    fn gives_no_write_tool_on_production_before_it_is_confirmed() {
        // Arrange
        let grant = grant(Tool::Restore, Access::Ask);

        // Act
        let access = grant.access(Tool::Restore, Engine::Postgres, Environment::Production);

        // Assert
        assert_eq!(access, Access::Off);
    }

    #[test]
    fn gives_a_write_tool_on_production_once_confirmed() {
        // Arrange
        let grant = Grant {
            production_writes: true,
            ..grant(Tool::RunWrite, Access::Allow)
        };

        // Act
        let access = grant.access(Tool::RunWrite, Engine::Postgres, Environment::Production);

        // Assert
        assert_eq!(access, Access::Allow);
    }

    #[test]
    fn forgets_the_production_confirmation_outside_production() {
        // Arrange
        let grant = Grant {
            production_writes: true,
            ..grant(Tool::RunWrite, Access::Allow)
        };

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert!(!saved.unwrap().production_writes);
    }

    #[test]
    fn asks_about_removing_data_on_production_until_it_is_confirmed() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.destructive = Destructive::Allow;

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Production);

        // Assert
        assert_eq!(saved.unwrap().limits.destructive, Destructive::Ask);
    }

    #[test]
    fn saves_an_unconfirmed_write_tool_on_production_as_off() {
        // Arrange
        let grant = grant(Tool::Import, Access::Ask);

        // Act
        let saved = grant
            .checked(Engine::Postgres, Environment::Production)
            .unwrap();

        // Assert
        assert_eq!(saved.tools[&Tool::Import], Access::Off);
    }

    #[test]
    fn refuses_a_row_limit_that_is_not_offered() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.rows = Some(5000);

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert!(saved.is_err());
    }

    #[test]
    fn saves_a_grant_without_a_row_limit() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.rows = None;

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(saved.unwrap().limits.rows, None);
    }

    #[test]
    fn saves_a_grant_without_a_time_limit() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.timeout_seconds = None;

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(saved.unwrap().limits.timeout_seconds, None);
    }

    #[test]
    fn writes_a_hidden_column_alone_as_hidden_in_every_table() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.hidden_columns = vec![" password_hash ".into()];

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert_eq!(saved.unwrap().limits.hidden_columns, ["*.password_hash"]);
    }

    #[test]
    fn refuses_a_hidden_column_with_a_wildcard_inside() {
        // Arrange
        let mut grant = Grant::default();
        grant.limits.hidden_columns = vec!["*.pass*".into()];

        // Act
        let saved = grant.checked(Engine::Postgres, Environment::Development);

        // Assert
        assert!(saved.is_err());
    }

    #[test]
    fn sets_the_write_tools_of_the_write_preset_to_ask() {
        // Act
        let tools = preset(Preset::Write, Engine::Mysql);

        // Assert
        assert_eq!(tools[&Tool::RunWrite], Access::Ask);
    }

    #[test]
    fn leaves_the_diagram_off_for_redis() {
        // Act
        let tools = preset(Preset::Read, Engine::Redis);

        // Assert
        assert_eq!(tools[&Tool::ErDiagram], Access::Off);
    }

    #[test]
    fn knows_an_assistant_by_its_token() {
        // Arrange
        let mut config = Config::default();
        let (added, token) = config.add_assistant("Claude").unwrap();

        // Act
        let found = config.authenticate(&token);

        // Assert
        assert_eq!(found.map(|a| &a.id), Some(&added.id));
    }

    #[test]
    fn keeps_no_token_in_the_file() {
        // Arrange
        let dir = std::env::temp_dir().join(format!("teiu-mcp-{}", uuid::Uuid::new_v4()));
        let mut config = Config::default();
        let (_, token) = config.add_assistant("Claude").unwrap();

        // Act
        save(&dir, &config).unwrap();

        // Assert
        let file = std::fs::read_to_string(path(&dir)).unwrap();
        assert!(!file.contains(token.trim_start_matches("teiu_")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stops_knowing_a_token_that_was_replaced() {
        // Arrange
        let mut config = Config::default();
        let (added, token) = config.add_assistant("Claude").unwrap();
        config.rotate_token(&added.id).unwrap();

        // Act
        let found = config.authenticate(&token);

        // Assert
        assert!(found.is_none());
    }

    #[test]
    fn uses_the_folder_tauri_calls_the_configuration_folder() {
        // Arrange
        let tauri: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();

        // Act
        let dir = app_dir().unwrap();

        // Assert
        assert!(dir.ends_with(tauri["identifier"].as_str().unwrap()));
    }
}
