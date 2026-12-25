//! Which Redis commands may be sent.
//!
//! An allow-list: a command that is not here is refused, on every connection.
//! That keeps out `KEYS`, `FLUSHALL`, `FLUSHDB`, `AUTH`, scripts, functions,
//! `CONFIG SET`, `MODULE`, `DEBUG`, blocking commands, those that change the
//! state of the connection (`SELECT`, `MULTI`, `SUBSCRIBE`) and whatever a
//! newer server adds.

use super::{DbError, ErrorKind, Result};

/// Commands that change nothing.
#[rustfmt::skip]
const READS: &[&str] = &[
    "SCAN", "TYPE", "TTL", "PTTL", "EXPIRETIME", "PEXPIRETIME", "EXISTS", "DBSIZE", "RANDOMKEY",
    "PING", "ECHO", "TIME", "LASTSAVE", "INFO", "ROLE",
    "GET", "MGET", "STRLEN", "GETRANGE", "SUBSTR", "GETBIT", "BITCOUNT", "BITPOS",
    "HGET", "HMGET", "HGETALL", "HKEYS", "HVALS", "HLEN", "HEXISTS", "HSTRLEN", "HSCAN",
    "HRANDFIELD",
    "LLEN", "LRANGE", "LINDEX", "LPOS",
    "SCARD", "SMEMBERS", "SISMEMBER", "SMISMEMBER", "SRANDMEMBER", "SSCAN", "SINTER", "SUNION",
    "SDIFF", "SINTERCARD",
    "ZCARD", "ZCOUNT", "ZLEXCOUNT", "ZRANGE", "ZRANGEBYSCORE", "ZRANGEBYLEX", "ZREVRANGE",
    "ZREVRANGEBYSCORE", "ZREVRANGEBYLEX", "ZRANK", "ZREVRANK", "ZSCORE", "ZMSCORE", "ZSCAN",
    "ZRANDMEMBER", "ZUNION", "ZINTER", "ZDIFF",
    "XLEN", "XRANGE", "XREVRANGE",
    "GEOPOS", "GEODIST", "GEOHASH", "GEOSEARCH",
];

/// Commands that write without removing what was there.
#[rustfmt::skip]
const WRITES: &[&str] = &[
    "SET", "SETNX", "SETEX", "PSETEX", "MSET", "MSETNX", "APPEND", "SETRANGE", "SETBIT", "INCR",
    "DECR", "INCRBY", "DECRBY", "INCRBYFLOAT", "GETSET", "GETEX",
    "HSET", "HSETNX", "HMSET", "HINCRBY", "HINCRBYFLOAT",
    "LPUSH", "RPUSH", "LPUSHX", "RPUSHX", "LSET", "LINSERT", "LMOVE", "RPOPLPUSH",
    "SADD", "SMOVE", "ZADD", "ZINCRBY", "XADD", "PFADD", "PFMERGE", "GEOADD",
    "EXPIRE", "PEXPIRE", "EXPIREAT", "PEXPIREAT", "PERSIST", "TOUCH", "RENAMENX", "COPY",
];

/// Commands that remove data from their key.
#[rustfmt::skip]
const REMOVALS: &[&str] = &[
    "DEL", "UNLINK", "GETDEL", "HDEL", "SREM", "SPOP", "ZREM", "ZPOPMIN", "ZPOPMAX",
    "ZREMRANGEBYRANK", "ZREMRANGEBYSCORE", "ZREMRANGEBYLEX", "LPOP", "RPOP", "LREM", "LTRIM",
    "XDEL", "XTRIM",
];

/// Commands that replace whatever a destination key held, and where that key is.
const OVERWRITES: &[(&str, usize)] = &[
    ("RENAME", 2),
    ("BITOP", 2),
    ("SINTERSTORE", 1),
    ("SUNIONSTORE", 1),
    ("SDIFFSTORE", 1),
    ("ZINTERSTORE", 1),
    ("ZUNIONSTORE", 1),
    ("ZDIFFSTORE", 1),
    ("ZRANGESTORE", 1),
];

/// Commands of which only some subcommands are allowed, and they change nothing.
/// `ACL LIST` and `ACL GETUSER` are left out, since they show password hashes.
const SUBCOMMANDS: &[(&str, &[&str])] = &[
    ("MEMORY", &["USAGE"]),
    ("OBJECT", &["ENCODING", "FREQ", "IDLETIME", "REFCOUNT"]),
    ("XINFO", &["STREAM", "GROUPS", "CONSUMERS"]),
    ("SLOWLOG", &["GET", "LEN"]),
    ("ACL", &["USERS", "WHOAMI", "CAT"]),
    ("CLUSTER", &["INFO", "NODES", "SLOTS", "SHARDS", "KEYSLOT"]),
    ("PUBSUB", &["CHANNELS", "NUMSUB", "NUMPAT"]),
    ("SENTINEL", &["GET-MASTER-ADDR-BY-NAME"]),
];

/// The only settings `CONFIG GET` may read: others hold passwords and paths.
const SETTINGS: [&str; 9] = [
    "databases",
    "maxmemory",
    "maxmemory-policy",
    "maxclients",
    "slowlog-log-slower-than",
    "slowlog-max-len",
    "appendonly",
    "save",
    "timeout",
];

/// What only the app sends, to write one key safely. Typed in the console they
/// would leave the connection in a state the other screens do not expect.
const INTERNAL: [&str; 4] = ["WATCH", "UNWATCH", "MULTI", "EXEC"];

/// What a command does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    Read,
    Write,
    /// Removes data from these keys.
    Removes(Vec<Vec<u8>>),
    /// Replaces what this key held.
    Overwrites(Vec<u8>),
}

fn name_of<A: AsRef<[u8]>>(args: &[A]) -> String {
    args.first()
        .map(|a| String::from_utf8_lossy(a.as_ref()).to_uppercase())
        .unwrap_or_default()
}

fn refused(name: String) -> DbError {
    DbError::other("The command {0} is not allowed").arg(name)
}

/// What a command of the console does, or why it may not be sent.
pub fn classify<A: AsRef<[u8]>>(args: &[A]) -> Result<Class> {
    let name = name_of(args);
    let arg = |at: usize| {
        args.get(at)
            .map(|a| a.as_ref().to_vec())
            .unwrap_or_default()
    };
    let has = |word: &str| {
        args.iter()
            .skip(1)
            .any(|a| a.as_ref().eq_ignore_ascii_case(word.as_bytes()))
    };
    let number = |at: usize| String::from_utf8_lossy(&arg(at)).parse::<i64>().ok();
    let listed = |list: &[&str]| list.contains(&name.as_str());

    if listed(REMOVALS) {
        let keys = match name.as_str() {
            "DEL" | "UNLINK" => (1..args.len()).map(arg).collect(),
            _ => vec![arg(1)],
        };
        return Ok(Class::Removes(keys));
    }
    if let Some((_, at)) = OVERWRITES.iter().find(|(n, _)| *n == name) {
        return Ok(Class::Overwrites(arg(*at)));
    }
    if listed(WRITES) {
        // A time that has passed deletes the key, and a trimmed stream loses entries.
        let removes = match name.as_str() {
            "EXPIRE" | "PEXPIRE" => number(2).is_none_or(|left| left <= 0),
            "EXPIREAT" | "PEXPIREAT" => true,
            "SET" | "GETEX" => has("EXAT") || has("PXAT"),
            "XADD" => has("MAXLEN") || has("MINID"),
            _ => false,
        };
        if removes {
            return Ok(Class::Removes(vec![arg(1)]));
        }
        if name == "COPY" && has("REPLACE") {
            return Ok(Class::Overwrites(arg(2)));
        }
        return Ok(Class::Write);
    }
    if listed(READS) {
        return Ok(Class::Read);
    }
    let sub = String::from_utf8_lossy(&arg(1)).to_uppercase();
    if SUBCOMMANDS
        .iter()
        .any(|(n, subs)| *n == name && subs.contains(&sub.as_str()))
    {
        return Ok(Class::Read);
    }
    let setting = |a: &A| {
        SETTINGS
            .iter()
            .any(|s| a.as_ref().eq_ignore_ascii_case(s.as_bytes()))
    };
    if name == "CONFIG" && sub == "GET" && args.len() > 2 && args[2..].iter().all(setting) {
        return Ok(Class::Read);
    }
    Err(refused(name))
}

fn read_only() -> DbError {
    DbError::new(ErrorKind::ReadOnly, "This connection is read-only")
}

/// Whether the command of these arguments may be sent.
pub fn check<A: AsRef<[u8]>>(args: &[A], writable: bool) -> Result<()> {
    let writes = if INTERNAL.contains(&name_of(args).as_str()) {
        true
    } else {
        classify(args)? != Class::Read
    };
    if writes && !writable {
        return Err(read_only());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &str) -> Vec<&[u8]> {
        command.split(' ').map(str::as_bytes).collect()
    }

    fn kind(command: &str, writable: bool) -> Option<ErrorKind> {
        check(&args(command), writable)
            .err()
            .map(|error| error.kind)
    }

    #[test]
    fn allows_a_read_on_a_read_only_session() {
        // Act
        let refused = kind("SCAN 0 MATCH *", false);

        // Assert
        assert_eq!(refused, None);
    }

    #[test]
    fn refuses_every_write_on_a_read_only_session() {
        // Arrange
        let names: Vec<_> = WRITES
            .iter()
            .chain(REMOVALS)
            .chain(OVERWRITES.iter().map(|(n, _)| n))
            .chain(&INTERNAL)
            .collect();

        // Act
        let allowed: Vec<_> = names
            .iter()
            .filter(|name| kind(name, false) != Some(ErrorKind::ReadOnly))
            .collect();

        // Assert
        assert!(allowed.is_empty(), "{allowed:?}");
    }

    #[test]
    fn allows_a_write_on_a_writable_session() {
        // Act
        let refused = kind("del cart:1", true);

        // Assert
        assert_eq!(refused, None);
    }

    #[test]
    fn refuses_dangerous_commands_even_when_writable() {
        // Arrange
        let commands = [
            "KEYS *",
            "FLUSHALL",
            "FLUSHDB",
            "AUTH secret",
            "HELLO 3",
            "SELECT 1",
            "EVAL return 0",
            "EVALSHA abc 0",
            "FCALL f 0",
            "FUNCTION FLUSH",
            "SCRIPT FLUSH",
            "CONFIG SET dir /tmp",
            "CONFIG GET requirepass",
            "CONFIG GET *",
            "CONFIG GET databases requirepass",
            "MODULE LOAD x.so",
            "DEBUG SEGFAULT",
            "ACL SETUSER x",
            "ACL LIST",
            "ACL GETUSER x",
            "SORT list STORE other",
            "BLPOP k 0",
            "XREAD BLOCK 0 STREAMS s 0",
            "SUBSCRIBE c",
            "MONITOR",
            "SHUTDOWN",
            "REPLICAOF host 1",
            "MIGRATE host 1 k 0 0",
            "RESTORE k 0 x",
            "SWAPDB 0 1",
            "SLOWLOG RESET",
            "CLUSTER RESET",
            "SENTINEL REMOVE m",
            "CLIENT KILL",
        ];

        // Act
        let allowed: Vec<_> = commands
            .iter()
            .filter(|command| kind(command, true).is_none())
            .collect();

        // Assert
        assert!(allowed.is_empty(), "{allowed:?}");
    }

    #[test]
    fn names_every_key_a_delete_removes() {
        // Act
        let class = classify(&args("unlink a b"));

        // Assert
        assert_eq!(
            class.unwrap(),
            Class::Removes(vec![b"a".to_vec(), b"b".to_vec()])
        );
    }

    #[test]
    fn takes_an_expiry_in_the_past_as_a_removal() {
        // Act
        let class = classify(&args("EXPIRE k 0"));

        // Assert
        assert_eq!(class.unwrap(), Class::Removes(vec![b"k".to_vec()]));
    }

    #[test]
    fn takes_a_later_expiry_as_a_write() {
        // Act
        let class = classify(&args("EXPIRE k 60"));

        // Assert
        assert_eq!(class.unwrap(), Class::Write);
    }

    #[test]
    fn names_the_key_a_rename_overwrites() {
        // Act
        let class = classify(&args("RENAME a b"));

        // Assert
        assert_eq!(class.unwrap(), Class::Overwrites(b"b".to_vec()));
    }
}
