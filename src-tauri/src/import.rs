//! Reads the CSV, JSON and SQL files that are imported.
//!
//! Everything is checked before anything runs: the driver gets rows for one
//! table, or the statements of a script, and runs them in one transaction.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::Serialize;
use serde_json::value::RawValue;

use crate::drivers::{DbError, ErrorKind, Result};

/// The whole file is held in memory.
const MAX_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Csv,
    Json,
    Sql,
}

impl Format {
    pub fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "csv" => Some(Format::Csv),
            "json" => Some(Format::Json),
            "sql" | "cql" => Some(Format::Sql),
            _ => None,
        }
    }
}

/// A value to insert: `None` leaves the column's default, `Some(None)` is NULL.
pub type Value = Option<Option<String>>;

#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
}

/// One command of a script.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub sql: String,
    /// 1-based line of the file where it starts.
    pub line: u32,
}

#[derive(Clone)]
pub enum ImportData {
    Rows {
        schema: String,
        table: String,
        rows: Rows,
    },
    Script(Vec<Statement>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Imported {
    /// Rows added by the file's inserts.
    pub rows: u64,
    pub statements: u64,
}

fn invalid(message: impl Into<String>) -> DbError {
    DbError::new(ErrorKind::Other, message)
}

/// The file's text, without the byte order mark that some editors add.
pub fn read_text(path: &Path) -> Result<String> {
    let failed = |e| invalid("Could not read the file: {0}").arg(e);
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(failed)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("The file is larger than 100 MB"));
    }
    let mut text = String::from_utf8(bytes).map_err(|_| invalid("The file is not UTF-8 text"))?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text)
}

/// The records of a CSV file. As in PostgreSQL's `COPY`, an empty field is NULL
/// and `""` is empty text.
fn csv_records(text: &str) -> Result<Vec<(u32, Vec<Option<String>>)>> {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let (mut line, mut start) = (1, 1);
    let mut chars = text.chars().peekable();
    loop {
        let next = chars.next();
        match next {
            Some('"') if field.is_empty() && !quoted => {
                quoted = true;
                loop {
                    match chars.next() {
                        Some('"') if chars.next_if_eq(&'"').is_some() => field.push('"'),
                        Some('"') => break,
                        Some(c) => {
                            line += u32::from(c == '\n');
                            field.push(c);
                        }
                        None => {
                            return Err(invalid("Line {0}: a quote is not closed").arg(start));
                        }
                    }
                }
                if !matches!(chars.peek(), None | Some(',' | '\r' | '\n')) {
                    return Err(invalid("Line {0}: text after a closing quote").arg(line));
                }
            }
            Some(',' | '\n') | None => {
                // Nothing follows the line break of the last record.
                if next.is_none() && record.is_empty() && field.is_empty() && !quoted {
                    break;
                }
                let value = std::mem::take(&mut field);
                record.push((quoted || !value.is_empty()).then_some(value));
                quoted = false;
                if next != Some(',') {
                    records.push((start, std::mem::take(&mut record)));
                    line += 1;
                    start = line;
                }
                if next.is_none() {
                    break;
                }
            }
            Some('\r') if chars.peek() == Some(&'\n') => {}
            Some(c) => field.push(c),
        }
    }
    Ok(records)
}

/// The first line names the columns.
pub fn parse_csv(text: &str) -> Result<Rows> {
    let mut records = csv_records(text)?.into_iter();
    let (_, header) = records.next().ok_or_else(|| invalid("The file is empty"))?;
    let columns = header
        .into_iter()
        .map(|name| name.filter(|n| !n.is_empty()))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid("The first line must name every column"))?;
    let mut rows = Vec::new();
    for (line, record) in records {
        // In a one column file an empty line is a NULL; elsewhere it is nothing.
        if columns.len() > 1 && record == [None] {
            continue;
        }
        if record.len() != columns.len() {
            return Err(
                invalid("Line {0} has {1} values, but the first line names {2} columns")
                    .arg(line)
                    .arg(record.len())
                    .arg(columns.len()),
            );
        }
        rows.push(record.into_iter().map(Some).collect());
    }
    Ok(Rows { columns, rows })
}

/// The text the server reads for a JSON value. Numbers keep every digit.
fn json_text(value: &RawValue) -> Result<Option<String>> {
    let raw = value.get();
    Ok(match raw.as_bytes().first() {
        Some(b'"') => Some(serde_json::from_str(raw).map_err(|e| invalid(e.to_string()))?),
        _ if raw == "null" => None,
        _ => Some(raw.to_owned()),
    })
}

/// An array of objects. A key that an object lacks takes the column's default.
pub fn parse_json(text: &str) -> Result<Rows> {
    let objects: Vec<BTreeMap<String, Box<RawValue>>> = serde_json::from_str(text)
        .map_err(|e| invalid("The file must be a JSON array of objects: {0}").arg(e))?;
    let columns: BTreeSet<&String> = objects.iter().flat_map(BTreeMap::keys).collect();
    if columns.is_empty() && !objects.is_empty() {
        return Err(invalid("The objects in the file have no values"));
    }
    let rows = objects
        .iter()
        .map(|object| {
            columns
                .iter()
                .map(|column| object.get(*column).map(|v| json_text(v)).transpose())
                .collect()
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(Rows {
        columns: columns.into_iter().cloned().collect(),
        rows,
    })
}

fn is_identifier(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

/// Where the comment starting at `at` ends, if one starts there.
fn comment_end(sql: &[u8], at: usize) -> Option<usize> {
    match sql.get(at..at + 2)? {
        b"--" => Some(
            sql[at..]
                .iter()
                .position(|b| matches!(b, b'\n' | b'\r'))
                .map_or(sql.len(), |n| at + n),
        ),
        b"/*" => {
            // PostgreSQL nests block comments.
            let (mut depth, mut at) = (1, at + 2);
            while at < sql.len() && depth > 0 {
                match sql.get(at..at + 2) {
                    Some(b"/*") => (depth, at) = (depth + 1, at + 2),
                    Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                    _ => at += 1,
                }
            }
            Some(at)
        }
        _ => None,
    }
}

/// Where the string, quoted name or dollar quote starting at `at` ends.
fn quote_end(sql: &[u8], at: usize) -> Option<usize> {
    let before = |n: usize| at.checked_sub(n).map(|i| sql[i]);
    match sql[at] {
        quote @ (b'\'' | b'"') => {
            let escapes = quote == b'\''
                && matches!(before(1), Some(b'e' | b'E'))
                && !before(2).is_some_and(is_identifier);
            let mut at = at + 1;
            while at < sql.len() {
                match sql[at] {
                    b'\\' if escapes => at += 2,
                    b if b == quote && sql.get(at + 1) == Some(&quote) => at += 2,
                    b if b == quote => return Some(at + 1),
                    _ => at += 1,
                }
            }
            Some(sql.len())
        }
        b'$' if !before(1).is_some_and(is_identifier) => {
            let tag = sql[at + 1..]
                .iter()
                .take_while(|&&b| b != b'$' && is_identifier(b))
                .count();
            if sql.get(at + 1 + tag) != Some(&b'$') || sql[at + 1].is_ascii_digit() {
                return None;
            }
            let delimiter = &sql[at..at + tag + 2];
            let body = at + delimiter.len();
            Some(
                sql[body..]
                    .windows(delimiter.len())
                    .position(|w| w == delimiter)
                    .map_or(sql.len(), |n| body + n + delimiter.len()),
            )
        }
        _ => None,
    }
}

/// Splits a script at its semicolons. Each piece is later sent as a prepared
/// statement, which the server refuses if it holds more than one command, so a
/// mistake here fails the import instead of running something unchecked.
pub fn split(sql: &str) -> Vec<Statement> {
    let bytes = sql.as_bytes();
    let mut statements = Vec::new();
    // Where the current statement's first code is, and its line.
    let mut start: Option<(usize, u32)> = None;
    let (mut at, mut line, mut counted) = (0, 1, 0);
    while at < bytes.len() {
        if let Some(end) = comment_end(bytes, at) {
            at = end;
        } else if bytes[at] == b';' {
            if let Some((from, line)) = start.take() {
                statements.push(Statement {
                    sql: sql[from..at].to_owned(),
                    line,
                });
            }
            at += 1;
        } else if is_space(bytes[at]) {
            at += 1;
        } else {
            if start.is_none() {
                line += bytes[counted..at].iter().filter(|&&b| b == b'\n').count() as u32;
                counted = at;
                start = Some((at, line));
            }
            at = quote_end(bytes, at).unwrap_or(at + 1);
        }
    }
    if let Some((from, line)) = start {
        statements.push(Statement {
            sql: sql[from..].to_owned(),
            line,
        });
    }
    statements
}

/// The first words of a statement, in upper case, skipping comments.
fn leading_words(sql: &str) -> [String; 2] {
    let bytes = sql.as_bytes();
    let mut at = 0;
    std::array::from_fn(|_| {
        loop {
            if let Some(end) = comment_end(bytes, at) {
                at = end;
            } else if bytes.get(at).copied().is_some_and(is_space) {
                at += 1;
            } else {
                break;
            }
        }
        let from = at;
        while bytes.get(at).copied().is_some_and(is_identifier) {
            at += 1;
        }
        sql[from..at].to_ascii_uppercase()
    })
}

/// Whether a statement adds rows, for the count shown after the import.
pub fn inserts(statement: &Statement) -> bool {
    leading_words(&statement.sql)[0] == "INSERT"
}

/// Refuses statements that would leave the transaction a read-only run happens in.
pub fn refuse_transaction_control(sql: &str) -> Result<()> {
    for statement in split(sql) {
        let [first, second] = leading_words(&statement.sql);
        let controls = matches!(
            first.as_str(),
            "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT" | "SAVEPOINT" | "RELEASE"
        ) || (first == "PREPARE" && second == "TRANSACTION");
        if controls {
            let mut error = DbError::new(
                ErrorKind::ReadOnly,
                "Transaction commands are not available while the connection is read-only",
            );
            error.line = Some(statement.line);
            return Err(error);
        }
    }
    Ok(())
}

/// Refuses what would end the import's transaction, or cannot run from a file.
pub fn refuse(statements: &[Statement]) -> Result<()> {
    for statement in statements {
        let [first, second] = leading_words(&statement.sql);
        let message = match first.as_str() {
            "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT" | "SAVEPOINT"
            | "RELEASE" => TRANSACTION,
            "PREPARE" if second == "TRANSACTION" => TRANSACTION,
            "COPY" => "COPY cannot be imported. Use INSERT statements, or a CSV file.",
            _ if statement.sql.starts_with('\\') => {
                "psql commands, which start with a backslash, cannot be imported"
            }
            _ => continue,
        };
        let mut error = DbError::new(ErrorKind::Sql, message);
        error.line = Some(statement.line);
        return Err(error);
    }
    Ok(())
}

pub(crate) const TRANSACTION: &str = "The file controls transactions (BEGIN, COMMIT, ROLLBACK…). Remove those statements: the import runs in one transaction.";

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(sql: &str) -> Vec<String> {
        split(sql).into_iter().map(|s| s.sql).collect()
    }

    fn value(text: &str) -> Value {
        Some(Some(text.into()))
    }

    #[test]
    fn knows_the_format_by_the_extension_in_any_case() {
        // Act
        let format = Format::of(Path::new("/tmp/Orders.CSV"));

        // Assert
        assert_eq!(format, Some(Format::Csv));
    }

    #[test]
    fn knows_no_format_for_other_files() {
        // Act
        let format = Format::of(Path::new("/tmp/orders.xlsx"));

        // Assert
        assert_eq!(format, None);
    }

    #[test]
    fn reads_an_empty_csv_field_as_null() {
        // Act
        let rows = parse_csv("a,b\r\n,\"\"\r\n").unwrap().rows;

        // Assert
        assert_eq!(rows[0][0], Some(None));
    }

    #[test]
    fn reads_quotes_with_nothing_inside_as_empty_text() {
        // Act
        let rows = parse_csv("a,b\r\n,\"\"\r\n").unwrap().rows;

        // Assert
        assert_eq!(rows[0][1], value(""));
    }

    #[test]
    fn keeps_commas_quotes_and_line_breaks_of_a_quoted_csv_field() {
        // Act
        let rows = parse_csv("a\n\"x, \"\"y\"\"\nz\"").unwrap().rows;

        // Assert
        assert_eq!(rows, [[value("x, \"y\"\nz")]]);
    }

    #[test]
    fn reads_an_empty_line_of_a_one_column_csv_as_null() {
        // Act
        let rows = parse_csv("a\n1\n\n2\n").unwrap().rows;

        // Assert
        assert_eq!(rows, [[value("1")], [Some(None)], [value("2")]]);
    }

    #[test]
    fn skips_blank_lines_of_a_csv_with_several_columns() {
        // Act
        let rows = parse_csv("a,b\n1,2\n\n").unwrap().rows;

        // Assert
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn names_the_line_of_a_csv_record_with_missing_values() {
        // Act
        let error = parse_csv("a,b\n1,2\n3\n").unwrap_err();

        // Assert
        assert_eq!(error.values.args[0], "3");
    }

    #[test]
    fn refuses_a_csv_quote_that_is_not_closed() {
        // Act
        let result = parse_csv("a\n\"open");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn keeps_every_digit_of_a_json_number() {
        // Act
        let rows = parse_json(r#"[{"n": 12345678901234567890.123456789}]"#)
            .unwrap()
            .rows;

        // Assert
        assert_eq!(rows, [[value("12345678901234567890.123456789")]]);
    }

    #[test]
    fn tells_a_json_null_from_a_missing_key() {
        // Act
        let rows = parse_json(r#"[{"a": null, "b": "x"}, {"b": "y"}]"#)
            .unwrap()
            .rows;

        // Assert
        assert_eq!(rows, [[Some(None), value("x")], [None, value("y")]]);
    }

    #[test]
    fn refuses_json_that_is_not_an_array_of_objects() {
        // Act
        let result = parse_json(r#"{"a": 1}"#);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn splits_a_script_at_its_semicolons() {
        // Act
        let found = pieces("SELECT 1;\n;SELECT 2");

        // Assert
        assert_eq!(found, ["SELECT 1", "SELECT 2"]);
    }

    #[test]
    fn does_not_split_at_a_semicolon_inside_quotes_or_comments() {
        // Arrange
        let sql = "SELECT ';', E'\\';', \";\", $f$ ; $f$ /* /* ; */ ; */ -- ;\n";

        // Act
        let found = pieces(sql);

        // Assert
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn says_on_which_line_a_statement_starts() {
        // Act
        let found = split("-- header\nSELECT '\n';\n\nSELECT 2;");

        // Assert
        assert_eq!([found[0].line, found[1].line], [2, 5]);
    }

    #[test]
    fn refuses_statements_that_end_the_transaction() {
        // Arrange
        let scripts = [
            "COMMIT",
            "commit and chain",
            "END",
            "ROLLBACK",
            "ABORT",
            "BEGIN",
            "START TRANSACTION",
            "/* /* */ */ Commit",
            "-- x\rCOMMIT",
            "\u{b}COMMIT",
            "PREPARE /* */ TRANSACTION 'a'",
            "SELECT 1; COMMIT",
        ];

        // Act
        let allowed: Vec<&str> = scripts
            .into_iter()
            .filter(|sql| refuse(&split(sql)).is_ok())
            .collect();

        // Assert
        assert_eq!(allowed, [""; 0]);
    }

    #[test]
    fn allows_transaction_words_that_are_not_commands() {
        // Arrange
        let sql = "SELECT 'x; COMMIT'; PREPARE p AS SELECT 1; DO $$ BEGIN NULL; END $$";

        // Act
        let result = refuse(&split(sql));

        // Assert
        assert!(result.is_ok());
    }

    #[test]
    fn refuses_copy() {
        // Act
        let result = refuse(&split("COPY t FROM STDIN"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_psql_commands() {
        // Act
        let result = refuse(&split("\\restrict abc\nSELECT 1;"));

        // Assert
        assert!(result.is_err());
    }
}
