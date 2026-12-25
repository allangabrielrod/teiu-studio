//! The database profiler: what `system.profile` holds, grouped by the shape of
//! the operation.
//!
//! `system.profile` is capped, so the figures are of the operations still in it.
//! The level is set on the server, for every client of the database, and stays
//! until it is set again.

use std::collections::HashMap;

use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc};

use super::documents::{CollectionRef, FindQuery, extended_value};
use super::mongo::MongoSession;
use super::{DbError, ErrorKind, Result, StatementStats, StatsSnapshot};

/// The newest entries read.
const ENTRIES: i64 = 10_000;
const QUERY_CHARS: usize = 1000;
/// What a command carries that is not part of what it asks.
const NOISE: [&str; 7] = [
    "lsid",
    "$db",
    "$clusterTime",
    "$readPreference",
    "txnNumber",
    "autocommit",
    "apiVersion",
];

fn number(entry: &Document, key: &str) -> i64 {
    match entry.get(key) {
        Some(Bson::Int32(n)) => i64::from(*n),
        Some(Bson::Int64(n)) => *n,
        Some(Bson::Double(n)) => *n as i64,
        _ => 0,
    }
}

/// The operation as text. A find is written as the history writes it, so that it
/// can be explained.
fn described(entry: &Document) -> String {
    let op = entry.get_str("op").unwrap_or_default();
    let namespace = entry.get_str("ns").unwrap_or_default();
    let mut command = entry.get_document("command").cloned().unwrap_or_default();
    for key in NOISE {
        command.remove(key);
    }
    if command.contains_key("find")
        && let Some((database, _)) = namespace.split_once('.')
    {
        let part = |key| {
            command
                .get_document(key)
                .ok()
                .filter(|d| !d.is_empty())
                .map(|d| extended_value(&Bson::Document(d.clone())))
                .unwrap_or_default()
        };
        let query = FindQuery {
            filter: part("filter"),
            sort: part("sort"),
            projection: part("projection"),
        };
        let collection = CollectionRef {
            database: database.to_owned(),
            name: command.get_str("find").unwrap_or_default().to_owned(),
        };
        return query.text(&collection);
    }
    format!(
        "{op} {namespace} {}",
        extended_value(&Bson::Document(command))
    )
}

/// One row for each shape of operation on a collection.
fn grouped(entries: &[Document]) -> Vec<StatementStats> {
    let mut found: HashMap<String, StatementStats> = HashMap::new();
    // Newest first, so the text shown is of the latest run.
    for entry in entries {
        let text = described(entry);
        let shape = entry
            .get_str("queryHash")
            .or_else(|_| entry.get_str("planCacheShapeHash"))
            .map(str::to_owned)
            .unwrap_or_else(|_| text.clone());
        let id = format!(
            "{} {} {shape}",
            entry.get_str("op").unwrap_or_default(),
            entry.get_str("ns").unwrap_or_default()
        );
        let millis = number(entry, "millis") as f64;
        let rows = ["nreturned", "nModified", "ndeleted", "ninserted"]
            .iter()
            .map(|key| number(entry, key))
            .sum::<i64>();
        let stats = found.entry(id.clone()).or_insert_with(|| StatementStats {
            id,
            calls: 0,
            total_ms: 0.0,
            max_ms: 0.0,
            rows: 0,
            query: text.chars().take(QUERY_CHARS).collect(),
        });
        stats.calls += 1;
        stats.total_ms += millis;
        stats.max_ms = stats.max_ms.max(millis);
        stats.rows += rows;
    }
    found.into_values().collect()
}

impl MongoSession {
    pub(super) async fn level(&self, database: &str) -> Result<i32> {
        let reply = self
            .client
            .database(database)
            .run_command(doc! { "profile": -1 })
            .await
            .map_err(|e| self.failed(e))?;
        Ok(number(&reply, "was") as i32)
    }

    pub(super) async fn set_level(&self, database: &str, level: i32) -> Result<()> {
        self.may_write()?;
        if !(0..=2).contains(&level) {
            return Err(DbError::new(ErrorKind::Other, "Unknown profiler level"));
        }
        self.client
            .database(database)
            .run_command(doc! { "profile": level })
            .await
            .map_err(|e| self.failed(e))?;
        Ok(())
    }

    pub(super) async fn profiled(&self, database: &str) -> Result<StatsSnapshot> {
        let level = self.level(database).await?;
        let entries: Vec<Document> = self
            .client
            .database(database)
            .collection::<Document>("system.profile")
            // Not the profiler's own reads.
            .find(doc! { "ns": { "$ne": format!("{database}.system.profile") }, "command.profile": { "$exists": false } })
            .sort(doc! { "$natural": -1 })
            .limit(ENTRIES)
            .max_time(self.max_time())
            .await
            .map_err(|e| self.failed(e))?
            .try_collect()
            .await
            .map_err(|e| self.failed(e))?;
        if level == 0 && entries.is_empty() {
            return Ok(StatsSnapshot::ProfilerOff);
        }
        // Needs a privilege of its own; the figures show without it.
        let connections = self
            .client
            .database("admin")
            .run_command(doc! { "serverStatus": 1 })
            .await
            .ok()
            .and_then(|status| status.get_document("connections").cloned().ok())
            .unwrap_or_default();
        let current = number(&connections, "current");
        Ok(StatsSnapshot::Ready {
            statements: grouped(&entries),
            hidden: 0,
            connections: current as _,
            max_connections: (current + number(&connections, "available")) as _,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(millis: i32) -> Document {
        doc! {
            "op": "query", "ns": "shop.products", "queryHash": "A1", "millis": millis, "nreturned": 2,
            "command": { "find": "products", "filter": { "stock": 1 }, "lsid": 1, "$db": "shop" },
        }
    }

    #[test]
    fn adds_up_the_runs_of_one_shape() {
        // Act
        let stats = grouped(&[found(10), found(30)]);

        // Assert
        assert_eq!(
            (
                stats.len(),
                stats[0].calls,
                stats[0].total_ms,
                stats[0].max_ms
            ),
            (1, 2, 40.0, 30.0)
        );
    }

    #[test]
    fn writes_a_find_so_that_it_can_be_explained() {
        // Act
        let text = described(&found(1));

        // Assert
        assert_eq!(text, "find shop.products\nfilter {\"stock\":1}");
    }
}
