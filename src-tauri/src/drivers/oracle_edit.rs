//! The table editor for Oracle. What is reviewed is what runs, so the values
//! are written into the SQL as literals of each column's type, which is why the
//! columns of a table are remembered from the load to the review and the apply.
//!
//! Each column is read as text the server writes, and a row that must not have
//! changed is compared with that same text.

use std::collections::HashMap;
use std::time::Duration;

use super::oracle::{Link, quote, refuse_user_code};
use super::oracle_literal::{Kind, holds, kind_of, literal, presence, selected, text, with_empty};
use super::postgres::clip;
use super::{
    Change, Column, ColumnValue, DbError, ErrorKind, Result, ScriptSink, TableData, TableRef,
};
use crate::oraclesql::{self, Statement};

/// How long the read of a table, and each statement of a change, may take.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Seconds a change waits for a lock held by someone else.
const LOCK_WAIT: u32 = 10;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Field {
    pub(super) name: String,
    /// With its size, as shown.
    data_type: String,
    pub(super) kind: Kind,
    nullable: bool,
    /// The server writes it, or the editor cannot.
    generated: bool,
}

/// What the statements of a table depend on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shape {
    columns: Vec<Field>,
    /// In key order.
    primary_key: Vec<String>,
}

struct Known {
    loaded: Shape,
    /// What the SQL last shown for review was written from.
    reviewed: Option<Shape>,
}

/// The tables loaded by this session.
#[derive(Default)]
pub(super) struct Shapes(std::sync::Mutex<HashMap<(String, String), Known>>);

fn name_of(table: &TableRef) -> (String, String) {
    (table.schema.clone(), table.name.clone())
}

impl Shapes {
    fn with<T>(&self, table: &TableRef, read: impl FnOnce(&mut Known) -> T) -> Result<T> {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        tables
            .get_mut(&name_of(table))
            .map(read)
            .ok_or_else(changed_table)
    }

    pub(super) fn remember(&self, table: &TableRef, loaded: Shape) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = name_of(table);
        let reviewed = tables.remove(&key).and_then(|known| known.reviewed);
        tables.insert(key, Known { loaded, reviewed });
    }

    /// The loaded table, for SQL that is about to be reviewed.
    pub(super) fn review(&self, table: &TableRef) -> Result<Shape> {
        self.with(table, |known| {
            known.reviewed = Some(known.loaded.clone());
            known.loaded.clone()
        })
    }

    /// What the reviewed SQL was written from, so that a reload in between
    /// cannot change what runs.
    pub(super) fn reviewed(&self, table: &TableRef) -> Result<Shape> {
        self.with(table, |known| {
            known.reviewed.as_ref().unwrap_or(&known.loaded).clone()
        })
    }
}

fn changed_table() -> DbError {
    DbError::other("The columns of this table changed. Reload it and try again.")
}

/// A quoted name. Oracle allows neither a quote nor a NUL inside one.
pub(super) fn identifier(name: &str) -> Result<String> {
    if name.contains(['"', '\0']) {
        return Err(DbError::other("{0} has characters that are not allowed").arg(name));
    }
    Ok(quote(name))
}

pub(super) fn qualified(table: &TableRef) -> Result<String> {
    Ok(format!(
        "{}.{}",
        identifier(&table.schema)?,
        identifier(&table.name)?
    ))
}

fn field<'a>(shape: &'a Shape, name: &str) -> Result<&'a Field> {
    shape
        .columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(changed_table)
}

fn whole_key() -> DbError {
    DbError::other("A row needs its whole primary key")
}

fn held(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    holds(
        column.kind,
        &identifier(&column.name)?,
        &column.data_type,
        &column.name,
        value.value.as_deref(),
    )
}

/// The condition that finds one row by its primary key, so that its index is
/// used.
fn key_condition(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    let name = identifier(&column.name)?;
    let Some(was) = value.value.as_deref() else {
        return Err(whole_key());
    };
    Ok(match column.kind {
        Kind::Raw => held(shape, value)?,
        Kind::Rowid => format!("{name} = {}", text(was, false)),
        _ => format!(
            "{name} = {}",
            literal(column.kind, &column.name, Some(was))?
        ),
    })
}

/// The key, then what the row must still hold, so that a change made by someone
/// else in the meantime is not overwritten. A statement is never written without
/// it.
fn unchanged_row(shape: &Shape, key: &[ColumnValue], old: &[ColumnValue]) -> Result<String> {
    if key.is_empty() {
        return Err(whole_key());
    }
    let mut parts = key
        .iter()
        .map(|v| key_condition(shape, v))
        .collect::<Result<Vec<_>>>()?;
    // The key is compared again where its collation calls different texts equal.
    for value in old {
        let repeats_key = key.iter().any(|k| k.column == value.column);
        let is_text = matches!(field(shape, &value.column)?.kind, Kind::Char { .. });
        if !repeats_key || is_text {
            parts.push(held(shape, value)?);
        }
    }
    Ok(parts.join(" AND "))
}

fn assignment(shape: &Shape, value: &ColumnValue) -> Result<(String, String)> {
    let column = field(shape, &value.column)?;
    if column.generated {
        return Err(DbError::other("{0} cannot be written").arg(column.name.clone()));
    }
    Ok((
        identifier(&column.name)?,
        literal(column.kind, &column.name, value.value.as_deref())?,
    ))
}

/// One statement, without the `;` that ends it in a script.
struct Written {
    /// Locks the row that is to change, which must be exactly one.
    lock: Option<String>,
    sql: String,
}

fn written(shape: &Shape, table: &str, change: &Change) -> Result<Written> {
    let lock = |filter: &str| {
        Some(format!(
            "SELECT 1 FROM {table} WHERE {filter} FOR UPDATE WAIT {LOCK_WAIT}"
        ))
    };
    Ok(match change {
        Change::Delete { key, old } => {
            let filter = unchanged_row(shape, key, old)?;
            Written {
                lock: lock(&filter),
                sql: format!("DELETE FROM {table} WHERE {filter}"),
            }
        }
        Change::Update { key, values, old } => {
            if values.is_empty() {
                return Err(DbError::other("Nothing to change"));
            }
            let set = values
                .iter()
                .map(|v| assignment(shape, v).map(|(name, value)| format!("{name} = {value}")))
                .collect::<Result<Vec<_>>>()?;
            let filter = unchanged_row(shape, key, old)?;
            Written {
                lock: lock(&filter),
                sql: format!("UPDATE {table} SET {} WHERE {filter}", set.join(", ")),
            }
        }
        Change::Insert { values } => {
            let (columns, literals): (Vec<_>, Vec<_>) = if values.is_empty() {
                // Oracle has no `DEFAULT VALUES`.
                let column = shape
                    .columns
                    .first()
                    .ok_or_else(changed_table)?
                    .name
                    .clone();
                let column = shape
                    .columns
                    .iter()
                    .find(|c| !c.generated)
                    .map_or(column, |c| c.name.clone());
                (vec![identifier(&column)?], vec!["DEFAULT".to_owned()])
            } else {
                values
                    .iter()
                    .map(|v| assignment(shape, v))
                    .collect::<Result<Vec<_>>>()?
                    .into_iter()
                    .unzip()
            };
            Written {
                lock: None,
                sql: format!(
                    "INSERT INTO {table} ({}) VALUES ({})",
                    columns.join(", "),
                    literals.join(", ")
                ),
            }
        }
    })
}

/// One statement per change: deletes first and inserts last, so a removed row
/// frees its unique values for the others.
fn script(shape: &Shape, table: &TableRef, changes: &[Change]) -> Result<Vec<Written>> {
    let table = qualified(table)?;
    let mut ordered: Vec<&Change> = changes.iter().collect();
    ordered.sort_by_key(|change| match change {
        Change::Delete { .. } => 0,
        Change::Update { .. } => 1,
        Change::Insert { .. } => 2,
    });
    ordered.iter().map(|c| written(shape, &table, c)).collect()
}

/// The statements as shown for review.
pub(super) fn statements(
    shape: &Shape,
    table: &TableRef,
    changes: &[Change],
) -> Result<Vec<String>> {
    Ok(script(shape, table, changes)?
        .into_iter()
        .map(|w| format!("{};", w.sql))
        .collect())
}

/// Refuses changes unless each row is identified by exactly the primary key.
fn check_keys(primary_key: &[String], changes: &[Change]) -> Result<()> {
    if primary_key.is_empty() {
        return Err(DbError::other("This table has no primary key"));
    }
    let mut expected: Vec<&str> = primary_key.iter().map(String::as_str).collect();
    expected.sort_unstable();
    let whole = |key: &[ColumnValue]| {
        let mut columns: Vec<&str> = key.iter().map(|v| v.column.as_str()).collect();
        columns.sort_unstable();
        columns == expected
    };
    let ok = changes.iter().all(|change| match change {
        Change::Insert { .. } => true,
        Change::Update { key, .. } | Change::Delete { key, .. } => whole(key),
    });
    if !ok {
        return Err(DbError::other(
            "The primary key of this table changed. Reload it and try again.",
        ));
    }
    Ok(())
}

async fn describe(link: &mut Link, table: &TableRef) -> Result<Shape> {
    let names = vec![table.schema.clone(), table.name.clone()];
    // Invisible columns are left out, as by `SELECT *`.
    let sql = format!(
        "SELECT c.column_name, {}, c.data_type, c.data_type_owner, c.nullable, c.virtual_column, \
           (SELECT i.generation_type FROM all_tab_identity_cols i WHERE i.owner = c.owner \
            AND i.table_name = c.table_name AND i.column_name = c.column_name) \
         FROM all_tab_cols c WHERE c.owner = :1 AND c.table_name = :2 \
           AND c.hidden_column = 'NO' \
           AND EXISTS (SELECT 1 FROM all_tables t WHERE t.owner = c.owner \
                       AND t.table_name = c.table_name) \
         ORDER BY c.column_id",
        super::oracle::COLUMN_TYPE
    );
    let columns: Vec<Field> = link
        .rows(sql, names.clone())
        .await?
        .into_iter()
        .map(|row| {
            let value = |at: usize| row[at].clone().unwrap_or_default();
            let kind = kind_of(&value(2), row[3].is_some());
            Field {
                name: value(0),
                data_type: value(1),
                kind,
                nullable: value(4) == "Y",
                generated: value(5) == "YES"
                    || value(6) == "ALWAYS"
                    || matches!(
                        kind,
                        Kind::Long
                            | Kind::LongRaw
                            | Kind::Xml
                            | Kind::Vector
                            | Kind::Rowid
                            | Kind::Other
                    ),
            }
        })
        .collect();
    if columns.is_empty() {
        return Err(DbError::other("Table not found"));
    }
    // A disabled key lets two rows share a value.
    let primary_key = link
        .rows(
            "SELECT p.column_name FROM all_constraints k \
             JOIN all_cons_columns p ON p.owner = k.owner \
               AND p.constraint_name = k.constraint_name \
             WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type = 'P' \
               AND k.status = 'ENABLED' ORDER BY p.position",
            names,
        )
        .await?
        .into_iter()
        .filter_map(|row| row.into_iter().next().flatten())
        .collect();
    Ok(Shape {
        columns,
        primary_key,
    })
}

/// The query of the rows matching `filter`.
fn query(shape: &Shape, table: &TableRef, filter: &str, limit: usize) -> Result<String> {
    let names = shape
        .columns
        .iter()
        .map(|c| identifier(&c.name))
        .collect::<Result<Vec<_>>>()?;
    let mut columns: Vec<String> = shape
        .columns
        .iter()
        .zip(&names)
        .map(|(c, name)| selected(c.kind, name, &c.data_type))
        .collect();
    let kinds = shape.columns.iter().map(|c| c.kind);
    columns.extend(presence(kinds.zip(names.iter().map(String::as_str))));
    let mut sql = format!("SELECT {} FROM {}", columns.join(", "), qualified(table)?);
    if !filter.trim().is_empty() {
        // On its own lines, so a trailing comment cannot swallow the rest.
        sql = format!("{sql} WHERE (\n{filter}\n)");
    }
    if !shape.primary_key.is_empty() {
        // By the column, not by the text selected under its name.
        let order = shape
            .primary_key
            .iter()
            .map(|c| Ok(format!("{}.{}", qualified(table)?, identifier(c)?)))
            .collect::<Result<Vec<_>>>()?;
        sql = format!("{sql} ORDER BY {}", order.join(", "));
    }
    Ok(format!("{sql} FETCH FIRST {} ROWS ONLY", limit + 1))
}

fn refused_filter(line: u32) -> DbError {
    let mut error = DbError::new(
        ErrorKind::ReadOnly,
        "A filter is one condition: it cannot hold another statement, a command that writes or a function of your own",
    );
    error.line = Some(line);
    error
}

/// The rows matching `filter`, on a read-only connection of their own.
pub(super) async fn read(
    link: &mut Link,
    table: &TableRef,
    filter: &str,
    limit: usize,
    read_only: bool,
) -> Result<(TableData, Shape)> {
    let filtered = !filter.trim().is_empty();
    if filtered {
        oraclesql::is_condition(filter).map_err(refused_filter)?;
    }
    // The filter may name a function without calling it as one, or a view or a
    // virtual column that calls one.
    if filtered || read_only {
        let sql = format!("SELECT * FROM {} WHERE (\n{filter}\n)", qualified(table)?);
        refuse_user_code(link, &Statement { sql, line: 1 }).await?;
    }
    let shape = describe(link, table).await?;
    let sql = query(&shape, table, filter, limit)?;
    if !link.sealed() {
        link.execute("SET TRANSACTION READ ONLY".into()).await?;
    }
    link.limit(Some(TIMEOUT)).await?;
    let found = link.rows(sql, Vec::new()).await?;

    let truncated = found.len() > limit;
    let mut clipped = Vec::new();
    let rows = found
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(r, row)| {
            with_empty(shape.columns.iter().map(|c| c.kind), row)
                .into_iter()
                .enumerate()
                .map(|(c, value)| {
                    value.map(|value| {
                        let (value, cut) = clip(&value);
                        if cut {
                            clipped.push((r, c));
                        }
                        value
                    })
                })
                .collect()
        })
        .collect();
    let data = TableData {
        columns: shape
            .columns
            .iter()
            .map(|c| Column {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                nullable: c.nullable,
                generated: c.generated,
            })
            .collect(),
        primary_key: shape.primary_key.clone(),
        rows,
        clipped,
        truncated,
    };
    Ok((data, shape))
}

/// Refuses text the database's character set cannot hold, which the server
/// would replace without an error.
async fn check_characters(link: &mut Link, shape: &Shape, changes: &[Change]) -> Result<()> {
    let charset = link
        .rows(
            "SELECT value FROM nls_database_parameters WHERE parameter = 'NLS_CHARACTERSET'",
            Vec::new(),
        )
        .await?;
    let charset = charset.first().and_then(|row| row[0].clone());
    if matches!(charset.as_deref(), Some("AL32UTF8" | "UTF8")) {
        return Ok(());
    }
    let values = changes.iter().flat_map(|change| match change {
        Change::Insert { values } | Change::Update { values, .. } => values.as_slice(),
        Change::Delete { .. } => &[],
    });
    for value in values {
        let column = field(shape, &value.column)?;
        let plain = !matches!(
            column.kind,
            Kind::Char { national: true } | Kind::Clob { national: true }
        );
        let Some(typed) = value.value.as_deref().filter(|v| plain && !v.is_ascii()) else {
            continue;
        };
        for part in typed.chars().collect::<Vec<_>>().chunks(500) {
            let part: String = part.iter().collect();
            let sql = format!(
                "SELECT CASE WHEN TO_NCHAR({}) = TO_NCHAR({}) THEN 1 ELSE 0 END FROM dual",
                text(&part, false),
                text(&part, true)
            );
            let found = link.rows(sql, Vec::new()).await?;
            if found.first().and_then(|row| row[0].as_deref()) != Some("1") {
                return Err(DbError::other("{0} cannot hold some of these characters")
                    .arg(column.name.clone()));
            }
        }
    }
    Ok(())
}

fn row_gone(sql: &str) -> DbError {
    let mut error = DbError::other(
        "A row was changed or removed by someone else, so nothing was applied. Reload the table.",
    );
    error.detail = Some(sql.to_owned());
    error
}

fn of_statement(mut error: DbError, sql: &str) -> DbError {
    // Another transaction holds the row or the table.
    if ["ORA-00054", "ORA-30006"]
        .iter()
        .any(|code| error.message.starts_with(code))
    {
        error.hint = Some(
            "Someone else holds a lock. Commit or roll back that transaction, then try again."
                .into(),
        );
    }
    error.detail = Some(sql.to_owned());
    error
}

async fn run_one(link: &mut Link, written: &Written) -> Result<()> {
    let sql = &written.sql;
    if let Some(lock) = &written.lock {
        let held = link
            .rows(lock.clone(), Vec::new())
            .await
            .map_err(|e| of_statement(e, sql))?;
        if held.len() != 1 {
            return Err(row_gone(sql));
        }
    }
    let affected = link
        .execute(sql.clone())
        .await
        .map_err(|e| of_statement(e, sql))?;
    if affected != 1 {
        return Err(row_gone(sql));
    }
    Ok(())
}

/// Runs the statements of `changes` in one transaction, on a connection of their
/// own.
pub(super) async fn apply(
    link: &mut Link,
    table: &TableRef,
    reviewed: &Shape,
    changes: &[Change],
    sent: ScriptSink<'_>,
) -> Result<()> {
    let script = script(reviewed, table, changes)?;
    link.limit(Some(TIMEOUT)).await?;
    for setting in ["NLS_COMP", "NLS_SORT"] {
        link.execute(format!("ALTER SESSION SET {setting} = BINARY"))
            .await?;
    }
    let result = async {
        // Held until the end, so that the table cannot be altered.
        let lock = format!(
            "LOCK TABLE {} IN ROW SHARE MODE WAIT {LOCK_WAIT}",
            qualified(table)?
        );
        link.execute(lock.clone())
            .await
            .map_err(|e| of_statement(e, &lock))?;
        let shape = describe(link, table).await?;
        check_keys(&shape.primary_key, changes)?;
        if shape != *reviewed {
            return Err(changed_table());
        }
        check_characters(link, &shape, changes).await?;
        let shown: Vec<String> = script.iter().map(|w| format!("{};", w.sql)).collect();
        sent(&shown.join("\n"));
        for written in &script {
            run_one(link, written).await?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        // The error that matters is the one above; closing rolls back as well.
        let _ = link.rollback().await;
        return result;
    }
    link.commit().await.map_err(|mut error| {
        if error.kind == ErrorKind::Connection {
            error.hint = Some("Reload the table to check whether the changes were applied.".into());
        }
        error
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(columns: &[(&str, &str)]) -> Shape {
        Shape {
            columns: columns
                .iter()
                .map(|(name, data_type)| Field {
                    name: (*name).into(),
                    data_type: (*data_type).into(),
                    kind: kind_of(data_type, false),
                    nullable: true,
                    generated: false,
                })
                .collect(),
            primary_key: vec![columns[0].0.into()],
        }
    }

    fn table() -> TableRef {
        TableRef {
            database: "FREEPDB1".into(),
            schema: "TEIU".into(),
            name: "ORDERS".into(),
        }
    }

    fn value(column: &str, value: Option<&str>) -> ColumnValue {
        ColumnValue {
            column: column.into(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn refuses_a_name_with_a_quote() {
        // Act
        let result = identifier("a\" ; DROP TABLE x; --");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_delete_without_a_key() {
        // Arrange
        let change = Change::Delete {
            key: vec![],
            old: vec![],
        };

        // Act
        let result = statements(&shape(&[("ID", "NUMBER")]), &table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_to_delete_a_row_with_a_value_it_cannot_compare() {
        // Arrange
        let change = Change::Delete {
            key: vec![value("ID", Some("1"))],
            old: vec![value("NOTE", Some("x"))],
        };
        let shape = shape(&[("ID", "NUMBER"), ("NOTE", "LONG")]);

        // Act
        let result = statements(&shape, &table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn compares_the_old_text_byte_for_byte() {
        // Arrange
        let change = Change::Update {
            key: vec![value("ID", Some("1"))],
            values: vec![value("NAME", Some("b"))],
            old: vec![value("NAME", Some("a"))],
        };
        let shape = shape(&[("ID", "NUMBER"), ("NAME", "VARCHAR2")]);

        // Act
        let sql = statements(&shape, &table(), &[change]).unwrap();

        // Assert
        assert_eq!(
            sql,
            [
                "UPDATE \"TEIU\".\"ORDERS\" SET \"NAME\" = 'b' WHERE \"ID\" = 1 AND \
              STANDARD_HASH(\"NAME\") = STANDARD_HASH('a');"
            ]
        );
    }

    #[test]
    fn inserts_a_default_when_no_value_was_typed() {
        // Act
        let sql = statements(
            &shape(&[("ID", "NUMBER")]),
            &table(),
            &[Change::Insert { values: vec![] }],
        )
        .unwrap();

        // Assert
        assert_eq!(
            sql,
            ["INSERT INTO \"TEIU\".\"ORDERS\" (\"ID\") VALUES (DEFAULT);"]
        );
    }

    #[test]
    fn orders_deletes_before_inserts() {
        // Arrange
        let changes = [
            Change::Insert { values: vec![] },
            Change::Delete {
                key: vec![value("ID", Some("1"))],
                old: vec![],
            },
        ];

        // Act
        let sql = statements(&shape(&[("ID", "NUMBER")]), &table(), &changes).unwrap();

        // Assert
        assert!(sql[0].starts_with("DELETE"), "{sql:?}");
    }
}
