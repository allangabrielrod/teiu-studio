//! Reads the statement statistics of the shared pool. The counters are
//! cumulative while a statement stays cached; the interface turns two snapshots
//! into figures over time.
//!
//! Everything here only reads, on the catalog connection. It needs `SELECT` on
//! `V$SQLAREA`, `V$SESSION` and `V$PARAMETER`. These views need no licensed
//! pack, unlike the history of the workload repository.

use super::oracle::OracleSession;
use super::{DbError, Engine, Result, StatementStats, StatsSnapshot};
use crate::redact::redact_for;

const MAX_QUERY_CHARS: usize = 4000;

/// The statements run by schemas that are not Oracle's own, those with the most
/// total time first. Times are in microseconds. `teiu_profiler` marks the
/// profiler's own statements, which it leaves out of what it reports.
const STATEMENTS: &str = "SELECT /* teiu_profiler */ sql_id, executions, elapsed_time / 1000, \
       rows_processed, sql_fulltext \
     FROM v$sqlarea \
     WHERE executions > 0 AND command_type IN (2, 3, 6, 7, 47, 189) \
       AND (parsing_schema_name = SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') \
         OR parsing_schema_name IN \
           (SELECT username FROM all_users WHERE oracle_maintained = 'N')) \
       AND sql_fulltext NOT LIKE '%teiu!_profiler%' ESCAPE '!' \
     ORDER BY elapsed_time DESC FETCH FIRST 2000 ROWS ONLY";

const CONNECTIONS: &str = "SELECT /* teiu_profiler */ \
       (SELECT COUNT(*) FROM v$session WHERE type = 'USER'), \
       (SELECT value FROM v$parameter WHERE name = 'sessions') \
     FROM dual";

/// Whether the server refused for lack of permission: the view is hidden, or
/// the privilege is named as missing.
fn denied(error: &DbError) -> bool {
    ["ORA-00942", "ORA-01031", "ORA-41900"]
        .iter()
        .any(|code| error.message.starts_with(code))
}

/// The statement as it may be shown: passwords removed, and cut when too long.
fn shown(query: &str) -> String {
    let query = redact_for(Engine::Oracle, query.trim());
    match query.char_indices().nth(MAX_QUERY_CHARS) {
        Some((end, _)) => format!("{}…", &query[..end]),
        None => query,
    }
}

fn number<T: std::str::FromStr + Default>(row: &[Option<String>], at: usize) -> T {
    row.get(at)
        .and_then(Option::as_deref)
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

pub(super) async fn snapshot(session: &OracleSession) -> Result<StatsSnapshot> {
    let read = async {
        let statements = session.catalog(STATEMENTS, &[]).await?;
        let server = session.catalog(CONNECTIONS, &[]).await?;
        Ok((statements, server))
    };
    let (rows, server) = match read.await {
        Ok(read) => read,
        Err(error) if denied(&error) => return Ok(StatsSnapshot::NoPrivilege),
        Err(error) => return Err(error),
    };
    let statements = rows
        .iter()
        .map(|row| StatementStats {
            id: row[0].clone().unwrap_or_default(),
            calls: number(row, 1),
            total_ms: number(row, 2),
            // The server keeps no longest time for a statement.
            max_ms: 0.0,
            rows: number(row, 3),
            query: shown(row[4].as_deref().unwrap_or_default()),
        })
        .collect();
    let server = server.first().map(Vec::as_slice).unwrap_or_default();

    Ok(StatsSnapshot::Ready {
        statements,
        // Who may read the view reads the statements of every user.
        hidden: 0,
        connections: number(server, 0),
        max_connections: number(server, 1),
    })
}
