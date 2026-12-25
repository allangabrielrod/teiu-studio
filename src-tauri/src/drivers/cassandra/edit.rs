//! The table editor. Cassandra has no transaction, and `INSERT` and `UPDATE`
//! create or replace whatever has the key, so each change is a lightweight
//! transaction of its own: a new row only if its key is free, and a change only
//! if the row still holds what was loaded.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use scylla::errors::{DbError as ServerError, ExecutionError, RequestAttemptError};
use scylla::response::{PagingState, PagingStateResponse};
use scylla::statement::Consistency;
use scylla::statement::unprepared::Statement;
use scylla::value::{CqlValue, Row};

use super::{
    CATALOG_TIMEOUT, CassandraSession, SchemaColumn, busy, cell, clip, locked, quote, request_error,
};
use crate::cql;
use crate::drivers::{
    Change, Column, ColumnValue, DbError, ErrorKind, Result, ScriptSink, TableData, TableRef,
};

/// What the editor needs of each column of the tables it loaded.
pub(super) type Loaded = HashMap<(String, String), Vec<Known>>;

#[derive(Clone)]
pub(super) struct Known {
    name: String,
    data_type: String,
    /// `partition_key`, `clustering`, `static` or `regular`.
    kind: String,
}

impl Known {
    fn is_key(&self) -> bool {
        matches!(self.kind.as_str(), "partition_key" | "clustering")
    }
}

impl From<&SchemaColumn> for Known {
    fn from(column: &SchemaColumn) -> Self {
        Self {
            name: column.name.clone(),
            data_type: column.data_type.clone(),
            kind: column.kind.clone(),
        }
    }
}

/// One change, as it will be sent.
pub(super) struct Planned {
    pub sql: String,
    /// What to tell when the server does not apply it.
    refused: &'static str,
    /// Reads the row first. A condition of only nulls is also true of a row that
    /// is not there, which the change would then create.
    exists: Option<String>,
}

const ROW_CHANGED: &str = "The row changed or no longer exists since it was loaded";
const ROW_EXISTS: &str = "A row with this key already exists, and it was not replaced";
pub(super) const UNKNOWN_OUTCOME: &str =
    "The server did not confirm the write: it may or may not have been applied";

/// `value` as a literal of a column of `data_type`, or why it is none.
pub(super) fn written(column: &str, data_type: &str, value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("null".into());
    };
    let quoted = || format!("'{}'", value.replace('\'', "''"));
    match data_type {
        // The server reads these from a string, and nothing in one can end it.
        "text" | "ascii" | "varchar" | "timestamp" | "date" | "time" | "inet" => Ok(quoted()),
        _ if cql::is_literal(value) => Ok(value.to_owned()),
        _ => Err(
            DbError::new(ErrorKind::Other, "The value of {0} is not a CQL {1}")
                .arg(column)
                .arg(data_type),
        ),
    }
}

fn find<'a>(columns: &'a [Known], name: &str) -> Result<&'a Known> {
    columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| DbError::other("The table has no column {0}").arg(name))
}

/// `"name" = literal` for each value.
fn equals(columns: &[Known], values: &[&ColumnValue]) -> Result<Vec<String>> {
    values
        .iter()
        .map(|v| {
            let column = find(columns, &v.column)?;
            let value = written(&v.column, &column.data_type, v.value.as_deref())?;
            Ok(format!("{} = {value}", quote(&v.column)))
        })
        .collect()
}

fn row_of(columns: &[Known], key: &[ColumnValue]) -> Result<String> {
    let whole = columns
        .iter()
        .filter(|c| c.is_key())
        .all(|c| key.iter().any(|k| k.column == c.name && k.value.is_some()));
    if !whole {
        return Err(DbError::other(
            "A row without its whole primary key cannot be changed here",
        ));
    }
    Ok(equals(columns, &key.iter().collect::<Vec<_>>())?.join(" AND "))
}

/// The conditions that hold while the row is as it was loaded. Only regular
/// columns are compared: a key cannot be, and a static one is not the row's.
fn unchanged(columns: &[Known], old: &[ColumnValue]) -> Result<(String, bool)> {
    let compared: Vec<&ColumnValue> = old
        .iter()
        .filter(|v| {
            columns
                .iter()
                .any(|c| c.name == v.column && c.kind == "regular")
        })
        .collect();
    if compared.is_empty() {
        return Ok(("IF EXISTS".into(), false));
    }
    let all_null = compared.iter().all(|v| v.value.is_none());
    let conditions = equals(columns, &compared)?.join(" AND ");
    Ok((format!("IF {conditions}"), all_null))
}

fn plan(target: &str, columns: &[Known], change: &Change) -> Result<Planned> {
    Ok(match change {
        Change::Insert { values } => {
            let mut names = Vec::new();
            let mut literals = Vec::new();
            // A null would leave a tombstone where nothing is.
            for value in values.iter().filter(|v| v.value.is_some()) {
                let column = find(columns, &value.column)?;
                names.push(quote(&value.column));
                literals.push(written(
                    &value.column,
                    &column.data_type,
                    value.value.as_deref(),
                )?);
            }
            Planned {
                sql: format!(
                    "INSERT INTO {target} ({}) VALUES ({}) IF NOT EXISTS",
                    names.join(", "),
                    literals.join(", ")
                ),
                refused: ROW_EXISTS,
                exists: None,
            }
        }
        Change::Update { key, values, old } => {
            for value in values {
                if find(columns, &value.column)?.kind != "regular" {
                    return Err(
                        DbError::other("The column {0} cannot be changed here").arg(&value.column)
                    );
                }
            }
            let row = row_of(columns, key)?;
            let set = equals(columns, &values.iter().collect::<Vec<_>>())?.join(", ");
            let (condition, all_null) = unchanged(columns, old)?;
            let keys: Vec<String> = key.iter().map(|k| quote(&k.column)).collect();
            Planned {
                sql: format!("UPDATE {target} SET {set} WHERE {row} {condition}"),
                refused: ROW_CHANGED,
                exists: all_null
                    .then(|| format!("SELECT {} FROM {target} WHERE {row}", keys.join(", "))),
            }
        }
        Change::Delete { key, old } => {
            let row = row_of(columns, key)?;
            let (condition, _) = unchanged(columns, old)?;
            Planned {
                sql: format!("DELETE FROM {target} WHERE {row} {condition}"),
                refused: ROW_CHANGED,
                exists: None,
            }
        }
    })
}

/// A failed write, told apart from one whose outcome is not known.
pub(super) fn write_error(error: ExecutionError) -> DbError {
    let unknown = matches!(
        &error,
        ExecutionError::LastAttemptError(RequestAttemptError::DbError(
            ServerError::WriteTimeout { .. } | ServerError::WriteFailure { .. },
            _
        ))
    );
    let mut error = request_error(error);
    if unknown {
        error.kind = ErrorKind::Connection;
    }
    if error.kind == ErrorKind::Connection {
        error.hint = Some(UNKNOWN_OUTCOME.to_owned());
    }
    error
}

impl CassandraSession {
    /// Runs one write of the app's making. `false` when it was conditional and
    /// the server did not apply it.
    pub(super) async fn write(&self, sql: &str) -> Result<bool> {
        let request = self.driver.query_unpaged(sql, ());
        let result = tokio::time::timeout(CATALOG_TIMEOUT, request)
            .await
            .map_err(|_| {
                let mut error =
                    DbError::new(ErrorKind::Connection, "The server did not answer in time");
                error.hint = Some(UNKNOWN_OUTCOME.to_owned());
                error
            })?
            .map_err(write_error)?;
        if !result.is_rows() {
            return Ok(true);
        }
        let result = result.into_rows_result().map_err(DbError::other)?;
        let applied = result
            .column_specs()
            .iter()
            .next()
            .is_some_and(|c| c.name() == "[applied]");
        if !applied {
            return Ok(true);
        }
        let row = result.maybe_first_row::<Row>().map_err(DbError::other)?;
        Ok(!matches!(
            row.and_then(|r| r.columns.into_iter().next().flatten()),
            Some(CqlValue::Boolean(false))
        ))
    }

    pub(super) async fn load_rows(
        &self,
        table: &TableRef,
        filter: &str,
        limit: usize,
    ) -> Result<TableData> {
        let mut tables = self.columns(&table.schema, Some(&table.name)).await?;
        let schema = tables
            .remove(&table.name)
            .ok_or_else(|| DbError::other("The table no longer exists"))?;
        let (condition, allow) = cql::filter_parts(filter)
            .ok_or_else(|| DbError::new(ErrorKind::Sql, "The filter must be one condition"))?;
        let names: Vec<String> = schema.iter().map(|c| quote(&c.name)).collect();
        let mut sql = format!(
            "SELECT {} FROM {}.{}",
            names.join(", "),
            quote(&table.schema),
            quote(&table.name)
        );
        if !condition.trim().is_empty() {
            sql = format!("{sql} WHERE {condition}");
        }
        // On a line of its own, past a comment that ends the condition.
        sql = format!("{sql}\nLIMIT {}", limit.saturating_add(1));
        if allow {
            sql.push_str(" ALLOW FILTERING");
        }

        let mut statement = Statement::new(sql);
        statement.set_page_size(1_000);
        let mut state = PagingState::start();
        let mut data = TableData {
            columns: schema
                .iter()
                .map(|c| Column {
                    name: c.name.clone(),
                    data_type: c.data_type.clone(),
                    nullable: c.rank().0 == 2,
                    // A static value belongs to the whole partition, and a
                    // counter can only be added to.
                    generated: c.kind == "static" || c.data_type == "counter",
                })
                .collect(),
            primary_key: schema
                .iter()
                .filter(|c| c.rank().0 < 2)
                .map(|c| c.name.clone())
                .collect(),
            rows: Vec::new(),
            clipped: Vec::new(),
            truncated: false,
        };
        loop {
            let request = self
                .driver
                .query_single_page(statement.clone(), (), state.clone());
            let (result, next) = tokio::time::timeout(CATALOG_TIMEOUT, request)
                .await
                .map_err(|_| {
                    DbError::new(ErrorKind::Connection, "The server did not answer in time")
                })?
                .map_err(request_error)?;
            let result = result.into_rows_result().map_err(DbError::other)?;
            for row in result.rows::<Row>().map_err(DbError::other)? {
                let row = row.map_err(DbError::other)?;
                if data.rows.len() == limit {
                    data.truncated = true;
                    break;
                }
                let at = data.rows.len();
                let cells = row.columns.iter().enumerate().map(|(column, value)| {
                    value.as_ref().map(|value| {
                        let (text, cut) = clip(&cell(value));
                        if cut {
                            data.clipped.push((at, column));
                        }
                        text
                    })
                });
                let cells = cells.collect();
                data.rows.push(cells);
            }
            match next {
                PagingStateResponse::HasMorePages { state: more } if !data.truncated => {
                    state = more
                }
                _ => break,
            }
        }
        locked(&self.loaded).insert(
            (table.schema.clone(), table.name.clone()),
            schema.iter().map(Known::from).collect(),
        );
        Ok(data)
    }

    pub(super) fn planned(&self, table: &TableRef, changes: &[Change]) -> Result<Vec<Planned>> {
        let columns = locked(&self.loaded)
            .get(&(table.schema.clone(), table.name.clone()))
            .cloned()
            .ok_or_else(|| DbError::other("Load the table again"))?;
        if columns.iter().any(|c| c.data_type == "counter") {
            return Err(DbError::other(
                "A counter table cannot be edited here: change its counters in the editor",
            ));
        }
        let target = format!("{}.{}", quote(&table.schema), quote(&table.name));
        changes
            .iter()
            .map(|change| plan(&target, &columns, change))
            .collect()
    }

    /// Whether the row a change names is there, as the last lightweight
    /// transaction left it.
    async fn has_row(&self, sql: &str) -> Result<bool> {
        let mut statement = Statement::new(sql);
        statement.set_consistency(Consistency::LocalSerial);
        let request = self.driver.query_unpaged(statement, ());
        let result = tokio::time::timeout(CATALOG_TIMEOUT, request)
            .await
            .map_err(|_| DbError::new(ErrorKind::Connection, "The server did not answer in time"))?
            .map_err(request_error)?;
        let result = result.into_rows_result().map_err(DbError::other)?;
        Ok(result.rows_num() > 0)
    }

    async fn run_planned(&self, change: &Planned) -> Result<()> {
        let refused = || DbError::new(ErrorKind::Other, change.refused);
        if let Some(sql) = &change.exists
            && !self.has_row(sql).await?
        {
            return Err(refused());
        }
        if !self.write(&change.sql).await? {
            return Err(refused());
        }
        Ok(())
    }

    /// Applies the changes one at a time, stopping at the first that fails.
    pub(super) async fn apply(
        &self,
        table: &TableRef,
        changes: &[Change],
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        let _editor = self.editor.try_lock().map_err(|_| busy())?;
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let planned = self.planned(table, changes)?;
        let script: Vec<String> = planned.iter().map(|c| format!("{};", c.sql)).collect();
        sent(&script.join("\n"));
        for (applied, change) in planned.iter().enumerate() {
            self.run_planned(change).await.map_err(|mut error| {
                if applied > 0 {
                    error.detail = Some(
                        "{0} of {1} changes were applied before this one, and they stay".into(),
                    );
                    error.values.detail_args = vec![applied.to_string(), planned.len().to_string()];
                    error.values.partial = true;
                }
                error
            })?;
        }
        Ok(())
    }
}
