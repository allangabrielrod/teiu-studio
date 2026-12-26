//! Users and permissions of the engines other than PostgreSQL. What is reviewed is
//! what runs: `preview` keeps the statements in the session and `apply` takes only
//! their token. These engines take a new password in the statement itself, so the
//! statement is masked in everything the interface, the history and the errors see,
//! and a server's own message about it is never passed on.
//!
//! An engine says how to read its accounts and how to write its statements; the
//! checks that protect the data and the connection's own account are here.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use async_trait::async_trait;
use sha2::{Digest, Sha256};

use super::roles::{
    ChangeRequest, Grant, Implied, Membership, Privilege, PrivilegeTable, Privileges, Review, Role,
    RoleEdit, RoleStore, Roles,
};
use super::{DbError, ErrorKind, Result, ScriptSink};

pub(super) const MASKED: &str = "••••••••";

/// Starts the name of what belongs to the whole server, where the database's own
/// users and roles may have the same names (SQL Server).
pub(super) const SERVER: char = '\u{1}';

/// A name as the server has it.
pub(super) fn bare(name: &str) -> &str {
    name.strip_prefix(SERVER).unwrap_or(name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Statement {
    pub sql: String,
    /// As shown and recorded.
    pub masked: String,
}

impl Statement {
    pub fn plain(sql: String) -> Self {
        Self {
            masked: sql.clone(),
            sql,
        }
    }

    /// A statement around a password, which `quote` writes as a literal.
    pub fn secret(
        password: &str,
        quote: impl Fn(&str) -> Result<String>,
        write: impl Fn(&str) -> String,
    ) -> Result<Self> {
        if password.is_empty() || password.contains('\0') {
            return Err(DbError::other("This password cannot be used"));
        }
        Ok(Self {
            sql: write(&quote(password)?),
            masked: write(&quote(MASKED)?),
        })
    }
}

/// `member` belongs to `group`.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub group: String,
    pub member: String,
    pub inherits: bool,
    pub admin: bool,
    /// The member only manages the group, which gives it nothing to lose: the
    /// grant Oracle makes to whoever creates a role.
    pub manages: bool,
}

/// The accounts and roles as the server has them.
#[derive(Debug, Clone, Default)]
pub(super) struct Snapshot {
    pub roles: Vec<Role>,
    pub members: Vec<Member>,
    pub can_create: bool,
    pub logins: bool,
    /// What each database user or role owns, by name (SQL Server).
    pub owned: BTreeMap<String, Vec<String>>,
    /// The roles each account turns on when it signs in (MySQL).
    pub defaults: BTreeMap<String, Vec<String>>,
    /// Every granted role is on without being a default one (MySQL).
    pub all_roles_on: bool,
    /// How many objects each user owns (Oracle).
    pub objects: BTreeMap<String, u32>,
}

impl Snapshot {
    pub fn role(&self, name: &str) -> Option<&Role> {
        self.roles.iter().find(|r| r.name == name)
    }

    pub fn require(&self, name: &str) -> Result<&Role> {
        self.role(name).ok_or_else(stale)
    }

    /// The connection's own accounts and every role they belong to: taking
    /// anything from these takes it from the connection.
    pub fn own(&self) -> HashSet<&str> {
        let mut own: HashSet<&str> = self
            .roles
            .iter()
            .filter(|r| r.current)
            .map(|r| r.name.as_str())
            .collect();
        loop {
            let before = own.len();
            for m in &self.members {
                if !m.manages && own.contains(m.member.as_str()) {
                    own.insert(&m.group);
                }
            }
            if own.len() == before {
                return own;
            }
        }
    }

    /// Sets the version of every role: its attributes and every membership it is in.
    pub fn stamp(mut self) -> Self {
        for i in 0..self.roles.len() {
            let r = &self.roles[i];
            let mut hash = Fingerprint::default();
            hash.add(&[
                &r.name,
                &format!("{}{}{}{}", r.login, r.createrole, r.connect, r.group),
                &r.connection_limit.to_string(),
                r.mapped.as_deref().unwrap_or(""),
            ]);
            for m in &self.members {
                if m.group == r.name || m.member == r.name {
                    hash.add(&[&m.group, &m.member, &format!("{}{}", m.admin, m.inherits)]);
                }
            }
            self.roles[i].version = hash.finish();
        }
        self
    }

    fn unchanged(&self, versions: &BTreeMap<String, String>) -> bool {
        versions
            .iter()
            .all(|(name, version)| self.role(name).map(|r| &r.version) == Some(version))
    }
}

/// A privilege on one column, which revoking on the table also takes.
#[derive(Debug, Clone)]
pub(super) struct ColumnGrant {
    pub role: Option<String>,
    pub table: String,
    pub privilege: Privilege,
    pub column: String,
    pub grantable: bool,
    pub denied: bool,
}

/// The table privileges of one schema.
#[derive(Debug, Clone, Default)]
pub(super) struct Grants {
    pub tables: Vec<PrivilegeTable>,
    pub grants: Vec<Grant>,
    pub implied: Vec<Implied>,
    pub denied: Vec<Grant>,
    pub columns: Vec<ColumnGrant>,
}

impl Grants {
    fn version(&self) -> String {
        let mut hash = Fingerprint::default();
        for table in &self.tables {
            hash.add(&[&table.name]);
        }
        for (kind, grants) in [("g", &self.grants), ("d", &self.denied)] {
            for g in grants {
                let role = g.role.as_deref().unwrap_or("");
                hash.add(&[kind, &g.table, role, g.privilege.sql()]);
            }
        }
        for i in &self.implied {
            let role = i.role.as_deref().unwrap_or("");
            hash.add(&[role, i.privilege.sql(), &i.from]);
        }
        for c in &self.columns {
            let role = c.role.as_deref().unwrap_or("");
            hash.add(&[
                &c.table,
                role,
                c.privilege.sql(),
                &c.column,
                &format!("{}{}", c.grantable, c.denied),
            ]);
        }
        hash.finish()
    }

    fn holds(&self, role: &str, table: &str, privilege: Privilege) -> bool {
        self.grants.iter().any(|g| {
            g.role.as_deref() == Some(role) && g.table == table && g.privilege == privilege
        })
    }
}

#[derive(Default)]
struct Fingerprint(Sha256);

impl Fingerprint {
    /// Names cannot hold NUL, so it separates the parts without ambiguity.
    fn add(&mut self, parts: &[&str]) {
        for part in parts {
            self.0.update(part.as_bytes());
            self.0.update([0]);
        }
        self.0.update([1]);
    }

    fn finish(self) -> String {
        self.0
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

pub(super) fn stale() -> DbError {
    DbError::other("Users or groups changed on the server. Reload them and review again.")
}

fn own_account() -> DbError {
    DbError::other("The account used by this connection cannot lose its rights")
}

fn system_role() -> DbError {
    DbError::other("Roles built into the server cannot be changed")
}

/// The design's rule for new names: it never needs quoting by hand. Oracle folds
/// unquoted names to uppercase, so there it is uppercase.
pub(super) fn check_new_name(name: &str, upper: bool, most: usize) -> Result<()> {
    let letter = |c: char| {
        if upper {
            c.is_ascii_uppercase()
        } else {
            c.is_ascii_lowercase()
        }
    };
    let mut chars = name.chars();
    let valid = chars.next().is_some_and(|c| letter(c) || c == '_')
        && chars.all(|c| letter(c) || c.is_ascii_digit() || c == '_')
        && name.len() <= most;
    if !valid {
        return Err(DbError::other(if upper {
            "Use uppercase letters, numbers and _, starting with a letter."
        } else {
            "Use lowercase letters, numbers and _, starting with a letter."
        }));
    }
    if ["public", "none"]
        .iter()
        .any(|r| name.eq_ignore_ascii_case(r))
    {
        return Err(DbError::other("{0} is a reserved name").arg(name));
    }
    Ok(())
}

/// The statements of some edits, kept apart by when they must run.
#[derive(Debug, Default)]
pub(super) struct Script {
    pub creates: Vec<Statement>,
    pub alters: Vec<Statement>,
    pub leave: Vec<Statement>,
    pub join: Vec<Statement>,
    /// After the memberships, as MySQL's default roles must name what is granted.
    pub after: Vec<Statement>,
    pub revokes: Vec<Statement>,
    pub grants: Vec<Statement>,
}

impl Script {
    fn statements(self) -> Vec<Statement> {
        [
            self.creates,
            self.alters,
            self.leave,
            self.join,
            self.after,
            self.revokes,
            self.grants,
        ]
        .concat()
    }
}

/// The privileges of one table that are granted or revoked together.
pub(super) struct TableChange<'a> {
    pub role: &'a Role,
    pub schema: &'a str,
    pub table: &'a str,
    pub privileges: BTreeSet<Privilege>,
    pub grant: bool,
    pub grants: &'a Grants,
}

impl TableChange<'_> {
    pub fn list(&self) -> String {
        let list: Vec<&str> = self.privileges.iter().map(|p| p.sql()).collect();
        list.join(", ")
    }

    /// The column privileges of this role that the change would take with it.
    pub fn columns(&self) -> impl Iterator<Item = &ColumnGrant> {
        self.grants.columns.iter().filter(|c| {
            c.role.as_deref() == Some(self.role.name.as_str())
                && c.table == self.table
                && self.privileges.contains(&c.privilege)
        })
    }
}

/// How one engine writes its statements.
pub(super) trait Dialect: Send + Sync {
    /// Its statements can be undone, so they run in one transaction.
    const ATOMIC: bool;
    /// What a new role is before any statement of the edit runs.
    fn new_role(&self, snapshot: &Snapshot, edit: &RoleEdit) -> Result<Role>;
    /// Creates `role`, or changes its attributes.
    fn attributes(
        &self,
        snapshot: &Snapshot,
        role: &Role,
        edit: &RoleEdit,
        script: &mut Script,
    ) -> Result<()>;
    fn membership(&self, group: &Role, member: &Role, join: bool) -> Result<Statement>;
    /// What keeps the memberships of one role in effect after they changed.
    fn after_memberships(
        &self,
        _snapshot: &Snapshot,
        _member: &Role,
        _edit: &RoleEdit,
    ) -> Result<Option<Statement>> {
        Ok(None)
    }
    fn privilege(&self, change: &TableChange<'_>, script: &mut Script) -> Result<()>;
    fn drop_role(&self, snapshot: &Snapshot, role: &Role, heir: &str) -> Result<Vec<Statement>>;
}

/// The statements of the edits, after checking that each may be made.
pub(super) fn plan<D: Dialect>(
    dialect: &D,
    snapshot: &Snapshot,
    schemas: &BTreeMap<String, Grants>,
    edits: &[RoleEdit],
) -> Result<Vec<Statement>> {
    let own = snapshot.own();
    let mut seen = HashSet::new();
    let mut created = BTreeMap::new();
    for edit in edits.iter().filter(|e| e.create) {
        if snapshot.role(&edit.name).is_some() {
            return Err(DbError::other(
                "A user or group with this name already exists.",
            ));
        }
        created.insert(edit.name.as_str(), dialect.new_role(snapshot, edit)?);
    }
    let find = |name: &str| {
        snapshot
            .role(name)
            .or_else(|| created.get(name))
            .ok_or_else(stale)
    };
    let mut script = Script::default();
    // A database user is made after the login it signs in with.
    let mut ordered: Vec<&RoleEdit> = edits.iter().collect();
    ordered.sort_by_key(|e| !e.server);
    for edit in ordered {
        let name = edit.name.as_str();
        if !seen.insert(name) {
            return Err(DbError::other("{0} is edited twice").arg(bare(name)));
        }
        let role = find(name)?;
        if !edit.create {
            if role.system {
                return Err(system_role());
            }
            let takes = !edit.remove_groups.is_empty()
                || edit.privileges.iter().any(|p| !p.grant)
                || [edit.login, edit.connect, edit.createrole].contains(&Some(false));
            if own.contains(name) && takes {
                return Err(own_account());
            }
        }
        if edit.password.is_some() && (role.group || (role.server != name.starts_with(SERVER))) {
            return Err(DbError::other("A group cannot have a password"));
        }
        dialect.attributes(snapshot, role, edit, &mut script)?;
        for group in &edit.remove_groups {
            if !snapshot
                .members
                .iter()
                .any(|m| &m.group == group && m.member == name)
            {
                return Err(stale());
            }
            script
                .leave
                .push(dialect.membership(find(group)?, role, false)?);
        }
        for group in &edit.add_groups {
            let found = find(group)?;
            if group == name || !found.group || found.server != role.server {
                return Err(stale());
            }
            script.join.push(dialect.membership(found, role, true)?);
        }
        if !(edit.add_groups.is_empty() && edit.remove_groups.is_empty()) {
            script
                .after
                .extend(dialect.after_memberships(snapshot, role, edit)?);
        }

        // One statement per table and direction, as a person would write it.
        let mut by_table: BTreeMap<(&str, &str, bool), BTreeSet<Privilege>> = BTreeMap::new();
        for p in &edit.privileges {
            by_table
                .entry((&p.schema, &p.table, p.grant))
                .or_default()
                .insert(p.privilege);
        }
        for ((schema, table, grant), privileges) in by_table {
            let grants = schemas
                .get(schema)
                .filter(|s| s.tables.iter().any(|t| t.name == table))
                .ok_or_else(stale)?;
            if role.server {
                return Err(stale());
            }
            let change = TableChange {
                role,
                schema,
                table,
                privileges,
                grant,
                grants,
            };
            dialect.privilege(&change, &mut script)?;
        }
    }
    let statements = script.statements();
    if statements.is_empty() {
        return Err(DbError::other("Nothing to change"));
    }
    Ok(statements)
}

/// The statements that delete `name`, after checking that it may be deleted.
pub(super) fn drop_plan<D: Dialect>(
    dialect: &D,
    snapshot: &Snapshot,
    name: &str,
    heir: &str,
) -> Result<Vec<Statement>> {
    let role = snapshot.require(name)?;
    if snapshot.own().contains(name) {
        return Err(DbError::other(
            "The account used by this connection cannot be deleted",
        ));
    }
    if role.system {
        return Err(system_role());
    }
    dialect.drop_role(snapshot, role, heir)
}

/// One connection to the server, of its own for the screen.
#[async_trait]
pub(super) trait Admin: Send {
    async fn snapshot(&mut self) -> Result<Snapshot>;
    /// The schemas with tables to grant on, the connection's own first.
    async fn schemas(&mut self) -> Result<Vec<String>>;
    async fn grants(&mut self, schema: &str) -> Result<Grants>;
    async fn execute(&mut self, sql: &str) -> Result<()>;
    /// Only called for a dialect that is atomic, as are the two below.
    async fn begin(&mut self) -> Result<()> {
        Ok(())
    }
    async fn commit(&mut self) -> Result<()> {
        Ok(())
    }
    async fn rollback(&mut self) -> Result<()> {
        Ok(())
    }
}

/// The statements of the last review, which only `apply` can run.
#[derive(Debug, Clone)]
struct Plan {
    token: String,
    statements: Vec<Statement>,
    versions: BTreeMap<String, String>,
    schema_versions: BTreeMap<String, String>,
    /// The name to type, when it deletes a role.
    confirm: Option<String>,
    /// What the edits have to have done once the statements ran.
    edits: Vec<RoleEdit>,
}

/// Where a session keeps its last review.
#[derive(Debug, Default)]
pub(super) struct Kept(std::sync::Mutex<Option<Plan>>);

impl Kept {
    fn set(&self, plan: Option<Plan>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = plan;
    }

    fn get(&self, token: &str) -> Option<Plan> {
        let plan = self.0.lock().unwrap_or_else(|e| e.into_inner());
        plan.clone().filter(|p| p.token == token)
    }
}

/// A session whose engine manages users this way.
#[async_trait]
pub(super) trait Managed: Send + Sync {
    type Admin: Admin;
    type Dialect: Dialect;
    fn dialect(&self) -> Self::Dialect;
    fn kept(&self) -> &Kept;
    fn may_write(&self) -> bool;
    /// Refuses a server that cannot do this.
    async fn supported(&self) -> Result<()> {
        Ok(())
    }
    async fn admin(&self) -> Result<Self::Admin>;
}

/// The error of a statement. A message about a password may quote it, so only its
/// code is kept.
fn hide(mut error: DbError, statement: &Statement) -> DbError {
    if statement.sql == statement.masked {
        error.detail.get_or_insert_with(|| statement.masked.clone());
        return error;
    }
    let code = error
        .message
        .split_once(':')
        .map(|(code, _)| code)
        .filter(|code| code.starts_with("ERROR ") || code.starts_with("ORA-"))
        .unwrap_or("unknown")
        .to_owned();
    let kind = error.kind;
    let mut hidden = DbError::new(kind, "The server refused to set the password ({0}).").arg(code);
    hidden.detail = Some(statement.masked.clone());
    hidden
}

/// The error of a statement that ran after others which stay applied.
fn partial(error: DbError, done: usize, all: usize) -> DbError {
    let kind = error.kind;
    // A hidden error of a password has the server's code in its place.
    let message = error.values.args.first().unwrap_or(&error.message).clone();
    let mut stopped = DbError::new(
        kind,
        "Statement {0} of {1} failed. The statements before it were applied and stay applied.",
    )
    .arg(done + 1)
    .arg(all);
    stopped.values.partial = true;
    stopped.detail = Some(match &error.detail {
        Some(detail) => format!("{message}\n{detail}"),
        None => message,
    });
    stopped
}

/// What the edits asked for that the server, read again, does not show.
async fn unmet<A: Admin>(admin: &mut A, edits: &[RoleEdit]) -> Result<Option<String>> {
    let after = admin.snapshot().await?;
    let mut schemas: BTreeMap<String, Grants> = BTreeMap::new();
    for edit in edits {
        let member = |group: &String| {
            after
                .members
                .iter()
                .any(|m| &m.group == group && m.member == edit.name)
        };
        let wrong = edit
            .add_groups
            .iter()
            .find(|g| !member(g))
            .or_else(|| edit.remove_groups.iter().find(|g| member(g)));
        if let Some(group) = wrong {
            return Ok(Some(format!("{} / {}", bare(&edit.name), bare(group))));
        }
        for p in &edit.privileges {
            if !schemas.contains_key(&p.schema) {
                schemas.insert(p.schema.clone(), admin.grants(&p.schema).await?);
            }
            if schemas[&p.schema].holds(&edit.name, &p.table, p.privilege) != p.grant {
                return Ok(Some(format!(
                    "{} / {} {}.{}",
                    bare(&edit.name),
                    p.privilege.sql(),
                    p.schema,
                    p.table
                )));
            }
        }
    }
    Ok(None)
}

/// Checks that nothing changed, runs the statements and checks their effect.
async fn run<A: Admin>(
    admin: &mut A,
    plan: &Plan,
    atomic: bool,
    sent: ScriptSink<'_>,
) -> Result<()> {
    if !admin.snapshot().await?.unchanged(&plan.versions) {
        return Err(stale());
    }
    for (schema, version) in &plan.schema_versions {
        if &admin.grants(schema).await?.version() != version {
            return Err(stale());
        }
    }
    let script: Vec<&str> = plan.statements.iter().map(|s| s.masked.as_str()).collect();
    sent(&script.join("\n"));
    let all = plan.statements.len();
    for (done, statement) in plan.statements.iter().enumerate() {
        if let Err(error) = admin.execute(&statement.sql).await {
            let error = hide(error, statement);
            if atomic || done == 0 {
                return Err(error);
            }
            sent(&script[..=done].join("\n"));
            return Err(partial(error, done, all));
        }
    }
    let Some(what) = unmet(admin, &plan.edits).await? else {
        return Ok(());
    };
    let mut wrong = DbError::other(if atomic {
        "{0} did not change, so nothing was applied. Another account may have granted it, or this one lacks the right."
    } else {
        "Every statement ran, but {0} did not change. Another account may have granted it, or this one lacks the right."
    })
    .arg(what);
    wrong.values.partial = !atomic;
    Err(wrong)
}

fn review<D: Dialect>(plan: &Plan) -> Review {
    Review {
        token: Some(plan.token.clone()),
        statements: plan.statements.iter().map(|s| s.masked.clone()).collect(),
        elsewhere: Vec::new(),
        owns: 0,
        atomic: D::ATOMIC,
    }
}

#[async_trait]
impl<T: Managed> RoleStore for T {
    async fn list(&self) -> Result<Roles> {
        self.supported().await?;
        let found = self.admin().await?.snapshot().await?;
        Ok(Roles {
            memberships: found
                .members
                .into_iter()
                .map(|m| Membership {
                    group: m.group,
                    member: m.member,
                    inherits: m.inherits,
                    admin: m.admin,
                })
                .collect(),
            roles: found.roles,
            can_create: found.can_create,
            logins: found.logins,
        })
    }

    async fn privileges(&self, schema: &str) -> Result<Privileges> {
        self.supported().await?;
        let mut admin = self.admin().await?;
        let schemas = admin.schemas().await?;
        let found = admin.grants(schema).await?;
        Ok(Privileges {
            version: found.version(),
            schema: schema.to_owned(),
            schemas,
            tables: found.tables,
            grants: found.grants,
            implied: found.implied,
            denied: found.denied,
        })
    }

    async fn preview(&self, request: ChangeRequest) -> Result<Review> {
        // An earlier review no longer says what is pending.
        self.kept().set(None);
        self.supported().await?;
        let mut admin = self.admin().await?;
        let found = admin.snapshot().await?;
        // Every role the edits touch has to be the one they were made on.
        let mut versions = BTreeMap::new();
        for edit in &request.edits {
            let groups = edit.add_groups.iter().chain(&edit.remove_groups);
            for name in std::iter::once(&edit.name).chain(groups) {
                if found.role(name).is_none() {
                    continue;
                }
                let version = request.versions.get(name).ok_or_else(stale)?;
                versions.insert(name.clone(), version.clone());
            }
        }
        if !found.unchanged(&versions) {
            return Err(stale());
        }
        let mut schemas = BTreeMap::new();
        for p in request.edits.iter().flat_map(|e| &e.privileges) {
            if schemas.contains_key(&p.schema) {
                continue;
            }
            let grants = admin.grants(&p.schema).await?;
            if request.schema_versions.get(&p.schema) != Some(&grants.version()) {
                return Err(stale());
            }
            schemas.insert(p.schema.clone(), grants);
        }
        let plan = Plan {
            token: uuid::Uuid::new_v4().to_string(),
            statements: plan(&self.dialect(), &found, &schemas, &request.edits)?,
            versions,
            schema_versions: schemas
                .iter()
                .map(|(schema, grants)| (schema.clone(), grants.version()))
                .collect(),
            confirm: None,
            edits: request.edits,
        };
        let shown = review::<T::Dialect>(&plan);
        self.kept().set(Some(plan));
        Ok(shown)
    }

    async fn preview_drop(&self, name: &str, heir: &str) -> Result<Review> {
        self.kept().set(None);
        self.supported().await?;
        let found = self.admin().await?.snapshot().await?;
        let plan = Plan {
            token: uuid::Uuid::new_v4().to_string(),
            statements: drop_plan(&self.dialect(), &found, name, heir)?,
            versions: [name, heir]
                .into_iter()
                .filter_map(|n| Some((n.to_owned(), found.role(n)?.version.clone())))
                .collect(),
            schema_versions: BTreeMap::new(),
            confirm: Some(bare(name).to_owned()),
            edits: Vec::new(),
        };
        let mut shown = review::<T::Dialect>(&plan);
        shown.owns = found.objects.get(name).copied().unwrap_or(0);
        if shown.owns == 0 {
            self.kept().set(Some(plan));
        } else {
            // Only `CASCADE` would delete it, and that destroys what it owns.
            shown.token = None;
        }
        Ok(shown)
    }

    async fn apply(&self, token: &str, typed: Option<&str>, sent: ScriptSink<'_>) -> Result<()> {
        if !self.may_write() {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let plan = self
            .kept()
            .get(token)
            .ok_or_else(|| DbError::other("Review the changes again before applying them"))?;
        if plan.confirm.is_some() && plan.confirm.as_deref() != typed {
            return Err(DbError::other("Type the name to confirm"));
        }
        // A session of its own, so it never joins a transaction of the editor.
        let mut admin = self.admin().await?;
        let atomic = <T::Dialect as Dialect>::ATOMIC;
        if !atomic {
            // Part of it may stay: the same review never runs twice.
            self.kept().set(None);
            return run(&mut admin, &plan, atomic, sent).await;
        }
        admin.begin().await?;
        if let Err(error) = run(&mut admin, &plan, atomic, sent).await {
            // Rolled back now, not when the connection closes, so no lock outlives the error.
            let _ = admin.rollback().await;
            return Err(error);
        }
        admin.commit().await.map_err(|mut error| {
            if error.kind == ErrorKind::Connection {
                error.hint = Some("Reload to check whether the changes were applied.".to_owned());
            }
            error
        })?;
        self.kept().set(None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_code_of_a_message_about_a_password() {
        // Arrange
        let statement =
            Statement::secret("s3cret", |p| Ok(p.to_owned()), |p| format!("SET {p}")).unwrap();
        let error = DbError::other("ERROR 1064 (42000): syntax error near 's3cret'");

        // Act
        let shown = serde_json::to_string(&hide(error, &statement)).unwrap();

        // Assert
        assert!(
            shown.contains("ERROR 1064") && !shown.contains("s3cret"),
            "{shown}"
        );
    }
}
