//! Which Redis commands may be sent.
//!
//! An allow-list: a command that is not here is refused, on every connection.
//! That keeps out `KEYS`, `FLUSHALL`, `FLUSHDB`, scripts, functions,
//! `CONFIG SET`, `MODULE`, `DEBUG` and whatever a newer server adds.

use super::{DbError, ErrorKind, Result};

/// Commands that change nothing.
const READS: [&str; 13] = [
    "SCAN",
    "TYPE",
    "PTTL",
    "STRLEN",
    "GETRANGE",
    "HSCAN",
    "LLEN",
    "LRANGE",
    "SCARD",
    "SSCAN",
    "ZCARD",
    "ZREVRANGE",
    "INFO",
];

/// Commands only a writable session sends. `WATCH` and `UNWATCH` belong to a write.
const WRITES: [&str; 17] = [
    "SET", "DEL", "EXPIRE", "PEXPIRE", "PERSIST", "HSET", "HDEL", "RPUSH", "LSET", "SADD", "SREM",
    "ZADD", "ZREM", "WATCH", "UNWATCH", "MULTI", "EXEC",
];

/// Commands of which only one form is allowed, and it changes nothing.
const EXACT: [&[&str]; 2] = [&["CONFIG", "GET", "databases"], &["ACL", "USERS"]];

/// Whether the command of these arguments may be sent.
pub fn check(args: &[&[u8]], writable: bool) -> Result<()> {
    let name = String::from_utf8_lossy(args.first().copied().unwrap_or_default()).to_uppercase();
    if READS.contains(&name.as_str()) {
        return Ok(());
    }
    let exact = |form: &&[&str]| {
        form.len() == args.len()
            && form
                .iter()
                .zip(args)
                .all(|(word, arg)| arg.eq_ignore_ascii_case(word.as_bytes()))
    };
    if EXACT.iter().any(exact) {
        return Ok(());
    }
    if WRITES.contains(&name.as_str()) {
        return if writable {
            Ok(())
        } else {
            Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ))
        };
    }
    Err(DbError::other("The command {0} is not allowed").arg(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(command: &str, writable: bool) -> Option<ErrorKind> {
        let args: Vec<&[u8]> = command.split(' ').map(str::as_bytes).collect();
        check(&args, writable).err().map(|error| error.kind)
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
        // Act
        let refused: Vec<_> = WRITES.map(|name| kind(name, false)).into();

        // Assert
        assert_eq!(refused, vec![Some(ErrorKind::ReadOnly); WRITES.len()]);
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
            "EVAL return 0",
            "EVALSHA abc 0",
            "FCALL f 0",
            "FUNCTION FLUSH",
            "SCRIPT FLUSH",
            "CONFIG SET dir /tmp",
            "CONFIG GET requirepass",
            "MODULE LOAD x.so",
            "DEBUG SEGFAULT",
            "ACL SETUSER x",
            "SORT list STORE other",
            "GETDEL k",
            "SHUTDOWN",
            "REPLICAOF host 1",
            "MIGRATE host 1 k 0 0",
            "SWAPDB 0 1",
        ];

        // Act
        let allowed: Vec<_> = commands
            .iter()
            .filter(|command| kind(command, true).is_none())
            .collect();

        // Assert
        assert!(allowed.is_empty(), "{allowed:?}");
    }
}
