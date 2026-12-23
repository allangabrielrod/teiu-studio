//! Reads what `pg_stat_statements` has gathered. The counters are cumulative;
//! the interface turns two snapshots into figures over time.

use tokio_postgres::Client;
use tokio_postgres::error::SqlState;

use super::postgres::db_error;
use super::{Result, StatementStats, StatsSnapshot};
use crate::redact::redact;

const MAX_QUERY_CHARS: usize = 4_000;

/// Marks the profiler's own statements, which it leaves out of what it reports.
const MARK: &str = "/* teiu:profiler */";

/// The statement text to show: without passwords, which utility statements keep,
/// and cut when very long.
fn shown(query: &str) -> String {
    let query = redact(query);
    match query.char_indices().nth(MAX_QUERY_CHARS) {
        Some((end, _)) => format!("{}…", &query[..end]),
        None => query,
    }
}

/// The server raises this when the library is not in `shared_preload_libraries`.
fn not_loaded(code: Option<&SqlState>) -> bool {
    code == Some(&SqlState::OBJECT_NOT_IN_PREREQUISITE_STATE)
}

pub async fn snapshot(client: &Client) -> Result<StatsSnapshot> {
    // The extension may live in a schema outside the search path.
    let sql = format!(
        "SELECT {MARK} quote_ident(n.nspname) FROM pg_extension e \
         JOIN pg_namespace n ON n.oid = e.extnamespace WHERE e.extname = 'pg_stat_statements'"
    );
    let installed = client
        .query_opt(&sql, &[])
        .await
        .map_err(|e| db_error(e, &sql))?;
    let Some(schema) = installed.map(|row| row.get::<_, String>(0)) else {
        return Ok(StatsSnapshot::NotInstalled);
    };

    // Statements of other users come without id or text unless the role may
    // read all statistics. They end up in one group, counted apart.
    let sql = format!(
        "SELECT {MARK} s.queryid::text, sum(s.calls)::bigint, sum(s.total_exec_time)::float8, \
                max(s.max_exec_time)::float8, sum(s.rows)::bigint, min(s.query), count(*) \
         FROM {schema}.pg_stat_statements s \
         WHERE s.dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND (s.queryid IS NULL OR s.query NOT LIKE '%teiu:profiler%') \
         GROUP BY s.queryid"
    );
    let rows = match client.query(&sql, &[]).await {
        Ok(rows) => rows,
        Err(error) if not_loaded(error.code()) => return Ok(StatsSnapshot::NotLoaded),
        Err(error) => return Err(db_error(error, &sql)),
    };
    let mut statements = Vec::with_capacity(rows.len());
    let mut hidden = 0;
    for row in rows {
        match row.get::<_, Option<String>>(0) {
            Some(id) => statements.push(StatementStats {
                id,
                calls: row.get(1),
                total_ms: row.get(2),
                max_ms: row.get(3),
                rows: row.get(4),
                query: shown(row.get(5)),
            }),
            None => hidden += row.get::<_, i64>(6),
        }
    }

    // Unlike pg_stat_activity, this is complete for every role.
    let sql = format!(
        "SELECT {MARK} coalesce(sum(numbackends), 0)::bigint, \
                current_setting('max_connections')::bigint \
         FROM pg_stat_database WHERE datid <> 0"
    );
    let row = client
        .query_one(&sql, &[])
        .await
        .map_err(|e| db_error(e, &sql))?;

    Ok(StatsSnapshot::Ready {
        statements,
        hidden,
        connections: row.get(0),
        max_connections: row.get(1),
    })
}

/// The tests that need the library loaded use the database from
/// dev/docker-compose.yml, each in a database of its own.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::postgres::PgSession;
    use crate::drivers::{Environment, Profile, Session, SslMode};

    fn profile(database: &str) -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: "127.0.0.1".into(),
            port: 55432,
            database: database.into(),
            user: "teiu".into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
        }
    }

    async fn connect(database: &str) -> PgSession {
        PgSession::connect(profile(database), "teiu".into())
            .await
            .expect("is the compose database up?")
    }

    async fn run(session: &PgSession, sql: &str) {
        session.execute(sql, 1, &mut |_| {}).await.unwrap();
    }

    /// A new database with the extension, or `None` on a server that did not
    /// load the library. CI must load it, so there that is a failure.
    async fn database(name: &str) -> Option<String> {
        let admin = connect("postgres").await;
        let mut loaded = false;
        admin
            .execute("SHOW shared_preload_libraries", 1, &mut |event| {
                if let crate::drivers::QueryEvent::Rows { rows } = event {
                    loaded = rows[0][0]
                        .as_deref()
                        .is_some_and(|v| v.contains("pg_stat_statements"));
                }
            })
            .await
            .unwrap();
        if !loaded {
            assert!(
                std::env::var_os("CI").is_none(),
                "the test server must load pg_stat_statements"
            );
            eprintln!("NOT RUN: restart the dev database to load pg_stat_statements");
            return None;
        }
        let name = format!("teiu_profiler_{name}_{}", std::process::id());
        run(&admin, &format!("CREATE DATABASE {name}")).await;
        run(&connect(&name).await, "CREATE EXTENSION pg_stat_statements").await;
        Some(name)
    }

    async fn drop_database(name: &str) {
        let sql = format!("DROP DATABASE {name} WITH (FORCE)");
        run(&connect("postgres").await, &sql).await;
    }

    async fn statements(session: &PgSession) -> Vec<StatementStats> {
        match session.statement_stats().await.unwrap() {
            StatsSnapshot::Ready { statements, .. } => statements,
            other => panic!("expected statistics, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_database_without_the_extension_reports_it_is_not_installed() {
        // Arrange
        let session = connect("postgres").await;

        // Act
        let snapshot = session.statement_stats().await.unwrap();

        // Assert
        assert!(matches!(snapshot, StatsSnapshot::NotInstalled));
    }

    #[test]
    fn the_prerequisite_error_means_the_library_is_not_loaded() {
        // Act
        let result = not_loaded(Some(&SqlState::OBJECT_NOT_IN_PREREQUISITE_STATE));

        // Assert
        assert!(result);
    }

    #[test]
    fn another_error_is_not_taken_for_a_missing_library() {
        // Act
        let result = not_loaded(Some(&SqlState::INSUFFICIENT_PRIVILEGE));

        // Assert
        assert!(!result);
    }

    #[test]
    fn a_password_left_in_a_statement_is_not_shown() {
        // Act
        let text = shown("ALTER ROLE ana PASSWORD 'hunter2'");

        // Assert
        assert!(!text.contains("hunter2"));
    }

    #[test]
    fn a_very_long_statement_is_cut() {
        // Arrange
        let sql = "x".repeat(MAX_QUERY_CHARS + 1);

        // Act
        let text = shown(&sql);

        // Assert
        assert_eq!(text.chars().count(), MAX_QUERY_CHARS + 1);
    }

    #[tokio::test]
    async fn counts_every_run_of_a_statement() {
        // Arrange
        let Some(name) = database("counts").await else {
            return;
        };
        let session = connect(&name).await;
        run(&session, "SELECT 1 AS counted").await;
        run(&session, "SELECT 2 AS counted").await;

        // Act
        let found = statements(&session).await;
        drop_database(&name).await;

        // Assert
        let counted = found.iter().find(|s| s.query.contains("AS counted"));
        assert_eq!(counted.map(|s| s.calls), Some(2));
    }

    #[tokio::test]
    async fn leaves_its_own_statements_out() {
        // Arrange
        let Some(name) = database("own").await else {
            return;
        };
        let session = connect(&name).await;
        statements(&session).await;

        // Act
        let found = statements(&session).await;
        drop_database(&name).await;

        // Assert
        assert!(!found.iter().any(|s| s.query.contains("teiu:profiler")));
    }

    #[tokio::test]
    async fn reports_only_statements_of_the_current_database() {
        // Arrange
        let Some(name) = database("scoped").await else {
            return;
        };
        run(&connect("postgres").await, "SELECT 1 AS elsewhere").await;
        let session = connect(&name).await;

        // Act
        let found = statements(&session).await;
        drop_database(&name).await;

        // Assert
        assert!(!found.iter().any(|s| s.query.contains("AS elsewhere")));
    }

    #[tokio::test]
    async fn reports_the_connections_in_use() {
        // Arrange
        let Some(name) = database("connections").await else {
            return;
        };
        let session = connect(&name).await;

        // Act
        let snapshot = session.statement_stats().await.unwrap();
        drop_database(&name).await;

        // Assert
        assert!(matches!(
            snapshot,
            StatsSnapshot::Ready { connections, max_connections, .. }
                if connections > 0 && connections <= max_connections
        ));
    }
}
