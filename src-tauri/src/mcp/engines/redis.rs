//! Redis: `run_read` is one command that reads keys, from a list shorter than
//! the console's: nothing that tells about the server or its other clients.
//! The session is read-only too, so its own gate refuses anything that writes.

use async_trait::async_trait;
use serde_json::{Value, json};

use super::{EngineTools, Failure, MAX_ANSWER, ReadArgs, Reading, SchemaArgs, Target};
use crate::drivers::redis_gate::{self, Class};
use crate::drivers::{DbError, QueryEvent};
use crate::mcp::hidden::{HIDDEN, Hidden};
use crate::redis_script;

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
        let text = std::mem::take(cell);
        // Other writers than JSON can spell a name in escaped bytes.
        *cell = if text.contains("\\x") && hidden.mentioned(&text) {
            HIDDEN.to_owned()
        } else {
            hidden.cell(text)
        };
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
        let store = target
            .session
            .keys()
            .ok_or_else(|| DbError::other("This connection does not store keys"))?;
        let pattern = args.pattern.as_deref().unwrap_or("*");
        let mut keys = Vec::new();
        let mut cursor: Option<String> = None;
        // A few pages: a large database is narrowed with a pattern.
        for _ in 0..20 {
            let page = store.scan(pattern, cursor.as_deref()).await?;
            keys.extend(
                page.keys
                    .into_iter()
                    .filter(|k| !target.hidden.mentioned(&k.key))
                    .map(|k| json!({ "key": k.key, "type": k.kind })),
            );
            cursor = page.cursor;
            if cursor.is_none() || keys.len() >= MAX_KEYS {
                break;
            }
        }
        let truncated = cursor.is_some() || keys.len() > MAX_KEYS;
        keys.truncate(MAX_KEYS);
        Ok(json!({ "keys": keys, "truncated": truncated }))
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
