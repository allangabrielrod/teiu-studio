//! The SQL Server query planner.
//!
//! Every statement is first compiled under `SHOWPLAN_XML`, with which the server
//! runs nothing. It is then run under `STATISTICS XML`, to be measured, only if
//! it is a single `SELECT` that a read-only connection could send, inside a
//! transaction that is rolled back. Anything that writes keeps the estimate.
//!
//! The connection is the planner's own and is closed afterwards, so neither
//! setting outlives the call.

use mssql_tds::connection::tds_client::{ExecuteOptions, ResultSet, StatementResult};
use mssql_tds::core::CancelHandle;
use mssql_tds::error::Error;
use serde_json::{Value, json};

use super::sqlserver::{Link, db_error, quote};
use super::sqlserver_value::text;
use super::{DbError, ErrorKind, Result, ScriptSink};
use crate::tsql;

/// The name of the column that carries a plan.
const SHOWPLAN: &str = "Microsoft SQL Server 2005 XML Showplan";
const ONE_STATEMENT: &str =
    "The planner explains one statement at a time. Select the one to explain.";
/// "SHOWPLAN permission denied in database".
const DENIED: &str = "ERROR 262 ";

/// Runs a request and keeps the plans it returns, reading past other results.
async fn plans(
    link: &mut Link,
    sql: &str,
    cancel: &CancelHandle,
) -> std::result::Result<Vec<String>, Error> {
    let client = &mut link.client;
    let mut plans = Vec::new();
    let result = async {
        let options = ExecuteOptions::new().cancel(cancel);
        let mut result = client.execute(sql.to_owned(), options).await?;
        loop {
            match result {
                StatementResult::Rows => {
                    let plan = client
                        .get_metadata()
                        .first()
                        .is_some_and(|c| c.column_name == SHOWPLAN);
                    while let Some(row) = client.next_row().await? {
                        if plan {
                            plans.extend(row.first().and_then(|v| text(v, 0)));
                        }
                    }
                }
                StatementResult::NoRows { .. } => {}
                StatementResult::End => return Ok(()),
            }
            result = client.advance().await?;
        }
    }
    .await;
    let closed = client.close_query().await;
    result.and(closed)?;
    Ok(plans)
}

/// The kind of the only statement of a plan, such as `SELECT`.
fn statement_type(plans: &[String]) -> Result<&str> {
    let statements: usize = plans
        .iter()
        .map(|plan| {
            ["<StmtSimple ", "<StmtCond ", "<StmtCursor "]
                .iter()
                .map(|tag| plan.matches(tag).count())
                .sum::<usize>()
        })
        .sum();
    if statements > 1 {
        return Err(DbError::new(ErrorKind::Sql, ONE_STATEMENT));
    }
    plans
        .first()
        .and_then(|plan| plan.split_once("StatementType=\""))
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(kind, _)| kind)
        .filter(|kind| {
            matches!(
                *kind,
                "SELECT" | "SELECT INTO" | "INSERT" | "UPDATE" | "DELETE" | "MERGE"
            )
        })
        .ok_or_else(|| {
            DbError::other("Only SELECT, INSERT, UPDATE, DELETE and MERGE statements have a plan")
        })
}

fn failed(error: Error, database: &str) -> DbError {
    let error = db_error(error);
    if error.message.starts_with(DENIED) {
        return DbError::other(
            "Your user is not allowed to see execution plans. Ask an administrator to grant it SHOWPLAN on the {0} database",
        )
        .arg(database);
    }
    error
}

pub(super) async fn explain(
    link: &mut Link,
    sql: &str,
    cancel: &CancelHandle,
    sent: ScriptSink<'_>,
) -> Result<Value> {
    let batches = tsql::batches(sql);
    let [batch] = batches.as_slice() else {
        return Err(DbError::new(ErrorKind::Sql, ONE_STATEMENT));
    };
    if batch.repeat != 1 {
        return Err(DbError::new(ErrorKind::Sql, ONE_STATEMENT));
    }
    let database = link.client.database().to_owned();
    // The error line is left as the batch's own: the selection is what was sent.
    let fail = |error| failed(error, &quote(&database));

    link.run("SET SHOWPLAN_XML ON").await?;
    sent(&format!("SET SHOWPLAN_XML ON\nGO\n{}", batch.sql));
    let estimated = plans(link, &batch.sql, cancel).await.map_err(fail)?;
    if statement_type(&estimated)? != "SELECT" || tsql::reads_only(&batch.sql).is_err() {
        return Ok(plan(estimated, Some("write")));
    }

    link.run("SET SHOWPLAN_XML OFF").await?;
    link.run("SET STATISTICS XML ON").await?;
    link.run("BEGIN TRANSACTION").await?;
    sent(&format!("SET STATISTICS XML ON\nGO\n{}", batch.sql));
    let measured = plans(link, &batch.sql, cancel).await.map_err(fail);
    let ended = link
        .run("SET STATISTICS XML OFF; IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION")
        .await;
    let measured = measured?;
    ended?;
    if measured.is_empty() {
        return Err(DbError::other("The server returned no plan"));
    }
    Ok(plan(measured, None))
}

fn plan(xml: Vec<String>, estimated: Option<&str>) -> Value {
    json!({ "sqlserver": { "estimated": estimated, "xml": xml.first() } })
}
