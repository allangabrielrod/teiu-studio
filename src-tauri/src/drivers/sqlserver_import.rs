//! Import into SQL Server.
//!
//! It runs in one transaction, with `XACT_ABORT` on, on a connection of its own.
//! A rollback undoes almost everything, DDL included, but not what a procedure or
//! another server did, nor the numbers taken from sequences and identity columns.
//! Batches that may leave something behind are confirmed first. A file can also
//! end the transaction from inside dynamic text: a temporary table created in the
//! transaction tells afterwards whether it was committed.

use std::pin::pin;

use mssql_tds::connection::tds_client::{ExecuteOptions, ResultSet, StatementResult};
use mssql_tds::core::CancelHandle;
use mssql_tds::error::Error;
use tokio::sync::watch;

use super::postgres::asked_to_stop;
use super::sqlserver::{Link, db_error, literal, quote, script_error};
use super::sqlserver_value::text;
use super::{DbError, ErrorKind, Result};
use crate::import::{ImportData, Imported, Rows, Statement, Value};
use crate::tsql::{self, Batch};

const ROWS_PER_INSERT: usize = 500;
const BYTES_PER_INSERT: usize = 4 * 1024 * 1024;

const MARKER: &str = "CREATE TABLE #teiu_import (x int)";
/// The open transactions, whether the marker is there, and the transaction.
const STATE: &str = "SELECT @@TRANCOUNT, IIF(OBJECT_ID(N'tempdb..#teiu_import') IS NULL, 0, 1), \
     CURRENT_TRANSACTION_ID()";

const SETTINGS: &str = "SET ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, \
     CONCAT_NULL_YIELDS_NULL, QUOTED_IDENTIFIER, XACT_ABORT ON; \
     SET IMPLICIT_TRANSACTIONS, NUMERIC_ROUNDABORT OFF; \
     SET LOCK_TIMEOUT 10000";

/// The batches of a script file, once none is refused. A repeated batch keeps
/// its `GO` line.
pub fn statements(script: &str) -> Result<Vec<Statement>> {
    tsql::batches(script)
        .into_iter()
        .filter(|batch| batch.repeat > 0)
        .map(|batch| {
            refuse(&batch)?;
            let sql = match batch.repeat {
                1 => batch.sql,
                count => format!("{}\nGO {count}", batch.sql),
            };
            Ok(Statement {
                sql,
                line: batch.line,
            })
        })
        .collect()
}

fn refuse(batch: &Batch) -> Result<()> {
    match tsql::import_refusal(&batch.sql) {
        Some((line, message)) => {
            let mut error = DbError::new(ErrorKind::Sql, message);
            error.line = Some(batch.line + line - 1);
            Err(error)
        }
        None => Ok(()),
    }
}

/// The batches whose effects may stay after a failure, by their index.
pub(super) fn irreversible(statements: &[Statement]) -> Vec<usize> {
    (0..statements.len())
        .filter(|&at| {
            tsql::batches(&statements[at].sql)
                .iter()
                .any(|batch| tsql::outlives_rollback(&batch.sql))
        })
        .collect()
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Import cancelled")
}

/// Runs one request. Returns the rows it changed and, of the rows it returned,
/// the last.
async fn send(
    link: &mut Link,
    sql: &str,
    cancel: &CancelHandle,
) -> std::result::Result<(u64, Vec<Option<String>>), Error> {
    let client = &mut link.client;
    let (mut affected, mut last) = (0, Vec::new());
    let result = async {
        let options = ExecuteOptions::new().cancel(cancel);
        let mut result = client.execute(sql.to_owned(), options).await?;
        loop {
            match result {
                StatementResult::Rows => {
                    while let Some(row) = client.next_row().await? {
                        last = row.iter().map(|v| text(v, 0)).collect();
                    }
                }
                StatementResult::NoRows { rows_affected, .. } => {
                    affected += rows_affected.unwrap_or_default();
                }
                StatementResult::End => return Ok(()),
            }
            result = client.advance().await?;
        }
    }
    .await;
    let closed = client.close_query().await;
    result.and(closed)?;
    Ok((affected, last))
}

struct State {
    open: bool,
    marked: bool,
    transaction: String,
}

async fn state(link: &mut Link) -> Result<State> {
    let rows = link.rows(STATE).await.map_err(db_error)?;
    let field = |at: usize| {
        rows.first()
            .and_then(|row| row.get(at))
            .and_then(Option::as_deref)
            .unwrap_or_default()
    };
    Ok(State {
        open: field(0) != "0",
        marked: field(1) == "1",
        transaction: field(2).to_owned(),
    })
}

#[derive(Default)]
struct Progress {
    /// The transaction the import opened.
    transaction: String,
    /// The batches of the script that have started.
    started: usize,
}

/// Says that the file itself ended the transaction.
fn ended_by_file(mut error: DbError, started: usize) -> DbError {
    error.values.partial = true;
    error.detail = Some(
        "The file ended the import's transaction: what ran up to batch {0} may have been kept"
            .to_owned(),
    );
    error.values.detail_args = vec![started.to_string()];
    error
}

struct Column {
    name: String,
    /// The system type, such as `nvarchar`.
    kind: String,
    identity: bool,
    collation: Option<String>,
}

impl Column {
    fn takes_empty_text(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "char" | "varchar" | "nchar" | "nvarchar" | "text" | "ntext" | "xml" | "sql_variant"
        )
    }

    fn binary(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "binary" | "varbinary" | "image" | "timestamp"
        )
    }

    /// The collation of a column that cannot hold every character: a text it
    /// cannot store would become `?` without an error.
    fn narrow(&self) -> Option<&str> {
        let narrow = matches!(self.kind.as_str(), "char" | "varchar" | "text");
        self.collation
            .as_deref()
            .filter(|c| narrow && !c.ends_with("_UTF8"))
    }

    /// A value of the file as T-SQL. The server converts the text to the type.
    fn literal(&self, value: &Value) -> Result<String> {
        let value = match value {
            None => return Ok("DEFAULT".into()),
            Some(None) => return Ok("NULL".into()),
            Some(Some(value)) => value,
        };
        // The server would take empty text as 0 or as 1900-01-01.
        if value.trim().is_empty() && !self.takes_empty_text() {
            return Err(
                DbError::other("Column {0}: empty text is not a value of the {1} type")
                    .arg(&self.name)
                    .arg(&self.kind),
            );
        }
        // And it cuts a text that is too long for an identifier.
        if self.kind == "uniqueidentifier" && value.len() > 38 {
            return Err(DbError::other("Column {0}: not a unique identifier").arg(&self.name));
        }
        Ok(if self.binary() {
            format!("CONVERT(varbinary(max), {}, 1)", literal(value))
        } else {
            literal(value)
        })
    }
}

async fn columns(link: &mut Link, into: &str, table: &str, file: &[String]) -> Result<Vec<Column>> {
    let sql = format!(
        "SELECT name, TYPE_NAME(system_type_id), is_identity, collation_name \
         FROM sys.columns WHERE object_id = OBJECT_ID({}, N'U')",
        literal(into)
    );
    let all = link.rows(&sql).await.map_err(db_error)?;
    if all.is_empty() {
        return Err(DbError::other("The table {0} was not found").arg(table));
    }
    let names: Vec<&str> = all.iter().filter_map(|row| row[0].as_deref()).collect();
    file.iter()
        .map(|wanted| {
            // The exact name, or the only one that differs in case.
            let found = names.iter().position(|n| n == wanted).or_else(|| {
                let lower = wanted.to_lowercase();
                let mut matches = (0..names.len()).filter(|&i| names[i].to_lowercase() == lower);
                matches.next().filter(|_| matches.next().is_none())
            });
            let row = &all
                [found.ok_or_else(|| DbError::other("The table has no column {0}").arg(wanted))?];
            Ok(Column {
                name: row[0].clone().unwrap_or_default(),
                kind: row[1].clone().unwrap_or_default(),
                identity: row[2].as_deref() == Some("1"),
                collation: row[3].clone(),
            })
        })
        .collect()
}

/// Says which rows of the file an error is about.
fn in_rows(mut error: DbError, first: usize, last: usize) -> DbError {
    error.detail = Some("Rows {0} to {1} of the file".to_owned());
    error.values.detail_args = vec![first.to_string(), last.to_string()];
    error.line = None;
    error
}

/// Refuses characters that a column's code page does not have.
async fn check_characters(
    link: &mut Link,
    column: &Column,
    values: &[&str],
    cancel: &CancelHandle,
) -> Result<()> {
    let Some(collation) = column.narrow() else {
        return Ok(());
    };
    let values: Vec<String> = values.iter().map(|v| format!("({})", literal(v))).collect();
    if values.is_empty() {
        return Ok(());
    }
    let sql = format!(
        "SELECT COUNT(*) FROM (VALUES {}) v(x) \
         WHERE CONVERT(nvarchar(max), CONVERT(varchar(max), x COLLATE {collation})) \
         COLLATE Latin1_General_BIN2 <> x COLLATE Latin1_General_BIN2",
        values.join(", ")
    );
    let (_, row) = send(link, &sql, cancel).await.map_err(db_error)?;
    if row.first().and_then(Option::as_deref) != Some("0") {
        return Err(DbError::other(
            "Column {0}: a value has characters that its collation cannot store",
        )
        .arg(&column.name));
    }
    Ok(())
}

async fn send_rows(
    link: &mut Link,
    schema: &str,
    table: &str,
    rows: &Rows,
    cancel: &CancelHandle,
) -> Result<Imported> {
    let into = format!("{}.{}", quote(schema), quote(table));
    let columns = columns(link, &into, table, &rows.columns).await?;
    // Dates of the file are read as year, month and day.
    link.run("SET LANGUAGE us_english; SET DATEFORMAT ymd")
        .await?;
    if columns.iter().any(|c| c.identity) {
        link.run(&format!("SET IDENTITY_INSERT {into} ON")).await?;
    }
    let names: Vec<String> = columns.iter().map(|c| quote(&c.name)).collect();
    let names = names.join(", ");
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    let mut tuples: Vec<String> = Vec::new();
    let mut bytes = 0;
    for (at, row) in rows.rows.iter().enumerate() {
        let values = columns
            .iter()
            .zip(row)
            .map(|(column, value)| column.literal(value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| in_rows(error, at + 1, at + 1))?;
        let tuple = format!("({})", values.join(", "));
        bytes += tuple.len();
        tuples.push(tuple);
        if tuples.len() < ROWS_PER_INSERT && bytes < BYTES_PER_INSERT && at + 1 < rows.rows.len() {
            continue;
        }
        let first = at + 2 - tuples.len();
        let failed = |error| in_rows(error, first, at + 1);
        for (index, column) in columns.iter().enumerate() {
            let wide: Vec<&str> = rows.rows[first - 1..=at]
                .iter()
                .filter_map(|row| row[index].as_ref()?.as_deref())
                .filter(|value| !value.is_ascii())
                .collect();
            check_characters(link, column, &wide, cancel)
                .await
                .map_err(failed)?;
        }
        // A trigger may change other rows, so only the insert's own are counted.
        let sql = format!(
            "INSERT INTO {into} ({names}) VALUES {};\nSELECT @@ROWCOUNT",
            tuples.join(", ")
        );
        let (_, count) = send(link, &sql, cancel)
            .await
            .map_err(|error| failed(db_error(error)))?;
        done.rows += count
            .first()
            .and_then(Option::as_deref)
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or_default();
        done.statements += 1;
        tuples.clear();
        bytes = 0;
    }
    Ok(done)
}

async fn send_script(
    link: &mut Link,
    statements: &[Statement],
    cancel: &CancelHandle,
    stop: &watch::Receiver<bool>,
    progress: &mut Progress,
) -> Result<Imported> {
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    for (at, statement) in statements.iter().enumerate() {
        for mut batch in tsql::batches(&statement.sql) {
            batch.line += statement.line - 1;
            for _ in 0..batch.repeat {
                if *stop.borrow() {
                    return Err(cancelled());
                }
                progress.started = at + 1;
                let (affected, _) = send(link, &batch.sql, cancel)
                    .await
                    .map_err(|error| script_error(error, &batch))?;
                if tsql::only_inserts(&batch.sql) {
                    done.rows += affected;
                }
                let now = state(link).await?;
                if !now.open || now.transaction != progress.transaction {
                    let mut error = DbError::new(ErrorKind::Sql, "The import stopped");
                    error.line = Some(batch.line);
                    return Err(ended_by_file(error, progress.started));
                }
            }
        }
        done.statements += 1;
    }
    Ok(done)
}

/// Rolls back after a failure, and adds to the error what may have been kept.
async fn abandon(link: &mut Link, mut error: DbError, progress: &Progress) -> DbError {
    match state(link).await {
        Ok(now) => {
            let same = now.transaction == progress.transaction;
            // The marker outlives its transaction only if that was committed. A
            // new transaction means the file ended the one of the import.
            let committed = now.marked && !(now.open && same);
            let replaced = now.open && !same;
            if (committed || replaced) && !error.values.partial {
                error = ended_by_file(error, progress.started);
            }
        }
        // Nothing can be said about what was kept.
        Err(_) => error.kind = ErrorKind::Connection,
    }
    // Closing the connection, next, rolls back what this cannot.
    let _ = link.run("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
    error
}

async fn work(
    link: &mut Link,
    data: &ImportData,
    handle: &CancelHandle,
    stop: &watch::Receiver<bool>,
    progress: &mut Progress,
) -> Result<Imported> {
    match data {
        ImportData::Rows {
            schema,
            table,
            rows,
        } => send_rows(link, schema, table, rows, handle).await,
        ImportData::Script(statements) => {
            send_script(link, statements, handle, stop, progress).await
        }
    }
}

/// Imports on a connection of its own, which the caller closes afterwards.
pub(super) async fn import(
    link: &mut Link,
    data: &ImportData,
    mut cancel: watch::Receiver<bool>,
) -> Result<Imported> {
    if let ImportData::Script(statements) = data {
        for statement in statements {
            for batch in tsql::batches(&statement.sql) {
                refuse(&batch)?;
            }
        }
    }
    link.run(SETTINGS).await?;
    link.run("BEGIN TRANSACTION").await?;
    link.run(MARKER).await?;
    let mut progress = Progress {
        transaction: state(link).await?.transaction,
        started: 0,
    };
    let handle = CancelHandle::new();
    let running = handle.child_handle();
    let seen = cancel.clone();
    let result = {
        let mut work = pin!(work(link, data, &running, &seen, &mut progress));
        tokio::select! {
            biased;
            _ = asked_to_stop(&mut cancel) => {
                handle.cancel();
                // Awaited so that the connection can be asked what happened.
                match work.await {
                    Err(error) if error.values.partial => Err(error),
                    _ => Err(cancelled()),
                }
            }
            result = &mut work => result,
        }
    };
    let result = match result {
        // Past this point a cancel comes too late, and is not reported as done.
        Ok(_) if *cancel.borrow() => Err(cancelled()),
        other => other,
    };
    let done = match result {
        Ok(done) => done,
        Err(error) => return Err(abandon(link, error, &progress).await),
    };
    link.run("COMMIT TRANSACTION").await.map_err(|mut error| {
        if error.kind == ErrorKind::Connection {
            error.hint = Some("Check the table to see whether the file was imported.".to_owned());
        }
        error
    })?;
    Ok(done)
}
