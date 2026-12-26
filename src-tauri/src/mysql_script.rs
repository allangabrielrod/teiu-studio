//! Reads MySQL scripts: where each statement ends, `DELIMITER` included, and what a
//! read-only connection may send. The destructive statement check and the driver
//! share it, so what is checked is what runs.

use crate::import::Statement;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Space,
    Comment,
    /// `/*! … */` and MariaDB's `/*M! … */`, which the server runs.
    Executable,
    /// A `'…'` or `"…"` string.
    Text,
    /// A backquoted name.
    Name,
    Word,
    Punct,
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

fn line_end(sql: &[u8], at: usize) -> usize {
    sql[at..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(sql.len(), |n| at + n)
}

/// The token starting at `at`: its kind and where it ends. A word stops where
/// `delimiter` starts, so that `END$$` ends a statement.
pub(crate) fn token(sql: &[u8], at: usize, delimiter: &[u8]) -> (Kind, usize) {
    let rest = &sql[at..];
    match rest[0] {
        b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c => (Kind::Space, at + 1),
        b'#' => (Kind::Comment, line_end(sql, at)),
        // Only with a blank after it: `1--1` is arithmetic.
        b'-' if rest.get(1) == Some(&b'-')
            && rest
                .get(2)
                .is_none_or(|b| *b == b' ' || b.is_ascii_control()) =>
        {
            (Kind::Comment, line_end(sql, at))
        }
        // Block comments do not nest.
        b'/' if rest.get(1) == Some(&b'*') => {
            let kind = if rest[2..].starts_with(b"!") || rest[2..].starts_with(b"M!") {
                Kind::Executable
            } else {
                Kind::Comment
            };
            let end = rest[2..]
                .windows(2)
                .position(|w| w == b"*/")
                .map_or(sql.len(), |n| at + n + 4);
            (kind, end)
        }
        quote @ (b'\'' | b'"' | b'`') => {
            let kind = if quote == b'`' {
                Kind::Name
            } else {
                Kind::Text
            };
            let mut at = at + 1;
            while at < sql.len() {
                match sql[at] {
                    b'\\' if quote != b'`' => at += 2,
                    b if b == quote && sql.get(at + 1) == Some(&quote) => at += 2,
                    b if b == quote => return (kind, at + 1),
                    _ => at += 1,
                }
            }
            (kind, sql.len())
        }
        b if is_word(b) => {
            let mut end = at + 1;
            while end < sql.len() && is_word(sql[end]) && !sql[end..].starts_with(delimiter) {
                end += 1;
            }
            (Kind::Word, end)
        }
        _ => (Kind::Punct, at + 1),
    }
}

/// The new delimiter and where its line ends, if a `DELIMITER` command starts at `at`.
fn delimiter_command(sql: &str, at: usize) -> Option<(&str, usize)> {
    const COMMAND: &str = "delimiter";
    let word = sql.as_bytes().get(at..at + COMMAND.len())?;
    let blank_before = sql[..at]
        .rsplit('\n')
        .next()
        .is_some_and(|line| line.trim().is_empty());
    if !word.eq_ignore_ascii_case(COMMAND.as_bytes()) || !blank_before {
        return None;
    }
    let end = line_end(sql.as_bytes(), at);
    let rest = &sql[at + COMMAND.len()..end];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((rest.split_whitespace().next()?, end))
}

/// The statements of a script, without their delimiters. Comments between
/// statements are left out, executable ones are not.
pub fn split(sql: &str) -> Vec<Statement> {
    let bytes = sql.as_bytes();
    let mut statements = Vec::new();
    let mut delimiter = ";";
    // Where the current statement's first code is, and its line.
    let mut start: Option<(usize, u32)> = None;
    let (mut at, mut line, mut counted) = (0, 1, 0);
    let mut push = |start: &mut Option<(usize, u32)>, end: usize| {
        if let Some((from, line)) = start.take() {
            statements.push(Statement {
                sql: sql[from..end].trim_end().to_owned(),
                line,
            });
        }
    };
    while at < bytes.len() {
        if bytes[at..].starts_with(delimiter.as_bytes()) {
            push(&mut start, at);
            at += delimiter.len();
            continue;
        }
        if start.is_none()
            && let Some((next, end)) = delimiter_command(sql, at)
        {
            delimiter = next;
            at = end;
            continue;
        }
        let (kind, end) = token(bytes, at, delimiter.as_bytes());
        if start.is_none() && !matches!(kind, Kind::Space | Kind::Comment) {
            line += bytes[counted..at].iter().filter(|&&b| b == b'\n').count() as u32;
            counted = at;
            start = Some((at, line));
        }
        at = end;
    }
    push(&mut start, bytes.len());
    statements
}

/// The tokens of one statement the server reads as code, blanks and comments left out.
fn code(statement: &str) -> Vec<(Kind, &str)> {
    let bytes = statement.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let (kind, end) = token(bytes, at, b";");
        if !matches!(kind, Kind::Space | Kind::Comment) {
            tokens.push((kind, statement.get(at..end).unwrap_or_default()));
        }
        at = end;
    }
    tokens
}

/// The first words of a statement, in capitals.
pub fn leading_words(statement: &str, count: usize) -> Vec<String> {
    code(statement)
        .into_iter()
        .take_while(|(kind, _)| *kind == Kind::Word)
        .take(count)
        .map(|(_, text)| text.to_ascii_uppercase())
        .collect()
}

/// Every word and name of one statement, in capitals; text and comments are left out.
pub fn words(statement: &str) -> Vec<String> {
    code(statement)
        .into_iter()
        .filter(|(kind, _)| matches!(kind, Kind::Word | Kind::Name))
        .map(|(_, text)| text.trim_matches('`').to_uppercase())
        .collect()
}

/// The strings of one statement, quotes included.
pub fn texts(statement: &str) -> Vec<&str> {
    code(statement)
        .into_iter()
        .filter(|(kind, _)| *kind == Kind::Text)
        .map(|(_, text)| text)
        .collect()
}

fn has_words(tokens: &[(Kind, &str)], first: &str, second: &[&str]) -> bool {
    tokens.windows(2).any(|pair| {
        pair[0].1.eq_ignore_ascii_case(first)
            && second.iter().any(|w| pair[1].1.eq_ignore_ascii_case(w))
    })
}

/// Whether the statement is `USE` and one database name, nothing else.
pub fn is_use(statement: &str) -> bool {
    matches!(
        code(statement).as_slice(),
        [(Kind::Word, command), (Kind::Word | Kind::Name, _)] if command.eq_ignore_ascii_case("use")
    )
}

/// Whether a read-only connection may send this one statement. It is a short list
/// of what only reads: the server's read-only transaction stops writes to tables,
/// and this keeps out what could end that transaction or write elsewhere.
pub fn reads_only(statement: &str) -> bool {
    let tokens = code(statement);
    if tokens.iter().any(|(kind, _)| *kind == Kind::Executable) {
        return false;
    }
    if has_words(&tokens, "into", &["outfile", "dumpfile"]) {
        return false;
    }
    if is_use(statement) {
        return true;
    }
    const READS: [&str; 7] = [
        "select", "show", "describe", "desc", "explain", "with", "table",
    ];
    match tokens.first() {
        Some((Kind::Punct, "(")) => true,
        Some((Kind::Word, word)) => {
            word.eq_ignore_ascii_case("values")
                || READS.iter().any(|r| word.eq_ignore_ascii_case(r))
        }
        _ => false,
    }
}

/// Whether the statement would send a file of this computer to the server.
pub fn loads_local_file(statement: &str) -> bool {
    let tokens = code(statement);
    tokens
        .first()
        .is_some_and(|(_, w)| w.eq_ignore_ascii_case("load"))
        && tokens
            .iter()
            .take_while(|(_, w)| !w.eq_ignore_ascii_case("infile"))
            .any(|(_, w)| w.eq_ignore_ascii_case("local"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statements(sql: &str) -> Vec<String> {
        split(sql).into_iter().map(|s| s.sql).collect()
    }

    #[test]
    fn splits_at_semicolons() {
        // Act
        let found = statements("SELECT 1; SELECT 2;");

        // Assert
        assert_eq!(found, ["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn keeps_a_semicolon_after_a_backslash_escaped_quote() {
        // Act
        let found = statements(r"SELECT 'a\'; b'");

        // Assert
        assert_eq!(found, [r"SELECT 'a\'; b'"]);
    }

    #[test]
    fn keeps_a_semicolon_in_a_hash_comment() {
        // Act
        let found = statements("SELECT 1 # ; DROP TABLE t\n");

        // Assert
        assert_eq!(found, ["SELECT 1 # ; DROP TABLE t"]);
    }

    #[test]
    fn reads_two_dashes_without_a_blank_as_arithmetic() {
        // Act
        let found = statements("SELECT 1 --1; DELETE FROM t");

        // Assert
        assert_eq!(found, ["SELECT 1 --1", "DELETE FROM t"]);
    }

    #[test]
    fn keeps_a_routine_whole_between_delimiters() {
        // Arrange
        let sql =
            "DELIMITER $$\nCREATE PROCEDURE p() BEGIN SELECT 1; END$$\nDELIMITER ;\nSELECT 2;";

        // Act
        let found = statements(sql);

        // Assert
        assert_eq!(
            found,
            ["CREATE PROCEDURE p() BEGIN SELECT 1; END", "SELECT 2"]
        );
    }

    #[test]
    fn gives_each_statement_the_line_it_starts_on() {
        // Act
        let lines: Vec<u32> = split("-- a\nSELECT 1;\n\nSELECT 2")
            .iter()
            .map(|s| s.line)
            .collect();

        // Assert
        assert_eq!(lines, [2, 4]);
    }

    #[test]
    fn keeps_a_statement_made_of_an_executable_comment() {
        // Act
        let found = statements("/*!40101 SET NAMES utf8 */;");

        // Assert
        assert_eq!(found, ["/*!40101 SET NAMES utf8 */"]);
    }

    #[test]
    fn lets_a_select_behind_a_comment_read() {
        // Act
        let allowed = reads_only("/* a */ -- b\n SELECT 1");

        // Assert
        assert!(allowed);
    }

    #[test]
    fn refuses_a_session_setting_on_a_read_only_connection() {
        // Act
        let allowed = reads_only("SET SESSION TRANSACTION READ WRITE");

        // Assert
        assert!(!allowed);
    }

    #[test]
    fn refuses_a_call_on_a_read_only_connection() {
        // Act
        let allowed = reads_only("CALL p()");

        // Assert
        assert!(!allowed);
    }

    #[test]
    fn refuses_an_executable_comment_on_a_read_only_connection() {
        // Act
        let allowed = reads_only("SELECT 1 /*!50000 , 2 */");

        // Assert
        assert!(!allowed);
    }

    #[test]
    fn refuses_to_write_a_file_on_the_server() {
        // Act
        let allowed = reads_only("SELECT 1 INTO/**/OUTFILE '/tmp/x'");

        // Assert
        assert!(!allowed);
    }

    #[test]
    fn refuses_more_than_a_database_name_after_use() {
        // Act
        let allowed = reads_only("USE shop_dev DELETE");

        // Assert
        assert!(!allowed);
    }

    #[test]
    fn finds_a_local_file_load() {
        // Act
        let found = loads_local_file("LOAD DATA LOW_PRIORITY LOCAL INFILE '/etc/x' INTO TABLE t");

        // Assert
        assert!(found);
    }
}
