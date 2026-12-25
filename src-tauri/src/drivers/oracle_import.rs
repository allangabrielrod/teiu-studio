//! Import into Oracle.
//!
//! It runs in one transaction, on a connection of its own. Rows roll back.
//! A script may not: DDL commits before and after it runs, and PL/SQL can
//! commit, so such statements are confirmed first. The transaction's id, read
//! after each statement, tells whether the file committed, and the error then
//! says up to where. Sequence numbers are never returned.

use std::sync::atomic::{AtomicBool, Ordering};

use oracledb::{Connection, ToDbValue};
use tokio::sync::watch;

use super::oracle::{
    Link, code_of, compile_errors, db_error, fetch, is_query, quote, script_error,
};
use super::oracle_stop::stoppable;
use super::postgres::asked_to_stop;
use super::{DbError, ErrorKind, Result};
use crate::import::{self, ImportData, Imported, Rows, Statement, Value};
use crate::oraclesql;

const ROWS_PER_BATCH: usize = 500;
const BYTES_PER_BATCH: usize = 4 * 1024 * 1024;

/// Creates a transaction, so that one that ends can be told from none.
const BEGIN: &str = "DECLARE id VARCHAR2(100); \
     BEGIN id := DBMS_TRANSACTION.LOCAL_TRANSACTION_ID(TRUE); END;";
const TRANSACTION: &str = "SELECT DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM dual";

/// The session reads dates, timestamps and numbers as the app's exports write
/// them.
const SETTINGS: &str = "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS' \
     NLS_TIMESTAMP_FORMAT = 'YYYY-MM-DD HH24:MI:SSXFF' \
     NLS_TIMESTAMP_TZ_FORMAT = 'YYYY-MM-DD HH24:MI:SSXFF TZH:TZM' \
     NLS_NUMERIC_CHARACTERS = '.,' NLS_DATE_LANGUAGE = 'AMERICAN'";

const SQLPLUS: &str = "SQL*Plus commands cannot be imported. Remove them from the file.";

/// The words that start a command of SQL*Plus, not of the server.
const COMMANDS: [&str; 20] = [
    "ACCEPT", "COLUMN", "CONNECT", "DEFINE", "DESC", "DESCRIBE", "EXEC", "EXECUTE", "EXIT", "HOST",
    "PRINT", "PROMPT", "QUIT", "REM", "REMARK", "SHOW", "SPOOL", "UNDEFINE", "VARIABLE",
    "WHENEVER",
];

/// Why a statement cannot be in a file, if it cannot.
fn refusal(sql: &str) -> Option<&'static str> {
    let tokens = oraclesql::lex(sql).0;
    let first = tokens.first()?;
    let second = |word: &str| tokens.get(1).is_some_and(|t| t.is(word));
    if ["COMMIT", "ROLLBACK", "SAVEPOINT"]
        .iter()
        .any(|word| first.is(word))
        || (first.is("SET")
            && (second("TRANSACTION") || second("CONSTRAINT") || second("CONSTRAINTS")))
    {
        return Some(import::TRANSACTION);
    }
    let command = first.text == "@"
        || COMMANDS.iter().any(|word| first.is(word))
        || (first.is("SET") && !second("ROLE"));
    command.then_some(SQLPLUS)
}

fn refuse(statement: &Statement) -> Result<()> {
    match refusal(&statement.sql) {
        Some(message) => {
            let mut error = DbError::new(ErrorKind::Sql, message);
            error.line = Some(statement.line);
            Err(error)
        }
        None => Ok(()),
    }
}

/// The statements of a script file, once none is refused.
pub fn statements(script: &str) -> Result<Vec<Statement>> {
    oraclesql::split(script)
        .into_iter()
        .map(|statement| {
            let statement = Statement {
                sql: statement.sql,
                line: statement.line,
            };
            refuse(&statement)?;
            Ok(statement)
        })
        .collect()
}

/// Whether a rollback undoes all a statement does. DDL commits, what PL/SQL
/// does cannot be followed, and a sequence never goes back.
fn undoable(sql: &str) -> bool {
    let tokens = oraclesql::lex(sql).0;
    let Some(first) = tokens.iter().find(|t| t.text != "(") else {
        return true;
    };
    let second = |word: &str| tokens.get(1).is_some_and(|t| t.is(word));
    if tokens
        .iter()
        .any(|t| t.name().is_some_and(|n| n == "NEXTVAL"))
    {
        return false;
    }
    if first.is("WITH") {
        return !(second("FUNCTION") || second("PROCEDURE"));
    }
    ["SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "LOCK"]
        .iter()
        .any(|word| first.is(word))
        || (first.is("SET") && second("ROLE"))
        || (first.is("ALTER") && second("SESSION"))
}

/// The statements whose effects may stay after a failure, by their index.
pub(super) fn irreversible(statements: &[Statement]) -> Vec<usize> {
    (0..statements.len())
        .filter(|&at| !undoable(&statements[at].sql))
        .collect()
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Import cancelled")
}

/// Says that the file committed, up to the statement numbered `through`.
fn committed(mut error: DbError, through: usize) -> DbError {
    error.values.partial = true;
    error.detail = Some(
        "The file committed while it ran: what ran up to statement {0} may have been kept"
            .to_owned(),
    );
    error.values.detail_args = vec![through.to_string()];
    error
}

fn transaction(conn: &Connection) -> std::result::Result<Option<String>, oracledb::Error> {
    let rows = fetch(conn, TRANSACTION, &[])?;
    Ok(rows
        .into_iter()
        .next()
        .and_then(|row| row.into_iter().next().flatten()))
}

fn begin(conn: &Connection) -> std::result::Result<Option<String>, oracledb::Error> {
    conn.execute(BEGIN, &[])?;
    transaction(conn)
}

/// Runs one statement of a script, returning the rows it inserted.
fn run(conn: &Connection, statement: &Statement) -> Result<u64> {
    let run = oraclesql::Statement {
        sql: statement.sql.clone(),
        line: statement.line,
    };
    let failed = |error| script_error(error, &run);
    if is_query(&run.sql) {
        for row in conn.query(&run.sql, &[]).map_err(failed)? {
            row.map_err(failed)?;
        }
        return Ok(0);
    }
    let done = conn.execute(&run.sql, &[]).map_err(failed)?;
    if let Some(error) = compile_errors(conn, &run).map_err(failed)? {
        return Err(error);
    }
    Ok(if import::inserts(statement) {
        done.rows_affected()
    } else {
        0
    })
}

fn send_script(conn: &Connection, statements: &[Statement], stop: &AtomicBool) -> Result<Imported> {
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    let mut current = begin(conn).map_err(db_error)?;
    // The last statement up to which the file has committed.
    let mut kept = None;
    let partial = |error, kept: Option<usize>| match kept {
        Some(through) => committed(error, through),
        None => error,
    };
    for (at, statement) in statements.iter().enumerate() {
        if stop.load(Ordering::SeqCst) {
            return Err(partial(cancelled(), kept));
        }
        let result = run(conn, statement);
        let now = transaction(conn).map_err(|error| partial(db_error(error), kept))?;
        if now != current {
            // A DDL statement that fails has committed only what came before.
            let failed_ddl = result.is_err() && !undoable(&statement.sql) && is_ddl(&statement.sql);
            let through = if failed_ddl { at } else { at + 1 };
            if through > 0 {
                kept = Some(through);
            }
            current = begin(conn).map_err(|error| partial(db_error(error), kept))?;
        }
        done.rows += result.map_err(|mut error| {
            if stop.load(Ordering::SeqCst) {
                error = cancelled();
            }
            partial(error, kept)
        })?;
        done.statements += 1;
    }
    if stop.load(Ordering::SeqCst) {
        return Err(partial(cancelled(), kept));
    }
    conn.commit().map_err(commit_failed)?;
    Ok(done)
}

/// Whether a statement is one the server commits around, PL/SQL aside.
fn is_ddl(sql: &str) -> bool {
    oraclesql::lex(sql).0.first().is_some_and(|t| {
        ![
            "BEGIN", "DECLARE", "CALL", "INSERT", "UPDATE", "DELETE", "MERGE", "SELECT", "WITH",
        ]
        .iter()
        .any(|word| t.is(word))
    })
}

fn commit_failed(error: oracledb::Error) -> DbError {
    let mut error = db_error(error);
    if error.kind == ErrorKind::Connection {
        error.hint = Some("Check the table to see whether the file was imported.".to_owned());
    }
    error
}

#[derive(Clone)]
struct Column {
    name: String,
    /// The type's name, such as `VARCHAR2`.
    kind: String,
}

impl Column {
    fn binary(&self) -> bool {
        matches!(self.kind.as_str(), "RAW" | "LONG RAW" | "BLOB")
    }

    fn temporal(&self) -> bool {
        self.kind == "DATE" || self.kind.starts_with("TIMESTAMP")
    }

    /// A value of the file as the text the server converts.
    fn text(&self, value: &str) -> String {
        if self.temporal() && value.as_bytes().get(10) == Some(&b'T') {
            return value.replacen('T', " ", 1);
        }
        // Oracle keeps booleans of older schemas as numbers.
        if self.kind == "NUMBER" && (value == "true" || value == "false") {
            return u8::from(value == "true").to_string();
        }
        value.to_owned()
    }
}

/// The bytes written as hexadecimal, with or without `0x`.
fn bytes(value: &str) -> Option<Vec<u8>> {
    let digits = value.strip_prefix("0x").unwrap_or(value);
    if !digits.len().is_multiple_of(2) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).ok())
        .collect()
}

enum Bound {
    Text(Option<String>),
    Bytes(Option<Vec<u8>>),
}

impl Bound {
    fn value(&self) -> &dyn ToDbValue {
        match self {
            Bound::Text(value) => value,
            Bound::Bytes(value) => value,
        }
    }

    fn size(&self) -> usize {
        match self {
            Bound::Text(value) => value.as_ref().map_or(0, String::len),
            Bound::Bytes(value) => value.as_ref().map_or(0, Vec::len),
        }
    }
}

fn columns(conn: &Connection, schema: &str, table: &str, file: &[String]) -> Result<Vec<Column>> {
    let sql = "SELECT column_name, data_type FROM all_tab_columns \
               WHERE owner = :1 AND table_name = :2";
    let all = fetch(conn, sql, &[schema.to_owned(), table.to_owned()]).map_err(db_error)?;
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

fn bind(column: &Column, value: &Value) -> Result<Option<Bound>> {
    Ok(match value {
        None => None,
        Some(None) if column.binary() => Some(Bound::Bytes(None)),
        Some(None) => Some(Bound::Text(None)),
        Some(Some(value)) if column.binary() => {
            Some(Bound::Bytes(Some(bytes(value).ok_or_else(|| {
                DbError::other("Column {0}: binary values are written in hexadecimal")
                    .arg(&column.name)
            })?)))
        }
        Some(Some(value)) => Some(Bound::Text(Some(column.text(value)))),
    })
}

/// Inserts rows that leave out the same columns.
fn insert(
    conn: &Connection,
    into: &str,
    columns: &[Column],
    rows: &[Vec<Option<Bound>>],
) -> std::result::Result<(), oracledb::Error> {
    let mut place = 0;
    let places: Vec<String> = rows[0]
        .iter()
        .map(|value| match value {
            Some(_) => {
                place += 1;
                format!(":{place}")
            }
            None => "DEFAULT".to_owned(),
        })
        .collect();
    let names: Vec<String> = columns.iter().map(|c| quote(&c.name)).collect();
    let sql = format!(
        "INSERT INTO {into} ({}) VALUES ({})",
        names.join(", "),
        places.join(", ")
    );
    if place == 0 {
        for _ in rows {
            conn.execute(&sql, &[])?;
        }
        return Ok(());
    }
    let params: Vec<Vec<&dyn ToDbValue>> = rows
        .iter()
        .map(|row| row.iter().flatten().map(Bound::value).collect())
        .collect();
    let params: Vec<&[&dyn ToDbValue]> = params.iter().map(Vec::as_slice).collect();
    conn.execute_batch(&sql, params.as_slice())?;
    Ok(())
}

fn send_rows(
    conn: &Connection,
    schema: &str,
    table: &str,
    rows: &Rows,
    stop: &AtomicBool,
) -> Result<Imported> {
    let columns = columns(conn, schema, table, &rows.columns)?;
    let into = format!("{}.{}", quote(schema), quote(table));
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    let mut batch: Vec<Vec<Option<Bound>>> = Vec::new();
    let mut size = 0;
    let mut send = |batch: &mut Vec<Vec<Option<Bound>>>, end: usize| -> Result<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if stop.load(Ordering::SeqCst) {
            return Err(cancelled());
        }
        insert(conn, &into, &columns, batch).map_err(|error| {
            let interrupted = code_of(&error) == Some(1013);
            let error = db_error(error);
            if interrupted {
                error
            } else {
                in_rows(error, end - batch.len() + 1, end)
            }
        })?;
        done.rows += batch.len() as u64;
        done.statements += 1;
        batch.clear();
        Ok(())
    };
    for (at, row) in rows.rows.iter().enumerate() {
        let values = columns
            .iter()
            .zip(row)
            .map(|(column, value)| bind(column, value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| in_rows(error, at + 1, at + 1))?;
        // A statement names one set of defaults.
        let differs = batch.last().is_some_and(|last| {
            last.iter()
                .zip(&values)
                .any(|(a, b)| a.is_none() != b.is_none())
        });
        if differs || batch.len() >= ROWS_PER_BATCH || size >= BYTES_PER_BATCH {
            send(&mut batch, at)?;
            size = 0;
        }
        size += values.iter().flatten().map(Bound::size).sum::<usize>();
        batch.push(values);
    }
    send(&mut batch, rows.rows.len())?;
    if stop.load(Ordering::SeqCst) {
        return Err(cancelled());
    }
    conn.commit().map_err(commit_failed)?;
    Ok(done)
}

fn work(conn: &Connection, data: &ImportData, stop: &AtomicBool) -> Result<Imported> {
    conn.execute(SETTINGS, &[]).map_err(db_error)?;
    match data {
        ImportData::Rows {
            schema,
            table,
            rows,
        } => send_rows(conn, schema, table, rows, stop),
        ImportData::Script(statements) => send_script(conn, statements, stop),
    }
}

/// Imports on a connection of its own, which the caller closes afterwards.
pub(super) async fn import(
    link: &mut Link,
    data: &ImportData,
    mut cancel: watch::Receiver<bool>,
) -> Result<Imported> {
    if let ImportData::Script(statements) = data {
        statements.iter().try_for_each(refuse)?;
    }
    let data = data.clone();
    let result = stoppable(link, asked_to_stop(&mut cancel), move |conn, stop| {
        let result = work(conn, &data, stop);
        // Signing off would commit what is left, so nothing may be. A late
        // interrupt can take the first rollback for its own, so it is tried again.
        match result {
            Ok(done) => Ok(done),
            Err(mut error) => {
                if conn.rollback().is_err() && conn.rollback().is_err() {
                    error.kind = ErrorKind::Connection;
                }
                Err(error)
            }
        }
    })
    .await?;
    result.map_err(|error| {
        if error.kind == ErrorKind::Cancelled && !error.values.partial {
            cancelled()
        } else {
            error
        }
    })
}
