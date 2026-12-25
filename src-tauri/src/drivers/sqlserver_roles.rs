//! Logins, database users, roles and table permissions of SQL Server. Its
//! statements run in one transaction. The server takes a new password in the
//! statement, which its traces and audits hide.
//!
//! Logins and server roles share no names with database users and roles, but may
//! have the same ones: theirs start with [`SERVER`] here.

use std::collections::BTreeMap;

use async_trait::async_trait;

use super::roles::{Grant, Implied, Privilege, PrivilegeTable, Role, RoleEdit};
use super::roles_admin::{
    Admin, ColumnGrant, Dialect, Grants, Kept, Managed, Member, SERVER, Script, Snapshot,
    Statement, TableChange, bare, check_new_name,
};
use super::sqlserver::{Link, SqlServerSession, db_error, literal, quote};
use super::{DbError, Result, Session};

fn identifier(name: &str) -> Result<String> {
    let name = bare(name);
    if name.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    Ok(quote(name))
}

fn password(value: &str) -> Result<String> {
    Ok(literal(value))
}

/// Owned things are written as `SCHEMA::name` or `ROLE::name`.
fn owned(kind: &str, name: &str) -> String {
    format!("{kind}::{name}")
}

pub(super) struct SqlServer;

/// The screen's connection, which knows whether its transaction is open.
pub(super) struct Connection {
    link: Link,
    in_transaction: bool,
}

impl Dialect for SqlServer {
    const ATOMIC: bool = true;

    fn new_role(&self, snapshot: &Snapshot, edit: &RoleEdit) -> Result<Role> {
        if edit.server != edit.name.starts_with(SERVER) || (edit.server && !snapshot.logins) {
            return Err(DbError::other("Nothing to change"));
        }
        if edit.server && edit.group {
            return Err(DbError::other("Server roles cannot be created here"));
        }
        check_new_name(bare(&edit.name), false, 128)?;
        Ok(principal(&edit.name, edit.group, edit.server))
    }

    fn attributes(
        &self,
        _: &Snapshot,
        role: &Role,
        edit: &RoleEdit,
        script: &mut Script,
    ) -> Result<()> {
        let name = identifier(&edit.name)?;
        if role.group {
            if edit.create {
                script
                    .creates
                    .push(Statement::plain(format!("CREATE ROLE {name};")));
            }
            return Ok(());
        }
        if !role.server {
            if edit.password.is_some() || edit.login.is_some() && !edit.create {
                return Err(DbError::other("A database user has no password of its own"));
            }
            if edit.create {
                let login = edit
                    .login_name
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .ok_or_else(|| DbError::other("Choose the login of the user"))?;
                script.creates.push(Statement::plain(format!(
                    "CREATE USER {name} FOR LOGIN {};",
                    identifier(login)?
                )));
            }
            return Ok(());
        }
        if edit.create {
            let secret = edit
                .password
                .as_ref()
                .ok_or_else(|| DbError::other("Enter or generate a password."))?;
            script
                .creates
                .push(Statement::secret(secret.expose(), password, |password| {
                    format!("CREATE LOGIN {name} WITH PASSWORD = {password};")
                })?);
        } else if let Some(secret) = &edit.password {
            script
                .alters
                .push(Statement::secret(secret.expose(), password, |password| {
                    format!("ALTER LOGIN {name} WITH PASSWORD = {password};")
                })?);
        }
        match edit.login {
            Some(false) => script
                .alters
                .push(Statement::plain(format!("ALTER LOGIN {name} DISABLE;"))),
            Some(true) if !edit.create => script
                .alters
                .push(Statement::plain(format!("ALTER LOGIN {name} ENABLE;"))),
            _ => {}
        }
        Ok(())
    }

    fn membership(&self, group: &Role, member: &Role, join: bool) -> Result<Statement> {
        let server = if group.server { "SERVER " } else { "" };
        let change = if join { "ADD" } else { "DROP" };
        Ok(Statement::plain(format!(
            "ALTER {server}ROLE {} {change} MEMBER {};",
            identifier(&group.name)?,
            identifier(&member.name)?
        )))
    }

    fn privilege(&self, change: &TableChange<'_>, script: &mut Script) -> Result<()> {
        let target = format!(
            "{}.{}",
            identifier(change.schema)?,
            identifier(change.table)?
        );
        let name = identifier(&change.role.name)?;
        let list = change.list();
        let (statements, sql) = if change.grant {
            (
                &mut script.grants,
                format!("GRANT {list} ON {target} TO {name};"),
            )
        } else {
            (
                &mut script.revokes,
                format!("REVOKE {list} ON {target} FROM {name};"),
            )
        };
        statements.push(Statement::plain(sql));
        // A statement about a table also changes its columns, which the screen
        // does not show: say again what they had.
        for column in change.columns() {
            let verb = if column.denied { "DENY" } else { "GRANT" };
            let option = if column.grantable {
                " WITH GRANT OPTION"
            } else {
                ""
            };
            statements.push(Statement::plain(format!(
                "{verb} {} ON {target} ({}) TO {name}{option};",
                column.privilege.sql(),
                identifier(&column.column)?
            )));
        }
        Ok(())
    }

    fn drop_role(&self, snapshot: &Snapshot, role: &Role, heir: &str) -> Result<Vec<Statement>> {
        let name = identifier(&role.name)?;
        let mut statements = Vec::new();
        if let Some(owned) = snapshot.owned.get(&role.name) {
            let receives = snapshot
                .role(heir)
                .filter(|r| !r.server && heir != role.name)
                .ok_or_else(|| DbError::other("Choose another role to receive the objects"))?;
            let heir = identifier(&receives.name)?;
            for thing in owned {
                let (kind, inner) = thing.split_once("::").unwrap_or(("SCHEMA", thing));
                statements.push(Statement::plain(format!(
                    "ALTER AUTHORIZATION ON {kind}::{} TO {heir};",
                    identifier(inner)?
                )));
            }
        }
        if role.group {
            // A role with members cannot be dropped.
            for m in snapshot.members.iter().filter(|m| m.group == role.name) {
                statements.push(self.membership(role, snapshot.require(&m.member)?, false)?);
            }
        }
        let what = match (role.server, role.group) {
            (true, false) => "LOGIN",
            (true, true) => "SERVER ROLE",
            (false, false) => "USER",
            (false, true) => "ROLE",
        };
        statements.push(Statement::plain(format!("DROP {what} {name};")));
        Ok(statements)
    }
}

fn principal(name: &str, group: bool, server: bool) -> Role {
    Role {
        name: name.to_owned(),
        login: !group,
        superuser: false,
        createdb: false,
        createrole: false,
        replication: false,
        connection_limit: -1,
        valid_until: None,
        system: false,
        current: false,
        inherit: true,
        editable: true,
        password_editable: server && !group,
        grantable: true,
        version: String::new(),
        group,
        server,
        connect: false,
        mapped: None,
    }
}

/// Principals the server makes for itself.
fn built_in(name: &str, server: bool) -> bool {
    if server {
        name == "public"
            || ["##", "NT AUTHORITY\\", "NT SERVICE\\"]
                .iter()
                .any(|p| name.starts_with(p))
    } else {
        ["public", "dbo", "guest", "sys", "INFORMATION_SCHEMA"].contains(&name)
    }
}

type Rows = Vec<Vec<Option<String>>>;

fn at(row: &[Option<String>], column: usize) -> &str {
    row.get(column)
        .and_then(Option::as_deref)
        .unwrap_or_default()
}

/// A catalog read is only sent again after a deadlock outside a transaction: the
/// deadlock ends the transaction, and what ran next would commit statement by
/// statement.
async fn rows(connection: &mut Connection, sql: &str) -> Result<Rows> {
    if connection.in_transaction {
        connection.link.rows(sql).await.map_err(db_error)
    } else {
        connection.link.catalog_rows(sql).await
    }
}

fn keyed(name: &str, server: bool) -> String {
    if server {
        format!("{SERVER}{name}")
    } else {
        name.to_owned()
    }
}

/// What fixed database roles give on every table, without a grant.
const FIXED: [(&str, bool, &[Privilege]); 5] = [
    ("db_datareader", false, &[Privilege::Select]),
    (
        "db_datawriter",
        false,
        &[Privilege::Insert, Privilege::Update, Privilege::Delete],
    ),
    ("db_owner", false, &Privilege::ALL),
    ("db_denydatareader", true, &[Privilege::Select]),
    (
        "db_denydatawriter",
        true,
        &[Privilege::Insert, Privilege::Update, Privilege::Delete],
    ),
];

#[async_trait]
impl Admin for Connection {
    async fn snapshot(&mut self) -> Result<Snapshot> {
        let me = rows(
            self,
            "SELECT ORIGINAL_LOGIN(), USER_NAME(), \
                    CONVERT(int, SERVERPROPERTY('EngineEdition')), \
                    HAS_PERMS_BY_NAME(NULL, NULL, 'ALTER ANY LOGIN'), \
                    HAS_PERMS_BY_NAME(DB_NAME(), 'DATABASE', 'ALTER ANY USER')",
        )
        .await?;
        let me = me.first().map(Vec::as_slice).unwrap_or_default();
        let (login, user) = (at(me, 0).to_owned(), at(me, 1).to_owned());
        // Azure SQL Database keeps its logins in `master`, apart from this screen.
        let logins = at(me, 2) != "5";
        let can_create = at(me, 3) == "1" || at(me, 4) == "1";

        let mut roles = Vec::new();
        let mut members = Vec::new();
        if logins {
            let sql = "SELECT name, type, is_disabled, is_fixed_role FROM sys.server_principals \
                       WHERE type IN ('S', 'U', 'G', 'R', 'E', 'X') ORDER BY name";
            for row in rows(self, sql).await? {
                let (name, group) = (at(&row, 0), at(&row, 1).trim() == "R");
                roles.push(Role {
                    login: !group && at(&row, 2) != "1",
                    system: at(&row, 3) == "1" || built_in(name, true),
                    current: !group && name == login,
                    ..principal(&keyed(name, true), group, true)
                });
            }
        }
        let sql = "SELECT p.name, p.type, p.is_fixed_role, l.name \
                   FROM sys.database_principals p \
                   LEFT JOIN sys.server_principals l ON l.sid = p.sid AND l.type <> 'R' \
                   WHERE p.type IN ('S', 'U', 'G', 'R', 'E', 'X') ORDER BY p.name";
        for row in rows(self, sql).await? {
            let (name, group) = (at(&row, 0), at(&row, 1).trim() == "R");
            roles.push(Role {
                login: !group,
                system: at(&row, 2) == "1" || built_in(name, false),
                current: !group && name == user,
                mapped: row.get(3).cloned().flatten(),
                ..principal(name, group, false)
            });
        }

        for (server, kind) in [(false, "database"), (true, "server")] {
            if server && !logins {
                continue;
            }
            let sql = format!(
                "SELECT r.name, m.name FROM sys.{kind}_role_members x \
                 JOIN sys.{kind}_principals r ON r.principal_id = x.role_principal_id \
                 JOIN sys.{kind}_principals m ON m.principal_id = x.member_principal_id \
                 ORDER BY 1, 2"
            );
            members.extend(rows(self, &sql).await?.iter().map(|row| Member {
                group: keyed(at(row, 0), server),
                member: keyed(at(row, 1), server),
                inherits: true,
                admin: false,
                manages: false,
            }));
        }

        let sql = "SELECT p.name, 'SCHEMA', s.name FROM sys.schemas s \
                   JOIN sys.database_principals p ON p.principal_id = s.principal_id \
                   WHERE p.is_fixed_role = 0 \
                     AND p.name NOT IN ('dbo', 'guest', 'sys', 'INFORMATION_SCHEMA') \
                   UNION ALL SELECT p.name, 'ROLE', r.name FROM sys.database_principals r \
                   JOIN sys.database_principals p ON p.principal_id = r.owning_principal_id \
                   WHERE r.type = 'R' AND r.is_fixed_role = 0 ORDER BY 1, 2, 3";
        let mut owns: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows(self, sql).await? {
            owns.entry(at(&row, 0).to_owned())
                .or_default()
                .push(owned(at(&row, 1), at(&row, 2)));
        }

        Ok(Snapshot {
            roles,
            members,
            can_create,
            logins,
            owned: owns,
            ..Default::default()
        }
        .stamp())
    }

    async fn schemas(&mut self) -> Result<Vec<String>> {
        let sql = "SELECT name FROM sys.schemas \
                   WHERE schema_id < 16384 AND name NOT IN ('sys', 'INFORMATION_SCHEMA', 'guest') \
                   ORDER BY CASE name WHEN 'dbo' THEN 0 ELSE 1 END, name";
        Ok(rows(self, sql)
            .await?
            .iter()
            .map(|row| at(row, 0).to_owned())
            .collect())
    }

    async fn grants(&mut self, schema: &str) -> Result<Grants> {
        let schema = literal(schema);
        let sql = format!(
            "SELECT name FROM sys.tables WHERE schema_id = SCHEMA_ID({schema}) \
             AND is_ms_shipped = 0 ORDER BY name"
        );
        let tables: Vec<PrivilegeTable> = rows(self, &sql)
            .await?
            .iter()
            .map(|row| PrivilegeTable {
                name: at(row, 0).to_owned(),
                grantable: Privilege::ALL.to_vec(),
            })
            .collect();

        let mut found = Grants::default();
        let holder = |name: &str| (name != "public").then(|| name.to_owned());
        let sql = format!(
            "SELECT p.name, t.name, d.permission_name, d.state, c.name \
             FROM sys.database_permissions d \
             JOIN sys.database_principals p ON p.principal_id = d.grantee_principal_id \
             JOIN sys.tables t ON t.object_id = d.major_id \
             LEFT JOIN sys.columns c ON c.object_id = d.major_id AND c.column_id = d.minor_id \
             WHERE d.class = 1 AND t.schema_id = SCHEMA_ID({schema}) \
             ORDER BY 1, 2, 3, 5"
        );
        for row in rows(self, &sql).await? {
            let Some(privilege) = privilege(at(&row, 2)) else {
                continue;
            };
            let (role, table, state) = (holder(at(&row, 0)), at(&row, 1).to_owned(), at(&row, 3));
            match row.get(4).cloned().flatten() {
                Some(column) => found.columns.push(ColumnGrant {
                    role,
                    table,
                    privilege,
                    column,
                    grantable: state == "W",
                    denied: state == "D",
                }),
                None => {
                    let grant = Grant {
                        role,
                        table,
                        privilege,
                    };
                    if state == "D" {
                        found.denied.push(grant);
                    } else {
                        found.grants.push(grant);
                    }
                }
            }
        }

        let sql = format!(
            "SELECT p.name, d.permission_name, d.state, \
                    CASE d.class WHEN 0 THEN 'DATABASE' ELSE 'SCHEMA' END \
             FROM sys.database_permissions d \
             JOIN sys.database_principals p ON p.principal_id = d.grantee_principal_id \
             WHERE d.class = 0 OR (d.class = 3 AND d.major_id = SCHEMA_ID({schema})) \
             ORDER BY 1, 2, 4"
        );
        let mut wider: Vec<(Option<String>, Privilege, bool, String)> = Vec::new();
        for row in rows(self, &sql).await? {
            let (name, state) = (at(&row, 1), at(&row, 2));
            for p in Privilege::ALL {
                if name == p.sql() || name == "CONTROL" {
                    let from = format!("{name} ON {}", at(&row, 3));
                    wider.push((holder(at(&row, 0)), p, state == "D", from));
                }
            }
        }
        for (role, denies, privileges) in FIXED {
            for &privilege in privileges {
                wider.push((Some(role.to_owned()), privilege, denies, role.to_owned()));
            }
        }
        for (role, privilege, denied, from) in wider {
            if denied {
                found.denied.extend(tables.iter().map(|table| Grant {
                    role: role.clone(),
                    table: table.name.clone(),
                    privilege,
                }));
            } else {
                found.implied.push(Implied {
                    role,
                    privilege,
                    table: None,
                    from,
                });
            }
        }
        found.tables = tables;
        Ok(found)
    }

    async fn execute(&mut self, sql: &str) -> Result<()> {
        self.link.run(sql).await
    }

    async fn begin(&mut self) -> Result<()> {
        // Fail instead of waiting forever on a lock another transaction holds.
        self.link
            .run("SET XACT_ABORT ON; SET LOCK_TIMEOUT 10000; BEGIN TRANSACTION")
            .await?;
        self.in_transaction = true;
        Ok(())
    }

    async fn commit(&mut self) -> Result<()> {
        self.link.run("COMMIT TRANSACTION").await
    }

    async fn rollback(&mut self) -> Result<()> {
        self.link
            .run("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION")
            .await
    }
}

fn privilege(name: &str) -> Option<Privilege> {
    Privilege::ALL.into_iter().find(|p| p.sql() == name)
}

#[async_trait]
impl Managed for SqlServerSession {
    type Admin = Connection;
    type Dialect = SqlServer;

    fn dialect(&self) -> SqlServer {
        SqlServer
    }

    fn kept(&self) -> &Kept {
        &self.role_plan
    }

    fn may_write(&self) -> bool {
        self.writable()
    }

    async fn admin(&self) -> Result<Connection> {
        Ok(Connection {
            link: self.open_admin().await?,
            in_transaction: false,
        })
    }
}

#[cfg(test)]
mod tests;
