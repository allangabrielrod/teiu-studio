//! The query planner: Cassandra explains nothing, but traces what it ran.

use std::num::NonZeroU32;
use std::time::Duration;

use scylla::response::PagingState;
use scylla::statement::unprepared::Statement;
use serde_json::json;

use super::{CassandraSession, busy, request_error};
use crate::cql;
use crate::drivers::{DbError, ErrorKind, Result, ScriptSink};

pub(super) const FETCH_ATTEMPTS: NonZeroU32 = NonZeroU32::new(40).unwrap();
pub(super) const FETCH_INTERVAL: Duration = Duration::from_millis(50);
/// The traced request reads this many rows at most.
const PAGE: i32 = 1_000;

/// The one `SELECT` of a script. Tracing runs the statement and nothing can roll
/// it back, so no other kind is traced.
fn traceable(script: &str) -> Result<String> {
    let mut statements = cql::split(script);
    if statements.len() != 1 {
        return Err(DbError::new(
            ErrorKind::Sql,
            "The planner explains one statement at a time. Select the one to explain.",
        ));
    }
    let sql = statements.remove(0).sql;
    let select = sql
        .get(..6)
        .is_some_and(|w| w.eq_ignore_ascii_case("SELECT"));
    if !select || !cql::reads_only(&sql) {
        return Err(DbError::new(
            ErrorKind::Sql,
            "Only a SELECT is traced: tracing runs the statement, and Cassandra cannot roll it back",
        ));
    }
    Ok(sql)
}

impl CassandraSession {
    pub(super) async fn trace(
        &self,
        script: &str,
        sent: ScriptSink<'_>,
    ) -> Result<serde_json::Value> {
        let _editor = self.editor.try_lock().map_err(|_| busy())?;
        let sql = traceable(script)?;
        let mut statement = Statement::new(sql.as_str());
        statement.set_tracing(true);
        statement.set_page_size(PAGE);
        self.cancel.send_replace(false);
        sent(&sql);
        let request = async {
            let (result, _) = self
                .driver
                .query_single_page(statement, (), PagingState::start())
                .await
                .map_err(request_error)?;
            let id = result
                .tracing_id()
                .ok_or_else(|| DbError::other("The server did not trace the statement"))?;
            let rows = result
                .into_rows_result()
                .map_err(DbError::other)?
                .rows_num();
            let info = self
                .driver
                .get_tracing_info(&id)
                .await
                .map_err(DbError::other)?;
            Ok((rows, info))
        };
        let (rows, info) = self.bounded(request).await?;
        let events: Vec<_> = info
            .events
            .iter()
            .map(|event| {
                json!({
                    "activity": event.activity,
                    "source": event.source.map(|s| s.to_string()),
                    "thread": event.thread,
                    "elapsedUs": event.source_elapsed,
                })
            })
            .collect();
        Ok(json!({
            "cassandraTrace": {
                "durationUs": info.duration,
                "coordinator": info.coordinator.map(|c| c.to_string()),
                "rows": rows,
                "events": events,
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traces_no_write() {
        // Act
        let result = traceable("DELETE FROM t WHERE k = 1");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn traces_no_script_of_two_statements() {
        // Act
        let result = traceable("SELECT * FROM t; SELECT * FROM t");

        // Assert
        assert!(result.is_err());
    }
}
