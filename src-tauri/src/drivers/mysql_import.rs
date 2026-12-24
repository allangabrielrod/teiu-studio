//! Import into MySQL.
//!
//! It runs in a transaction, but MySQL cannot promise that everything or nothing
//! is kept: statements such as `CREATE` commit what came before them, and some
//! storage engines cannot undo. Such scripts are confirmed first, and a failure
//! says what stayed.

use std::future::Future;
use std::pin::pin;

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row};
use tokio::sync::watch;

use super::mysql::{self, db_error, field, in_transaction, plain_strings, quote, script_error};
use super::mysql_edit::{self, Shape};
use super::postgres::asked_to_stop;
use super::{DbError, ErrorKind, Result, TableRef};
use crate::import::{self, ImportData, Imported, Rows, Statement, Value};
use crate::mysql_script;

const ROWS_PER_INSERT: usize = 500;
/// Kept well below the server's default packet limit.
const BYTES_PER_INSERT: usize = 4 * 1024 * 1024;
/// A rollback could not undo changes to tables that have no transactions.
const NOT_ROLLED_BACK: u64 = 1196;

/// The statements of a script file, `DELIMITER` included, once none is refused.
pub fn statements(script: &str) -> Result<Vec<Statement>> {
    let statements = mysql_script::split(script);
    refuse(&statements)?;
    Ok(statements)
}

/// Refuses what would end the import's transaction, or cannot run from a file.
fn refuse(statements: &[Statement]) -> Result<()> {
    for statement in statements {
        let words = mysql_script::words(&statement.sql);
        let word = |at: usize| words.get(at).map_or("", String::as_str);
        let controls = match word(0) {
            "BEGIN" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "XA" => true,
            "START" => word(1) == "TRANSACTION",
            "SET" => words.iter().any(|w| w == "AUTOCOMMIT"),
            _ => false,
        };
        let message = if controls {
            import::TRANSACTION
        } else if mysql_script::loads_local_file(&statement.sql) {
            "LOAD DATA LOCAL is not supported"
        } else if statement.sql.starts_with('\\') {
            "Commands of the mysql client, which start with a backslash, cannot be imported"
        } else {
            continue;
        };
        let mut error = DbError::new(ErrorKind::Sql, message);
        error.line = Some(statement.line);
        return Err(error);
    }
    Ok(())
}

/// Whether the statement only changes the session, so no transaction is needed.
fn is_setting(words: &[String]) -> bool {
    match words.first().map(String::as_str) {
        Some("USE") => true,
        Some("SET") => {
            !matches!(
                words.get(1).map(String::as_str),
                Some("PASSWORD" | "DEFAULT")
            ) && !words
                .iter()
                .any(|w| matches!(w.as_str(), "GLOBAL" | "PERSIST" | "PERSIST_ONLY"))
        }
        _ => false,
    }
}

fn writes_rows(words: &[String]) -> bool {
    matches!(
        words.first().map(String::as_str),
        Some("INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "WITH")
    )
}

/// Whether a rollback undoes the statement, or it leaves nothing behind. Only
/// what is known to is listed, so the rest is warned about.
fn can_be_undone(statement: &str) -> bool {
    // An executable comment has no words of its own.
    if mysql_script::leading_words(statement, 1).is_empty() && !statement.starts_with('(') {
        return false;
    }
    let words = mysql_script::words(statement);
    if is_setting(&words) || writes_rows(&words) {
        return true;
    }
    match words.first().map(String::as_str) {
        Some("SELECT" | "DO" | "SHOW" | "DESCRIBE" | "DESC" | "EXPLAIN") => true,
        Some("CREATE" | "DROP") => words.get(1).is_some_and(|w| w == "TEMPORARY"),
        _ => statement.starts_with('('),
    }
}

/// The statements whose effects would stay after a failure, by their index.
/// `non_transactional` are the tables that cannot roll back, in capitals.
fn irreversible(statements: &[Statement], non_transactional: &[String]) -> Vec<usize> {
    (0..statements.len())
        .filter(|&at| {
            let sql = &statements[at].sql;
            if !can_be_undone(sql) {
                return true;
            }
            let words = mysql_script::words(sql);
            writes_rows(&words) && words.iter().any(|w| non_transactional.contains(w))
        })
        .collect()
}

pub(super) async fn find_irreversible(
    session: &mysql::MySqlSession,
    statements: &[Statement],
) -> Result<Vec<usize>> {
    let sql = format!(
        "SELECT t.table_name FROM information_schema.tables t \
         JOIN information_schema.engines e ON e.engine = t.engine \
         WHERE e.transactions <> 'YES' AND t.table_type = 'BASE TABLE' \
         AND t.table_schema NOT IN {}",
        mysql::SYSTEM
    );
    let tables: Vec<String> = session
        .catalog(&sql, &[])
        .await?
        .iter()
        .map(|row| field(row, 0).to_uppercase())
        .collect();
    Ok(irreversible(statements, &tables))
}

/// How far an import got, to tell what a failure leaves behind.
#[derive(Default)]
struct Progress {
    /// Whether a transaction of the import is open.
    open: bool,
    /// The first statements of the script that can no longer be undone.
    committed: usize,
    /// The statement being run.
    current: usize,
    /// Whether the current statement only writes rows.
    rows_only: bool,
    /// Whether a savepoint tells if a procedure ended the transaction.
    marked: bool,
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Import cancelled")
}

async fn run(conn: &mut Conn, sql: &str) -> Result<()> {
    conn.query_drop(sql).await.map_err(db_error)
}

async fn begin(conn: &mut Conn, progress: &mut Progress) -> Result<()> {
    run(conn, "START TRANSACTION").await?;
    progress.open = true;
    Ok(())
}

/// Whether the table has every column of the file, and how each is written.
fn insert_columns(shape: &Shape, columns: &[String]) -> Result<Vec<String>> {
    columns
        .iter()
        .map(|name| {
            shape
                .column_name(name)
                .map(quote)
                .ok_or_else(|| DbError::other("The table has no column {0}").arg(name))
        })
        .collect()
}

fn tuple(shape: &Shape, columns: &[String], row: &[Value]) -> Result<String> {
    let values = columns
        .iter()
        .zip(row)
        .map(|(column, value)| match value {
            Some(value) => shape.import_literal(column, value.as_deref()),
            None => Ok("DEFAULT".into()),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!("({})", values.join(", ")))
}

/// Says which rows of the file an error is about.
fn in_rows(mut error: DbError, first: usize, last: usize) -> DbError {
    error.detail = Some("Rows {0} to {1} of the file".to_owned());
    error.values.detail_args = vec![first.to_string(), last.to_string()];
    error
}

async fn send_rows(
    conn: &mut Conn,
    table: &TableRef,
    rows: &Rows,
    cancel: &watch::Receiver<bool>,
    progress: &mut Progress,
) -> Result<Imported> {
    let into = format!("{}.{}", quote(&table.schema), quote(&table.name));
    begin(conn, progress).await?;
    // Held until the end, so that the table cannot be altered meanwhile.
    run(conn, &format!("SELECT 1 FROM {into} LIMIT 0")).await?;
    let shape = mysql_edit::describe(conn, table).await?;
    if !shape.transactional() {
        return Err(DbError::other(
            "The {0} table uses the {1} engine, which cannot undo changes, so a file cannot be imported into it",
        )
        .arg(&table.name)
        .arg(shape.engine()));
    }
    let names = insert_columns(&shape, &rows.columns)?.join(", ");
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    let mut tuples: Vec<String> = Vec::new();
    let mut bytes = 0;
    for (at, row) in rows.rows.iter().enumerate() {
        let tuple =
            tuple(&shape, &rows.columns, row).map_err(|error| in_rows(error, at + 1, at + 1))?;
        bytes += tuple.len();
        tuples.push(tuple);
        if tuples.len() < ROWS_PER_INSERT && bytes < BYTES_PER_INSERT && at + 1 < rows.rows.len() {
            continue;
        }
        if *cancel.borrow() {
            return Err(cancelled());
        }
        let first = at + 2 - tuples.len();
        let sql = format!("INSERT INTO {into} ({names}) VALUES {}", tuples.join(", "));
        run(conn, &sql)
            .await
            .map_err(|error| in_rows(error, first, at + 1))?;
        done.rows += conn.affected_rows();
        done.statements += 1;
        tuples.clear();
        bytes = 0;
    }
    Ok(done)
}

/// Runs one statement of a script, prepared, so that the server takes only one
/// command whatever the splitter made of the file.
async fn send_one(conn: &mut Conn, statement: &Statement) -> Result<u64> {
    let mut sent = conn.exec_drop(statement.sql.as_str(), ()).await;
    // Some commands, such as `CREATE PROCEDURE`, cannot be prepared.
    if matches!(&sent, Err(mysql_async::Error::Server(e)) if e.code == mysql::code::NOT_PREPARABLE)
    {
        sent = conn.query_drop(statement.sql.as_str()).await;
    }
    sent.map_err(|e| script_error(e, statement))?;
    Ok(conn.affected_rows())
}

async fn send_script(
    conn: &mut Conn,
    statements: &[Statement],
    cancel: &watch::Receiver<bool>,
    progress: &mut Progress,
) -> Result<Imported> {
    let mut done = Imported {
        rows: 0,
        statements: 0,
    };
    for (at, statement) in statements.iter().enumerate() {
        if *cancel.borrow() {
            return Err(cancelled());
        }
        let words = mysql_script::words(&statement.sql);
        let first = words.first().map_or("", String::as_str);
        progress.current = at;
        progress.rows_only = writes_rows(&words);
        if !progress.open && !is_setting(&words) {
            begin(conn, progress).await?;
        }
        // A procedure may commit and open another transaction.
        if progress.open && matches!(first, "CALL" | "EXECUTE") {
            run(conn, "SAVEPOINT teiu_import").await?;
            progress.marked = true;
        }
        let affected = send_one(conn, statement).await?;
        if progress.marked {
            progress.marked = false;
            if run(conn, "RELEASE SAVEPOINT teiu_import").await.is_err() {
                (progress.committed, progress.open) = (at + 1, false);
            }
        } else if progress.open && !can_be_undone(&statement.sql) && !in_transaction(conn).await? {
            (progress.committed, progress.open) = (at + 1, false);
        }
        if matches!(first, "INSERT" | "REPLACE") {
            done.rows += affected;
        }
        done.statements += 1;
    }
    Ok(done)
}

/// Rolls back after a failure, and adds to the error what could not be undone.
async fn abandon(conn: &mut Conn, mut error: DbError, progress: Progress) -> DbError {
    let mut committed = progress.committed;
    if progress.open {
        match in_transaction(conn).await {
            Ok(false) => {
                // A deadlock or a lock timeout on rows rolls back by itself.
                let rolled_back = progress.rows_only
                    && ["ERROR 1205 ", "ERROR 1213 "]
                        .iter()
                        .any(|code| error.message.starts_with(code));
                if !rolled_back {
                    committed = progress.current;
                }
            }
            Ok(true) => {
                if progress.marked && run(conn, "RELEASE SAVEPOINT teiu_import").await.is_err() {
                    committed = progress.current + 1;
                }
            }
            // Nothing can be said about what was kept.
            Err(_) => error.kind = ErrorKind::Connection,
        }
    }
    if run(conn, "ROLLBACK").await.is_ok() {
        let warnings: Vec<Row> = conn.query("SHOW WARNINGS").await.unwrap_or_default();
        if warnings
            .iter()
            .any(|row| row.get::<u64, _>(1) == Some(NOT_ROLLED_BACK))
        {
            error.values.partial = true;
            error.hint =
                Some("Changes to tables that cannot roll back stayed in the database.".to_owned());
        }
    }
    if committed > 0 {
        error.values.partial = true;
        // The server's errors have no detail to replace.
        error.detail =
            Some("Committed before the import stopped: statements 1 to {0} of the file".to_owned());
        error.values.detail_args = vec![committed.to_string()];
    }
    error
}

/// Imports on a connection of its own. `stop` asks the server to end what the
/// connection is running, and is only awaited when `cancel` becomes true.
pub(super) async fn import(
    conn: &mut Conn,
    data: &ImportData,
    mut cancel: watch::Receiver<bool>,
    stop: impl Future<Output = Result<()>> + Send,
) -> Result<Imported> {
    if let ImportData::Script(statements) = data {
        refuse(statements)?;
    }
    run(conn, "SET NAMES utf8mb4").await?;
    // Fail instead of waiting forever on what another transaction holds.
    run(
        conn,
        "SET SESSION innodb_lock_wait_timeout = 10, SESSION lock_wait_timeout = 10",
    )
    .await?;
    if matches!(data, ImportData::Rows { .. }) {
        plain_strings(conn, mysql::QUOTED_NAMES).await?;
        // A value that does not fit is an error, and a 0 in an automatic key stays 0.
        run(
            conn,
            "SET SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode, ''), \
             'STRICT_ALL_TABLES', 'NO_AUTO_VALUE_ON_ZERO')",
        )
        .await?;
    }
    let mut progress = Progress::default();
    let seen = cancel.clone();
    let result = {
        let mut work = pin!(async {
            match data {
                ImportData::Rows {
                    schema,
                    table,
                    rows,
                } => {
                    let table = TableRef {
                        database: schema.clone(),
                        schema: schema.clone(),
                        name: table.clone(),
                    };
                    send_rows(conn, &table, rows, &seen, &mut progress).await
                }
                ImportData::Script(statements) => {
                    send_script(conn, statements, &seen, &mut progress).await
                }
            }
        });
        tokio::select! {
            biased;
            _ = asked_to_stop(&mut cancel) => {
                // Both are awaited, to know what the statement did.
                let _ = tokio::join!(&mut work, stop);
                Err(cancelled())
            }
            result = &mut work => result,
        }
    };
    let done = match result {
        // Past this point a cancel comes too late, and is not reported as done.
        Ok(_) if *cancel.borrow() => Err(cancelled()),
        other => other,
    };
    let done = match done {
        Ok(done) => done,
        Err(error) => return Err(abandon(conn, error, progress).await),
    };
    conn.query_drop("COMMIT").await.map_err(|e| {
        let mut error = db_error(e);
        if error.kind == ErrorKind::Connection {
            error.hint = Some("Check the table to see whether the file was imported.".to_owned());
        }
        error.values.partial = progress.committed > 0;
        error
    })?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(sql: &str, non_transactional: &[String]) -> Vec<usize> {
        irreversible(&mysql_script::split(sql), non_transactional)
    }

    #[test]
    fn refuses_statements_that_control_the_transaction() {
        // Arrange
        let scripts = [
            "COMMIT",
            "rollback",
            "BEGIN",
            "START TRANSACTION",
            "SAVEPOINT a",
            "XA START 'a'",
            "SET autocommit = 0",
            "SET @@session.autocommit = 1",
        ];

        // Act
        let allowed: Vec<&str> = scripts
            .into_iter()
            .filter(|sql| statements(sql).is_ok())
            .collect();

        // Assert
        assert_eq!(allowed, [""; 0]);
    }

    #[test]
    fn allows_a_routine_that_has_its_own_begin() {
        // Act
        let result = statements("DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$");

        // Assert
        assert!(result.is_ok());
    }

    #[test]
    fn refuses_a_local_file_load() {
        // Act
        let result = statements("LOAD DATA LOCAL INFILE '/etc/x' INTO TABLE t");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_commands_of_the_mysql_client() {
        // Act
        let result = statements("\\. other.sql");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn finds_nothing_irreversible_in_a_script_of_row_changes() {
        // Arrange
        let sql = "SET NAMES utf8mb4; USE a; INSERT INTO t VALUES (1); UPDATE t SET n = 2 \
                   WHERE n = 1; DELETE FROM t WHERE n = 2; CREATE TEMPORARY TABLE x (n int)";

        // Act
        let found = found(sql, &[]);

        // Assert
        assert_eq!(found, [0; 0]);
    }

    #[test]
    fn finds_statements_that_commit_or_outlive_the_transaction() {
        // Arrange
        let sql = "CREATE TABLE t (n int); ALTER TABLE t ADD m int; DROP TABLE t; \
                   TRUNCATE t; RENAME TABLE a TO b; LOCK TABLES t WRITE; CALL p(); \
                   SET GLOBAL max_connections = 5; SET PASSWORD = 'x'; /*!50000 DROP TABLE t */";

        // Act
        let found = found(sql, &[]);

        // Assert
        assert_eq!(found, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn finds_a_write_to_a_table_that_cannot_roll_back() {
        // Act
        let found = found(
            "INSERT INTO `logs` VALUES (1); INSERT INTO t VALUES ('logs')",
            &["LOGS".to_owned()],
        );

        // Assert
        assert_eq!(found, [0]);
    }
}
