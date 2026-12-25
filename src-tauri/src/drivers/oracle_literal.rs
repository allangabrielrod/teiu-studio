//! How the values of Oracle's types are read as text and written back as SQL.
//!
//! Nothing here depends on the session's NLS settings. A literal is written on
//! lines a client such as SQL*Plus takes as they are: no control character, no
//! `&` it would replace, and no line longer than it reads.

use std::fmt::Write as _;

use super::{DbError, Result};

/// The most bytes a `VARCHAR2` expression holds on a server with standard sizes.
const MOST_PLAIN_BYTES: usize = 4000;
/// Characters of one chunk of a long string.
const CHUNK_CHARS: usize = 500;
/// Characters of one literal inside a chunk.
const SEGMENT_CHARS: usize = 100;
/// The most bytes `HEXTORAW` takes in SQL.
pub(super) const MOST_RAW_BYTES: usize = 2000;
/// The longest value one statement is written with.
const MOST_TEXT_BYTES: usize = 64_000;

/// How a column's values are read and written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Number,
    BinaryFloat,
    BinaryDouble,
    /// `CHAR` and `VARCHAR2`, or the national ones.
    Char {
        national: bool,
    },
    Clob {
        national: bool,
    },
    Long,
    Date,
    Timestamp,
    TimestampTz,
    TimestampLtz,
    IntervalYm,
    IntervalDs,
    Raw,
    LongRaw,
    Blob,
    Boolean,
    Json,
    Xml,
    Vector,
    Rowid,
    /// Objects, collections, `BFILE` and what is not known.
    Other,
}

/// The kind of a `data_type` of the catalog; `user_defined` when it has an owner.
pub(super) fn kind_of(data_type: &str, user_defined: bool) -> Kind {
    if data_type == "XMLTYPE" {
        return Kind::Xml;
    }
    if user_defined {
        return Kind::Other;
    }
    match data_type {
        "NUMBER" | "FLOAT" => Kind::Number,
        "BINARY_FLOAT" => Kind::BinaryFloat,
        "BINARY_DOUBLE" => Kind::BinaryDouble,
        "CHAR" | "VARCHAR2" => Kind::Char { national: false },
        "NCHAR" | "NVARCHAR2" => Kind::Char { national: true },
        "CLOB" => Kind::Clob { national: false },
        "NCLOB" => Kind::Clob { national: true },
        "LONG" => Kind::Long,
        "DATE" => Kind::Date,
        "RAW" => Kind::Raw,
        "LONG RAW" => Kind::LongRaw,
        "BLOB" => Kind::Blob,
        "BOOLEAN" => Kind::Boolean,
        "JSON" => Kind::Json,
        "VECTOR" => Kind::Vector,
        "ROWID" | "UROWID" => Kind::Rowid,
        t if t.starts_with("TIMESTAMP") && t.ends_with("WITH LOCAL TIME ZONE") => {
            Kind::TimestampLtz
        }
        t if t.starts_with("TIMESTAMP") && t.ends_with("WITH TIME ZONE") => Kind::TimestampTz,
        t if t.starts_with("TIMESTAMP") => Kind::Timestamp,
        t if t.starts_with("INTERVAL YEAR") => Kind::IntervalYm,
        t if t.starts_with("INTERVAL DAY") => Kind::IntervalDs,
        _ => Kind::Other,
    }
}

/// The expression that reads column `name`, already quoted, as the text the
/// literals take back.
pub(super) fn selected(kind: Kind, name: &str, data_type: &str) -> String {
    const POINT: &str = "'TM9', 'NLS_NUMERIC_CHARACTERS=''.,'''";
    match kind {
        Kind::Number => format!("TO_CHAR({name}, {POINT})"),
        // The number format has no way to write these.
        Kind::BinaryFloat | Kind::BinaryDouble => format!(
            "CASE WHEN {name} IS NAN THEN 'Nan' WHEN {name} IS INFINITE THEN \
             CASE WHEN {name} > 0 THEN 'Inf' ELSE '-Inf' END \
             ELSE TO_CHAR({name}, {POINT}) END"
        ),
        Kind::Date => format!("LTRIM(TO_CHAR({name}, 'SYYYY-MM-DD HH24:MI:SS'))"),
        Kind::Timestamp => {
            format!("LTRIM(RTRIM(RTRIM(TO_CHAR({name}, 'SYYYY-MM-DD HH24:MI:SS.FF9'), '0'), '.'))")
        }
        Kind::TimestampTz => {
            format!("TRIM(TO_CHAR({name}, 'SYYYY-MM-DD HH24:MI:SS.FF9 TZR TZD'))")
        }
        // The same whatever the time zone of the session.
        Kind::TimestampLtz => format!(
            "LTRIM(TO_CHAR({name} AT TIME ZONE '+00:00', 'SYYYY-MM-DD HH24:MI:SS.FF9 TZH:TZM'))"
        ),
        Kind::IntervalYm | Kind::IntervalDs | Kind::Boolean => format!("TO_CHAR({name})"),
        Kind::Raw => format!("RAWTOHEX({name})"),
        Kind::Json => format!("JSON_SERIALIZE({name} RETURNING CLOB EXTENDED)"),
        Kind::Xml => format!("XMLSERIALIZE(CONTENT {name} AS CLOB)"),
        Kind::Vector => format!("FROM_VECTOR({name} RETURNING CLOB)"),
        Kind::Rowid => format!("ROWIDTOCHAR({name})"),
        // Only said to be there: its value cannot be read.
        Kind::Other => format!(
            "CASE WHEN {name} IS NOT NULL THEN {} END",
            text(&format!("<{data_type}>"), false)
        ),
        Kind::Char { .. } | Kind::Clob { .. } | Kind::Long | Kind::LongRaw | Kind::Blob => {
            name.to_owned()
        }
    }
}

fn is_lob(kind: Kind) -> bool {
    matches!(kind, Kind::Clob { .. } | Kind::Blob)
}

/// The driver reads an empty large object as `NULL`, so whether each one is
/// there is selected after the columns. `columns` are the kind and quoted name
/// of each.
pub(super) fn presence<'a>(
    columns: impl Iterator<Item = (Kind, &'a str)>,
) -> impl Iterator<Item = String> {
    columns
        .filter(|(kind, _)| is_lob(*kind))
        .map(|(_, name)| format!("NVL2({name}, 1, 0)"))
}

/// Takes the columns of [`presence`] out of a row, leaving an empty large
/// object as empty text.
pub(super) fn with_empty(
    kinds: impl ExactSizeIterator<Item = Kind>,
    mut row: Vec<Option<String>>,
) -> Vec<Option<String>> {
    let columns = kinds.len();
    let mut there = row.split_off(columns.min(row.len())).into_iter();
    for (kind, cell) in kinds.zip(&mut row) {
        if is_lob(kind) && there.next().flatten().as_deref() == Some("1") {
            cell.get_or_insert_default();
        }
    }
    row
}

/// Characters written by their code, so that a literal stays on one line and a
/// client replaces nothing in it.
fn coded(c: char) -> bool {
    c.is_control() || matches!(c, '&' | '\u{2028}' | '\u{2029}')
}

/// Text written as UTF-16 code units, with only what needs none left readable.
fn unistr(run: &str) -> String {
    let mut out = String::from("UNISTR('");
    for c in run.chars() {
        if c.is_ascii() && !coded(c) && !matches!(c, '\'' | '\\') {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, "\\{unit:04X}");
        }
    }
    out.push_str("')");
    out
}

/// The most character codes written one by one among [`SEGMENT_CHARS`]. The
/// server drops the connection over an expression with too many parts.
const MOST_CODES: usize = 4;

/// One segment as quoted runs and character codes.
fn segment(value: &[char], national: bool, parts: &mut Vec<String>) {
    // `UNISTR` gives a national string.
    let from_units = |run: &str| match national {
        true => unistr(run),
        false => format!("TO_CHAR({})", unistr(run)),
    };
    if value.iter().filter(|&&c| coded(c)).count() > MOST_CODES {
        parts.push(from_units(&value.iter().collect::<String>()));
        return;
    }
    let mut at = 0;
    while at < value.len() {
        let c = value[at];
        if coded(c) {
            parts.push(match c.is_ascii() {
                true => format!("CHR({})", u32::from(c)),
                false => from_units(&c.to_string()),
            });
            at += 1;
            continue;
        }
        // A national literal would go through the database's character set.
        let escaped = national && !c.is_ascii();
        let end = value[at..]
            .iter()
            .position(|&c| coded(c) || (national && c.is_ascii() == escaped))
            .unwrap_or(value.len() - at);
        let run: String = value[at..at + end].iter().collect();
        parts.push(if escaped {
            unistr(&run)
        } else {
            format!("'{}'", run.replace('\'', "''"))
        });
        at += end;
    }
}

/// One chunk of a string, on lines no longer than a client reads.
fn chunk(value: &[char], national: bool) -> String {
    let mut parts = Vec::new();
    for window in value.chunks(SEGMENT_CHARS) {
        segment(window, national, &mut parts);
    }
    let mut out = String::new();
    let mut line = 0;
    for part in parts {
        if !out.is_empty() {
            if line + part.len() > 1000 {
                out.push('\n');
                line = 0;
            }
            out.push_str("||");
        }
        line += part.len() + 2;
        out.push_str(&part);
    }
    out
}

/// The expressions of a string, a few hundred characters each.
pub(super) fn chunks(value: &str, national: bool) -> Vec<String> {
    let chars: Vec<char> = value.chars().collect();
    chars
        .chunks(CHUNK_CHARS)
        .map(|c| chunk(c, national))
        .collect()
}

/// A string expression. One too long for a `VARCHAR2` is a `CLOB`.
pub(super) fn text(value: &str, national: bool) -> String {
    if value.is_empty() {
        return "''".into();
    }
    let parts = chunks(value, national);
    let parts: Vec<String> = if value.len() <= MOST_PLAIN_BYTES {
        parts
    } else {
        let to = if national { "TO_NCLOB" } else { "TO_CLOB" };
        parts.iter().map(|c| format!("{to}({c})")).collect()
    };
    parts.join("\n||")
}

/// The expression of `HEXTORAW`, split where a line would be too long.
pub(super) fn raw(hex: &str) -> String {
    let parts: Vec<String> = hex
        .as_bytes()
        .chunks(1000)
        .map(|part| format!("'{}'", String::from_utf8_lossy(part)))
        .collect();
    format!("HEXTORAW({})", parts.join("\n||"))
}

pub(super) fn is_hex(value: &str) -> bool {
    value.len().is_multiple_of(2) && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Whether the text is one number and nothing else, so it may go without quotes.
pub(super) fn is_number(value: &str) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let (mantissa, exponent) = match value.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (value, None),
    };
    let whole = match mantissa.split_once('.') {
        // The server writes a half as `.5`.
        Some((whole, fraction)) => (whole.is_empty() || digits(whole)) && digits(fraction),
        None => digits(mantissa),
    };
    whole && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
}

/// Whether `value` follows `pattern`, where `9` is a digit and anything else is
/// itself.
fn shaped(value: &str, pattern: &str) -> bool {
    value.len() == pattern.len()
        && value.bytes().zip(pattern.bytes()).all(|(v, p)| {
            if p == b'9' {
                v.is_ascii_digit()
            } else {
                v == p
            }
        })
}

/// Whether it is `[-]YYYY-MM-DD[ HH:MI[:SS[.f]]]`, with fractions only when
/// `fraction`. The server would guess at other shapes, such as a two-digit year.
fn is_moment(value: &str, fraction: bool) -> bool {
    let value = value.strip_prefix('-').unwrap_or(value);
    let (value, part) = match value.split_once('.') {
        Some((value, part)) => (value, Some(part)),
        None => (value, None),
    };
    if let Some(part) = part
        && !(fraction && digits(part) && part.len() <= 9 && value.len() == 19)
    {
        return false;
    }
    ["9999-99-99", "9999-99-99 99:99", "9999-99-99 99:99:99"]
        .iter()
        .any(|p| shaped(value, p))
}

const DATE_FORMAT: &str = "SYYYY-MM-DD HH24:MI:SS";
const TIMESTAMP_FORMAT: &str = "SYYYY-MM-DD HH24:MI:SS.FF9";

/// The format of a moment with a time zone, which must be said: the session's
/// would otherwise be taken.
fn zoned_format(value: &str) -> Option<String> {
    let mut words = value.split(' ');
    let (date, time, zone) = (words.next()?, words.next()?, words.next()?);
    let daylight = words.next();
    if words.next().is_some() || !is_moment(&format!("{date} {time}"), true) {
        return None;
    }
    let offset = shaped(zone, "+99:99") || shaped(zone, "-99:99");
    let named = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
    };
    let zone_format = match daylight {
        None if offset => "TZH:TZM",
        None if named(zone) => "TZR",
        Some(daylight) if named(zone) && named(daylight) => "TZR TZD",
        _ => return None,
    };
    // Fractions are optional only when the format does not ask for them.
    let time_format = if time.contains('.') {
        "HH24:MI:SS.FF9"
    } else {
        "HH24:MI:SS"
    };
    Some(format!("SYYYY-MM-DD {time_format} {zone_format}"))
}

fn is_year_month(value: &str) -> bool {
    let value = value.strip_prefix(['+', '-']).unwrap_or(value);
    value
        .split_once('-')
        .is_some_and(|(years, months)| digits(years) && digits(months))
}

fn is_day_second(value: &str) -> bool {
    let value = value.strip_prefix(['+', '-']).unwrap_or(value);
    let Some((days, time)) = value.split_once(' ') else {
        return false;
    };
    let (time, part) = time.split_once('.').unwrap_or((time, "0"));
    let parts: Vec<&str> = time.split(':').collect();
    digits(days) && digits(part) && parts.len() == 3 && parts.iter().all(|p| digits(p))
}

/// The literal of a value to be written to column `name`. What the server would
/// read as something else is refused.
pub(super) fn literal(kind: Kind, name: &str, value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    let refuse = |message: &str| Err(DbError::other(message).arg(name));
    if value.len() > MOST_TEXT_BYTES {
        return refuse("{0} is too long to write here");
    }
    Ok(match kind {
        Kind::Number => {
            if !is_number(value) {
                return refuse("{0} takes a number");
            }
            value.to_owned()
        }
        Kind::BinaryFloat | Kind::BinaryDouble => {
            let (suffix, constant) = if kind == Kind::BinaryFloat {
                ('f', "BINARY_FLOAT")
            } else {
                ('d', "BINARY_DOUBLE")
            };
            match value.to_ascii_lowercase().as_str() {
                "inf" => format!("{constant}_INFINITY"),
                "-inf" => format!("-{constant}_INFINITY"),
                "nan" => format!("{constant}_NAN"),
                _ if is_number(value) => format!("{value}{suffix}"),
                _ => return refuse("{0} takes a number"),
            }
        }
        // Oracle keeps no empty string.
        Kind::Char { .. } | Kind::Long | Kind::Raw | Kind::LongRaw if value.is_empty() => {
            "NULL".into()
        }
        Kind::Char { national } => text(value, national),
        Kind::Long => text(value, false),
        Kind::Clob { .. } if value.is_empty() => "EMPTY_CLOB()".into(),
        Kind::Clob { national } => text(value, national),
        Kind::Date => {
            if !is_moment(value, false) {
                return refuse("{0} takes a date, such as 2026-01-31 10:20:30");
            }
            format!("TO_DATE('{value}', '{DATE_FORMAT}')")
        }
        Kind::Timestamp => {
            if !is_moment(value, true) {
                return refuse("{0} takes a date, such as 2026-01-31 10:20:30");
            }
            let format = if value.contains('.') {
                TIMESTAMP_FORMAT
            } else {
                DATE_FORMAT
            };
            format!("TO_TIMESTAMP('{value}', '{format}')")
        }
        Kind::TimestampTz | Kind::TimestampLtz => match zoned_format(value) {
            Some(format) => format!("TO_TIMESTAMP_TZ('{value}', '{format}')"),
            None => {
                return refuse(
                    "{0} takes a date with a time zone, such as 2026-01-31 10:20:30 +00:00",
                );
            }
        },
        Kind::IntervalYm => {
            if !is_year_month(value) {
                return refuse("{0} takes years and months, such as 1-6");
            }
            format!("TO_YMINTERVAL('{value}')")
        }
        Kind::IntervalDs => {
            if !is_day_second(value) {
                return refuse("{0} takes days and time, such as 1 02:03:04");
            }
            format!("TO_DSINTERVAL('{value}')")
        }
        Kind::Raw | Kind::LongRaw | Kind::Blob => {
            if !is_hex(value) {
                return refuse("{0} takes hexadecimal, such as 0A1B");
            }
            if value.len() > MOST_RAW_BYTES * 2 {
                return refuse("{0} takes at most 2000 bytes here");
            }
            match kind {
                Kind::Blob if value.is_empty() => "EMPTY_BLOB()".into(),
                Kind::Blob => format!("TO_BLOB({})", raw(value)),
                _ => raw(value),
            }
        }
        Kind::Boolean => match value.to_ascii_uppercase().as_str() {
            word @ ("TRUE" | "FALSE") => word.to_owned(),
            _ => return refuse("{0} takes TRUE or FALSE"),
        },
        Kind::Json => format!("JSON({} EXTENDED)", text(value, false)),
        Kind::Xml => format!("XMLTYPE({})", text(value, false)),
        Kind::Vector => format!("TO_VECTOR({})", text(value, false)),
        Kind::Rowid => format!("CHARTOROWID({})", text(value, false)),
        Kind::Other => return refuse("{0} cannot be written"),
    })
}

/// The condition that column `name`, already quoted, still holds `value`, as
/// [`selected`] read it.
pub(super) fn holds(
    kind: Kind,
    name: &str,
    data_type: &str,
    column: &str,
    value: Option<&str>,
) -> Result<String> {
    let Some(value) = value else {
        return Ok(format!("{name} IS NULL"));
    };
    let lob = |read: String, was: String| format!("DBMS_LOB.COMPARE({read}, {was}) = 0");
    let as_clob = |national: bool| {
        let to = if national { "TO_NCLOB" } else { "TO_CLOB" };
        format!("{to}({})", text(value, national))
    };
    Ok(match kind {
        Kind::Number | Kind::BinaryFloat | Kind::BinaryDouble => {
            format!("{name} = {}", literal(kind, column, Some(value))?)
        }
        // Byte for byte, whatever the column's collation calls equal.
        Kind::Char { national } => {
            let was = text(value, national);
            let was = if national {
                format!("TO_NCHAR({was})")
            } else {
                was
            };
            if value.len() > MOST_PLAIN_BYTES {
                lob(format!("TO_CLOB({name})"), as_clob(false))
            } else {
                format!("STANDARD_HASH({name}) = STANDARD_HASH({was})")
            }
        }
        Kind::Clob { .. } if value.is_empty() => format!("DBMS_LOB.GETLENGTH({name}) = 0"),
        Kind::Clob { national } => lob(name.to_owned(), as_clob(national)),
        Kind::Json | Kind::Xml | Kind::Vector => {
            lob(selected(kind, name, data_type), as_clob(false))
        }
        Kind::Raw => format!("{name} = {}", raw(value)),
        Kind::Blob => {
            if !is_hex(value) {
                return Err(DbError::other("{0} takes hexadecimal, such as 0A1B").arg(column));
            }
            let mut parts = vec![format!("DBMS_LOB.GETLENGTH({name}) = {}", value.len() / 2)];
            for (at, part) in value.as_bytes().chunks(MOST_RAW_BYTES * 2).enumerate() {
                parts.push(format!(
                    "DBMS_LOB.SUBSTR({name}, {}, {}) = {}",
                    part.len() / 2,
                    at * MOST_RAW_BYTES + 1,
                    raw(&String::from_utf8_lossy(part))
                ));
            }
            parts.join(" AND ")
        }
        Kind::Long | Kind::LongRaw | Kind::Other => {
            return Err(DbError::other(
                "{0} cannot be compared, so this row cannot be deleted here",
            )
            .arg(column));
        }
        Kind::Date
        | Kind::Timestamp
        | Kind::TimestampTz
        | Kind::TimestampLtz
        | Kind::IntervalYm
        | Kind::IntervalDs
        | Kind::Boolean
        | Kind::Rowid => format!(
            "{} = {}",
            selected(kind, name, data_type),
            text(value, false)
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_quotes_in_text() {
        // Act
        let written = text("' OR 1 = 1 --", false);

        // Assert
        assert_eq!(written, "''' OR 1 = 1 --'");
    }

    #[test]
    fn writes_line_breaks_and_ampersands_by_their_codes() {
        // Act
        let written = text("a\n/\n&b", false);

        // Assert
        assert_eq!(written, "'a'||CHR(10)||'/'||CHR(10)||CHR(38)||'b'");
    }

    #[test]
    fn writes_national_text_without_the_database_character_set() {
        // Act
        let written = text("a😀", true);

        // Assert
        assert_eq!(written, "'a'||UNISTR('\\D83D\\DE00')");
    }

    #[test]
    fn writes_many_control_characters_as_one_part() {
        // Act
        let written = text("a\n\n\n\n\n", false);

        // Assert
        assert_eq!(
            written,
            "TO_CHAR(UNISTR('a\\000A\\000A\\000A\\000A\\000A'))"
        );
    }

    #[test]
    fn keeps_every_line_of_a_long_string_short() {
        // Arrange
        let value = format!("{}{}", "é".repeat(3000), "\n".repeat(3000));

        // Act
        let written = text(&value, false);

        // Assert
        assert!(written.lines().all(|line| line.len() < 2500));
    }

    #[test]
    fn writes_a_string_too_long_for_varchar2_as_clobs() {
        // Act
        let written = text(&"a".repeat(4001), false);

        // Assert
        assert!(written.starts_with("TO_CLOB('aaaa"));
    }

    #[test]
    fn tells_an_empty_large_object_from_null() {
        // Arrange
        let kinds = [Kind::Blob, Kind::Blob];
        let row = vec![None, None, Some("1".into()), Some("0".into())];

        // Act
        let row = with_empty(kinds.into_iter(), row);

        // Assert
        assert_eq!(row, [Some(String::new()), None]);
    }

    macro_rules! refuses {
        ($($name:ident: $kind:expr, $value:expr,)*) => {$(
            #[test]
            fn $name() {
                // Act
                let result = literal($kind, "c", Some($value));

                // Assert
                assert!(result.is_err(), "{}", $value);
            }
        )*};
    }

    refuses! {
        refuses_text_for_a_number: Kind::Number, "1 OR 1",
        refuses_a_two_digit_year: Kind::Date, "26-01-31",
        refuses_text_after_a_date: Kind::Date, "2026-01-31') --",
        refuses_a_moment_without_a_zone: Kind::TimestampTz, "2026-01-31 10:20:30",
        refuses_binary_that_is_not_hexadecimal: Kind::Raw, "0G",
        refuses_more_bytes_than_hextoraw_takes: Kind::Blob, &"00".repeat(2001),
        refuses_an_unknown_type: Kind::Other, "x",
    }

    #[test]
    fn writes_a_half_as_the_server_does() {
        // Act
        let written = literal(Kind::Number, "c", Some(".5")).unwrap();

        // Assert
        assert_eq!(written, ".5");
    }

    #[test]
    fn writes_an_infinite_double_by_its_name() {
        // Act
        let written = literal(Kind::BinaryDouble, "c", Some("-Inf")).unwrap();

        // Assert
        assert_eq!(written, "-BINARY_DOUBLE_INFINITY");
    }

    #[test]
    fn writes_an_empty_string_as_null() {
        // Act
        let written = literal(Kind::Char { national: false }, "c", Some("")).unwrap();

        // Assert
        assert_eq!(written, "NULL");
    }

    #[test]
    fn reads_the_kind_of_a_sized_timestamp_with_a_zone() {
        // Act
        let kind = kind_of("TIMESTAMP(3) WITH TIME ZONE", false);

        // Assert
        assert_eq!(kind, Kind::TimestampTz);
    }
}
