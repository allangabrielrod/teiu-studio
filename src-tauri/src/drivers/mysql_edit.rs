//! The table editor for MySQL. What is reviewed is what runs, so the values are
//! written into the SQL as literals of each column's type, which is why the columns
//! of a table are remembered from the load to the review and the apply.

use std::collections::HashMap;

use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row, Value};

use super::mysql::{QUOTED_NAMES, check_single, db_error, plain_strings};
use super::postgres::{MAX_CELL_CHARS, clip};
use super::{
    Change, Column, ColumnValue, DbError, ErrorKind, Result, ScriptSink, TableData, TableRef,
};
use crate::import::Statement;
use crate::mysql_script;

/// How a column's values are read and written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Number,
    /// Its text does not say the exact value, so it is compared as text.
    Float,
    /// Shown and typed in hexadecimal.
    Binary,
    /// Shown and typed in hexadecimal, stored as a number.
    Bit,
    /// Character data, which the server cuts without converting it first.
    Text,
    /// Dates, JSON and everything else read through its text.
    Other,
}

fn kind_of(data_type: &str) -> Kind {
    match data_type.to_ascii_lowercase().as_str() {
        "tinyint" | "smallint" | "mediumint" | "int" | "bigint" | "decimal" | "double" => {
            Kind::Number
        }
        "float" => Kind::Float,
        "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob" | "vector"
        | "geometry" | "point" | "linestring" | "polygon" | "multipoint" | "multilinestring"
        | "multipolygon" | "geomcollection" | "geometrycollection" => Kind::Binary,
        "bit" => Kind::Bit,
        "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" | "enum" | "set" => {
            Kind::Text
        }
        _ => Kind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    name: String,
    data_type: String,
    kind: Kind,
    nullable: bool,
    generated: bool,
}

/// What the statements of a table depend on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shape {
    columns: Vec<Field>,
    /// In key order.
    primary_key: Vec<String>,
    engine: String,
    /// Whether the storage engine can undo a change.
    transactional: bool,
}

impl Shape {
    pub(super) fn engine(&self) -> &str {
        &self.engine
    }

    pub(super) fn transactional(&self) -> bool {
        self.transactional
    }

    /// The column as the table writes it; MySQL ignores the case of the name.
    pub(super) fn column_name(&self, name: &str) -> Option<&str> {
        self.columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .map(|c| c.name.as_str())
    }

    /// The literal of a value read from a file. `true` and `false` are taken by
    /// the types MySQL gives a boolean.
    pub(super) fn import_literal(&self, name: &str, value: Option<&str>) -> Result<String> {
        let column = self
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
            .ok_or_else(changed_table)?;
        let boolean = match value {
            Some("true") => Some(1),
            Some("false") => Some(0),
            _ => None,
        };
        match (column.data_type.as_str(), boolean) {
            ("tinyint(1)" | "bit(1)", Some(n)) => Ok(n.to_string()),
            _ => literal(column, value),
        }
    }
}

struct Known {
    loaded: Shape,
    /// What the SQL last shown for review was written from.
    reviewed: Option<Shape>,
}

/// The tables loaded by this session.
#[derive(Default)]
pub(super) struct Shapes(std::sync::Mutex<HashMap<(String, String), Known>>);

impl Shapes {
    fn with<T>(&self, table: &TableRef, read: impl FnOnce(&mut Known) -> T) -> Result<T> {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = (table.schema.clone(), table.name.clone());
        tables.get_mut(&key).map(read).ok_or_else(changed_table)
    }

    pub(super) fn remember(&self, table: &TableRef, loaded: Shape) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let key = (table.schema.clone(), table.name.clone());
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
    Ok(format!("`{}`", name.replace('`', "``")))
}

fn qualified(table: &TableRef) -> Result<String> {
    Ok(format!(
        "{}.{}",
        identifier(&table.schema)?,
        identifier(&table.name)?
    ))
}

/// A string literal. The session reads a backslash as an escape.
fn string(value: &str) -> String {
    format!(
        "'{}'",
        value
            .replace('\\', "\\\\")
            .replace('\'', "''")
            .replace('\0', "\\0")
    )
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

/// The digits of a value written `0x…`.
fn hex<'a>(field: &Field, value: &'a str) -> Result<&'a str> {
    value
        .strip_prefix("0x")
        .filter(|d| d.len() % 2 == 0 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            DbError::other("{0} takes hexadecimal, such as 0x0A1B").arg(field.name.clone())
        })
}

fn literal(field: &Field, value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    Ok(match field.kind {
        Kind::Binary => format!("X'{}'", hex(field, value)?),
        Kind::Bit => u64::from_str_radix(hex(field, value)?, 16)
            .map_err(|_| {
                DbError::other("{0} takes hexadecimal, such as 0x0A1B").arg(field.name.clone())
            })?
            .to_string(),
        Kind::Number | Kind::Float if is_number(value) => value.to_owned(),
        _ => string(value),
    })
}

fn field<'a>(shape: &'a Shape, name: &str) -> Result<&'a Field> {
    shape
        .columns
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(changed_table)
}

/// The column's value as text in bytes, which no collation can call equal to another.
fn bytes_of_text(column: &str) -> String {
    format!("CAST(CAST({column} AS CHAR) AS BINARY)")
}

/// The condition that finds one row by its primary key.
fn key_condition(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    let name = identifier(&column.name)?;
    let Some(text) = value.value.as_deref() else {
        return Err(whole_key());
    };
    Ok(match column.kind {
        Kind::Float => format!(
            "{} = CAST({} AS BINARY)",
            bytes_of_text(&name),
            string(text)
        ),
        // Quoted, the server would compare it as a float or read it as 0.
        Kind::Number if !is_number(text) => return Err(whole_key()),
        _ => format!("{name} = {}", literal(column, Some(text))?),
    })
}

/// The condition that the column still holds what was loaded.
fn held_condition(shape: &Shape, value: &ColumnValue) -> Result<String> {
    let column = field(shape, &value.column)?;
    let name = identifier(&column.name)?;
    let Some(text) = value.value.as_deref() else {
        return Ok(format!("{name} IS NULL"));
    };
    Ok(match column.kind {
        Kind::Binary => format!(
            "CAST({name} AS BINARY) <=> {}",
            literal(column, Some(text))?
        ),
        Kind::Bit => format!("{name} <=> {}", literal(column, Some(text))?),
        _ => format!(
            "{} <=> CAST({} AS BINARY)",
            bytes_of_text(&name),
            string(text)
        ),
    })
}

fn whole_key() -> DbError {
    DbError::other("A row needs its whole primary key")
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
    for value in old
        .iter()
        .filter(|o| key.iter().all(|k| k.column != o.column))
    {
        parts.push(held_condition(shape, value)?);
    }
    Ok(parts.join(" AND "))
}

fn assignment(shape: &Shape, value: &ColumnValue) -> Result<(String, String)> {
    let column = field(shape, &value.column)?;
    Ok((
        identifier(&column.name)?,
        literal(column, value.value.as_deref())?,
    ))
}

/// A statement and, for one that changes a row, the query that finds that row.
struct Written {
    sql: String,
    target: Option<String>,
}

fn written(shape: &Shape, table: &str, change: &Change) -> Result<Written> {
    let target = |filter: &str| Some(format!("SELECT 1 FROM {table} WHERE {filter} FOR UPDATE"));
    Ok(match change {
        Change::Delete { key, old } => {
            let filter = unchanged_row(shape, key, old)?;
            Written {
                sql: format!("DELETE FROM {table} WHERE {filter};"),
                target: target(&filter),
            }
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
            Written {
                sql: format!("UPDATE {table} SET {} WHERE {filter};", set.join(", ")),
                target: target(&filter),
            }
        }
        Change::Insert { values } => {
            let (columns, literals): (Vec<_>, Vec<_>) = values
                .iter()
                .map(|v| assignment(shape, v))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .unzip();
            Written {
                sql: format!(
                    "INSERT INTO {table} ({}) VALUES ({});",
                    columns.join(", "),
                    literals.join(", ")
                ),
                target: None,
            }
        }
    })
}

/// One statement per change: deletes first and inserts last, so a removed row
/// frees its unique values for the others.
fn all_written(shape: &Shape, table: &TableRef, changes: &[Change]) -> Result<Vec<Written>> {
    if !shape.transactional {
        return Err(DbError::other(
            "This table uses the {0} engine, which cannot undo changes, so it cannot be edited here",
        )
        .arg(shape.engine.clone()));
    }
    let table = qualified(table)?;
    let mut ordered: Vec<&Change> = changes.iter().collect();
    ordered.sort_by_key(|change| match change {
        Change::Delete { .. } => 0,
        Change::Update { .. } => 1,
        Change::Insert { .. } => 2,
    });
    ordered.iter().map(|c| written(shape, &table, c)).collect()
}

pub(super) fn statements(
    shape: &Shape,
    table: &TableRef,
    changes: &[Change],
) -> Result<Vec<String>> {
    let written = all_written(shape, table, changes)?;
    Ok(written.into_iter().map(|w| w.sql).collect())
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

async fn run(conn: &mut Conn, sql: &str) -> Result<()> {
    conn.query_drop(sql).await.map_err(db_error)
}

/// A catalog value as text; the server calls some of these binary.
fn catalog_text(row: &Row, at: usize) -> String {
    match row.as_ref(at) {
        Some(Value::Bytes(raw)) => String::from_utf8_lossy(raw).into_owned(),
        Some(Value::NULL) | None => String::new(),
        Some(other) => other.as_sql(true),
    }
}

pub(super) async fn describe(conn: &mut Conn, table: &TableRef) -> Result<Shape> {
    let names = (table.schema.as_str(), table.name.as_str());
    let found: Option<Row> = conn
        .exec_first(
            "SELECT t.engine, e.transactions FROM information_schema.tables t \
             LEFT JOIN information_schema.engines e ON e.engine = t.engine \
             WHERE t.table_schema = ? AND t.table_name = ? AND t.table_type = 'BASE TABLE'",
            names,
        )
        .await
        .map_err(db_error)?;
    let found = found.ok_or_else(|| DbError::other("Table not found"))?;
    let columns: Vec<Row> = conn
        .exec(
            "SELECT column_name, column_type, data_type, is_nullable, \
                    COALESCE(generation_expression, '') <> '' \
             FROM information_schema.columns \
             WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position",
            names,
        )
        .await
        .map_err(db_error)?;
    let primary_key: Vec<Row> = conn
        .exec(
            "SELECT column_name FROM information_schema.statistics \
             WHERE table_schema = ? AND table_name = ? AND index_name = 'PRIMARY' \
             ORDER BY seq_in_index",
            names,
        )
        .await
        .map_err(db_error)?;
    Ok(Shape {
        columns: columns
            .iter()
            .map(|row| Field {
                name: catalog_text(row, 0),
                data_type: catalog_text(row, 1),
                kind: kind_of(&catalog_text(row, 2)),
                nullable: catalog_text(row, 3) == "YES",
                generated: catalog_text(row, 4) == "1",
            })
            .collect(),
        primary_key: primary_key.iter().map(|row| catalog_text(row, 0)).collect(),
        engine: catalog_text(&found, 0),
        transactional: catalog_text(&found, 1) == "YES",
    })
}

/// The column as the text the editor shows, cut by the server just past what is
/// sent on, so that a huge value is neither transferred nor turned into NULL.
fn selected(column: &Field) -> Result<String> {
    let name = identifier(&column.name)?;
    let most = MAX_CELL_CHARS + 1;
    Ok(match column.kind {
        Kind::Binary => format!(
            "CONCAT('0x', HEX(LEFT(CAST({name} AS BINARY), {})))",
            MAX_CELL_CHARS / 2 + 1
        ),
        Kind::Bit => {
            format!("CONCAT('0x', IF(LENGTH(HEX({name} + 0)) % 2, '0', ''), HEX({name} + 0))")
        }
        Kind::Text => format!("LEFT({name}, {most})"),
        _ => format!("LEFT(CAST({name} AS CHAR), {most})"),
    })
}

/// The rows matching `filter`, on a connection of their own.
pub(super) async fn read(
    conn: &mut Conn,
    table: &TableRef,
    filter: &str,
    limit: usize,
) -> Result<(TableData, Shape)> {
    run(conn, "SET NAMES utf8mb4").await?;
    // So that the check below reads quotes as the server does.
    plain_strings(conn, QUOTED_NAMES).await?;
    run(conn, "SET SESSION lock_wait_timeout = 10").await?;
    // Not every server has this limit; the read goes on without it.
    let _ = conn
        .query_drop("SET SESSION max_execution_time = 30000")
        .await;
    // The filter is typed SQL: it is read as one statement that cannot write.
    run(conn, "SET SESSION TRANSACTION READ ONLY").await?;
    run(conn, "START TRANSACTION READ ONLY").await?;
    let shape = describe(conn, table).await?;
    let from = qualified(table)?;
    let columns = shape
        .columns
        .iter()
        .map(selected)
        .collect::<Result<Vec<_>>>()?;
    let mut sql = format!("SELECT {} FROM {from}", columns.join(", "));
    if !filter.trim().is_empty() {
        // On its own lines, so a trailing comment cannot swallow the rest.
        sql = format!("{sql} WHERE (\n{filter}\n)");
    }
    if !shape.primary_key.is_empty() {
        // Qualified, to sort by the column and not by its text.
        let order = shape
            .primary_key
            .iter()
            .map(|c| Ok(format!("{from}.{}", identifier(c)?)))
            .collect::<Result<Vec<_>>>()?;
        sql = format!("{sql} ORDER BY {}", order.join(", "));
    }
    sql = format!("{sql} LIMIT {}", limit + 1);
    // Writing a file on the server is not stopped by the transaction.
    if !mysql_script::reads_only(&sql) {
        return Err(DbError::new(
            ErrorKind::ReadOnly,
            "A filter cannot write a file or hold an executable comment",
        ));
    }
    let statement = Statement { sql, line: 1 };
    // The server takes one statement only here, whatever the filter holds.
    check_single(conn, &statement).await?;
    let found: Vec<Row> = conn.query(&statement.sql).await.map_err(db_error)?;

    let mut clipped = Vec::new();
    let rows = found
        .iter()
        .take(limit)
        .enumerate()
        .map(|(r, row)| {
            (0..shape.columns.len())
                .map(|c| match row.as_ref(c) {
                    Some(Value::NULL) | None => None,
                    Some(_) => {
                        let (value, cut) = clip(&catalog_text(row, c));
                        if cut {
                            clipped.push((r, c));
                        }
                        Some(value)
                    }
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
        truncated: found.len() > limit,
    };
    Ok((data, shape))
}

fn row_gone(sql: &str) -> DbError {
    let mut error = DbError::other(
        "A row was changed or removed by someone else, so nothing was applied. Reload the table.",
    );
    error.detail = Some(sql.to_owned());
    error
}

async fn run_one(conn: &mut Conn, written: &Written) -> Result<()> {
    let failed = |error| {
        let mut error = db_error(error);
        error.detail = Some(written.sql.clone());
        error
    };
    // An update that leaves a row as it was counts no row, so the row is looked
    // for first, and locked until the end.
    if let Some(target) = &written.target {
        let found: Vec<Row> = conn.query(target).await.map_err(failed)?;
        if found.len() != 1 {
            return Err(row_gone(&written.sql));
        }
    }
    conn.query_drop(&written.sql).await.map_err(failed)?;
    let affected = conn.affected_rows();
    let update = written.sql.starts_with("UPDATE");
    if affected > 1 || (affected == 0 && !update) {
        return Err(row_gone(&written.sql));
    }
    Ok(())
}

/// Runs the statements of `changes` in one transaction, on a connection of their own.
pub(super) async fn apply(
    conn: &mut Conn,
    table: &TableRef,
    reviewed: &Shape,
    changes: &[Change],
    sent: ScriptSink<'_>,
) -> Result<()> {
    let written = all_written(reviewed, table, changes)?;
    run(conn, "SET NAMES utf8mb4").await?;
    // A value that does not fit is an error, never cut or turned into another.
    run(
        conn,
        "SET SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode, ''), 'STRICT_ALL_TABLES')",
    )
    .await?;
    // Fail instead of waiting forever on what another transaction holds.
    run(
        conn,
        "SET SESSION innodb_lock_wait_timeout = 10, SESSION lock_wait_timeout = 10",
    )
    .await?;
    run(conn, "START TRANSACTION").await?;
    let result = async {
        // Held until the end, so that the table cannot be altered meanwhile.
        run(
            conn,
            &format!("SELECT 1 FROM {} LIMIT 0", qualified(table)?),
        )
        .await?;
        let shape = describe(conn, table).await?;
        check_keys(&shape.primary_key, changes)?;
        if shape != *reviewed {
            return Err(changed_table());
        }
        let script: Vec<&str> = written.iter().map(|w| w.sql.as_str()).collect();
        sent(&script.join("\n"));
        for statement in &written {
            run_one(conn, statement).await?;
        }
        Ok(())
    }
    .await;
    if result.is_err() {
        // The error that matters is the one above; closing rolls back as well.
        let _ = conn.query_drop("ROLLBACK").await;
        return result;
    }
    conn.query_drop("COMMIT").await.map_err(|e| {
        let mut error = db_error(e);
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
        }
    }

    fn shape(columns: &[(&str, &str)]) -> Shape {
        Shape {
            columns: columns.iter().map(|(n, t)| column(n, t)).collect(),
            primary_key: vec![columns[0].0.into()],
            engine: "InnoDB".into(),
            transactional: true,
        }
    }

    fn table() -> TableRef {
        TableRef {
            database: "shop_dev".into(),
            schema: "shop_dev".into(),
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
    fn doubles_backquotes_in_identifiers() {
        // Act
        let quoted = identifier("a`; DROP TABLE x; --").unwrap();

        // Assert
        assert_eq!(quoted, "`a``; DROP TABLE x; --`");
    }

    #[test]
    fn escapes_quotes_and_backslashes_in_values() {
        // Act
        let quoted = string("\\' OR 1");

        // Assert
        assert_eq!(quoted, "'\\\\'' OR 1'");
    }

    #[test]
    fn writes_a_number_without_quotes() {
        // Act
        let sql = literal(&column("id", "bigint"), Some("9007199254740993")).unwrap();

        // Assert
        assert_eq!(sql, "9007199254740993");
    }

    #[test]
    fn quotes_what_is_not_a_number_for_the_server_to_refuse() {
        // Act
        let sql = literal(&column("n", "int"), Some("1 OR 1")).unwrap();

        // Assert
        assert_eq!(sql, "'1 OR 1'");
    }

    #[test]
    fn writes_binary_data_as_a_hexadecimal_literal() {
        // Act
        let sql = literal(&column("b", "blob"), Some("0x00ff")).unwrap();

        // Assert
        assert_eq!(sql, "X'00ff'");
    }

    #[test]
    fn refuses_binary_data_that_is_not_hexadecimal() {
        // Act
        let result = literal(&column("b", "blob"), Some("0x0'); --"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn writes_bits_as_their_number() {
        // Act
        let sql = literal(&column("b", "bit"), Some("0x0101")).unwrap();

        // Assert
        assert_eq!(sql, "257");
    }

    #[test]
    fn refuses_a_key_that_is_not_a_number_on_a_number_column() {
        // Arrange
        let change = Change::Delete {
            key: vec![value("id", Some("a"))],
            old: vec![],
        };

        // Act
        let result = statements(&shape(&[("id", "int")]), &table(), &[change]);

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
    fn refuses_a_column_the_table_does_not_have() {
        // Arrange
        let change = Change::Insert {
            values: vec![value("nope", Some("1"))],
        };

        // Act
        let result = statements(&shape(&[("id", "int")]), &table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn compares_the_old_text_byte_by_byte() {
        // Arrange
        let change = Change::Update {
            key: vec![value("id", Some("1"))],
            values: vec![value("name", Some("b"))],
            old: vec![value("name", Some("a"))],
        };
        let shape = shape(&[("id", "int"), ("name", "varchar")]);

        // Act
        let sql = statements(&shape, &table(), &[change]).unwrap();

        // Assert
        assert_eq!(
            sql,
            [
                "UPDATE `shop_dev`.`orders` SET `name` = 'b' WHERE `id` = 1 AND \
              CAST(CAST(`name` AS CHAR) AS BINARY) <=> CAST('a' AS BINARY);"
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
        assert_eq!(sql, ["INSERT INTO `shop_dev`.`orders` () VALUES ();"]);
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
