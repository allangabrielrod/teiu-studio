//! The Oracle query planner.
//!
//! `EXPLAIN PLAN` compiles a statement without running it. A query is then run
//! to be measured only if a read-only connection could send it, on a session
//! the server keeps read-only, and only for a user who may read the measured
//! figures. Anything that writes keeps the estimate, which the server only
//! gives on a connection that can write.
//!
//! The connection is the planner's own and is closed afterwards, so nothing it
//! sets outlives the call.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use oracledb::Connection;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::oracle::{Link, code_of, fetch, refuse_user_code, script_error};
use super::oracle_stop::stoppable;
use super::postgres::asked_to_stop;
use super::{DbError, ErrorKind, Result, ScriptSink};
use crate::oraclesql::{self, Statement};

const ONE_STATEMENT: &str =
    "The planner explains one statement at a time. Select the one to explain.";

/// The plan `EXPLAIN PLAN` wrote. `PLAN_TABLE$` is the server's temporary table,
/// so a `PLAN_TABLE` of the user's is never written to.
const ESTIMATED: &str = "SELECT p.depth, p.operation, p.options, p.object_owner, p.object_name, \
       p.access_predicates, p.filter_predicates, p.cardinality, NULL, NULL, NULL, t.num_rows \
     FROM sys.plan_table$ p LEFT JOIN all_tables t \
       ON t.owner = p.object_owner AND t.table_name = p.object_name \
     WHERE p.statement_id = 'teiu_studio' ORDER BY p.id";

/// The plan of the statement the session ran last, with what each step took.
const MEASURED: &str = "SELECT p.depth, p.operation, p.options, p.object_owner, p.object_name, \
       p.access_predicates, p.filter_predicates, p.cardinality, p.last_elapsed_time, \
       p.last_output_rows, p.last_starts, t.num_rows \
     FROM v$session s JOIN v$sql_plan_statistics_all p \
       ON p.sql_id = s.prev_sql_id AND p.child_number = s.prev_child_number \
     LEFT JOIN all_tables t ON t.owner = p.object_owner AND t.table_name = p.object_name \
     WHERE s.sid = SYS_CONTEXT('USERENV', 'SID') ORDER BY p.id";

const MAY_MEASURE: &str = "SELECT 1 FROM v$session, v$sql_plan_statistics_all WHERE 1 = 0";

/// Whether the server says the user may not see a view: it does not exist, or
/// the privilege is missing.
pub(super) fn denied(code: Option<usize>) -> bool {
    matches!(code, Some(942 | 1031 | 41900))
}

/// The only statement of the script, of a kind that has a plan.
fn statement(sql: &str) -> Result<Statement> {
    let mut statements = oraclesql::split(sql);
    if statements.len() != 1 {
        return Err(DbError::new(ErrorKind::Sql, ONE_STATEMENT));
    }
    let statement = statements.remove(0);
    let explains = oraclesql::lex(&statement.sql)
        .0
        .iter()
        .find(|t| t.text != "(")
        .is_some_and(|t| {
            ["SELECT", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE"]
                .iter()
                .any(|word| t.is(word))
        });
    if !explains {
        return Err(DbError::other(
            "Only SELECT, INSERT, UPDATE, DELETE and MERGE statements have a plan",
        ));
    }
    Ok(statement)
}

fn steps(rows: Vec<Vec<Option<String>>>) -> Vec<Value> {
    let number = |value: &Option<String>| value.as_deref().and_then(|v| v.parse::<f64>().ok());
    rows.into_iter()
        .map(|row| {
            json!({
                "depth": number(&row[0]).unwrap_or_default() as u32,
                "operation": row[1],
                "options": row[2],
                "owner": row[3],
                "object": row[4],
                "access": row[5],
                "filter": row[6],
                "rows": number(&row[7]),
                "elapsedUs": number(&row[8]),
                "actualRows": number(&row[9]),
                "starts": number(&row[10]),
                "tableRows": number(&row[11]),
            })
        })
        .collect()
}

fn plan(rows: Vec<Vec<Option<String>>>, estimated: Option<&str>) -> Value {
    json!({ "oracle": { "estimated": estimated, "steps": steps(rows) } })
}

type Failed = oracledb::Error;

fn estimate(conn: &Connection, sql: &str) -> std::result::Result<Vec<Vec<Option<String>>>, Failed> {
    let result = conn
        .execute(
            &format!(
                "EXPLAIN PLAN SET STATEMENT_ID = 'teiu_studio' INTO sys.plan_table$ FOR {sql}"
            ),
            &[],
        )
        .and_then(|_| fetch(conn, ESTIMATED, &[]));
    // The rows of the plan are the session's own, and are not kept.
    let _ = conn.rollback();
    result
}

/// Runs a query to the end, reading past its rows, and returns its plan.
fn measure(
    conn: &Connection,
    sql: &str,
    sealed: bool,
    stop: &AtomicBool,
) -> std::result::Result<Option<Vec<Vec<Option<String>>>>, Failed> {
    conn.execute("ALTER SESSION SET statistics_level = ALL", &[])?;
    if !sealed {
        conn.execute("SET TRANSACTION READ ONLY", &[])?;
    }
    let cursor = conn
        .statement(sql)
        .and_then(|builder| builder.fetch_array_size(500).build())
        .and_then(|statement| statement.query(&[]))?;
    for row in cursor {
        row?;
        if stop.load(Ordering::SeqCst) {
            return Ok(None);
        }
    }
    let rows = fetch(conn, MEASURED, &[])?;
    conn.rollback()?;
    Ok(Some(rows))
}

fn cancelled() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Query cancelled")
}

fn timed_out() -> DbError {
    let mut error = cancelled();
    error.hint = Some("It ran longer than the query timeout in Settings.".to_owned());
    error
}

/// Ends when a cancel is asked for or the query timeout passes.
async fn asked_or_expired(
    mut cancel: watch::Receiver<bool>,
    timeout: Option<Duration>,
    expired: std::sync::Arc<AtomicBool>,
) {
    let deadline = async {
        match timeout {
            Some(limit) => tokio::time::sleep(limit).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        () = asked_to_stop(&mut cancel) => {}
        () = deadline => expired.store(true, Ordering::SeqCst),
    }
}

/// `link` must be a connection used for nothing else, read-only for a query.
pub(super) async fn explain(
    link: &mut Link,
    sql: &str,
    timeout: Option<Duration>,
    cancel: watch::Receiver<bool>,
    sent: ScriptSink<'_>,
) -> Result<Value> {
    let statement = statement(sql)?;
    let expired = std::sync::Arc::new(AtomicBool::new(false));
    let stopped = |expired: &AtomicBool| {
        if expired.load(Ordering::SeqCst) {
            timed_out()
        } else {
            cancelled()
        }
    };
    if link.relay.is_none() {
        // The driver's own limit, on each wait for the server.
        link.call(move |conn| conn.set_call_timeout(timeout))
            .await?;
    }

    sent(&format!("EXPLAIN PLAN FOR\n{}", statement.sql));
    let text = statement.sql.clone();
    let estimated = stoppable(
        link,
        asked_or_expired(cancel.clone(), timeout, expired.clone()),
        move |conn, _| estimate(conn, &text),
    )
    .await?;
    if *cancel.borrow() || expired.load(Ordering::SeqCst) {
        return Err(stopped(&expired));
    }
    let estimated = estimated.map_err(|error| {
        let mut error = script_error(error, &statement);
        if error.kind == ErrorKind::ReadOnly {
            error.message =
                "Oracle only explains a write on a connection that can write. Enable writing to see its plan"
                    .to_owned();
        }
        error
    })?;

    if oraclesql::reads_only(&statement.sql).is_err() {
        return Ok(plan(estimated, Some("write")));
    }
    match refuse_user_code(link, &statement).await {
        Ok(()) => {}
        Err(error) if error.kind == ErrorKind::ReadOnly => {
            return Ok(plan(estimated, Some("refused")));
        }
        Err(error) => return Err(error),
    }
    let allowed = link
        .call(|conn| match fetch(conn, MAY_MEASURE, &[]) {
            Ok(_) => Ok(true),
            Err(error) if denied(code_of(&error)) => Ok(false),
            Err(error) => Err(error),
        })
        .await?;
    if !allowed {
        return Ok(plan(estimated, Some("privilege")));
    }

    sent(&statement.sql);
    let (text, sealed) = (statement.sql.clone(), link.sealed);
    let measured = stoppable(
        link,
        asked_or_expired(cancel.clone(), timeout, expired.clone()),
        move |conn, stop| measure(conn, &text, sealed, stop),
    )
    .await?;
    if *cancel.borrow() || expired.load(Ordering::SeqCst) {
        return Err(stopped(&expired));
    }
    match measured.map_err(|error| script_error(error, &statement))? {
        Some(rows) if !rows.is_empty() => Ok(plan(rows, None)),
        Some(_) => Err(DbError::other("The server returned no plan")),
        None => Err(cancelled()),
    }
}
