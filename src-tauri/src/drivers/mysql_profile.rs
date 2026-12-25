//! Reads the statement digests of `performance_schema`. The counters are
//! cumulative; the interface turns two snapshots into figures over time.
//!
//! Everything here only reads, on the catalog connection.

use mysql_async::Row;

use super::mysql::{MySqlSession, field};
use super::postgres_profile::shown;
use super::{DbError, Result, StatementStats, StatsSnapshot};

// The alias `teiu_profiler` marks the profiler's own statements, which it leaves
// out of what it reports: the server drops comments from a digest, not names.

const ENABLED: &str = "SELECT @@performance_schema AS teiu_profiler";

const CONSUMERS: &str = "SELECT enabled AS teiu_profiler FROM performance_schema.setup_consumers \
     WHERE name IN ('global_instrumentation', 'statements_digest')";

/// The statements run with the connection's database as the default one, or all
/// of them when it has none. Times are in picoseconds. The row without a digest
/// gathers what no longer fits in the table.
const DIGESTS: &str = "SELECT digest AS teiu_profiler, SUM(count_star), \
            SUM(sum_timer_wait) / 1e9, MAX(max_timer_wait) / 1e9, \
            SUM(sum_rows_sent + sum_rows_affected), ANY_VALUE(digest_text) \
     FROM performance_schema.events_statements_summary_by_digest \
     WHERE digest IS NOT NULL AND (DATABASE() IS NULL OR schema_name = DATABASE()) \
       AND digest_text NOT LIKE '%teiu_profiler%' \
     GROUP BY digest";

/// Unlike the process list, this counts every connection for every user.
const CONNECTIONS: &str = "SELECT variable_value AS teiu_profiler, @@max_connections \
     FROM performance_schema.global_status WHERE variable_name = 'Threads_connected'";

/// Whether the server refused the user access to a table.
fn denied(error: &DbError) -> bool {
    // ER_DBACCESS_DENIED_ERROR and ER_TABLEACCESS_DENIED_ERROR.
    ["ERROR 1044 ", "ERROR 1142 "]
        .iter()
        .any(|code| error.message.starts_with(code))
}

fn number<T: std::str::FromStr + Default>(row: &Row, at: usize) -> T {
    field(row, at).parse().unwrap_or_default()
}

pub(super) async fn snapshot(session: &MySqlSession) -> Result<StatsSnapshot> {
    let enabled = session.catalog(ENABLED, &[]).await?;
    if enabled.first().is_none_or(|row| field(row, 0) != "1") {
        return Ok(StatsSnapshot::PerformanceSchemaOff);
    }
    match session.catalog(CONSUMERS, &[]).await {
        Ok(rows) if rows.iter().any(|row| field(row, 0) != "YES") => {
            return Ok(StatsSnapshot::DigestsOff);
        }
        Ok(_) => {}
        // A user may be granted the digests and not the settings.
        Err(error) if denied(&error) => {}
        Err(error) => return Err(error),
    }
    let rows = match session.catalog(DIGESTS, &[]).await {
        Ok(rows) => rows,
        Err(error) if denied(&error) => return Ok(StatsSnapshot::NoPrivilege),
        Err(error) => return Err(error),
    };
    let statements = rows
        .iter()
        .map(|row| StatementStats {
            id: field(row, 0),
            calls: number(row, 1),
            total_ms: number(row, 2),
            max_ms: number(row, 3),
            rows: number(row, 4),
            query: shown(&field(row, 5)),
        })
        .collect();
    let server = session.catalog(CONNECTIONS, &[]).await?;
    let server = server.first();

    Ok(StatsSnapshot::Ready {
        statements,
        // Who may read the digests reads those of every user.
        hidden: 0,
        connections: server.map_or(0, |row| number(row, 0)),
        max_connections: server.map_or(0, |row| number(row, 1)),
    })
}

/// These tests use the database from dev/docker-compose.yml, each in a database
/// of its own.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::drivers::{Engine, Environment, Profile, Session, SslMode};

    fn profile(database: &str, user: &str) -> Profile {
        Profile {
            id: "test".into(),
            name: "shop_dev".into(),
            host: "127.0.0.1".into(),
            port: 53306,
            engine: Engine::Mysql,
            database: database.into(),
            user: user.into(),
            ssl: SslMode::Prefer,
            environment: Environment::Development,
            read_only: false,
            ssh: None,
            mongo: None,
            oracle: None,
            redis: None,
        }
    }

    async fn connect(database: &str, user: &str) -> MySqlSession {
        MySqlSession::connect(profile(database, user), "teiu".into())
            .await
            .expect("is the compose database up?")
    }

    async fn run(session: &MySqlSession, sql: &str) {
        session.execute(sql, 1, &mut |_| {}).await.unwrap();
    }

    /// A new database, or `None` on a server with `performance_schema` off. CI
    /// must turn it on, so there that is a failure.
    async fn database(test: &str) -> Option<String> {
        let admin = connect("shop_dev", "teiu").await;
        let enabled = admin.catalog(ENABLED, &[]).await.unwrap();
        if field(&enabled[0], 0) != "1" {
            assert!(
                std::env::var_os("CI").is_none(),
                "the test server must enable performance_schema: recreate the dev database"
            );
            eprintln!("skipped: performance_schema is off, recreate the dev database");
            return None;
        }
        let name = format!("teiu_stats_{test}");
        run(
            &admin,
            &format!("DROP DATABASE IF EXISTS {name}; CREATE DATABASE {name}"),
        )
        .await;
        Some(name)
    }

    async fn statements(session: &MySqlSession) -> Vec<StatementStats> {
        match session.statement_stats().await.unwrap() {
            StatsSnapshot::Ready { statements, .. } => statements,
            other => panic!("unexpected {other:?}"),
        }
    }

    #[tokio::test]
    async fn counts_the_calls_of_a_statement_without_its_values() {
        // Arrange
        let Some(name) = database("calls").await else {
            return;
        };
        let session = connect(&name, "teiu").await;
        // The server keeps the digests of a dropped database, so the table of
        // each run has a name of its own.
        let since = std::time::UNIX_EPOCH.elapsed().unwrap();
        let table = format!("t{}", since.as_nanos());
        run(&session, &format!("CREATE TABLE {table} (a int)")).await;
        run(&session, &format!("SELECT a FROM {table} WHERE a = 1")).await;
        run(&session, &format!("SELECT a FROM {table} WHERE a = 2")).await;

        // Act
        let found = statements(&session).await;

        // Assert
        let expected = format!("SELECT `a` FROM `{table}` WHERE `a` = ?");
        let select = found.iter().find(|s| s.query == expected);
        assert_eq!(select.map(|s| s.calls), Some(2));
    }

    #[tokio::test]
    async fn measures_a_statement_in_milliseconds() {
        // Arrange
        let Some(name) = database("time").await else {
            return;
        };
        let session = connect(&name, "teiu").await;
        run(&session, "SELECT SLEEP(0.2)").await;

        // Act
        let found = statements(&session).await;

        // Assert
        let sleep = found.iter().find(|s| s.query.contains("SLEEP")).unwrap();
        assert!((200.0..2_000.0).contains(&sleep.total_ms), "{sleep:?}");
    }

    #[tokio::test]
    async fn leaves_out_the_statements_of_other_databases() {
        // Arrange
        let Some(name) = database("scope").await else {
            return;
        };
        let other = connect("shop_dev", "teiu").await;
        run(&other, "SELECT 1 AS elsewhere").await;
        let session = connect(&name, "teiu").await;

        // Act
        let found = statements(&session).await;

        // Assert
        assert!(found.iter().all(|s| !s.query.contains("elsewhere")));
    }

    #[tokio::test]
    async fn leaves_out_its_own_statements() {
        // Arrange
        let Some(name) = database("own").await else {
            return;
        };
        let session = connect(&name, "teiu").await;
        statements(&session).await;

        // Act
        let found = statements(&session).await;

        // Assert
        assert!(found.iter().all(|s| !s.query.contains("teiu_profiler")));
    }

    #[tokio::test]
    async fn says_that_the_user_may_not_read_the_digests() {
        // Arrange
        if database("denied").await.is_none() {
            return;
        }
        let admin = connect("shop_dev", "teiu").await;
        run(
            &admin,
            "CREATE USER IF NOT EXISTS 'stats_denied'@'%' IDENTIFIED BY 'teiu'",
        )
        .await;
        let session = connect("", "stats_denied").await;

        // Act
        let snapshot = session.statement_stats().await.unwrap();

        // Assert
        assert!(matches!(snapshot, StatsSnapshot::NoPrivilege));
    }
}
