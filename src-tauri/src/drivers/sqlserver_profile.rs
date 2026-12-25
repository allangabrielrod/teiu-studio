//! Reads the statement statistics of the plan cache. The counters are cumulative
//! while a plan stays cached; the interface turns two snapshots into figures
//! over time.
//!
//! Everything here only reads, on the catalog connection. It needs
//! `VIEW SERVER STATE`, or `VIEW SERVER PERFORMANCE STATE` since SQL Server 2022.

use super::postgres_profile::shown;
use super::sqlserver::SqlServerSession;
use super::{DbError, Result, StatementStats, StatsSnapshot};

/// The statements of the database the session is on. Times are in
/// microseconds. `teiu_profiler` marks the profiler's own batches, which it
/// leaves out of what it reports.
const STATEMENTS: &str = "/* teiu_profiler */
    SELECT TOP (5000)
      CONVERT(varchar(20), q.query_hash, 1)
        + ISNULL(CONVERT(varchar(130), q.handle, 1) + CONVERT(varchar(11), q.first_byte), ''),
      SUM(q.execution_count), SUM(q.total_elapsed_time) / 1000.0,
      MAX(q.max_elapsed_time) / 1000.0, SUM(q.total_rows), MIN(q.statement)
    FROM (
      SELECT s.query_hash, s.execution_count, s.total_elapsed_time, s.max_elapsed_time,
        s.total_rows,
        IIF(s.query_hash = 0x0000000000000000, s.sql_handle, NULL) AS handle,
        IIF(s.query_hash = 0x0000000000000000, s.statement_start_offset, NULL) AS first_byte,
        SUBSTRING(t.text, s.statement_start_offset / 2 + 1,
          (IIF(s.statement_end_offset = -1, DATALENGTH(t.text), s.statement_end_offset)
            - s.statement_start_offset) / 2 + 1) AS statement
      FROM sys.dm_exec_query_stats s
      CROSS APPLY sys.dm_exec_sql_text(s.sql_handle) t
      CROSS APPLY sys.dm_exec_plan_attributes(s.plan_handle) a
      WHERE a.attribute = N'dbid' AND CONVERT(int, a.value) = DB_ID()
        AND t.text NOT LIKE N'%teiu[_]profiler%'
    ) q
    GROUP BY q.query_hash, q.handle, q.first_byte
    ORDER BY SUM(q.total_elapsed_time) DESC";

const CONNECTIONS: &str = "/* teiu_profiler */
    SELECT COUNT(*), @@MAX_CONNECTIONS FROM sys.dm_exec_sessions WHERE is_user_process = 1";

/// Whether the server refused for lack of permission: 262, 297, 300 and 371.
fn denied(error: &DbError) -> bool {
    ["ERROR 262 ", "ERROR 297 ", "ERROR 300 ", "ERROR 371 "]
        .iter()
        .any(|code| error.message.starts_with(code))
}

fn number<T: std::str::FromStr + Default>(row: &[Option<String>], at: usize) -> T {
    row.get(at)
        .and_then(Option::as_deref)
        .and_then(|v| v.parse().ok())
        .unwrap_or_default()
}

pub(super) async fn snapshot(session: &SqlServerSession) -> Result<StatsSnapshot> {
    let rows = match session.catalog(STATEMENTS).await {
        Ok(rows) => rows,
        Err(error) if denied(&error) => return Ok(StatsSnapshot::NoPrivilege),
        Err(error) => return Err(error),
    };
    let statements = rows
        .iter()
        .map(|row| StatementStats {
            id: row[0].clone().unwrap_or_default(),
            calls: number(row, 1),
            total_ms: number(row, 2),
            max_ms: number(row, 3),
            rows: number(row, 4),
            query: shown(row[5].as_deref().unwrap_or_default().trim()),
        })
        .collect();
    let server = session.catalog(CONNECTIONS).await?;
    let server = server.first().map(Vec::as_slice).unwrap_or_default();

    Ok(StatsSnapshot::Ready {
        statements,
        // Who may read the views reads the statements of every user.
        hidden: 0,
        connections: number(server, 0),
        max_connections: number(server, 1),
    })
}
