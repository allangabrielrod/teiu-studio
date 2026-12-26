//! Accounts (`user@host`), roles and table privileges of MySQL. Every statement
//! commits on its own, so nothing here is all-or-nothing. The server takes a new
//! password in the statement; it rewrites it in its own logs unless `--log-raw`
//! is on.

use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;
use mysql_async::prelude::Queryable;
use mysql_async::{Row, Value};

use super::mysql::{Link, MySqlSession, db_error, field, quote};
use super::roles::{Grant, Implied, Privilege, PrivilegeTable, Role, RoleEdit};
use super::roles_admin::{
    Admin, Dialect, Grants, Kept, Managed, Member, Script, Snapshot, Statement, TableChange,
    check_new_name,
};
use super::{DbError, Result, Session};
use crate::versions::Feature;

/// A string literal, as the sessions of the app read them.
fn literal(value: &str) -> Result<String> {
    if value.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    Ok(format!(
        "'{}'",
        value.replace('\\', "\\\\").replace('\'', "''")
    ))
}

fn identifier(name: &str) -> Result<String> {
    if name.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    Ok(quote(name))
}

/// The user and the host of `user@host`. A host holds no `@`.
fn parts(name: &str) -> (&str, &str) {
    name.rsplit_once('@').unwrap_or((name, "%"))
}

/// An account as statements write it.
fn account(name: &str) -> Result<String> {
    let (user, host) = parts(name);
    Ok(format!("{}@{}", literal(user)?, literal(host)?))
}

/// The name in `'user'@'host'`, as `information_schema` writes a grantee.
fn grantee(written: &str) -> String {
    let inner = written
        .strip_prefix('\'')
        .and_then(|w| w.strip_suffix('\''))
        .unwrap_or(written);
    match inner.rsplit_once("'@'") {
        Some((user, host)) => format!("{user}@{host}"),
        None => inner.to_owned(),
    }
}

fn privilege(name: &str) -> Option<Privilege> {
    Privilege::ALL.into_iter().find(|p| p.sql() == name)
}

pub(super) struct MySql;

impl MySql {
    fn alter(&self, role: &Role, edit: &RoleEdit, script: &mut Script) -> Result<()> {
        let name = account(&edit.name)?;
        let mut options = String::new();
        if let Some(limit) = edit.connection_limit
            && !(edit.create && limit == -1)
        {
            if limit == 0 || limit < -1 {
                return Err(DbError::other(
                    "The connection limit must be -1 or at least 1",
                ));
            }
            // Zero is the server's way of writing no limit.
            options.push_str(&format!(" WITH MAX_USER_CONNECTIONS {}", limit.max(0)));
        }
        match edit.login {
            Some(false) => options.push_str(" ACCOUNT LOCK"),
            Some(true) if !edit.create => options.push_str(" ACCOUNT UNLOCK"),
            _ => {}
        }
        let (verb, target) = if edit.create {
            ("CREATE USER", &mut script.creates)
        } else {
            ("ALTER USER", &mut script.alters)
        };
        debug_assert!(!role.group);
        match &edit.password {
            Some(password) => {
                target.push(Statement::secret(password.expose(), literal, |password| {
                    format!("{verb} {name} IDENTIFIED BY {password}{options};")
                })?)
            }
            None if edit.create => return Err(DbError::other("Enter or generate a password.")),
            None if !options.is_empty() => {
                target.push(Statement::plain(format!("{verb} {name}{options};")));
            }
            None => {}
        }
        Ok(())
    }
}

impl Dialect for MySql {
    const ATOMIC: bool = false;

    fn new_role(&self, _: &Snapshot, edit: &RoleEdit) -> Result<Role> {
        let (user, host) = edit
            .name
            .rsplit_once('@')
            .ok_or_else(|| DbError::other("Enter the host the account signs in from"))?;
        check_new_name(user, false, 32)?;
        let allowed = |c: char| c.is_ascii_alphanumeric() || "._-%:/".contains(c);
        if host.is_empty() || host.len() > 255 || !host.chars().all(allowed) {
            return Err(DbError::other("{0} has characters that are not allowed").arg(host));
        }
        Ok(new_account(&edit.name, edit.group))
    }

    fn attributes(
        &self,
        _: &Snapshot,
        role: &Role,
        edit: &RoleEdit,
        script: &mut Script,
    ) -> Result<()> {
        if role.group {
            if edit.create {
                script.creates.push(Statement::plain(format!(
                    "CREATE ROLE {};",
                    account(&edit.name)?
                )));
            }
        } else {
            self.alter(role, edit, script)?;
        }
        if let Some(on) = edit.createrole
            && (on || !edit.create)
        {
            let name = account(&edit.name)?;
            if on {
                script.grants.push(Statement::plain(format!(
                    "GRANT CREATE USER ON *.* TO {name};"
                )));
            } else {
                script.revokes.push(Statement::plain(format!(
                    "REVOKE CREATE USER ON *.* FROM {name};"
                )));
            }
        }
        Ok(())
    }

    fn membership(&self, group: &Role, member: &Role, join: bool) -> Result<Statement> {
        let (group, member) = (account(&group.name)?, account(&member.name)?);
        Ok(Statement::plain(if join {
            format!("GRANT {group} TO {member};")
        } else {
            format!("REVOKE {group} FROM {member};")
        }))
    }

    /// A granted role does nothing until it is on: it is added to those the
    /// account turns on when it signs in.
    fn after_memberships(
        &self,
        snapshot: &Snapshot,
        member: &Role,
        edit: &RoleEdit,
    ) -> Result<Option<Statement>> {
        if member.group || edit.add_groups.is_empty() || snapshot.all_roles_on {
            return Ok(None);
        }
        let mut names: Vec<&String> = snapshot
            .defaults
            .get(&member.name)
            .into_iter()
            .flatten()
            .filter(|role| !edit.remove_groups.contains(role))
            .chain(&edit.add_groups)
            .collect();
        names.sort();
        names.dedup();
        let names: Vec<String> = names
            .into_iter()
            .map(|n| account(n))
            .collect::<Result<_>>()?;
        Ok(Some(Statement::plain(format!(
            "SET DEFAULT ROLE {} TO {};",
            names.join(", "),
            account(&member.name)?
        ))))
    }

    fn privilege(&self, change: &TableChange<'_>, script: &mut Script) -> Result<()> {
        let target = format!(
            "{}.{}",
            identifier(change.schema)?,
            identifier(change.table)?
        );
        let name = account(&change.role.name)?;
        let list = change.list();
        if change.grant {
            script.grants.push(Statement::plain(format!(
                "GRANT {list} ON {target} TO {name};"
            )));
            return Ok(());
        }
        script.revokes.push(Statement::plain(format!(
            "REVOKE {list} ON {target} FROM {name};"
        )));
        // Revoking on a table also revokes on its columns, which the screen does
        // not show: grant those again.
        for column in change.columns() {
            script.revokes.push(Statement::plain(format!(
                "GRANT {} ({}) ON {target} TO {name};",
                column.privilege.sql(),
                identifier(&column.column)?
            )));
        }
        Ok(())
    }

    fn drop_role(&self, _: &Snapshot, role: &Role, _: &str) -> Result<Vec<Statement>> {
        let what = if role.group { "ROLE" } else { "USER" };
        Ok(vec![Statement::plain(format!(
            "DROP {what} {};",
            account(&role.name)?
        ))])
    }
}

fn new_account(name: &str, group: bool) -> Role {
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
        password_editable: !group,
        grantable: true,
        version: String::new(),
        group,
        server: false,
        connect: false,
        mapped: None,
    }
}

async fn rows(link: &mut Link, sql: &str, args: &[&str]) -> Result<Vec<Row>> {
    let params: Vec<Value> = args.iter().map(|&a| a.into()).collect();
    let rows = if params.is_empty() {
        link.conn.query(sql).await
    } else {
        link.conn.exec(sql, params).await
    };
    rows.map_err(|error| {
        // Access denied to a table of `mysql`.
        if matches!(&error, mysql_async::Error::Server(e) if e.code == 1142) {
            return DbError::other("This account cannot read the users of this server");
        }
        db_error(error)
    })
}

#[async_trait]
impl Admin for Link {
    async fn snapshot(&mut self) -> Result<Snapshot> {
        let me = rows(
            self,
            "SELECT CURRENT_USER(), @@activate_all_roles_on_login",
            &[],
        )
        .await?;
        let me = me
            .first()
            .ok_or_else(|| DbError::other("Nothing to change"))?;
        let (current, all_roles_on) = (field(me, 0), field(me, 1) == "1");

        let edges = rows(
            self,
            "SELECT from_user, from_host, to_user, to_host, with_admin_option \
             FROM mysql.role_edges ORDER BY 1, 2, 3, 4",
            &[],
        )
        .await?;
        let name = |row: &Row, at: usize| format!("{}@{}", field(row, at), field(row, at + 1));
        let granted: HashSet<String> = edges.iter().map(|row| name(row, 0)).collect();

        let mut defaults: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for row in rows(
            self,
            "SELECT user, host, default_role_user, default_role_host \
             FROM mysql.default_roles ORDER BY 1, 2, 3, 4",
            &[],
        )
        .await?
        {
            defaults
                .entry(name(&row, 0))
                .or_default()
                .push(name(&row, 2));
        }

        let sql = "SELECT user, host, account_locked, password_expired, \
                          authentication_string = '', max_user_connections, create_user_priv \
                   FROM mysql.user ORDER BY 1, 2";
        let roles = rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| {
                let found = name(row, 0);
                let locked = field(row, 2) == "Y";
                // A role is an account nobody can sign in with.
                let group = locked
                    && (granted.contains(&found) || (field(row, 3) == "Y" && field(row, 4) == "1"));
                let limit: i32 = field(row, 5).parse().unwrap_or(0);
                Role {
                    login: !group && !locked,
                    createrole: field(row, 6) == "Y",
                    connection_limit: if limit == 0 { -1 } else { limit },
                    system: found.starts_with("mysql."),
                    current: found == current,
                    ..new_account(&found, group)
                }
            })
            .collect();

        let members = edges
            .iter()
            .map(|row| {
                let (group, member) = (name(row, 0), name(row, 2));
                let on = all_roles_on
                    || defaults.get(&member).is_some_and(|d| d.contains(&group))
                    // Between roles, a granted one is always part of the other.
                    || granted.contains(&member);
                Member {
                    group,
                    member,
                    inherits: on,
                    admin: field(row, 4) == "Y",
                    manages: false,
                }
            })
            .collect();

        Ok(Snapshot {
            roles,
            members,
            // The server has the last word.
            can_create: true,
            defaults,
            all_roles_on,
            ..Default::default()
        }
        .stamp())
    }

    async fn schemas(&mut self) -> Result<Vec<String>> {
        let sql = "SELECT schema_name FROM information_schema.schemata \
                   WHERE schema_name NOT IN ('information_schema', 'mysql', 'performance_schema', 'sys') \
                   ORDER BY schema_name <=> DATABASE() DESC, 1";
        Ok(rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| field(row, 0))
            .collect())
    }

    async fn grants(&mut self, schema: &str) -> Result<Grants> {
        let sql = "SELECT table_name FROM information_schema.tables \
                   WHERE table_schema = ? AND table_type = 'BASE TABLE' ORDER BY table_name";
        let tables = rows(self, sql, &[schema])
            .await?
            .iter()
            .map(|row| PrivilegeTable {
                name: field(row, 0),
                grantable: Privilege::ALL.to_vec(),
            })
            .collect();

        let sql = "SELECT grantee, table_name, privilege_type FROM information_schema.table_privileges \
                   WHERE table_schema = ? ORDER BY 1, 2, 3";
        let grants = rows(self, sql, &[schema])
            .await?
            .iter()
            .filter_map(|row| {
                Some(Grant {
                    role: Some(grantee(&field(row, 0))),
                    table: field(row, 1),
                    privilege: privilege(&field(row, 2))?,
                })
            })
            .collect();

        // A database grant names a pattern.
        let sql = "SELECT grantee, privilege_type, concat(table_schema, '.*') \
                   FROM information_schema.schema_privileges WHERE ? LIKE table_schema \
                   UNION ALL SELECT grantee, privilege_type, '*.*' \
                   FROM information_schema.user_privileges ORDER BY 1, 2, 3";
        let implied = rows(self, sql, &[schema])
            .await?
            .iter()
            .filter_map(|row| {
                Some(Implied {
                    role: Some(grantee(&field(row, 0))),
                    privilege: privilege(&field(row, 1))?,
                    table: None,
                    from: field(row, 2),
                })
            })
            .collect();

        let sql = "SELECT grantee, table_name, privilege_type, column_name \
                   FROM information_schema.column_privileges WHERE table_schema = ? \
                   ORDER BY 1, 2, 3, 4";
        let columns = rows(self, sql, &[schema])
            .await?
            .iter()
            .filter_map(|row| {
                Some(super::roles_admin::ColumnGrant {
                    role: Some(grantee(&field(row, 0))),
                    table: field(row, 1),
                    privilege: privilege(&field(row, 2))?,
                    column: field(row, 3),
                    grantable: false,
                    denied: false,
                })
            })
            .collect();

        Ok(Grants {
            tables,
            grants,
            implied,
            denied: Vec::new(),
            columns,
        })
    }

    async fn execute(&mut self, sql: &str) -> Result<()> {
        self.conn.query_drop(sql).await.map_err(db_error)
    }
}

#[async_trait]
impl Managed for MySqlSession {
    type Admin = Link;
    type Dialect = MySql;

    fn dialect(&self) -> MySql {
        MySql
    }

    fn kept(&self) -> &Kept {
        &self.role_plan
    }

    fn may_write(&self) -> bool {
        self.writable()
    }

    async fn supported(&self) -> Result<()> {
        self.require(Feature::Users).await
    }

    async fn admin(&self) -> Result<Link> {
        let mut link = self.open_admin().await?;
        // Fail instead of waiting forever on a lock another session holds.
        link.execute("SET SESSION lock_wait_timeout = 10").await?;
        Ok(link)
    }
}

#[cfg(test)]
mod tests;
