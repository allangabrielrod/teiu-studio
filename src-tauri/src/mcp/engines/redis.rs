//! Redis: `run_read` is one command that reads keys, from a list shorter than
//! the console's: nothing that tells about the server or its other clients.
//! The session is read-only too, so its own gate refuses anything that writes.

use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{
    EngineTools, ExportArgs, Exported, Failure, ImportArgs, Load, MAX_ANSWER, Plan, ReadArgs,
    Reading, SampleArgs, SchemaArgs, Target, Write, WriteArgs, export_format, file_text,
    first_word,
};
use crate::drivers::keys::{Dump, KeyStore, KeyValue, StoredKey};
use crate::drivers::redis_gate::{self, Class};
use crate::drivers::{DbError, QueryEvent};
use crate::mcp::files::Source;
use crate::mcp::hidden::{HIDDEN, Hidden};
use crate::mcp::text::{SHOWN_CHARS, cut, readable, scrub};
use crate::redact::redact_for;
use crate::{key_transfer, redis_script};

pub struct Redis;

/// The commands that read keys and their values.
const READS: &str = "SCAN TYPE TTL PTTL EXPIRETIME PEXPIRETIME EXISTS DBSIZE RANDOMKEY GET MGET \
    STRLEN GETRANGE SUBSTR GETBIT BITCOUNT BITPOS HGET HMGET HGETALL HKEYS HVALS HLEN HEXISTS \
    HSTRLEN HSCAN HRANDFIELD LLEN LRANGE LINDEX LPOS SCARD SMEMBERS SISMEMBER SMISMEMBER \
    SRANDMEMBER SSCAN SINTER SUNION SDIFF SINTERCARD ZCARD ZCOUNT ZLEXCOUNT ZRANGE ZRANGEBYSCORE \
    ZRANGEBYLEX ZREVRANGE ZREVRANGEBYSCORE ZREVRANGEBYLEX ZRANK ZREVRANK ZSCORE ZMSCORE ZSCAN \
    ZRANDMEMBER ZUNION ZINTER ZDIFF XLEN XRANGE XREVRANGE GEOPOS GEODIST GEOHASH GEOSEARCH";

/// Those whose answer is whole values or names, which can be cleaned. Parts of
/// a value, or what tells about one, are left out.
const READS_WITH_HIDDEN: &str = "SCAN TYPE TTL PTTL EXISTS DBSIZE GET MGET HGET HMGET HGETALL \
    HKEYS HLEN LLEN LRANGE LINDEX SCARD SMEMBERS ZCARD ZRANGE";

/// Keys described in one answer.
const MAX_KEYS: usize = 500;

fn listed(list: &str, name: &str) -> bool {
    list.split_ascii_whitespace().any(|n| n == name)
}

/// The one command of the request, as words.
fn command(args: &ReadArgs) -> Result<(String, Vec<Vec<u8>>), String> {
    let (Some(query), None) = (&args.query, &args.find) else {
        return Err("Give one Redis command in `query`".into());
    };
    let mut lines = redis_script::lines(query);
    if lines.len() != 1 {
        return Err("Send one command at a time".into());
    }
    let line = lines.remove(0);
    let words = line
        .words
        .ok_or_else(|| "A quote is not closed".to_owned())?;
    Ok((line.text, words))
}

#[derive(Default)]
struct Table {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    truncated: bool,
}

/// Commands that replace a whole value, or make a key expire and so be removed
/// later.
const REPLACES: &str = "SET SETEX PSETEX MSET GETSET GETEX EXPIRE PEXPIRE EXPIREAT PEXPIREAT";

/// Commands that change the bytes of a string, and so could rewrite the name of
/// a hidden field inside one until it no longer reads as hidden.
const REWRITES: &str = "SETRANGE SETBIT APPEND BITOP";

fn store<'a>(target: &Target<'a>) -> Result<&'a dyn KeyStore, Failure> {
    target
        .session
        .keys()
        .ok_or_else(|| Failure::Database(DbError::other("This connection does not store keys")))
}

fn scrubbed(text: &str, hidden: &Hidden) -> String {
    // Other writers than JSON can spell a name in escaped bytes.
    if !hidden.is_empty() && text.contains("\\x") && hidden.mentioned(text) {
        HIDDEN.to_owned()
    } else {
        hidden.cell(text.to_owned())
    }
}

/// A value without what is hidden, and whether what is left is as stored.
fn cleaned(value: KeyValue, hidden: &Hidden) -> (KeyValue, bool) {
    let mut whole = true;
    let mut clean = |text: String| {
        let shown = scrubbed(&text, hidden);
        whole &= shown == text;
        shown
    };
    let value = match value {
        KeyValue::String { value } => KeyValue::String {
            value: clean(value),
        },
        KeyValue::Hash { fields } => KeyValue::Hash {
            fields: fields
                .into_iter()
                .filter(|(field, _)| !hidden.names(field))
                .map(|(field, value)| (field, clean(value)))
                .collect(),
        },
        KeyValue::List { items } => KeyValue::List {
            items: items.into_iter().map(clean).collect(),
        },
        KeyValue::Set { members } => KeyValue::Set {
            members: members.into_iter().map(clean).collect(),
        },
        KeyValue::Zset { members } => KeyValue::Zset {
            members: members
                .into_iter()
                .map(|(member, score)| (clean(member), score))
                .collect(),
        },
        KeyValue::Other => KeyValue::Other,
    };
    (value, whole)
}

/// The elements of a value.
fn length(value: &KeyValue) -> usize {
    match value {
        KeyValue::Hash { fields } => fields.len(),
        KeyValue::List { items } => items.len(),
        KeyValue::Set { members } => members.len(),
        KeyValue::Zset { members } => members.len(),
        KeyValue::String { .. } | KeyValue::Other => 1,
    }
}

fn shorten(value: &mut KeyValue, limit: usize) {
    match value {
        KeyValue::Hash { fields } => fields.truncate(limit),
        KeyValue::List { items } => items.truncate(limit),
        KeyValue::Set { members } => members.truncate(limit),
        KeyValue::Zset { members } => members.truncate(limit),
        KeyValue::String { .. } | KeyValue::Other => {}
    }
}

/// Up to `limit` keys that match, and whether there are more.
async fn matching(
    target: &Target<'_>,
    pattern: Option<&str>,
    limit: usize,
) -> Result<(Vec<(String, String)>, bool), Failure> {
    let store = store(target)?;
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor: Option<String> = None;
    // A few pages: a large database is narrowed with a pattern.
    for _ in 0..20 {
        let page = store
            .scan(pattern.unwrap_or("*"), cursor.as_deref())
            .await?;
        keys.extend(
            page.keys
                .into_iter()
                .filter(|k| !target.hidden.mentioned(&k.key) && seen.insert(k.key.clone()))
                .map(|k| (k.key, k.kind)),
        );
        cursor = page.cursor;
        if cursor.is_none() || keys.len() > limit {
            break;
        }
    }
    let more = cursor.is_some() || keys.len() > limit;
    keys.truncate(limit);
    Ok((keys, more))
}

/// What the assistant may see of a reply.
fn clean(name: &str, table: &mut Table, hidden: &Hidden) {
    if hidden.is_empty() {
        return;
    }
    if name == "HGETALL" {
        table
            .rows
            .retain(|row| !matches!(row.first(), Some(Some(field)) if hidden.names(field)));
    }
    if name == "HKEYS" {
        table
            .rows
            .retain(|row| !matches!(row.last(), Some(Some(field)) if hidden.names(field)));
    }
    for cell in table.rows.iter_mut().flatten().flatten() {
        *cell = scrubbed(cell, hidden);
    }
}

#[async_trait]
impl EngineTools for Redis {
    fn check_read(&self, args: &ReadArgs, hidden: &Hidden) -> Result<String, String> {
        let (line, words) = command(args)?;
        let name = words
            .first()
            .map(|w| String::from_utf8_lossy(w).to_ascii_uppercase())
            .unwrap_or_default();
        let list = if hidden.is_empty() {
            READS
        } else {
            READS_WITH_HIDDEN
        };
        let reads = listed(list, &name) && matches!(redis_gate::classify(&words), Ok(Class::Read));
        if !reads {
            return Err(format!("The command {name} is not one a read may send"));
        }
        if !hidden.is_empty()
            && words[1..]
                .iter()
                .any(|w| hidden.mentioned(&String::from_utf8_lossy(w)))
        {
            return Err("The command names a hidden field".into());
        }
        Ok(line.trim().to_owned())
    }

    async fn run_read(
        &self,
        target: Target<'_>,
        args: &ReadArgs,
        rows: usize,
    ) -> Result<Reading, Failure> {
        let line = self.check_read(args, target.hidden)?;
        let (_, words) = command(args)?;
        let name = String::from_utf8_lossy(&words[0]).to_ascii_uppercase();
        let mut table = Table::default();
        target
            .session
            .execute(&line, rows, &mut |event| match event {
                QueryEvent::Columns { names } => table.columns = names,
                QueryEvent::Rows { rows } => table.rows.extend(rows),
                QueryEvent::StatementEnd {
                    truncated, clipped, ..
                } => table.truncated |= truncated || clipped,
                _ => {}
            })
            .await?;
        clean(&name, &mut table, target.hidden);
        let mut size = 0;
        let before = table.rows.len();
        table.rows.retain(|row| {
            size += row.iter().flatten().map(String::len).sum::<usize>();
            size <= MAX_ANSWER
        });
        table.truncated |= table.rows.len() < before;
        Ok(Reading {
            rows: table.rows.len() as u64,
            content: json!({
                "columns": table.columns,
                "rows": table.rows,
                "truncated": table.truncated,
            }),
        })
    }

    async fn describe_schema(
        &self,
        target: Target<'_>,
        args: &SchemaArgs,
    ) -> Result<Value, Failure> {
        let (keys, truncated) = matching(&target, args.pattern.as_deref(), MAX_KEYS).await?;
        let keys: Vec<_> = keys
            .into_iter()
            .map(|(key, kind)| json!({ "key": key, "type": kind }))
            .collect();
        Ok(json!({ "keys": keys, "truncated": truncated }))
    }

    async fn sample_rows(
        &self,
        target: Target<'_>,
        args: &SampleArgs,
        rows: usize,
    ) -> Result<Reading, Failure> {
        let store = store(&target)?;
        let (keys, mut truncated) = matching(&target, args.pattern.as_deref(), rows).await?;
        let mut size = 0;
        let mut found = Vec::new();
        for (key, _) in keys {
            let details = store.read(&key).await?;
            let (mut value, _) = cleaned(details.value, target.hidden);
            let long = details.truncated || length(&value) > rows;
            shorten(&mut value, rows);
            let entry = json!({
                "key": key,
                "type": details.kind,
                "ttlSeconds": details.ttl,
                "value": value,
                "truncated": long,
            });
            size += entry.to_string().len();
            if size > MAX_ANSWER {
                truncated = true;
                break;
            }
            found.push(entry);
        }
        Ok(Reading {
            rows: found.len() as u64,
            content: json!({ "keys": found, "truncated": truncated }),
        })
    }

    /// The slow log, which is what the app profiles Redis with.
    async fn profile(
        &self,
        target: Target<'_>,
        _: Option<&str>,
        rows: usize,
    ) -> Result<Value, Failure> {
        let log = store(&target)?.slowlog().await?;
        let truncated = log.commands.len() > rows;
        // Never the client that sent it, or the node that ran it.
        let commands: Vec<_> = log
            .commands
            .into_iter()
            .take(rows)
            .map(|c| {
                let command = if target.hidden.is_empty() {
                    let redacted = redact_for(target.profile.engine, &c.command);
                    cut(scrub(&redacted, target.profile), SHOWN_CHARS)
                } else {
                    first_word(&c.command, target.hidden)
                };
                json!({ "at": c.at, "micros": c.micros, "command": command })
            })
            .collect();
        Ok(json!({
            "thresholdMicros": log.threshold_micros,
            "commands": commands,
            "truncated": truncated,
        }))
    }

    fn check_write(&self, args: &WriteArgs, hidden: &Hidden) -> Result<Write, String> {
        let (Some(query), None) = (&args.query, &args.change) else {
            return Err("Give one Redis command in `query`".into());
        };
        if query.len() > 20_000 || !readable(query) {
            return Err("Send a shorter command, without control or invisible characters".into());
        }
        let (line, words) = command(&ReadArgs {
            query: Some(query.clone()),
            find: None,
        })?;
        let name = words
            .first()
            .map(|w| String::from_utf8_lossy(w).to_ascii_uppercase())
            .unwrap_or_default();
        let destructive = match redis_gate::classify(&words) {
            Err(_) => return Err(format!("The command {name} is not allowed")),
            Ok(Class::Read) => return Err("This command only reads: use run_read".into()),
            Ok(Class::Removes(_) | Class::Overwrites(_)) => true,
            // `SET … NX` only makes a key that is not there.
            Ok(Class::Write) => {
                listed(REPLACES, &name)
                    && !(name == "SET"
                        && words.iter().skip(3).any(|w| w.eq_ignore_ascii_case(b"NX")))
            }
        };
        if !hidden.is_empty() {
            if listed(REWRITES, &name) {
                return Err(format!(
                    "{name} is not accepted while this connection has hidden columns"
                ));
            }
            if words[1..]
                .iter()
                .any(|w| hidden.mentioned(&String::from_utf8_lossy(w)))
            {
                return Err("The command names a hidden field".into());
            }
        }
        Ok(Write {
            statement: line.trim().to_owned(),
            destructive,
            rows: None,
        })
    }

    async fn run_write(&self, target: Target<'_>, args: &WriteArgs) -> Result<Value, Failure> {
        let line = self.check_write(args, target.hidden)?.statement;
        // The reply is not returned: several writes answer with the old value.
        target.session.execute(&line, 1, &mut |_| {}).await?;
        Ok(json!({ "done": true }))
    }

    fn check_export(&self, args: &ExportArgs, _: &Hidden) -> Result<(), String> {
        if args.format != "json" || export_format(args, false).is_err() {
            return Err("Redis keys are exported as json".into());
        }
        if args.table.is_some() || args.query.is_some() || args.find.is_some() {
            return Err("Choose the keys with `pattern`".into());
        }
        Ok(())
    }

    async fn export(
        &self,
        target: Target<'_>,
        args: &ExportArgs,
        rows: usize,
        path: &Path,
        _: watch::Receiver<bool>,
    ) -> Result<Exported, Failure> {
        self.check_export(args, target.hidden)?;
        let store = store(&target)?;
        let (keys, mut truncated) = matching(&target, args.pattern.as_deref(), rows).await?;
        let mut size = 0;
        let mut kept: Vec<StoredKey> = Vec::new();
        for (key, _) in keys {
            // A key is written whole or not at all: an import replaces it.
            let Dump::Key(mut stored) = store.dump(&key).await? else {
                truncated = true;
                continue;
            };
            let (value, whole) = cleaned(stored.value, target.hidden);
            stored.value = value;
            let altered = !whole && !matches!(stored.value, KeyValue::Hash { .. });
            size += serde_json::to_string(&stored).map_or(0, |s| s.len());
            if altered || length(&stored.value) > rows || size > 16 * MAX_ANSWER {
                truncated = true;
                continue;
            }
            kept.push(stored);
        }
        key_transfer::write_keys(&kept, path)?;
        Ok(Exported {
            rows: kept.len() as u64,
            truncated,
        })
    }

    async fn plan_import(
        &self,
        target: Target<'_>,
        args: &ImportArgs,
        file: &Source,
    ) -> Result<Plan, Failure> {
        if args.table.is_some() || args.schema.is_some() || args.collection.is_some() {
            return Err("A file of keys needs only `file`".to_owned().into());
        }
        let keys = key_transfer::parse(file_text(file)?)?;
        let names: Vec<String> = keys.iter().map(|k| k.key.clone()).collect();
        let replace = store(&target)?.existing(&names).await?;
        let count = keys.len() as u64;
        let listed: Vec<String> = replace.iter().take(50).cloned().collect();
        let summary = match replace.len() {
            0 => format!("add {count} keys; none exists now"),
            n => format!(
                "write {count} keys, replacing the {n} that exist: {}{}",
                listed.join(", "),
                if n > listed.len() { ", …" } else { "" }
            ),
        };
        Ok(Plan {
            summary,
            destructive: !replace.is_empty(),
            load: Load::Keys {
                keys,
                replace: replace.into_iter().collect(),
            },
            rows: Some(count),
        })
    }

    async fn import(
        &self,
        target: Target<'_>,
        load: Load,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value, Failure> {
        let Load::Keys { keys, replace } = load else {
            return Err("This file is not of Redis keys".to_owned().into());
        };
        let written = key_transfer::import(store(&target)?, &keys, &replace, cancel).await?;
        Ok(json!({ "keys": written }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(query: &str) -> ReadArgs {
        ReadArgs {
            query: Some(query.into()),
            find: None,
        }
    }

    fn hidden() -> Hidden {
        Hidden::new(&["*.password_hash".into()])
    }

    /// Those of `commands` that were not refused.
    fn accepted<'a>(commands: &[&'a str], hidden: &Hidden) -> Vec<&'a str> {
        commands
            .iter()
            .copied()
            .filter(|c| Redis.check_read(&read(c), hidden).is_ok())
            .collect()
    }

    #[test]
    fn refuses_what_writes_or_tells_about_the_server() {
        // Arrange
        let commands = [
            "SET a 1",
            "DEL a",
            "GETDEL a",
            "GETEX a EX 1",
            "EXPIRE a 1",
            "FLUSHALL",
            "EVAL \"return redis.call('set','a','1')\" 0",
            "FCALL f 0",
            "CONFIG GET maxmemory",
            "INFO",
            "CLUSTER NODES",
            "ACL USERS",
            "SLOWLOG GET",
            "MONITOR",
            "GET a\nSET a 1",
        ];

        // Act
        let accepted = accepted(&commands, &Hidden::default());

        // Assert
        assert_eq!(accepted, Vec::<&str>::new());
    }

    #[test]
    fn refuses_parts_of_values_while_fields_are_hidden() {
        // Arrange
        let commands = [
            "GETRANGE user:1 10 20",
            "BITPOS user:1 1",
            "HSCAN user:1 0",
            "HVALS user:1",
            "SISMEMBER s x",
            "XRANGE s - +",
            "HGET user:1 password_hash",
            "HGET user:1 \"password_\\x68ash\"",
            "GET user:1:password_hash",
        ];

        // Act
        let accepted = accepted(&commands, &hidden());

        // Assert
        assert_eq!(accepted, Vec::<&str>::new());
    }

    #[test]
    fn removes_a_hidden_field_of_a_hash() {
        // Arrange
        let mut table = Table {
            rows: vec![
                vec![Some("name".into()), Some("ana".into())],
                vec![Some("password_hash".into()), Some("s3cret".into())],
            ],
            ..Table::default()
        };

        // Act
        clean("HGETALL", &mut table, &hidden());

        // Assert
        assert_eq!(table.rows, [[Some("name".into()), Some("ana".into())]]);
    }
}
