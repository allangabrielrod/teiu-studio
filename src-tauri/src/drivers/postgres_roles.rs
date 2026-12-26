//! Users and permissions of PostgreSQL. What is reviewed is what runs: `preview`
//! keeps the statements in the session and `apply` takes only their token.
//! A password leaves this computer as a SCRAM-SHA-256 verifier, and even that is
//! masked in everything the interface, the history and the errors see.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use async_trait::async_trait;
use postgres_protocol::password::scram_sha_256;
use sha2::{Digest, Sha256};
use tokio_postgres::Client;

use super::postgres::{PgSession, db_error};
use super::postgres_edit::{identifier, literal};
use super::roles::{
    ChangeRequest, Grant, Membership, Privilege, PrivilegeTable, Privileges, Review, Role,
    RoleEdit, RoleStore, Roles,
};
use super::{DbError, ErrorKind, Result, ScriptSink};

const MASKED: &str = "'••••••••'";

/// The statements of the last review, which only `apply` can run.
#[derive(Debug, Clone)]
pub(super) struct Plan {
    token: String,
    statements: Vec<Statement>,
    versions: BTreeMap<String, String>,
    schema_versions: BTreeMap<String, String>,
    /// The name to type, when it deletes a role.
    confirm: Option<String>,
    expected: Vec<Expected>,
}

#[derive(Debug, Clone)]
struct Statement {
    sql: String,
    /// As shown and recorded.
    masked: String,
}

impl Statement {
    fn plain(sql: String) -> Self {
        Self {
            masked: sql.clone(),
            sql,
        }
    }
}

/// What must hold once the statements ran. `GRANT` and `REVOKE` only warn when
/// they cannot do what they say.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Expected {
    Member {
        group: String,
        member: String,
        present: bool,
    },
    Privilege {
        schema: String,
        role: String,
        table: String,
        privilege: Privilege,
        present: bool,
    },
}

#[derive(Debug, Clone)]
struct RoleRow {
    role: Role,
    /// Exact expiry, so that any change of it changes the version.
    expires: String,
}

#[derive(Debug, Clone)]
struct MemberRow {
    group: String,
    member: String,
    grantor: String,
    admin: bool,
    inherits: bool,
}

/// Roles and memberships as the server has them.
#[derive(Debug, Clone)]
pub(super) struct Snapshot {
    /// `server_version_num`.
    server: i32,
    session_user: String,
    current_user: String,
    roles: Vec<RoleRow>,
    members: Vec<MemberRow>,
}

impl Snapshot {
    fn role(&self, name: &str) -> Option<&Role> {
        self.roles
            .iter()
            .find(|r| r.role.name == name)
            .map(|r| &r.role)
    }

    /// The version of one role: its attributes and every membership it is in.
    fn version(&self, name: &str) -> Option<String> {
        let row = self.roles.iter().find(|r| r.role.name == name)?;
        let r = &row.role;
        let mut hash = Fingerprint::default();
        hash.add(&[
            &r.name,
            &format!(
                "{}{}{}{}{}",
                r.login, r.superuser, r.createdb, r.createrole, r.replication
            ),
            &r.connection_limit.to_string(),
            &row.expires,
        ]);
        for m in &self.members {
            if m.group == name || m.member == name {
                hash.add(&[
                    &m.group,
                    &m.member,
                    &m.grantor,
                    &format!("{}{}", m.admin, m.inherits),
                ]);
            }
        }
        Some(hash.finish())
    }

    /// Whether none of these roles changed since it had that version.
    fn unchanged(&self, versions: &BTreeMap<String, String>) -> bool {
        versions
            .iter()
            .all(|(name, version)| self.version(name).as_ref() == Some(version))
    }

    /// One entry per pair, whoever granted it.
    fn memberships(&self) -> Vec<Membership> {
        let mut pairs: BTreeMap<(&str, &str), (bool, bool)> = BTreeMap::new();
        for m in &self.members {
            let pair = pairs.entry((&m.group, &m.member)).or_default();
            pair.0 |= m.inherits;
            pair.1 |= m.admin;
        }
        pairs
            .into_iter()
            .map(|((group, member), (inherits, admin))| Membership {
                group: group.into(),
                member: member.into(),
                inherits,
                admin,
            })
            .collect()
    }
}

/// The table privileges of one schema.
#[derive(Debug, Clone, Default)]
pub(super) struct SchemaGrants {
    tables: Vec<PrivilegeTable>,
    grants: Vec<Grant>,
    columns: Vec<ColumnGrant>,
}

#[derive(Debug, Clone)]
struct ColumnGrant {
    role: Option<String>,
    table: String,
    privilege: Privilege,
    column: String,
    grantable: bool,
}

impl SchemaGrants {
    fn version(&self) -> String {
        let mut hash = Fingerprint::default();
        for table in &self.tables {
            hash.add(&[&table.name]);
        }
        for g in &self.grants {
            let role = g.role.as_deref().unwrap_or("");
            hash.add(&[&g.table, role, g.privilege.sql()]);
        }
        for c in &self.columns {
            let role = c.role.as_deref().unwrap_or("");
            hash.add(&[
                &c.table,
                role,
                c.privilege.sql(),
                &c.column,
                &c.grantable.to_string(),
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

fn stale() -> DbError {
    DbError::other("Users or groups changed on the server. Reload them and review again.")
}

/// The design's rule for new names: lowercase, so it never needs quoting by hand.
fn check_new_name(name: &str) -> Result<()> {
    let mut chars = name.chars();
    let valid = chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && name.len() <= 63;
    if !valid {
        return Err(DbError::other(
            "Use lowercase letters, numbers and _, starting with a letter.",
        ));
    }
    if name.starts_with("pg_") || matches!(name, "public" | "none") {
        return Err(DbError::other("{0} is a reserved name").arg(name));
    }
    Ok(())
}

fn date(text: &str) -> Result<&str> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !shaped {
        return Err(DbError::other("Enter the date as year-month-day"));
    }
    Ok(text)
}

/// The options of `CREATE ROLE` and `ALTER ROLE`, as `(sql, masked)`.
fn options(edit: &RoleEdit, creating: bool) -> Result<(String, String)> {
    let mut words = Vec::new();
    for (value, word) in [
        (edit.login, "LOGIN"),
        (edit.superuser, "SUPERUSER"),
        (edit.createdb, "CREATEDB"),
        (edit.createrole, "CREATEROLE"),
        (edit.replication, "REPLICATION"),
    ] {
        match value {
            Some(true) => words.push(word.to_owned()),
            // A new role has none of these, but saying whether it logs in helps the reader.
            Some(false) if !creating || word == "LOGIN" => words.push(format!("NO{word}")),
            _ => {}
        }
    }
    if let Some(limit) = edit.connection_limit
        && !(creating && limit == -1)
    {
        if limit < -1 {
            return Err(DbError::other("The connection limit cannot be below -1"));
        }
        words.push(format!("CONNECTION LIMIT {limit}"));
    }
    match edit.valid_until.as_deref() {
        Some("") if !creating => words.push("VALID UNTIL 'infinity'".to_owned()),
        Some("") | None => {}
        Some(until) => words.push(format!("VALID UNTIL {}", literal(Some(date(until)?))?)),
    }
    let plain = words.join(" ");
    let Some(password) = &edit.password else {
        return Ok((plain.clone(), plain));
    };
    let password = password.expose();
    if password.is_empty() || password.contains('\0') {
        return Err(DbError::other("This password cannot be used"));
    }
    let verifier = literal(Some(&scram_sha_256(password.as_bytes())))?;
    let with = |secret: &str| {
        let space = if plain.is_empty() { "" } else { " " };
        format!("{plain}{space}PASSWORD {secret}")
    };
    Ok((with(&verifier), with(MASKED)))
}

fn role_statement(verb: &str, name: &str, options: (String, String)) -> Result<Statement> {
    let name = identifier(name)?;
    let write = |options: &str| {
        if options.is_empty() {
            format!("{verb} {name};")
        } else {
            format!("{verb} {name} {options};")
        }
    };
    Ok(Statement {
        sql: write(&options.0),
        masked: write(&options.1),
    })
}

/// The statements of the edits, in the order they must run: roles are created
/// before anything is granted to them, and memberships are revoked before new
/// ones are granted, so that a rearrangement never forms a loop on the way.
fn plan(
    snapshot: &Snapshot,
    schemas: &BTreeMap<String, SchemaGrants>,
    edits: &[RoleEdit],
) -> Result<(Vec<Statement>, Vec<Expected>)> {
    let mut seen = HashSet::new();
    let created: HashSet<&str> = edits
        .iter()
        .filter(|e| e.create)
        .map(|e| e.name.as_str())
        .collect();
    let (mut creates, mut alters) = (Vec::new(), Vec::new());
    let (mut leave, mut join) = (Vec::new(), Vec::new());
    let (mut revokes, mut grants) = (Vec::new(), Vec::new());
    let mut expected = Vec::new();

    for edit in edits {
        let name = edit.name.as_str();
        if !seen.insert(name) {
            return Err(DbError::other("{0} is edited twice").arg(name));
        }
        let existing = snapshot.role(name);
        if edit.create {
            check_new_name(name)?;
            if existing.is_some() {
                return Err(DbError::other(
                    "A user or group with this name already exists.",
                ));
            }
        } else {
            let role = existing.ok_or_else(stale)?;
            if role.system {
                return Err(DbError::other(
                    "Roles built into the server cannot be changed",
                ));
            }
            let own = name == snapshot.session_user || name == snapshot.current_user;
            if own && (edit.login == Some(false) || edit.superuser == Some(false)) {
                return Err(DbError::other(
                    "The account used by this connection cannot lose its login or superuser rights",
                ));
            }
        }
        let login = edit.login.or(existing.map(|r| r.login)).unwrap_or(false);
        if edit.password.is_some() {
            if !login {
                return Err(DbError::other("A group cannot have a password"));
            }
            // Older servers would store the verifier as if it were the password.
            if snapshot.server < 100_000 {
                return Err(DbError::other(
                    "Passwords can be set on PostgreSQL 10 or newer",
                ));
            }
        }
        let options = options(edit, edit.create)?;
        if edit.create {
            creates.push(role_statement("CREATE ROLE", name, options)?);
        } else if !options.0.is_empty() {
            alters.push(role_statement("ALTER ROLE", name, options)?);
        }

        for group in &edit.remove_groups {
            let granted: Vec<&MemberRow> = snapshot
                .members
                .iter()
                .filter(|m| &m.group == group && m.member == name)
                .collect();
            if granted.is_empty() {
                return Err(stale());
            }
            let (group_name, member) = (identifier(group)?, identifier(name)?);
            // Since version 16 each grantor's grant is separate, and a plain
            // `REVOKE` only removes the one of the current role.
            if snapshot.server >= 160_000 {
                for row in granted {
                    leave.push(Statement::plain(format!(
                        "REVOKE {group_name} FROM {member} GRANTED BY {};",
                        identifier(&row.grantor)?
                    )));
                }
            } else {
                leave.push(Statement::plain(format!(
                    "REVOKE {group_name} FROM {member};"
                )));
            }
            expected.push(Expected::Member {
                group: group.clone(),
                member: name.to_owned(),
                present: false,
            });
        }
        for group in &edit.add_groups {
            if group == name
                || (snapshot.role(group).is_none() && !created.contains(group.as_str()))
            {
                return Err(stale());
            }
            join.push(Statement::plain(format!(
                "GRANT {} TO {};",
                identifier(group)?,
                identifier(name)?
            )));
            expected.push(Expected::Member {
                group: group.clone(),
                member: name.to_owned(),
                present: true,
            });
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
            let known = schemas
                .get(schema)
                .filter(|s| s.tables.iter().any(|t| t.name == table))
                .ok_or_else(stale)?;
            let target = format!("{}.{}", identifier(schema)?, identifier(table)?);
            let list: Vec<&str> = privileges.iter().map(|p| p.sql()).collect();
            let list = list.join(", ");
            let role = identifier(name)?;
            if grant {
                grants.push(Statement::plain(format!(
                    "GRANT {list} ON TABLE {target} TO {role};"
                )));
            } else {
                revokes.push(Statement::plain(format!(
                    "REVOKE {list} ON TABLE {target} FROM {role};"
                )));
                // Revoking on a table also revokes on its columns, which the
                // screen does not show: grant those again.
                for column in known.columns.iter().filter(|c| {
                    c.role.as_deref() == Some(name)
                        && c.table == table
                        && privileges.contains(&c.privilege)
                }) {
                    let option = if column.grantable {
                        " WITH GRANT OPTION"
                    } else {
                        ""
                    };
                    revokes.push(Statement::plain(format!(
                        "GRANT {} ({}) ON TABLE {target} TO {role}{option};",
                        column.privilege.sql(),
                        identifier(&column.column)?
                    )));
                }
            }
            expected.extend(privileges.into_iter().map(|privilege| Expected::Privilege {
                schema: schema.to_owned(),
                role: name.to_owned(),
                table: table.to_owned(),
                privilege,
                present: grant,
            }));
        }
    }

    let statements = [creates, alters, leave, join, revokes, grants].concat();
    if statements.is_empty() {
        return Err(DbError::other("Nothing to change"));
    }
    Ok((statements, expected))
}

/// The statements that delete `name`, after checking that it may be deleted.
fn drop_plan(snapshot: &Snapshot, name: &str, heir: &str) -> Result<Vec<Statement>> {
    let role = snapshot.role(name).ok_or_else(stale)?;
    if name == snapshot.session_user || name == snapshot.current_user {
        return Err(DbError::other(
            "The account used by this connection cannot be deleted",
        ));
    }
    if role.system {
        return Err(DbError::other(
            "Roles built into the server cannot be changed",
        ));
    }
    if heir == name || snapshot.role(heir).is_none_or(|r| r.system) {
        return Err(DbError::other("Choose another role to receive the objects"));
    }
    let (name, heir) = (identifier(name)?, identifier(heir)?);
    Ok(vec![
        Statement::plain(format!("REASSIGN OWNED BY {name} TO {heir};")),
        Statement::plain(format!("DROP OWNED BY {name};")),
        Statement::plain(format!("DROP ROLE {name};")),
    ])
}

/// What one of `expected` says when it does not hold.
fn unmet(expected: &Expected) -> DbError {
    match expected {
        Expected::Member { group, member, .. } => DbError::other(
            "The membership of {0} in {1} did not change, so nothing was applied. This account may lack the right to change it.",
        )
        .arg(member)
        .arg(group),
        Expected::Privilege {
            schema,
            role,
            table,
            privilege,
            ..
        } => DbError::other(
            "{0} of {1} on {2} did not change, so nothing was applied. Another role may have granted it, or this account lacks the right.",
        )
        .arg(privilege.sql())
        .arg(role)
        .arg(format!("{schema}.{table}")),
    }
}

async fn query(
    client: &Client,
    sql: &str,
    params: &[&(dyn tokio_postgres::types::ToSql + Sync)],
) -> Result<Vec<tokio_postgres::Row>> {
    client
        .query(sql, params)
        .await
        .map_err(|e| db_error(e, sql))
}

async fn snapshot(client: &Client) -> Result<Snapshot> {
    let sql = "SELECT current_setting('server_version_num')::int4, session_user::text, current_user::text, \
                      me.rolsuper, me.rolcreaterole \
               FROM pg_roles me WHERE me.rolname = current_user";
    let me = client
        .query_one(sql, &[])
        .await
        .map_err(|e| db_error(e, sql))?;
    let server: i32 = me.get(0);
    let session_user: String = me.get(1);
    let current_user: String = me.get(2);
    let superuser: bool = me.get(3);
    let createrole: bool = me.get(4);

    let sql = "SELECT r.rolname::text, r.rolcanlogin, r.rolsuper, r.rolcreatedb, r.rolcreaterole, \
                      r.rolreplication, r.rolconnlimit, \
                      CASE WHEN isfinite(r.rolvaliduntil) THEN to_char(r.rolvaliduntil, 'YYYY-MM-DD') END, \
                      coalesce(extract(epoch FROM r.rolvaliduntil)::text, ''), \
                      pg_has_role(current_user, r.oid, 'MEMBER WITH ADMIN OPTION'), r.rolinherit \
               FROM pg_roles r ORDER BY r.rolname";
    let roles = query(client, sql, &[])
        .await?
        .iter()
        .map(|row| {
            let name: String = row.get(0);
            let is_super: bool = row.get(2);
            let replication: bool = row.get(5);
            let admin: bool = row.get(9);
            let system = name.starts_with("pg_");
            // The server has the last word; this only disables what it surely refuses.
            let may_alter = superuser
                || (createrole
                    && !is_super
                    && if server >= 160_000 {
                        admin
                    } else {
                        !replication
                    });
            let may_grant = superuser || admin || (server < 160_000 && createrole && !is_super);
            let current = name == session_user;
            RoleRow {
                role: Role {
                    login: row.get(1),
                    superuser: is_super,
                    createdb: row.get(3),
                    createrole: row.get(4),
                    replication,
                    connection_limit: row.get(6),
                    valid_until: row.get(7),
                    system,
                    current,
                    inherit: row.get(10),
                    editable: may_alter && !system,
                    password_editable: (may_alter || name == current_user) && !system,
                    grantable: may_grant,
                    version: String::new(),
                    group: !row.get::<_, bool>(1),
                    server: false,
                    connect: false,
                    mapped: None,
                    name,
                },
                expires: row.get(8),
            }
        })
        .collect();

    // Before version 16, whether privileges are inherited is the member's setting.
    let inherit = if server >= 160_000 {
        "am.inherit_option"
    } else {
        "m.rolinherit"
    };
    let sql = format!(
        "SELECT g.rolname::text, m.rolname::text, coalesce(gr.rolname::text, ''), am.admin_option, {inherit} \
         FROM pg_auth_members am \
         JOIN pg_roles g ON g.oid = am.roleid JOIN pg_roles m ON m.oid = am.member \
         LEFT JOIN pg_roles gr ON gr.oid = am.grantor \
         ORDER BY 1, 2, 3"
    );
    let members = query(client, &sql, &[])
        .await?
        .iter()
        .map(|row| MemberRow {
            group: row.get(0),
            member: row.get(1),
            grantor: row.get(2),
            admin: row.get(3),
            inherits: row.get(4),
        })
        .collect();

    let mut found = Snapshot {
        server,
        session_user,
        current_user,
        roles,
        members,
    };
    let versions: Vec<_> = found
        .roles
        .iter()
        .map(|r| found.version(&r.role.name).unwrap_or_default())
        .collect();
    for (row, version) in found.roles.iter_mut().zip(versions) {
        row.role.version = version;
    }
    Ok(found)
}

/// Ordinary, partitioned and foreign tables; partitions follow their parent.
const TABLES: &str = "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
                      WHERE n.nspname = $1 AND c.relkind IN ('r', 'p', 'f') AND NOT c.relispartition";

fn privilege(name: &str) -> Option<Privilege> {
    Privilege::ALL.into_iter().find(|p| p.sql() == name)
}

async fn schema_grants(client: &Client, schema: &str) -> Result<SchemaGrants> {
    let checks: Vec<String> = Privilege::ALL
        .iter()
        .map(|p| {
            format!(
                "pg_has_role(c.relowner, 'USAGE') OR has_table_privilege(c.oid, '{} WITH GRANT OPTION')",
                p.sql()
            )
        })
        .collect();
    // The owner is compared with `current_user`, which `pg_has_role` takes by default.
    let sql = format!(
        "SELECT c.relname::text, {} {TABLES} ORDER BY c.relname",
        checks.join(", ")
    );
    let tables = query(client, &sql, &[&schema])
        .await?
        .iter()
        .map(|row| PrivilegeTable {
            name: row.get(0),
            grantable: Privilege::ALL
                .into_iter()
                .enumerate()
                .filter(|(i, _)| row.get::<_, bool>(i + 1))
                .map(|(_, p)| p)
                .collect(),
        })
        .collect();

    let from = TABLES.replacen(
        "WHERE",
        "CROSS JOIN LATERAL aclexplode(coalesce(c.relacl, acldefault('r', c.relowner))) a \
         LEFT JOIN pg_roles r ON r.oid = a.grantee WHERE",
        1,
    );
    let sql = format!(
        "SELECT DISTINCT c.relname::text, r.rolname::text, a.privilege_type {from} \
         AND (a.grantee = 0 OR r.rolname IS NOT NULL) ORDER BY 1, 2, 3"
    );
    let grants = query(client, &sql, &[&schema])
        .await?
        .iter()
        .filter_map(|row| {
            Some(Grant {
                table: row.get(0),
                role: row.get(1),
                privilege: privilege(row.get(2))?,
            })
        })
        .collect();

    let from = TABLES.replacen(
        "WHERE",
        "JOIN pg_attribute t ON t.attrelid = c.oid AND t.attnum > 0 AND NOT t.attisdropped \
         CROSS JOIN LATERAL aclexplode(t.attacl) a \
         LEFT JOIN pg_roles r ON r.oid = a.grantee WHERE",
        1,
    );
    let sql = format!(
        "SELECT c.relname::text, r.rolname::text, a.privilege_type, t.attname::text, \
                bool_or(a.is_grantable) {from} AND (a.grantee = 0 OR r.rolname IS NOT NULL) \
         GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, 4"
    );
    let columns = query(client, &sql, &[&schema])
        .await?
        .iter()
        .filter_map(|row| {
            Some(ColumnGrant {
                table: row.get(0),
                role: row.get(1),
                privilege: privilege(row.get(2))?,
                column: row.get(3),
                grantable: row.get(4),
            })
        })
        .collect();

    Ok(SchemaGrants {
        tables,
        grants,
        columns,
    })
}

/// The databases, other than the current one, where `name` owns something or
/// holds a privilege.
async fn used_elsewhere(client: &Client, name: &str) -> Result<Vec<String>> {
    let sql = "SELECT DISTINCT d.datname::text FROM pg_shdepend s \
               JOIN pg_database d ON d.oid = s.dbid \
               JOIN pg_roles r ON r.oid = s.refobjid \
               WHERE s.refclassid = 'pg_authid'::regclass AND r.rolname = $1 \
               AND d.datname <> current_database() ORDER BY 1";
    Ok(query(client, sql, &[&name])
        .await?
        .iter()
        .map(|row| row.get(0))
        .collect())
}

/// Checks that nothing changed, runs the statements and checks their effect.
/// The transaction is open; the caller commits it.
async fn run(client: &Client, plan: &Plan, sent: ScriptSink<'_>) -> Result<()> {
    if !snapshot(client).await?.unchanged(&plan.versions) {
        return Err(stale());
    }
    for (schema, version) in &plan.schema_versions {
        if &schema_grants(client, schema).await?.version() != version {
            return Err(stale());
        }
    }
    let script: Vec<&str> = plan.statements.iter().map(|s| s.masked.as_str()).collect();
    sent(&script.join("\n"));
    for statement in &plan.statements {
        // The extended protocol runs a single statement.
        client
            .execute(statement.sql.as_str(), &[])
            .await
            .map_err(|e| hide(db_error(e, &statement.sql), statement))?;
    }
    if plan.expected.is_empty() {
        return Ok(());
    }
    let after = snapshot(client).await?;
    let mut schemas = BTreeMap::new();
    for expected in &plan.expected {
        let holds = match expected {
            Expected::Member {
                group,
                member,
                present,
            } => {
                let found = after
                    .members
                    .iter()
                    .any(|m| &m.group == group && &m.member == member);
                found == *present
            }
            Expected::Privilege {
                schema,
                role,
                table,
                privilege,
                present,
            } => {
                if !schemas.contains_key(schema) {
                    schemas.insert(schema.clone(), schema_grants(client, schema).await?);
                }
                schemas[schema].holds(role, table, *privilege) == *present
            }
        };
        if !holds {
            return Err(unmet(expected));
        }
    }
    Ok(())
}

/// A server's message may quote the statement: the verifier is taken out of it.
fn hide(mut error: DbError, statement: &Statement) -> DbError {
    if statement.sql == statement.masked {
        error.detail.get_or_insert_with(|| statement.masked.clone());
        return error;
    }
    DbError {
        message: "The server refused to set the password, so nothing was applied.".into(),
        detail: Some(statement.masked.clone()),
        hint: None,
        line: None,
        ..error
    }
}

impl PgSession {
    fn keep(&self, plan: Option<Plan>) {
        *self.role_plan.lock().unwrap_or_else(|e| e.into_inner()) = plan;
    }

    fn kept(&self, token: &str) -> Option<Plan> {
        let plan = self.role_plan.lock().unwrap_or_else(|e| e.into_inner());
        plan.clone().filter(|p| p.token == token)
    }
}

fn review(plan: &Plan) -> Review {
    Review {
        token: Some(plan.token.clone()),
        statements: plan.statements.iter().map(|s| s.masked.clone()).collect(),
        elsewhere: Vec::new(),
        owns: 0,
        atomic: true,
    }
}

#[async_trait]
impl RoleStore for PgSession {
    async fn list(&self) -> Result<Roles> {
        let found = snapshot(&*self.meta(None).await?).await?;
        let me = found.role(&found.current_user);
        Ok(Roles {
            can_create: me.is_some_and(|r| r.superuser || r.createrole),
            memberships: found.memberships(),
            logins: false,
            roles: found.roles.into_iter().map(|r| r.role).collect(),
        })
    }

    async fn privileges(&self, schema: &str) -> Result<Privileges> {
        let client = self.meta(None).await?;
        let sql = "SELECT nspname::text FROM pg_namespace \
                   WHERE nspname !~ '^pg_' AND nspname <> 'information_schema' ORDER BY 1";
        let schemas = query(&client, sql, &[])
            .await?
            .iter()
            .map(|row| row.get(0))
            .collect();
        let found = schema_grants(&client, schema).await?;
        Ok(Privileges {
            version: found.version(),
            schema: schema.to_owned(),
            schemas,
            tables: found.tables,
            grants: found.grants,
            implied: Vec::new(),
            denied: Vec::new(),
        })
    }

    async fn preview(&self, request: ChangeRequest) -> Result<Review> {
        // An earlier review no longer says what is pending.
        self.keep(None);
        let client = self.meta(None).await?;
        let found = snapshot(&client).await?;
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
        for edit in &request.edits {
            for p in &edit.privileges {
                if schemas.contains_key(&p.schema) {
                    continue;
                }
                let grants = schema_grants(&client, &p.schema).await?;
                if request.schema_versions.get(&p.schema) != Some(&grants.version()) {
                    return Err(stale());
                }
                schemas.insert(p.schema.clone(), grants);
            }
        }
        let (statements, expected) = plan(&found, &schemas, &request.edits)?;
        let plan = Plan {
            token: uuid::Uuid::new_v4().to_string(),
            statements,
            versions,
            schema_versions: schemas
                .iter()
                .map(|(schema, grants)| (schema.clone(), grants.version()))
                .collect(),
            confirm: None,
            expected,
        };
        let shown = review(&plan);
        self.keep(Some(plan));
        Ok(shown)
    }

    async fn preview_drop(&self, name: &str, heir: &str) -> Result<Review> {
        self.keep(None);
        let client = self.meta(None).await?;
        let found = snapshot(&client).await?;
        let plan = Plan {
            token: uuid::Uuid::new_v4().to_string(),
            statements: drop_plan(&found, name, heir)?,
            versions: [name, heir]
                .into_iter()
                .filter_map(|n| Some((n.to_owned(), found.version(n)?)))
                .collect(),
            schema_versions: BTreeMap::new(),
            confirm: Some(name.to_owned()),
            expected: Vec::new(),
        };
        let mut shown = review(&plan);
        shown.elsewhere = used_elsewhere(&client, name).await?;
        if shown.elsewhere.is_empty() {
            self.keep(Some(plan));
        } else {
            // `REASSIGN OWNED` and `DROP OWNED` cannot reach the other databases.
            shown.token = None;
        }
        Ok(shown)
    }

    async fn apply(&self, token: &str, typed: Option<&str>, sent: ScriptSink<'_>) -> Result<()> {
        self.check_writable()?;
        let plan = self
            .kept(token)
            .ok_or_else(|| DbError::other("Review the changes again before applying them"))?;
        if plan.confirm.is_some() && plan.confirm.as_deref() != typed {
            return Err(DbError::other("Type the name to confirm"));
        }
        // A session of its own, so it never joins a transaction of the editor.
        let client = self.open_current().await?;
        // Fail instead of waiting forever on a lock another transaction holds.
        let begin = "SET lock_timeout = '10s'; BEGIN";
        client
            .batch_execute(begin)
            .await
            .map_err(|e| db_error(e, begin))?;
        if let Err(error) = run(&client, &plan, sent).await {
            // Rolled back now, not when the connection closes, so no lock outlives the error.
            let _ = client.batch_execute("ROLLBACK").await;
            return Err(error);
        }
        client.batch_execute("COMMIT").await.map_err(|e| {
            let mut error = db_error(e, "COMMIT");
            if error.kind == ErrorKind::Connection {
                error.hint = Some("Reload to check whether the changes were applied.".to_owned());
            }
            error
        })?;
        self.keep(None);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
