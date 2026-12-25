//! The table editor for SQL Server. What is reviewed is what runs, so the values
//! are written into the SQL as literals of each column's type, which is why the
//! columns of a table are remembered from the load to the review and the apply.
//!
//! Each column is read as text the server writes, and a row that must not have
//! changed is compared with that same text.

use std::collections::HashMap;
use std::time::Duration;

use super::postgres::{MAX_CELL_CHARS, clip};
use super::sqlserver::{Link, db_error, literal as unicode, quote, type_of};
use super::{
    Change, Column, ColumnValue, DbError, ErrorKind, Result, ScriptSink, TableData, TableRef,
};
use crate::tsql;

/// How long the read of a table may take.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// What both the read and the apply need of their connection. Dates are written
/// year first, a failed statement undoes its transaction, a value that does not
/// fit is refused and a lock is not waited for forever. The other options are
/// those indexes on computed columns require.
const SETTINGS: &str = "SET DATEFORMAT ymd; SET XACT_ABORT ON; SET LOCK_TIMEOUT 10000; \
     SET ANSI_NULLS, ANSI_PADDING, ANSI_WARNINGS, ARITHABORT, CONCAT_NULL_YIELDS_NULL, \
     QUOTED_IDENTIFIER ON; SET NUMERIC_ROUNDABORT, NOCOUNT OFF";

/// Compares text code by code.
const BINARY: &str = "COLLATE Latin1_General_BIN2";

/// How a column's values are read and written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    Money,
    Bit,
    /// `float` or `real`, whose text the driver writes to the last digit.
    Float(&'static str),
    /// Dates and times.
    Temporal,
    /// Shown and typed in hexadecimal.
    Binary,
    /// `char`, `varchar` and `text`, limited to the characters of a code page.
    CodePage,
    Guid,
    /// Read through its text, such as `nvarchar` and `xml`.
    Other,
}

fn kind_of(data_type: &str) -> Kind {
    match data_type {
        "tinyint" | "smallint" | "int" | "bigint" | "decimal" | "numeric" => Kind::Number,
        "money" | "smallmoney" => Kind::Money,
        "bit" => Kind::Bit,
        "float" => Kind::Float("float"),
        "real" => Kind::Float("real"),
        "date" | "time" | "datetime" | "datetime2" | "datetimeoffset" | "smalldatetime" => {
            Kind::Temporal
        }
        "binary" | "varbinary" | "image" | "timestamp" => Kind::Binary,
        "char" | "varchar" | "text" => Kind::CodePage,
        "uniqueidentifier" => Kind::Guid,
        _ => Kind::Other,
    }
}

/// Types whose text does not say all the value holds, so writing it back would
/// lose some of it.
const UNWRITABLE: &[&str] = &["sql_variant", "geometry", "geography", "vector"];

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    name: String,
    /// With its size, as shown.
    data_type: String,
    kind: Kind,
    nullable: bool,
    /// The server writes it, or the editor cannot.
    generated: bool,
    /// Of character data.
    collation: Option<String>,
}

/// What the statements of a table depend on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shape {
    columns: Vec<Field>,
    /// In key order.
    primary_key: Vec<String>,
}

struct Known {
    loaded: Shape,
    /// What the SQL last shown for review was written from.
    reviewed: Option<Shape>,
}

type Name = (String, String, String);

/// The tables loaded by this session.
#[derive(Default)]
pub(super) struct Shapes(std::sync::Mutex<HashMap<Name, Known>>);

fn name_of(table: &TableRef) -> Name {
    (
        table.database.clone(),
        table.schema.clone(),
        table.name.clone(),
    )
}

impl Shapes {
    fn with<T>(&self, table: &TableRef, read: impl FnOnce(&mut Known) -> T) -> Result<T> {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        tables
            .get_mut(&name_of(table))
            .map(read)
            .ok_or_else(changed_table)
    }

    pub(super) fn remember(&self, table: &TableRef, loaded: Shape) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = name_of(table);
        let reviewed = tables.remove(&key).and_then(|known| known.reviewed);
        tables.insert(key, Known { loaded, reviewed });
    }

    /// The loaded table, for SQL that is about to be reviewed.
    pub(super) fn review(&self, table: &TableRef) -> Result<Shape> {
        self.with(table, |known| {
            known.reviewed = Some(known.loaded.clone());
            known.loaded.clone()
        })
    }

    /// What the reviewed SQL was written from, so that a reload in between
    /// cannot change what runs.
    pub(super) fn reviewed(&self, table: &TableRef) -> Result<Shape> {
        self.with(table, |known| {
            known.reviewed.as_ref().unwrap_or(&known.loaded).clone()
        })
    }
}

fn changed_table() -> DbError {
    DbError::other("The columns of this table changed. Reload it and try again.")
}

fn identifier(name: &str) -> Result<String> {
    if name.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    Ok(quote(name))
}

/// The table inside its database, which the connection is on.
fn qualified(table: &TableRef) -> Result<String> {
    Ok(format!(
        "{}.{}",
        identifier(&table.schema)?,
        identifier(&table.name)?
    ))
}

/// A string literal. A backslash at the end of a line inside one would be taken,
/// with the line break, as a continuation, so the string is split there.
fn string(value: &str, unicode_text: bool) -> String {
    let (prefix, long) = if unicode_text {
        ("N", "nvarchar(max)")
    } else {
        ("", "varchar(max)")
    };
    let mut parts = vec![String::new()];
    let mut previous = None;
    for c in value.chars() {
        if previous == Some('\\') && matches!(c, '\r' | '\n') {
            parts.push(String::new());
        }
        if let Some(part) = parts.last_mut() {
            part.push(c);
        }
        previous = Some(c);
    }
    let parts: Vec<String> = parts
        .iter()
        .map(|p| format!("{prefix}'{}'", p.replace('\'', "''")))
        .collect();
    match parts.as_slice() {
        [one] => one.clone(),
        // Without the cast, joined literals are cut at their own length limit.
        _ => format!("CAST('' AS {long}) + {}", parts.join(" + ")),
    }
}

/// Whether the text is one number and nothing else, so it may go without quotes.
fn is_number(value: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let value = value.strip_prefix('-').unwrap_or(value);
    let (mantissa, exponent) = match value.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (value, None),
    };
    let whole = match mantissa.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(mantissa),
    };
    whole && exponent.is_none_or(|e| digits(e.strip_prefix(['+', '-']).unwrap_or(e)))
}

/// A value written `0x…`, as typed.
fn hex<'a>(field: &Field, value: &'a str) -> Result<&'a str> {
    value
        .strip_prefix("0x")
        .filter(|d| d.len() % 2 == 0 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|_| value)
        .ok_or_else(|| {
            DbError::other("{0} takes hexadecimal, such as 0x0A1B").arg(field.name.clone())
        })
}

/// The literal of a value to be written. What the server would read as something
/// else, such as an empty number as zero, is refused.
fn literal(field: &Field, value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    let refuse = |message: &str| Err(DbError::other(message).arg(field.name.clone()));
    Ok(match field.kind {
        Kind::Bit if value.eq_ignore_ascii_case("true") => "1".into(),
        Kind::Bit if value.eq_ignore_ascii_case("false") => "0".into(),
        Kind::Number | Kind::Money | Kind::Bit | Kind::Float(_) => {
            if !is_number(value) {
                return refuse("{0} takes a number");
            }
            value.to_owned()
        }
        Kind::Temporal if value.trim().is_empty() => return refuse("{0} takes a date or time"),
        Kind::Binary => hex(field, value)?.to_owned(),
        // The server cuts what follows the 36 characters.
        Kind::Guid if value.len() != 36 || uuid::Uuid::try_parse(value).is_err() => {
            return refuse("{0} takes a unique identifier");
        }
        Kind::CodePage => string(value, !value.is_ascii()),
        _ => string(value, true),
    })
}

fn field<'a>(shape: &'a Shape, name: &str) -> Result<&'a Field> {
    shape
        .columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(changed_table)
}

/// The column as the text the editor shows.
fn as_text(field: &Field, name: &str) -> String {
    match field.kind {
        Kind::Temporal => format!("CONVERT(nvarchar(50), {name}, 121)"),
        // The default style keeps two decimals only.
        Kind::Money => format!("CONVERT(nvarchar(50), {name}, 2)"),
        _ => format!("CONVERT(nvarchar(max), {name})"),
    }
}

fn whole_key() -> DbError {
    DbError::other("A row needs its whole primary key")
}

/// The condition that finds one row by its primary key, so that its index is used.
fn key_condition(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    let name = identifier(&column.name)?;
    let Some(text) = value.value.as_deref() else {
        return Err(whole_key());
    };
    let value = match column.kind {
        Kind::Float(cast) => format!("CAST({} AS {cast})", unicode(text)),
        Kind::Temporal | Kind::Guid | Kind::Other => string(text, true),
        _ => literal(column, Some(text))?,
    };
    Ok(format!("{name} = {value}"))
}

/// The condition that the column still holds what was loaded.
fn held_condition(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    let name = identifier(&column.name)?;
    let Some(text) = value.value.as_deref() else {
        return Ok(format!("{name} IS NULL"));
    };
    Ok(match column.kind {
        Kind::Number | Kind::Money | Kind::Bit => {
            format!("{name} = {}", literal(column, Some(text))?)
        }
        Kind::Float(cast) => format!("{name} = CAST({} AS {cast})", unicode(text)),
        // Shorter bytes equal the same ones padded with zeros, so the length counts.
        Kind::Binary => {
            let bytes = hex(column, text)?;
            format!(
                "CAST({name} AS varbinary(max)) = {bytes} AND DATALENGTH({name}) = {}",
                (bytes.len() - 2) / 2
            )
        }
        // Trailing blanks do not count in a comparison, so the length does.
        _ => {
            let held = as_text(column, &name);
            let was = string(text, true);
            format!("{held} {BINARY} = {was} AND DATALENGTH({held}) = DATALENGTH({was})")
        }
    })
}

/// The key, then what the row must still hold, so that a change made by someone
/// else in the meantime is not overwritten. A statement is never written without it.
fn unchanged_row(shape: &Shape, key: &[ColumnValue], old: &[ColumnValue]) -> Result<String> {
    if key.is_empty() {
        return Err(whole_key());
    }
    let mut parts = key
        .iter()
        .map(|v| key_condition(shape, v))
        .collect::<Result<Vec<_>>>()?;
    // The key is compared again as text where its collation calls different
    // texts equal.
    for value in old {
        let repeats_key = key.iter().any(|k| k.column == value.column);
        let text = matches!(
            field(shape, &value.column)?.kind,
            Kind::CodePage | Kind::Other
        );
        if !repeats_key || text {
            parts.push(held_condition(shape, value)?);
        }
    }
    Ok(parts.join(" AND "))
}

fn assignment(shape: &Shape, value: &ColumnValue) -> Result<(String, String)> {
    let column = field(shape, &value.column)?;
    if column.generated {
        return Err(DbError::other("{0} cannot be written").arg(column.name.clone()));
    }
    Ok((
        identifier(&column.name)?,
        literal(column, value.value.as_deref())?,
    ))
}

fn written(shape: &Shape, table: &str, change: &Change) -> Result<String> {
    Ok(match change {
        Change::Delete { key, old } => {
            let filter = unchanged_row(shape, key, old)?;
            format!("DELETE FROM {table} WHERE {filter};")
        }
        Change::Update { key, values, old } => {
            if values.is_empty() {
                return Err(DbError::other("Nothing to change"));
            }
            let set = values
                .iter()
                .map(|v| assignment(shape, v).map(|(name, value)| format!("{name} = {value}")))
                .collect::<Result<Vec<_>>>()?;
            let filter = unchanged_row(shape, key, old)?;
            format!("UPDATE {table} SET {} WHERE {filter};", set.join(", "))
        }
        Change::Insert { values } if values.is_empty() => {
            format!("INSERT INTO {table} DEFAULT VALUES;")
        }
        Change::Insert { values } => {
            let (columns, literals): (Vec<_>, Vec<_>) = values
                .iter()
                .map(|v| assignment(shape, v))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .unzip();
            format!(
                "INSERT INTO {table} ({}) VALUES ({});",
                columns.join(", "),
                literals.join(", ")
            )
        }
    })
}

/// One statement per change: deletes first and inserts last, so a removed row
/// frees its unique values for the others.
pub(super) fn statements(
    shape: &Shape,
    table: &TableRef,
    changes: &[Change],
) -> Result<Vec<String>> {
    let table = qualified(table)?;
    let mut ordered: Vec<&Change> = changes.iter().collect();
    ordered.sort_by_key(|change| match change {
        Change::Delete { .. } => 0,
        Change::Update { .. } => 1,
        Change::Insert { .. } => 2,
    });
    ordered.iter().map(|c| written(shape, &table, c)).collect()
}

/// Refuses changes unless each row is identified by exactly the primary key.
fn check_keys(primary_key: &[String], changes: &[Change]) -> Result<()> {
    if primary_key.is_empty() {
        return Err(DbError::other("This table has no primary key"));
    }
    let mut expected: Vec<&str> = primary_key.iter().map(String::as_str).collect();
    expected.sort_unstable();
    let whole = |key: &[ColumnValue]| {
        let mut columns: Vec<&str> = key.iter().map(|v| v.column.as_str()).collect();
        columns.sort_unstable();
        columns == expected
    };
    let ok = changes.iter().all(|change| match change {
        Change::Insert { .. } => true,
        Change::Update { key, .. } | Change::Delete { key, .. } => whole(key),
    });
    if !ok {
        return Err(DbError::other(
            "The primary key of this table changed. Reload it and try again.",
        ));
    }
    Ok(())
}

async fn rows(link: &mut Link, sql: &str) -> Result<Vec<Vec<Option<String>>>> {
    link.rows(sql).await.map_err(db_error)
}

async fn describe(link: &mut Link, table: &TableRef) -> Result<Shape> {
    let object = unicode(&qualified(table)?);
    let data_type = type_of(&quote(&table.database));
    let found = link
        .catalog_rows(&format!(
            "SELECT c.name, {data_type}, \
               COALESCE((SELECT t.name FROM sys.types t WHERE t.user_type_id = c.system_type_id), \
                        TYPE_NAME(c.user_type_id)), \
               c.is_nullable, \
               IIF(c.is_identity = 1 OR c.is_computed = 1 OR c.generated_always_type <> 0, 1, 0), \
               c.collation_name \
             FROM sys.columns c \
             WHERE c.object_id = OBJECT_ID({object}, 'U') ORDER BY c.column_id"
        ))
        .await?;
    if found.is_empty() {
        return Err(DbError::other("Table not found"));
    }
    let columns = found
        .into_iter()
        .map(|row| {
            let text = |at: usize| row[at].clone().unwrap_or_default();
            let base = text(2);
            Field {
                name: text(0),
                data_type: text(1),
                kind: kind_of(&base),
                nullable: text(3) == "1",
                generated: text(4) == "1"
                    || base == "timestamp"
                    || UNWRITABLE.contains(&base.as_str()),
                collation: row[5].clone(),
            }
        })
        .collect();
    // A disabled key lets two rows share a value.
    let primary_key = link
        .catalog_rows(&format!(
            "SELECT c.name FROM sys.indexes i \
             JOIN sys.index_columns k ON k.object_id = i.object_id AND k.index_id = i.index_id \
             JOIN sys.columns c ON c.object_id = k.object_id AND c.column_id = k.column_id \
             WHERE i.object_id = OBJECT_ID({object}, 'U') AND i.is_primary_key = 1 \
               AND i.is_disabled = 0 AND k.key_ordinal > 0 \
             ORDER BY k.key_ordinal"
        ))
        .await?
        .into_iter()
        .filter_map(|row| row.into_iter().next().flatten())
        .collect();
    Ok(Shape {
        columns,
        primary_key,
    })
}

/// The column as read, cut by the server just past what is sent on.
fn selected(column: &Field) -> Result<String> {
    let name = identifier(&column.name)?;
    let most = MAX_CELL_CHARS + 1;
    Ok(match column.kind {
        Kind::Float(_) => name,
        Kind::Binary => format!(
            "CONVERT(varchar(max), SUBSTRING(CAST({name} AS varbinary(max)), 1, {}), 1)",
            MAX_CELL_CHARS / 2 + 1
        ),
        _ => format!("LEFT({}, {most})", as_text(column, &name)),
    })
}

/// The query of the rows matching `filter`.
fn query(shape: &Shape, table: &TableRef, filter: &str, limit: usize) -> Result<String> {
    let from = qualified(table)?;
    let columns = shape
        .columns
        .iter()
        .map(selected)
        .collect::<Result<Vec<_>>>()?;
    let mut sql = format!(
        "SELECT TOP ({}) {} FROM {from}",
        limit + 1,
        columns.join(", ")
    );
    if !filter.trim().is_empty() {
        // On its own lines, so a trailing comment cannot swallow the rest.
        sql = format!("{sql} WHERE (\n{filter}\n)");
    }
    if !shape.primary_key.is_empty() {
        let order = shape
            .primary_key
            .iter()
            .map(|c| Ok(format!("{from}.{}", identifier(c)?)))
            .collect::<Result<Vec<_>>>()?;
        sql = format!("{sql} ORDER BY {}", order.join(", "));
    }
    Ok(sql)
}

fn refused_filter(line: u32) -> DbError {
    let mut error = DbError::new(
        ErrorKind::ReadOnly,
        "A filter is one condition: it cannot hold another statement or a command that writes",
    );
    error.hint = Some("Write a column named like a command in brackets.".into());
    error.line = Some(line);
    error
}

/// The rows matching `filter`, on a connection of their own.
pub(super) async fn read(
    link: &mut Link,
    table: &TableRef,
    filter: &str,
    limit: usize,
) -> Result<(TableData, Shape)> {
    // The filter is typed SQL, and the server has no read-only transaction to
    // stop it: it is checked here, and what it did is rolled back anyway.
    tsql::is_condition(filter).map_err(refused_filter)?;
    let work = async {
        link.run(SETTINGS).await?;
        let shape = describe(link, table).await?;
        let sql = query(&shape, table, filter, limit)?;
        link.run("BEGIN TRANSACTION").await?;
        let found = rows(link, &sql).await;
        // Closing the connection undoes it too, so this error matters less.
        let undone = link.run("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
        let found = found?;
        undone?;
        Ok::<_, DbError>((shape, found))
    };
    let (shape, found) = tokio::time::timeout(READ_TIMEOUT, work)
        .await
        .map_err(|_| DbError::new(ErrorKind::Cancelled, "Query cancelled"))??;

    let truncated = found.len() > limit;
    let mut clipped = Vec::new();
    let rows = found
        .into_iter()
        .take(limit)
        .enumerate()
        .map(|(r, row)| {
            row.into_iter()
                .enumerate()
                .map(|(c, value)| {
                    value.map(|value| {
                        let (value, cut) = clip(&value);
                        if cut {
                            clipped.push((r, c));
                        }
                        value
                    })
                })
                .collect()
        })
        .collect();
    let data = TableData {
        columns: shape
            .columns
            .iter()
            .map(|c| Column {
                name: c.name.clone(),
                data_type: c.data_type.clone(),
                nullable: c.nullable,
                generated: c.generated,
            })
            .collect(),
        primary_key: shape.primary_key.clone(),
        rows,
        clipped,
        truncated,
    };
    Ok((data, shape))
}

/// Refuses text the column's code page cannot hold, which the server would turn
/// into question marks without an error.
async fn check_code_pages(link: &mut Link, shape: &Shape, changes: &[Change]) -> Result<()> {
    let values = changes.iter().flat_map(|change| match change {
        Change::Insert { values } | Change::Update { values, .. } => values.as_slice(),
        Change::Delete { .. } => &[],
    });
    for value in values {
        let column = field(shape, &value.column)?;
        let (Kind::CodePage, Some(text), Some(collation)) =
            (column.kind, &value.value, &column.collation)
        else {
            continue;
        };
        if text.is_ascii() {
            continue;
        }
        // The name comes from the catalog, and is one word.
        if !collation
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Err(changed_table());
        }
        let typed = string(text, true);
        let sql = format!(
            "SELECT IIF(CONVERT(nvarchar(max), CONVERT(varchar(max), {typed} COLLATE {collation})) \
             {BINARY} = {typed}, 1, 0)"
        );
        let found = rows(link, &sql).await?;
        if found.first().and_then(|row| row[0].as_deref()) != Some("1") {
            return Err(
                DbError::other("{0} cannot hold some of these characters").arg(column.name.clone())
            );
        }
    }
    Ok(())
}

fn row_gone(sql: &str) -> DbError {
    let mut error = DbError::other(
        "A row was changed or removed by someone else, so nothing was applied. Reload the table.",
    );
    error.detail = Some(sql.to_owned());
    error
}

async fn run_one(link: &mut Link, sql: &str) -> Result<()> {
    // Both are those of the statement, whatever its triggers did.
    let found = rows(link, &format!("{sql}\nSELECT @@ROWCOUNT, @@TRANCOUNT"))
        .await
        .map_err(|mut error| {
            error.detail = Some(sql.to_owned());
            error.line = None;
            error
        })?;
    // The last result: a trigger may return some of its own.
    let last = found.last().map(Vec::as_slice).unwrap_or_default();
    let read = |at: usize| last.get(at).and_then(Option::as_deref);
    if read(1) != Some("1") {
        let mut error = DbError::other(
            "A trigger ended the transaction, so some changes may have been applied. Reload the table.",
        );
        error.detail = Some(sql.to_owned());
        return Err(error);
    }
    if read(0) != Some("1") {
        return Err(row_gone(sql));
    }
    Ok(())
}

/// Runs the statements of `changes` in one transaction, on a connection of their own.
pub(super) async fn apply(
    link: &mut Link,
    table: &TableRef,
    reviewed: &Shape,
    changes: &[Change],
    sent: ScriptSink<'_>,
) -> Result<()> {
    let script = statements(reviewed, table, changes)?;
    link.run(SETTINGS).await?;
    link.run("BEGIN TRANSACTION").await?;
    let result = async {
        // Holds a lock on the table until the end, so that it cannot be altered.
        let held = format!(
            "SELECT TOP (1) 1 FROM {} WITH (UPDLOCK, HOLDLOCK)",
            qualified(table)?
        );
        link.run(&held).await?;
        let shape = describe(link, table).await?;
        check_keys(&shape.primary_key, changes)?;
        if shape != *reviewed {
            return Err(changed_table());
        }
        check_code_pages(link, &shape, changes).await?;
        sent(&script.join("\n"));
        for sql in &script {
            run_one(link, sql).await?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        // The error that matters is the one above; closing rolls back as well.
        let _ = link.run("IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION").await;
        return result;
    }
    link.run("COMMIT TRANSACTION").await.map_err(|mut error| {
        if error.kind == ErrorKind::Connection {
            error.hint = Some("Reload the table to check whether the changes were applied.".into());
        }
        error
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, data_type: &str) -> Field {
        Field {
            name: name.into(),
            data_type: data_type.into(),
            kind: kind_of(data_type),
            nullable: true,
            generated: false,
            collation: None,
        }
    }

    fn shape(columns: &[(&str, &str)]) -> Shape {
        Shape {
            columns: columns.iter().map(|(n, t)| column(n, t)).collect(),
            primary_key: vec![columns[0].0.into()],
        }
    }

    fn table() -> TableRef {
        TableRef {
            database: "shop_dev".into(),
            schema: "dbo".into(),
            name: "orders".into(),
        }
    }

    fn value(column: &str, value: Option<&str>) -> ColumnValue {
        ColumnValue {
            column: column.into(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn doubles_closing_brackets_in_identifiers() {
        // Act
        let quoted = identifier("a]; DROP TABLE x; --").unwrap();

        // Assert
        assert_eq!(quoted, "[a]]; DROP TABLE x; --]");
    }

    #[test]
    fn doubles_quotes_in_values() {
        // Act
        let quoted = string("' OR 1 = 1 --", true);

        // Assert
        assert_eq!(quoted, "N''' OR 1 = 1 --'");
    }

    #[test]
    fn splits_a_string_at_a_backslash_before_a_line_break() {
        // Act
        let quoted = string("a\\\nb", true);

        // Assert
        assert_eq!(quoted, "CAST('' AS nvarchar(max)) + N'a\\' + N'\nb'");
    }

    #[test]
    fn refuses_text_for_a_number() {
        // Act
        let result = literal(&column("n", "int"), Some("1 OR 1"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_an_empty_date() {
        // Act
        let result = literal(&column("d", "datetime"), Some(""));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_more_than_a_unique_identifier() {
        // Act
        let result = literal(
            &column("g", "uniqueidentifier"),
            Some("6F9619FF-8B86-D011-B42D-00C04FC964FFxx"),
        );

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_binary_data_that_is_not_hexadecimal() {
        // Act
        let result = literal(&column("b", "varbinary"), Some("0x0; DROP TABLE x"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_delete_without_a_key() {
        // Arrange
        let change = Change::Delete {
            key: vec![],
            old: vec![],
        };

        // Act
        let result = statements(&shape(&[("id", "int")]), &table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_to_write_a_generated_column() {
        // Arrange
        let mut shape = shape(&[("id", "int")]);
        shape.columns[0].generated = true;
        let change = Change::Insert {
            values: vec![value("id", Some("1"))],
        };

        // Act
        let result = statements(&shape, &table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn compares_the_old_text_code_by_code_and_length() {
        // Arrange
        let change = Change::Update {
            key: vec![value("id", Some("1"))],
            values: vec![value("name", Some("b"))],
            old: vec![value("name", Some("a"))],
        };
        let shape = shape(&[("id", "int"), ("name", "nvarchar")]);

        // Act
        let sql = statements(&shape, &table(), &[change]).unwrap();

        // Assert
        assert_eq!(
            sql,
            [
                "UPDATE [dbo].[orders] SET [name] = N'b' WHERE [id] = 1 AND \
              CONVERT(nvarchar(max), [name]) COLLATE Latin1_General_BIN2 = N'a' AND \
              DATALENGTH(CONVERT(nvarchar(max), [name])) = DATALENGTH(N'a');"
            ]
        );
    }

    #[test]
    fn inserts_defaults_when_no_value_was_typed() {
        // Act
        let sql = statements(
            &shape(&[("id", "int")]),
            &table(),
            &[Change::Insert { values: vec![] }],
        )
        .unwrap();

        // Assert
        assert_eq!(sql, ["INSERT INTO [dbo].[orders] DEFAULT VALUES;"]);
    }

    #[test]
    fn orders_deletes_before_updates_and_inserts() {
        // Arrange
        let key = vec![value("id", Some("1"))];
        let changes = [
            Change::Insert { values: vec![] },
            Change::Update {
                old: vec![],
                key: key.clone(),
                values: vec![value("id", Some("2"))],
            },
            Change::Delete { key, old: vec![] },
        ];

        // Act
        let sql = statements(&shape(&[("id", "int")]), &table(), &changes).unwrap();

        // Assert
        let commands: Vec<&str> = sql.iter().map(|s| &s[..6]).collect();
        assert_eq!(commands, ["DELETE", "UPDATE", "INSERT"]);
    }
}
