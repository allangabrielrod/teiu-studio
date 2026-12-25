//! Reads a backup file before the `mysql` client gets any of it.
//!
//! A restore runs what `mysqldump` writes. A file that switches database, creates
//! or drops one, or names another one could change data outside the database it
//! is restored into, so it is refused whole. Like the destructive statement check,
//! this guards against mistakes, such as a dump made with `--databases`; it is
//! not a sandbox for a hostile file, whose statements run with the user's rights.

use std::io::{BufRead, BufReader, Read};

use crate::drivers::{DbError, ErrorKind, Result};
use crate::mysql_script::{Kind, token};

/// How `mysqldump` starts and ends what it writes.
const HEADER: &str = "-- MySQL dump ";
const TRAILER: &str = "-- Dump completed";

const SYSTEM: [&str; 4] = ["information_schema", "mysql", "performance_schema", "sys"];

pub(super) struct Rules {
    /// The server's major version, which decides the versioned comments it runs.
    pub server: u32,
    /// The databases of the server.
    pub databases: Vec<String>,
    /// The one being restored into.
    pub target: String,
}

#[derive(Debug)]
pub(super) struct Found {
    /// The file only writes rows, so one transaction can hold all of it.
    pub rows_only: bool,
}

/// The lines of a file, with what its first and last say about its completeness.
struct Lines<R> {
    from: BufReader<R>,
    dumped: Option<bool>,
    last: Vec<u8>,
}

impl<R: Read> Lines<R> {
    fn new(from: R) -> Self {
        Self {
            from: BufReader::new(from),
            dumped: None,
            last: Vec::new(),
        }
    }

    /// Appends the next line; `false` at the end.
    fn read(&mut self, into: &mut Vec<u8>) -> Result<bool> {
        let at = into.len();
        let read = self
            .from
            .read_until(b'\n', into)
            .map_err(|e| DbError::other("Could not read or write the backup file: {0}").arg(e))?;
        let line = &into[at..];
        if read > 0 {
            if line.contains(&0) {
                return Err(unreadable());
            }
            self.dumped
                .get_or_insert_with(|| line.starts_with(HEADER.as_bytes()));
            if !line.trim_ascii().is_empty() {
                self.last.clear();
                // Only its start is ever looked at.
                self.last.extend_from_slice(&line[..line.len().min(64)]);
            }
        }
        Ok(read > 0)
    }

    fn ends_as_a_dump(&self) -> bool {
        self.last.starts_with(TRAILER.as_bytes())
    }
}

fn unreadable() -> DbError {
    DbError::other("This file is not a backup that mysql can restore")
}

fn stopped() -> DbError {
    DbError::new(ErrorKind::Cancelled, "Restore cancelled")
}

/// Whether the file has the first and last lines `mysqldump` writes.
pub(super) fn is_complete_dump(from: impl Read, stop: &dyn Fn() -> bool) -> Result<bool> {
    let mut lines = Lines::new(from);
    let mut line = Vec::new();
    while lines.read(&mut line)? {
        if stop() {
            return Err(DbError::new(ErrorKind::Cancelled, "Backup cancelled"));
        }
        line.clear();
    }
    Ok(lines.dumped == Some(true) && lines.ends_as_a_dump())
}

type Tokens<'a> = Vec<(Kind, &'a [u8])>;

/// The tokens the server reads as code. What is in a `/*! … */` comment is code
/// when the server's version runs it.
fn code<'a>(sql: &'a [u8], server: u32, into: &mut Tokens<'a>) -> bool {
    let mut at = 0;
    while at < sql.len() {
        let (kind, end) = token(sql, at, b";");
        let found = &sql[at..end];
        at = end;
        match kind {
            Kind::Space | Kind::Comment => {}
            // MySQL does not run MariaDB's `/*M! … */`.
            Kind::Executable if found.starts_with(b"/*M") => {}
            Kind::Executable => {
                let Some(inner) = found
                    .strip_prefix(b"/*!")
                    .and_then(|f| f.strip_suffix(b"*/"))
                else {
                    return false;
                };
                let digits = inner.iter().take_while(|b| b.is_ascii_digit()).count();
                let version = String::from_utf8_lossy(&inner[..digits]).parse::<u32>();
                if version.is_ok_and(|v| v >= (server + 1) * 10_000) {
                    continue;
                }
                if !code(&inner[digits..], server, into) {
                    return false;
                }
            }
            // A string cut short by the end of a comment reads otherwise to the
            // server than to this.
            Kind::Text | Kind::Name if found.len() < 2 || found.last() != found.first() => {
                return false;
            }
            _ => into.push((kind, found)),
        }
    }
    true
}

fn is(token: &(Kind, &[u8]), word: &str) -> bool {
    token.0 == Kind::Word && token.1.eq_ignore_ascii_case(word.as_bytes())
}

/// A word, backquoted name or quoted string as the name it would give.
fn name(token: &(Kind, &[u8])) -> Option<String> {
    let text = match token.0 {
        Kind::Word => token.1,
        Kind::Name | Kind::Text => &token.1[1..token.1.len() - 1],
        _ => return None,
    };
    Some(String::from_utf8_lossy(text).replace("``", "`"))
}

fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

enum Refusal {
    /// Nothing `mysqldump` writes, or something for the whole server.
    Statement,
    /// It reaches another database.
    Outside,
}

/// The first of these after `CREATE`, `DROP` or `ALTER` says what is changed.
const KINDS: [&str; 15] = [
    "table",
    "view",
    "trigger",
    "procedure",
    "function",
    "event",
    "index",
    "database",
    "schema",
    "user",
    "role",
    "server",
    "tablespace",
    "instance",
    "logfile",
];

fn judge(tokens: &Tokens, rules: &Rules, own: &[String]) -> std::result::Result<(), Refusal> {
    let Some(first) = tokens.first() else {
        return Ok(());
    };
    // A client command; the client is told not to read them, too.
    if tokens.iter().any(|t| t.1 == b"\\") {
        return Err(Refusal::Statement);
    }
    let word = String::from_utf8_lossy(first.1).to_ascii_lowercase();
    let kind = tokens.iter().position(|t| KINDS.iter().any(|k| is(t, k)));
    let mut view = false;
    match word.as_str() {
        "insert" | "replace" | "lock" | "unlock" | "begin" | "start" | "commit" => {}
        "set" => {
            const SERVER_WIDE: [&str; 5] =
                ["global", "persist", "persist_only", "password", "role"];
            let wide = tokens.iter().any(|t| SERVER_WIDE.iter().any(|w| is(t, w)));
            // With it, the client and this would read strings differently.
            let unescaped = tokens.iter().any(|t| {
                t.0 == Kind::Text
                    && String::from_utf8_lossy(t.1)
                        .to_ascii_uppercase()
                        .contains("NO_BACKSLASH_ESCAPES")
            });
            if wide || unescaped {
                return Err(Refusal::Statement);
            }
        }
        "create" | "drop" | "alter" => {
            let Some(at) = kind else {
                return Err(Refusal::Statement);
            };
            let changed = &tokens[at];
            if is(changed, "database") || is(changed, "schema") {
                // `mysqldump` sets a database's collation around some routines.
                let named = tokens.get(at + 1).and_then(name);
                if word != "alter" || !named.is_some_and(|n| same(&n, &rules.target)) {
                    return Err(Refusal::Outside);
                }
            } else if !KINDS[..7].iter().any(|k| is(changed, k)) {
                return Err(Refusal::Statement);
            }
            view = is(changed, "view");
        }
        _ => {
            return Err(if word == "use" {
                Refusal::Outside
            } else {
                Refusal::Statement
            });
        }
    }
    // Reading another database through a view or a foreign key changes nothing.
    if view {
        return Ok(());
    }
    for (at, pair) in tokens.windows(2).enumerate() {
        if pair[1].1 != b"." {
            continue;
        }
        let Some(qualifier) = name(&pair[0]) else {
            continue;
        };
        let referenced = at > 0 && is(&tokens[at - 1], "references");
        let elsewhere = !same(&qualifier, &rules.target)
            && rules
                .databases
                .iter()
                .map(String::as_str)
                .chain(SYSTEM)
                .any(|d| same(d, &qualifier))
            // `orders.id` is a column when the file has a table of that name.
            && !own.iter().any(|t| same(t, &qualifier));
        if elsewhere && !referenced {
            return Err(Refusal::Outside);
        }
    }
    Ok(())
}

/// The table a `CREATE TABLE` or `INSERT INTO` of the file names on its own.
fn own_table(tokens: &Tokens) -> Option<String> {
    let after = if tokens.first().is_some_and(|t| is(t, "insert")) {
        tokens.iter().position(|t| is(t, "into"))?
    } else if tokens.first().is_some_and(|t| is(t, "create")) {
        tokens.iter().position(|t| is(t, "table"))?
    } else {
        return None;
    };
    let mut rest = tokens[after + 1..]
        .iter()
        .skip_while(|t| is(t, "if") || is(t, "not") || is(t, "exists"));
    let found = name(rest.next()?)?;
    rest.next().is_none_or(|t| t.1 != b".").then_some(found)
}

/// The new delimiter, if the line is a `DELIMITER` command.
fn delimiter_command(line: &[u8]) -> Option<Vec<u8>> {
    let line = line.trim_ascii();
    let rest = line.get(9..)?;
    if !line[..9].eq_ignore_ascii_case(b"delimiter") || !rest.starts_with(b" ") {
        return None;
    }
    rest.split(|b| b.is_ascii_whitespace())
        .find(|part| !part.is_empty())
        .map(<[u8]>::to_vec)
}

/// Fails unless every statement of the file stays in the database being restored.
pub(super) fn restorable(from: impl Read, rules: &Rules, stop: &dyn Fn() -> bool) -> Result<Found> {
    let mut lines = Lines::new(from);
    let mut buffer = Vec::new();
    let mut delimiter = b";".to_vec();
    let mut own = Vec::new();
    let mut rows_only = true;
    // Where the statement being read starts, and where the reading is.
    let (mut start, mut at, mut line) = (None, 0, 1);
    let mut ended = false;
    loop {
        if at >= buffer.len() {
            if stop() {
                return Err(stopped());
            }
            line += buffer.iter().filter(|&&b| b == b'\n').count()
                - start.map_or(0, |from| {
                    buffer[from..].iter().filter(|&&b| b == b'\n').count()
                });
            // Keep only the unfinished statement.
            match start {
                Some(from) => {
                    buffer.drain(..from);
                    start = Some(0);
                }
                None => buffer.clear(),
            }
            at = buffer.len();
            if !ended && !lines.read(&mut buffer)? {
                ended = true;
            }
            // The file may end without the delimiter of its last statement.
            if at >= buffer.len() && start.is_none() {
                break;
            }
        }
        if start.is_none()
            && buffer[..at]
                .rsplit(|&b| b == b'\n')
                .next()
                .is_some_and(|line| line.trim_ascii().is_empty())
            && let Some(next) = delimiter_command(&buffer[at..])
        {
            delimiter = next;
            at = buffer.len();
            continue;
        }
        let ends = buffer[at..].starts_with(&delimiter);
        if !ends && at < buffer.len() {
            let (kind, end) = token(&buffer, at, &delimiter);
            // A string, name or comment that goes on in the next lines. As much
            // again is read, so a long one is not read over and over.
            let open = end == buffer.len()
                && matches!(
                    kind,
                    Kind::Text | Kind::Name | Kind::Comment | Kind::Executable
                );
            if open && !ended {
                let wanted = buffer.len() * 2 - at;
                while buffer.len() < wanted && !ended {
                    ended = !lines.read(&mut buffer)?;
                }
                continue;
            }
            if start.is_none() && !matches!(kind, Kind::Space | Kind::Comment) {
                start = Some(at);
            }
            at = end;
            continue;
        }
        // A statement ends at its delimiter, or with the file.
        let until = if ends { at } else { buffer.len() };
        if let Some(from) = start.take() {
            let mut tokens = Vec::new();
            let number = line + buffer[..from].iter().filter(|&&b| b == b'\n').count();
            let refused = |refusal| {
                let message = match refusal {
                    Refusal::Statement => {
                        "Line {0}: a restore does not run this statement, so nothing was restored"
                    }
                    Refusal::Outside => {
                        "Line {0}: this statement reaches another database, so nothing was restored"
                    }
                };
                DbError::other(message).arg(number)
            };
            if !code(&buffer[from..until], rules.server, &mut tokens) {
                return Err(refused(Refusal::Statement));
            }
            own.extend(own_table(&tokens));
            judge(&tokens, rules, &own).map_err(refused)?;
            rows_only &= tokens
                .first()
                .is_none_or(|t| ["set", "insert", "replace"].iter().any(|w| is(t, w)));
        }
        if ends {
            at += delimiter.len();
        } else {
            break;
        }
    }
    if lines.dumped == Some(true) && !lines.ends_as_a_dump() {
        return Err(DbError::other(
            "This backup is not complete: the end of the file is missing",
        ));
    }
    Ok(Found { rows_only })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules {
            server: 8,
            databases: vec!["shop".into(), "copy".into()],
            target: "copy".into(),
        }
    }

    fn check(sql: &str) -> Result<Found> {
        restorable(sql.as_bytes(), &rules(), &|| false)
    }

    fn refused(sql: &str) -> bool {
        check(sql).is_err()
    }

    #[test]
    fn accepts_what_mysqldump_writes() {
        // Arrange
        let sql = "-- MySQL dump 10.13\n/*!40101 SET NAMES utf8mb4 */;\nDROP TABLE IF EXISTS `t`;\n\
            CREATE TABLE `t` (`n` int);\nLOCK TABLES `t` WRITE;\nINSERT INTO `t` VALUES (1,'a;\\'b');\n\
            UNLOCK TABLES;\nDELIMITER ;;\n/*!50003 CREATE*/ /*!50017 DEFINER=`u`@`%`*/ /*!50003 TRIGGER `g` \
            BEFORE INSERT ON `t` FOR EACH ROW BEGIN SET NEW.n = 1; END */;;\nDELIMITER ;\n\
            -- Dump completed on 2026-12-24\n";

        // Act
        let result = check(sql);

        // Assert
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn refuses_a_switch_to_another_database() {
        // Act
        let result = refused("USE `shop`;\nDROP TABLE t;\n");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_to_drop_a_database() {
        // Act
        let result = refused("DROP DATABASE shop;");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_last_statement_without_a_delimiter() {
        // Act
        let result = refused("SET @a = 1;\nDROP DATABASE shop");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_table_of_another_database() {
        // Act
        let result = refused("DROP TABLE `shop`.`orders`;");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_another_database_named_inside_an_executable_comment() {
        // Act
        let result = refused("/*!50000 INSERT INTO shop /* x */ . orders VALUES (1) */;");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_statement_hidden_from_the_server_behind_a_version() {
        // Act
        let result = refused("/*!99999 SET */ DROP DATABASE shop;");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_client_command() {
        // Act
        let result = refused("SET @a = 1 \\! touch /tmp/x\n;");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_statement_that_is_not_part_of_a_backup() {
        // Act
        let result = refused("system touch /tmp/x\n");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_setting_of_the_whole_server() {
        // Act
        let result = refused("SET GLOBAL general_log = 1;");

        // Assert
        assert!(result);
    }

    #[test]
    fn keeps_a_semicolon_and_a_database_name_inside_a_long_string() {
        // Arrange
        let sql = "INSERT INTO t VALUES ('one\ntwo; DROP TABLE shop.x;\nthree');\n";

        // Act
        let result = check(sql);

        // Assert
        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn says_on_which_line_it_refused() {
        // Act
        let error = check("SET @a = 1;\n\nUSE shop;\n").unwrap_err();

        // Assert
        assert_eq!(error.values.args, ["3"]);
    }

    #[test]
    fn tells_a_file_of_rows_alone() {
        // Act
        let found = check("SET @a = 1;\nINSERT INTO t VALUES (1);\n").unwrap();

        // Assert
        assert!(found.rows_only);
    }

    #[test]
    fn tells_a_file_that_changes_the_schema() {
        // Act
        let found = check("CREATE TABLE t (n int);\nINSERT INTO t VALUES (1);\n").unwrap();

        // Assert
        assert!(!found.rows_only);
    }

    #[test]
    fn refuses_a_dump_without_its_end() {
        // Act
        let result = refused("-- MySQL dump 10.13\nCREATE TABLE t (n int);\n");

        // Assert
        assert!(result);
    }

    #[test]
    fn refuses_a_file_that_is_not_text() {
        // Act
        let result = refused("PGDMP\u{0}\u{1}");

        // Assert
        assert!(result);
    }
}
