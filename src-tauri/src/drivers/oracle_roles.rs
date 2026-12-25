//! Users, roles and object privileges of Oracle. Every statement commits on its
//! own, so nothing here is all-or-nothing. The server takes a new password in the
//! statement; auditing and `V$SQL` hide it, SQL traces may not. A user that owns
//! objects is not deleted: only `CASCADE` would do it, which destroys them.

use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;

use super::oracle::{Link, OracleSession};
use super::oracle_edit::identifier;
use super::roles::{Grant, Implied, Privilege, PrivilegeTable, Role, RoleEdit};
use super::roles_admin::{
    Admin, ColumnGrant, Dialect, Grants, Kept, Managed, Member, Script, Snapshot, Statement,
    TableChange, check_new_name,
};
use super::{DbError, Result, Session};

/// A password is written as a quoted name, which holds no quote.
fn password(value: &str) -> Result<String> {
    if value.contains('"') {
        return Err(DbError::other("This password cannot be used"));
    }
    Ok(format!("\"{value}\""))
}

/// The system privileges the screen shows as attributes.
const SESSION: &str = "CREATE SESSION";
const USERS: &str = "CREATE USER";

pub(super) struct Oracle;

impl Dialect for Oracle {
    const ATOMIC: bool = false;

    fn new_role(&self, _: &Snapshot, edit: &RoleEdit) -> Result<Role> {
        check_new_name(&edit.name, true, 128)?;
        Ok(account(&edit.name, edit.group))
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
        } else {
            let lock = match edit.login {
                Some(false) => " ACCOUNT LOCK",
                Some(true) if !edit.create => " ACCOUNT UNLOCK",
                _ => "",
            };
            let (verb, target) = if edit.create {
                ("CREATE USER", &mut script.creates)
            } else {
                ("ALTER USER", &mut script.alters)
            };
            match &edit.password {
                Some(secret) => {
                    target.push(Statement::secret(secret.expose(), password, |password| {
                        format!("{verb} {name} IDENTIFIED BY {password}{lock};")
                    })?)
                }
                None if edit.create => {
                    return Err(DbError::other("Enter or generate a password."));
                }
                None if !lock.is_empty() => {
                    target.push(Statement::plain(format!("{verb} {name}{lock};")));
                }
                None => {}
            }
        }
        for (value, privilege) in [(edit.connect, SESSION), (edit.createrole, USERS)] {
            match value {
                Some(true) => script
                    .grants
                    .push(Statement::plain(format!("GRANT {privilege} TO {name};"))),
                Some(false) if !edit.create => script
                    .revokes
                    .push(Statement::plain(format!("REVOKE {privilege} FROM {name};"))),
                _ => {}
            }
        }
        Ok(())
    }

    fn membership(&self, group: &Role, member: &Role, join: bool) -> Result<Statement> {
        let (group, member) = (identifier(&group.name)?, identifier(&member.name)?);
        Ok(Statement::plain(if join {
            format!("GRANT {group} TO {member};")
        } else {
            format!("REVOKE {group} FROM {member};")
        }))
    }

    fn privilege(&self, change: &TableChange<'_>, script: &mut Script) -> Result<()> {
        let target = format!(
            "{}.{}",
            identifier(change.schema)?,
            identifier(change.table)?
        );
        let name = identifier(&change.role.name)?;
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
            let option = if column.grantable {
                " WITH GRANT OPTION"
            } else {
                ""
            };
            script.revokes.push(Statement::plain(format!(
                "GRANT {} ({}) ON {target} TO {name}{option};",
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
            identifier(&role.name)?
        ))])
    }
}

fn account(name: &str, group: bool) -> Role {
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

type Rows = Vec<Vec<Option<String>>>;

fn at(row: &[Option<String>], column: usize) -> &str {
    row.get(column)
        .and_then(Option::as_deref)
        .unwrap_or_default()
}

async fn rows(link: &mut Link, sql: &str, binds: &[&str]) -> Result<Rows> {
    let binds = binds.iter().map(|&v| v.to_owned()).collect();
    link.rows(sql, binds).await.map_err(|error| {
        // The `DBA_` views are out of reach.
        if error.message.starts_with("ORA-00942") {
            return DbError::other("This account cannot read the users of this server");
        }
        error
    })
}

fn privilege(name: &str) -> Option<Privilege> {
    Privilege::ALL.into_iter().find(|p| p.sql() == name)
}

/// `None` for `PUBLIC`.
fn holder(name: &str) -> Option<String> {
    (name != "PUBLIC").then(|| name.to_owned())
}

#[async_trait]
impl Admin for Link {
    async fn snapshot(&mut self) -> Result<Snapshot> {
        let me = rows(
            self,
            "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER'), \
                    (SELECT COUNT(*) FROM session_privs WHERE privilege = 'CREATE USER') FROM dual",
            &[],
        )
        .await?;
        let me = me.first().map(Vec::as_slice).unwrap_or_default();
        let (current, can_create) = (at(me, 0).to_owned(), at(me, 1) != "0");

        let sql = "SELECT grantee, privilege FROM dba_sys_privs \
                   WHERE privilege IN ('CREATE SESSION', 'CREATE USER')";
        let privileges: HashSet<(String, String)> = rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| (at(row, 0).to_owned(), at(row, 1).to_owned()))
            .collect();
        let has = |name: &str, privilege: &str| {
            privileges.contains(&(name.to_owned(), privilege.to_owned()))
        };

        let sql = "SELECT username, account_status, oracle_maintained, 'N' FROM dba_users \
                   UNION ALL SELECT role, 'OPEN', oracle_maintained, 'Y' FROM dba_roles ORDER BY 1";
        let roles: Vec<Role> = rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| {
                let (name, group) = (at(row, 0), at(row, 3) == "Y");
                Role {
                    login: !group && !at(row, 1).contains("LOCKED"),
                    system: at(row, 2) == "Y",
                    current: !group && name == current,
                    connect: has(name, SESSION),
                    createrole: has(name, USERS),
                    ..account(name, group)
                }
            })
            .collect();

        let sql = "SELECT granted_role, grantee, admin_option, default_role FROM dba_role_privs \
                   WHERE grantee <> 'PUBLIC' ORDER BY 1, 2";
        let members = rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| {
                let (group, admin) = (at(row, 0).to_owned(), at(row, 2) == "YES");
                Member {
                    member: at(row, 1).to_owned(),
                    manages: admin && !roles.iter().any(|r| r.name == group && r.system),
                    inherits: at(row, 3) == "YES",
                    admin,
                    group,
                }
            })
            .collect();

        let sql = "SELECT owner, COUNT(*) FROM dba_objects WHERE oracle_maintained = 'N' \
                   GROUP BY owner";
        let objects: BTreeMap<String, u32> = rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| (at(row, 0).to_owned(), at(row, 1).parse().unwrap_or(1)))
            .collect();

        Ok(Snapshot {
            roles,
            members,
            can_create,
            objects,
            ..Default::default()
        }
        .stamp())
    }

    async fn schemas(&mut self) -> Result<Vec<String>> {
        let sql = "SELECT username FROM all_users \
                   WHERE oracle_maintained = 'N' \
                      OR username = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') \
                   ORDER BY CASE username \
                            WHEN SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') THEN 0 ELSE 1 END, username";
        Ok(rows(self, sql, &[])
            .await?
            .iter()
            .map(|row| at(row, 0).to_owned())
            .collect())
    }

    async fn grants(&mut self, schema: &str) -> Result<Grants> {
        let sql = "SELECT table_name FROM all_tables WHERE owner = :1 \
                   AND nested = 'NO' AND secondary = 'N' ORDER BY table_name";
        let tables = rows(self, sql, &[schema])
            .await?
            .iter()
            .map(|row| PrivilegeTable {
                name: at(row, 0).to_owned(),
                grantable: Privilege::ALL.to_vec(),
            })
            .collect();

        let mut grants = Vec::new();
        let mut implied = Vec::new();
        let sql = "SELECT grantee, table_name, privilege FROM dba_tab_privs WHERE owner = :1 \
                   AND privilege IN ('SELECT', 'INSERT', 'UPDATE', 'DELETE', 'READ') \
                   ORDER BY 1, 2, 3";
        for row in rows(self, sql, &[schema]).await? {
            let (role, table) = (holder(at(&row, 0)), at(&row, 1).to_owned());
            match privilege(at(&row, 2)) {
                Some(privilege) => grants.push(Grant {
                    role,
                    table,
                    privilege,
                }),
                // `READ` selects, but is not revoked as `SELECT`.
                None => implied.push(Implied {
                    role,
                    privilege: Privilege::Select,
                    table: Some(table),
                    from: "READ".to_owned(),
                }),
            }
        }
        // Two grantors make two rows.
        grants.dedup();

        let sql = "SELECT grantee, privilege FROM dba_sys_privs WHERE privilege IN \
                   ('SELECT ANY TABLE', 'READ ANY TABLE', 'INSERT ANY TABLE', \
                    'UPDATE ANY TABLE', 'DELETE ANY TABLE') ORDER BY 1, 2";
        for row in rows(self, sql, &[]).await? {
            let from = at(&row, 1);
            let word = from.split(' ').next().unwrap_or_default();
            let privilege = privilege(word).unwrap_or(Privilege::Select);
            implied.push(Implied {
                role: holder(at(&row, 0)),
                privilege,
                table: None,
                from: from.to_owned(),
            });
        }

        let sql = "SELECT grantee, table_name, privilege, column_name, grantable \
                   FROM dba_col_privs WHERE owner = :1 ORDER BY 1, 2, 3, 4";
        let columns = rows(self, sql, &[schema])
            .await?
            .iter()
            .filter_map(|row| {
                Some(ColumnGrant {
                    role: holder(at(row, 0)),
                    table: at(row, 1).to_owned(),
                    privilege: privilege(at(row, 2))?,
                    column: at(row, 3).to_owned(),
                    grantable: at(row, 4) == "YES",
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
        // The server takes no `;`, which is shown as in a script.
        let sql = sql.strip_suffix(';').unwrap_or(sql).to_owned();
        Link::execute(self, sql).await.map(drop)
    }
}

#[async_trait]
impl Managed for OracleSession {
    type Admin = Link;
    type Dialect = Oracle;

    fn dialect(&self) -> Oracle {
        Oracle
    }

    fn kept(&self) -> &Kept {
        &self.role_plan
    }

    fn may_write(&self) -> bool {
        self.writable()
    }

    async fn admin(&self) -> Result<Link> {
        self.open_admin().await
    }
}

#[cfg(test)]
mod tests;
