//! The MySQL query planner.
//!
//! `EXPLAIN ANALYZE` runs the statement. MySQL has no way to run one and undo
//! everything it did (a MyISAM table keeps its writes), so only a statement that
//! reads is measured, inside `START TRANSACTION READ ONLY`, where the server
//! refuses to write to a table. A statement that writes only gets the estimated
//! plan, which does not run it, and none at all on a connection that cannot write.
//!
//! The server refuses even a plain `EXPLAIN` of a write in a read-only
//! transaction, so that estimate is read in an ordinary one, rolled back.

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row};
use serde_json::{Value, json};

use super::mysql::{QUOTED_NAMES, check_single, db_error, field, plain_strings};
use super::{DbError, ErrorKind, Result, ScriptSink};
use crate::import::Statement;
use crate::mysql_script;

const REFUSED: &str =
    "This connection is read-only, and MySQL refuses to explain a statement that writes on it";

/// What the server says about a variable it does not have.
const UNKNOWN_VARIABLE: &str = "ERROR 1193 ";
/// The whole plan of a `DELETE` or `UPDATE` of one table, in the JSON format.
const NO_TREE: &str = "<not executable by iterator executor>";

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Read,
    Write,
}

/// Why a plan was not measured, as the interface reads it.
const STATEMENT_WRITES: &str = "write";
const RUNNING_WRITES: &str = "refused";

fn kind(statement: &str) -> Result<Kind> {
    let first = mysql_script::leading_words(statement, 1).pop();
    match first.as_deref() {
        Some("INSERT" | "REPLACE" | "UPDATE" | "DELETE") => Ok(Kind::Write),
        // `None` is a statement in parentheses. The check also refuses what would
        // write a file or hide code, which no rollback undoes.
        None | Some("SELECT" | "TABLE" | "WITH" | "VALUES")
            if mysql_script::reads_only(statement) =>
        {
            Ok(Kind::Read)
        }
        _ => Err(DbError::other(
            "Only SELECT, TABLE, INSERT, REPLACE, UPDATE and DELETE statements have a plan, without executable comments or INTO OUTFILE",
        )),
    }
}

/// The plan of one statement, on a connection that is closed afterwards, so
/// nothing the statement set on its session outlives it.
pub(super) async fn explain(
    conn: &mut Conn,
    sql: &str,
    writable: bool,
    sent: ScriptSink<'_>,
) -> Result<Value> {
    let statements = mysql_script::split(sql);
    let [statement] = statements.as_slice() else {
        return Err(DbError::new(
            ErrorKind::Sql,
            "The planner explains one statement at a time. Select the one to explain.",
        ));
    };
    let kind = kind(&statement.sql)?;
    if kind == Kind::Write && !writable {
        return Err(DbError::new(ErrorKind::ReadOnly, REFUSED));
    }
    plain_strings(conn, QUOTED_NAMES).await?;
    // The server takes one statement only, whatever this side made of the script.
    check_single(conn, statement).await?;
    conn.query_drop("SET SESSION explain_json_format_version = 2")
        .await
        .map_err(|e| {
            let error = db_error(e);
            if error.message.starts_with(UNKNOWN_VARIABLE) {
                DbError::other("The query planner needs MySQL 8.3 or later")
            } else {
                error
            }
        })?;

    if kind == Kind::Write {
        let root = estimate(conn, statement, false, sent).await?;
        return Ok(plan(root, Some(STATEMENT_WRITES)));
    }
    let measured = read(conn, statement, "ANALYZE ", true, sent).await;
    match measured {
        Err(error) if error.kind == ErrorKind::ReadOnly => {}
        other => return Ok(plan(other?, None)),
    }
    // Something in it writes: a function it calls, or a `WITH … DELETE`.
    let root = match estimate(conn, statement, true, sent).await {
        Err(error) if error.kind == ErrorKind::ReadOnly && writable => {
            estimate(conn, statement, false, sent).await?
        }
        Err(error) if error.kind == ErrorKind::ReadOnly => {
            return Err(DbError::new(ErrorKind::ReadOnly, REFUSED));
        }
        other => other?,
    };
    Ok(plan(root, Some(RUNNING_WRITES)))
}

fn plan(root: Value, estimated: Option<&str>) -> Value {
    json!({ "mysql": { "estimated": estimated, "root": root } })
}

/// The plan the server expects, without running the statement.
async fn estimate(
    conn: &mut Conn,
    statement: &Statement,
    read_only: bool,
    sent: ScriptSink<'_>,
) -> Result<Value> {
    let root = read(conn, statement, "", read_only, &mut *sent).await?;
    if root["operation"] != NO_TREE {
        return Ok(root);
    }
    table_rows(conn, statement, &root).await
}

/// Sends `EXPLAIN` in a transaction of its own, which is always rolled back.
async fn read(
    conn: &mut Conn,
    statement: &Statement,
    analyze: &str,
    read_only: bool,
    sent: ScriptSink<'_>,
) -> Result<Value> {
    let explain = format!("EXPLAIN {analyze}FORMAT=JSON {}", statement.sql);
    let text = rolled_back(conn, read_only, &explain, sent)
        .await?
        .first()
        .map(|row| field(row, 0))
        .unwrap_or_default();
    serde_json::from_str(&text)
        .map(root_step)
        .map_err(|_| DbError::other("The server returned no plan"))
}

/// The plan's first step. MySQL 9 nests it in `query_plan`, beside what it says
/// of the whole statement, where MySQL 8 writes both in one object.
fn root_step(mut explained: Value) -> Value {
    let Some(mut root) = explained.get_mut("query_plan").map(Value::take) else {
        return explained;
    };
    if let (Some(root), Some(kind)) = (root.as_object_mut(), explained.get("query_type")) {
        root.insert("query_type".to_owned(), kind.clone());
    }
    root
}

async fn rolled_back(
    conn: &mut Conn,
    read_only: bool,
    explain: &str,
    sent: ScriptSink<'_>,
) -> Result<Vec<Row>> {
    let start = if read_only {
        "START TRANSACTION READ ONLY"
    } else {
        "START TRANSACTION READ WRITE"
    };
    conn.query_drop(start).await.map_err(db_error)?;
    sent(explain);
    let rows = conn.query::<Row, _>(explain).await.map_err(db_error);
    let ended = conn.query_drop("ROLLBACK").await.map_err(db_error);
    let rows = rows?;
    ended?;
    Ok(rows)
}

/// The JSON format says nothing about a write to one table; the table format does.
/// It is put in the same shape, one step for each row of it.
async fn table_rows(conn: &mut Conn, statement: &Statement, root: &Value) -> Result<Value> {
    let explain = format!("EXPLAIN FORMAT=TRADITIONAL {}", statement.sql);
    let rows = rolled_back(conn, false, &explain, &mut |_| {}).await?;
    let steps: Vec<Value> = rows.iter().map(table_step).collect();
    let kind = root["query_type"].as_str().unwrap_or_default();
    let target = rows.first().map(|row| field(row, 2)).unwrap_or_default();
    let operation = match kind {
        "delete" => format!("Delete from {target}"),
        _ => format!("Update {target}"),
    };
    Ok(json!({ "operation": operation, "access_type": kind, "inputs": steps }))
}

/// A row of `EXPLAIN`: id, select_type, table, partitions, type, possible_keys,
/// key, key_len, ref, rows, filtered, Extra.
fn table_step(row: &Row) -> Value {
    let (table, access, index, extra) =
        (field(row, 2), field(row, 4), field(row, 6), field(row, 11));
    let using = if index.is_empty() {
        String::new()
    } else {
        format!(" using {index}")
    };
    let (operation, access_type) = match access.as_str() {
        "ALL" => (format!("Table scan on {table}"), "table"),
        "index" => (format!("Index scan on {table}{using}"), "index"),
        "range" => (format!("Index range scan on {table}{using}"), "index"),
        "" => (extra.clone(), ""),
        _ => (format!("Index lookup on {table}{using}"), "index"),
    };
    let operation = if extra.is_empty() || access.is_empty() {
        operation
    } else {
        format!("{operation}: {extra}")
    };
    json!({
        "operation": operation,
        "access_type": access_type,
        "table_name": table,
        "estimated_rows": field(row, 9).parse::<f64>().ok(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_first_step_out_of_the_plan_mysql_9_nests() {
        // Arrange
        let explained = json!({ "query_plan": { "operation": "scan" }, "query_type": "delete" });

        // Act
        let root = root_step(explained);

        // Assert
        assert_eq!(root, json!({ "operation": "scan", "query_type": "delete" }));
    }

    #[test]
    fn keeps_the_plan_mysql_8_writes_flat() {
        // Act
        let root = root_step(json!({ "operation": "scan" }));

        // Assert
        assert_eq!(root, json!({ "operation": "scan" }));
    }
}
