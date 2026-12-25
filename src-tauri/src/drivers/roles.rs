//! Users, groups or roles, and table privileges, for engines that manage them. The interface
//! sends what it wants changed; the engine writes the statements, keeps them, and
//! runs exactly those when the review is accepted.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use super::{Result, ScriptSink};

/// A password on its way to the server. It cannot be printed or serialized.
#[derive(Clone, Deserialize)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret")
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Role {
    pub name: String,
    pub login: bool,
    pub superuser: bool,
    pub createdb: bool,
    pub createrole: bool,
    pub replication: bool,
    /// -1 means no limit.
    pub connection_limit: i32,
    /// `YYYY-MM-DD`; `None` when it never expires.
    pub valid_until: Option<String>,
    /// Built into the server.
    pub system: bool,
    /// The account this connection signed in with.
    pub current: bool,
    /// Before PostgreSQL 16, whether it has the privileges of its groups.
    pub inherit: bool,
    /// The connection's account may change its attributes.
    pub editable: bool,
    /// It may change the password.
    pub password_editable: bool,
    /// It may add and remove members of this role.
    pub grantable: bool,
    /// Changes when its attributes or memberships do.
    pub version: String,
    /// A role that holds privileges for others. PostgreSQL has none of its own:
    /// there, a role that cannot log in is a group.
    pub group: bool,
    /// Belongs to the whole server (SQL Server logins and server roles).
    pub server: bool,
    /// May open a session (Oracle's `CREATE SESSION`).
    pub connect: bool,
    /// The login a database user signs in with (SQL Server).
    pub mapped: Option<String>,
}

/// `member` belongs to `group`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub group: String,
    pub member: String,
    /// The member has the group's privileges without asking for them.
    pub inherits: bool,
    /// The member may grant the group to others.
    pub admin: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Roles {
    pub roles: Vec<Role>,
    pub memberships: Vec<Membership>,
    pub can_create: bool,
    /// The server has logins apart from the database's users (SQL Server).
    pub logins: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Privilege {
    Select,
    Insert,
    Update,
    Delete,
}

impl Privilege {
    pub const ALL: [Self; 4] = [Self::Select, Self::Insert, Self::Update, Self::Delete];

    pub fn sql(self) -> &'static str {
        match self {
            Self::Select => "SELECT",
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PrivilegeTable {
    pub name: String,
    /// The privileges the connection's account may grant and revoke on it.
    pub grantable: Vec<Privilege>,
}

/// A privilege held directly on a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Grant {
    /// `None` for everyone (`PUBLIC`).
    pub role: Option<String>,
    pub table: String,
    pub privilege: Privilege,
}

#[derive(Debug, Clone, Serialize)]
pub struct Privileges {
    pub version: String,
    pub schema: String,
    pub schemas: Vec<String>,
    pub tables: Vec<PrivilegeTable>,
    pub grants: Vec<Grant>,
    /// Held through a wider grant, or one that says more.
    pub implied: Vec<Implied>,
    /// Refused outright, whatever else grants it (SQL Server's `DENY`).
    pub denied: Vec<Grant>,
}

/// A privilege a role has on tables without the same grant on them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Implied {
    /// `None` for everyone.
    pub role: Option<String>,
    pub privilege: Privilege,
    /// `None` for every table of the schema.
    pub table: Option<String>,
    /// The grant it comes from, as the server writes it.
    pub from: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PrivilegeEdit {
    pub schema: String,
    pub table: String,
    pub privilege: Privilege,
    /// Grant it, or else revoke it.
    pub grant: bool,
}

/// What to change in one role. What is left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoleEdit {
    pub name: String,
    pub create: bool,
    pub login: Option<bool>,
    pub superuser: Option<bool>,
    pub createdb: Option<bool>,
    pub createrole: Option<bool>,
    pub replication: Option<bool>,
    pub connection_limit: Option<i32>,
    /// Empty removes the expiry.
    pub valid_until: Option<String>,
    pub password: Option<Secret>,
    pub add_groups: Vec<String>,
    pub remove_groups: Vec<String>,
    pub privileges: Vec<PrivilegeEdit>,
    /// Of a new role: it is a group, not an account.
    pub group: bool,
    /// Of a new role: it belongs to the whole server.
    pub server: bool,
    pub connect: Option<bool>,
    /// Of a new database user: the login it signs in with.
    pub login_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequest {
    /// The `version` of each existing role the edits touch, as they were made on.
    pub versions: BTreeMap<String, String>,
    /// The `version` of each schema whose privileges were edited.
    #[serde(default)]
    pub schema_versions: BTreeMap<String, String>,
    pub edits: Vec<RoleEdit>,
}

/// What would run, with passwords masked.
#[derive(Debug, Clone, Serialize)]
pub struct Review {
    /// Names these statements to `apply`; `None` when they cannot be run yet.
    pub token: Option<String>,
    pub statements: Vec<String>,
    /// Other databases where a role to delete still owns something.
    pub elsewhere: Vec<String>,
    /// Objects a user to delete owns, which deleting it would take along (Oracle).
    pub owns: u32,
    /// The statements run in one transaction: all of them or none.
    pub atomic: bool,
}

#[async_trait]
pub trait RoleStore: Send + Sync {
    async fn list(&self) -> Result<Roles>;
    async fn privileges(&self, schema: &str) -> Result<Privileges>;
    /// Writes the statements of the edits and keeps them for `apply`. Nothing runs.
    async fn preview(&self, request: ChangeRequest) -> Result<Review>;
    /// The same for deleting a role, giving what it owns to `heir`.
    async fn preview_drop(&self, name: &str, heir: &str) -> Result<Review>;
    /// Runs the statements of a review, in one transaction where the engine can
    /// undo them. Deleting a role also takes its name, as the user typed it.
    async fn apply(&self, token: &str, typed: Option<&str>, sent: ScriptSink<'_>) -> Result<()>;
}
