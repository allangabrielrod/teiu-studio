//! Importing files. Cassandra has no transaction: what ran before a failure
//! stays, and the error says so.

use std::sync::atomic::Ordering;

use tokio::sync::watch;

use super::edit::written;
use super::{CassandraSession, busy, locked, quote};
use crate::cql;
use crate::drivers::{DbError, ErrorKind, Result};
use crate::import::{ImportData, Imported, Rows, Statement};

const EXISTS: &str = "A row with this key already exists, and it was not replaced";

/// Says where the import stopped, and whether anything stays.
fn stopped_at(mut error: DbError, done: u64, line: Option<u32>) -> DbError {
    // A write the server did not confirm may stay too.
    error.values.partial = done > 0 || error.kind == ErrorKind::Connection;
    error.line = line;
    if done > 0 {
        error.detail = Some("{0} writes ran before this one, and they stay".into());
        error.values.detail_args = vec![done.to_string()];
    }
    error
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Import cancelled")
}

/// The statements of a CQL file, as the driver runs them.
pub fn statements(script: &str) -> Result<Vec<Statement>> {
    let statements: Vec<Statement> = cql::split(script)
        .into_iter()
        .map(|s| Statement {
            sql: s.sql,
            line: s.line,
        })
        .collect();
    // It would move the whole connection, the editor included.
    if let Some(used) = statements
        .iter()
        .find(|s| cql::used_keyspace(&s.sql).is_some())
    {
        let mut error = DbError::other("Name the keyspace in each statement instead of USE");
        error.line = Some(used.line);
        return Err(error);
    }
    Ok(statements)
}

impl CassandraSession {
    pub(super) async fn import_data(
        &self,
        data: &ImportData,
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        let _editor = self.editor.try_lock().map_err(|_| busy())?;
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        match data {
            ImportData::Script(script) => self.run_script(script, cancel).await,
            ImportData::Rows {
                schema,
                table,
                rows,
            } => self.insert_rows(schema, table, rows, cancel).await,
        }
    }

    async fn run_script(
        &self,
        script: &[Statement],
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        let (mut done, mut rows) = (0, 0);
        for statement in script {
            let line = Some(statement.line);
            if *cancel.borrow() {
                return Err(stopped_at(cancelled(), done, None));
            }
            let applied = self
                .write(&statement.sql)
                .await
                .map_err(|error| stopped_at(error, done, line))?;
            if !cql::reads_only(&statement.sql) {
                done += 1;
            }
            let insert = statement
                .sql
                .get(..6)
                .is_some_and(|w| w.eq_ignore_ascii_case("INSERT"));
            rows += u64::from(insert && applied);
        }
        // The keyspace may be another now, and so may the tables.
        locked(&self.loaded).clear();
        Ok(Imported {
            rows,
            statements: script.len() as u64,
        })
    }

    /// Inserts each row unless its key is taken: an `INSERT` alone would
    /// replace what is there.
    async fn insert_rows(
        &self,
        keyspace: &str,
        table: &str,
        rows: &Rows,
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        let mut tables = self.columns(keyspace, Some(table)).await?;
        let schema = tables
            .remove(table)
            .ok_or_else(|| DbError::other("The table no longer exists"))?;
        if schema.iter().any(|c| c.data_type == "counter") {
            return Err(DbError::other(
                "Rows cannot be imported into a counter table: a counter can only be added to",
            ));
        }
        let types = rows
            .columns
            .iter()
            .map(|name| {
                schema
                    .iter()
                    .find(|c| &c.name == name)
                    .map(|c| c.data_type.as_str())
                    .ok_or_else(|| DbError::other("The table has no column {0}").arg(name))
            })
            .collect::<Result<Vec<_>>>()?;
        let target = format!("{}.{}", quote(keyspace), quote(table));
        // Everything is checked before the first row is written.
        let mut inserts = Vec::with_capacity(rows.rows.len());
        for row in &rows.rows {
            let mut names = Vec::new();
            let mut values = Vec::new();
            for ((name, data_type), value) in rows.columns.iter().zip(&types).zip(row) {
                // A null is left out, not written: it would leave a tombstone.
                if let Some(Some(value)) = value {
                    names.push(quote(name));
                    values.push(written(name, data_type, Some(value))?);
                }
            }
            inserts.push(format!(
                "INSERT INTO {target} ({}) VALUES ({}) IF NOT EXISTS",
                names.join(", "),
                values.join(", ")
            ));
        }
        for (done, sql) in inserts.iter().enumerate() {
            let done = done as u64;
            if *cancel.borrow() {
                return Err(stopped_at(cancelled(), done, None));
            }
            let applied = self
                .write(sql)
                .await
                .map_err(|error| stopped_at(error, done, None))?;
            if !applied {
                let error = DbError::new(ErrorKind::Other, EXISTS);
                return Err(stopped_at(error, done, None));
            }
        }
        Ok(Imported {
            rows: inserts.len() as u64,
            statements: inserts.len() as u64,
        })
    }
}
