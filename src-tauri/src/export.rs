//! Writes query results and tables as CSV, JSON or SQL inserts.
//!
//! Values are the server's text, so nothing is rounded on the way out.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use tokio::sync::watch;

use crate::drivers::documents::{CollectionRef, FindQuery};
use crate::drivers::oracle_export::result_literal;
use crate::drivers::postgres::qualified_name;
use crate::drivers::{DbError, Engine, ErrorKind, ReadItem, Result, Session, WrittenRow};

/// The table that inserts go into when the rows come from a query.
const QUERY_TABLE: &str = "exported_rows";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Csv,
    Json,
    Sql,
}

impl Format {
    pub fn extension(self, engine: Engine) -> &'static str {
        match self {
            Format::Sql if engine == Engine::Cassandra => "cql",
            Format::Csv => "csv",
            Format::Json => "json",
            Format::Sql => "sql",
        }
    }

    pub fn label(self, engine: Engine) -> &'static str {
        match self {
            Format::Sql if engine == Engine::Cassandra => "CQL",
            Format::Csv => "CSV",
            Format::Json => "JSON",
            Format::Sql => "SQL",
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub format: Format,
    pub column_names: bool,
    /// CSV only: keeps spreadsheets from reading a value as a formula.
    pub guard_formulas: bool,
    /// Whose SQL the inserts are written in. Set from the connection, never by
    /// the interface.
    #[serde(skip)]
    pub engine: Engine,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportSource {
    /// Rows the interface already holds. The query is not run again.
    Results {
        name: String,
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
        /// Positions of the columns that hold binary data as hexadecimal text.
        #[serde(default)]
        binary: Vec<usize>,
        /// Oracle's type of each column.
        #[serde(default)]
        types: Vec<String>,
    },
    /// Every row of a table or view, read from the server.
    Table { schema: String, table: String },
    /// The documents of a collection that match a find, read from the server.
    Documents {
        collection: CollectionRef,
        query: FindQuery,
    },
}

impl ExportSource {
    /// The name the save dialog starts with.
    pub fn file_name(&self, format: Format, engine: Engine) -> String {
        let name = match self {
            ExportSource::Results { name, .. } => name.strip_suffix(".sql").unwrap_or(name),
            ExportSource::Table { table, .. } => table,
            ExportSource::Documents { collection, .. } => &collection.name,
        };
        format!("{}.{}", safe_name(name), format.extension(engine))
    }
}

/// `name` without the characters a file system refuses.
fn safe_name(name: &str) -> String {
    name.replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_")
}

/// The name the save dialog of a diagram starts with.
pub fn png_file_name(name: &str) -> String {
    format!("{}.png", safe_name(name))
}

/// Writes a PNG made by the interface. Nothing but a PNG is accepted.
pub fn write_png(path: &Path, png: &[u8]) -> Result<()> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(DbError::other("This is not a PNG image"));
    }
    let part = PartFile::beside(path);
    fs::write(&part.0, png).map_err(io_error)?;
    fs::rename(&part.0, path).map_err(io_error)
}

fn io_error(error: io::Error) -> DbError {
    DbError::new(ErrorKind::Other, "Could not write the file: {0}").arg(error)
}

/// A CSV field. As in PostgreSQL's `COPY`, NULL is an empty field and empty
/// text is `""`.
fn csv_field(value: Option<&str>, guard_formulas: bool) -> String {
    let Some(value) = value else {
        return String::new();
    };
    // Spreadsheets run text that starts like this. Numbers such as -5 are safe.
    let formula = value.starts_with(['=', '+', '-', '@', '\t', '\r', '\n', '＝', '＋', '－', '＠'])
        && value.parse::<f64>().is_err();
    let value = if guard_formulas && formula {
        format!("'{value}")
    } else {
        value.to_owned()
    };
    if value.is_empty() || value.contains([',', '"', '\r', '\n']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

fn json_value(value: Option<&str>) -> String {
    value.map_or_else(|| "null".into(), |v| serde_json::Value::from(v).to_string())
}

/// Repeated column names would overwrite each other in a JSON object.
fn unique_names(names: &[String]) -> Vec<String> {
    let mut unique: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let mut candidate = name.clone();
        let mut number = 1;
        while unique.contains(&candidate) || (number > 1 && names.contains(&candidate)) {
            number += 1;
            candidate = format!("{name}_{number}");
        }
        unique.push(candidate);
    }
    unique
}

fn sql_identifier(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn sql_literal(value: Option<&str>) -> String {
    match value {
        None => "NULL".into(),
        // An E'' string reads the same whatever `standard_conforming_strings` says.
        Some(v) if v.contains('\\') => {
            format!("E'{}'", v.replace('\\', "\\\\").replace('\'', "''"))
        }
        Some(v) => format!("'{}'", v.replace('\'', "''")),
    }
}

fn mysql_identifier(name: &str) -> String {
    format!("`{}`", name.replace('`', "``"))
}

/// A value that reads the same under any `sql_mode`. Text with a backslash or a
/// control character is written as its bytes, so nothing in it is ever escaped.
fn mysql_literal(value: Option<&str>) -> String {
    match value {
        None => "NULL".into(),
        Some(v) if v.contains(|c: char| c == '\\' || c.is_control()) => {
            let hex: String = v.bytes().map(|byte| format!("{byte:02X}")).collect();
            format!("_utf8mb4 X'{hex}'")
        }
        Some(v) => format!("'{}'", v.replace('\'', "''")),
    }
}

/// A binary value, which arrives as `0x…`.
fn mysql_binary(value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    value
        .strip_prefix("0x")
        .filter(|hex| hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|hex| format!("X'{hex}'"))
        .ok_or_else(|| {
            DbError::new(
                ErrorKind::Other,
                "A binary value of this result was cut. To export it whole, choose the table as the source",
            )
        })
}

/// Rows of a SQL Server script between two `GO` lines, so that no batch grows
/// past what the server compiles well.
const BATCH_ROWS: u64 = 1000;

fn mssql_identifier(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// A value that takes one line and reads as nothing but itself. Text with a line
/// break or another control character is written as its UTF-16 bytes, and so is
/// `$(`, which `sqlcmd` replaces even inside a string.
fn mssql_literal(value: Option<&str>) -> String {
    let unsafe_char = |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}');
    match value {
        None => "NULL".into(),
        Some(v) if v.contains(unsafe_char) || v.contains("$(") => {
            let hex: String = v
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .map(|byte| format!("{byte:02X}"))
                .collect();
            format!("CAST(0x{hex} AS nvarchar(max))")
        }
        Some(v) => format!("N'{}'", v.replace('\'', "''")),
    }
}

/// A binary value, which arrives as `0x…`, the way SQL Server writes it too.
fn mssql_binary(value: Option<&str>) -> Result<String> {
    mysql_binary(value)?;
    Ok(value.unwrap_or("NULL").to_owned())
}

/// Writes one result, row by row.
pub struct Exporter<W: Write> {
    out: W,
    options: ExportOptions,
    /// The quoted table name of SQL inserts.
    target: String,
    /// What precedes the values of each row, set from the column names.
    keys: Vec<String>,
    insert: String,
    /// Positions of MySQL's binary columns.
    binary: Vec<usize>,
    /// Oracle's type of each column of a query result.
    types: Vec<String>,
    /// What closes the SQL file.
    footer: String,
    rows: u64,
}

impl<W: Write> Exporter<W> {
    pub fn new(out: W, options: ExportOptions, target: String) -> Self {
        Self {
            out,
            options,
            target,
            keys: Vec::new(),
            insert: String::new(),
            binary: Vec::new(),
            types: Vec::new(),
            footer: String::new(),
            rows: 0,
        }
    }

    pub fn columns(&mut self, names: &[String]) -> Result<()> {
        let named = self.options.column_names;
        match self.options.format {
            Format::Csv if named => {
                let guard = self.options.guard_formulas;
                let header: Vec<_> = names.iter().map(|n| csv_field(Some(n), guard)).collect();
                write!(self.out, "{}\r\n", header.join(",")).map_err(io_error)?;
            }
            Format::Csv => {}
            Format::Json => {
                if named {
                    self.keys = unique_names(names)
                        .iter()
                        .map(|n| json_value(Some(n)))
                        .collect();
                }
                write!(self.out, "[").map_err(io_error)?;
            }
            // Every row names its own columns: a null one is left out.
            Format::Sql if self.options.engine == Engine::Cassandra => {
                self.keys = names.iter().map(|n| sql_identifier(n)).collect();
            }
            Format::Sql => {
                let mut columns = String::new();
                if named {
                    if unique_names(names) != names {
                        return Err(DbError::new(
                            ErrorKind::Other,
                            "SQL inserts need columns with different names",
                        ));
                    }
                    let identifier = match self.options.engine {
                        Engine::Mysql => mysql_identifier,
                        Engine::SqlServer => mssql_identifier,
                        _ => sql_identifier,
                    };
                    let quoted: Vec<_> = names.iter().map(|n| identifier(n)).collect();
                    columns = format!(" ({})", quoted.join(", "));
                }
                self.insert = format!("INSERT INTO {}{columns} VALUES", self.target);
                if self.options.engine == Engine::Mysql {
                    // The file is UTF-8, whatever the client that replays it assumes.
                    writeln!(self.out, "SET NAMES utf8mb4;").map_err(io_error)?;
                }
                if self.options.engine == Engine::SqlServer {
                    // Otherwise `datetime` takes the day for the month in some languages.
                    writeln!(self.out, "SET DATEFORMAT ymd;").map_err(io_error)?;
                }
            }
        }
        Ok(())
    }

    /// Positions of the columns whose values are binary, for MySQL's and SQL
    /// Server's inserts.
    pub fn binary_columns(&mut self, columns: Vec<usize>) {
        self.binary = columns;
    }

    /// Oracle's type of each column of a query result, for its inserts.
    pub fn column_types(&mut self, types: Vec<String>) {
        self.types = types;
    }

    /// Checks Oracle's inserts of a whole table, after [`Exporter::columns`].
    pub fn oracle_table_settings(&mut self, needs_names: bool) -> Result<()> {
        if needs_names && !self.options.column_names {
            return Err(DbError::new(
                ErrorKind::Other,
                "Include column names to export a table with virtual or invisible columns",
            ));
        }
        Ok(())
    }

    /// A row of a table the driver wrote as SQL.
    pub fn written(&mut self, row: &WrittenRow) -> Result<()> {
        // A line break before each value of a long row, so no line grows long.
        let values = row.values.join(",\n  ");
        let insert = format!("{} ({values});", self.insert);
        match &row.setup {
            None => writeln!(self.out, "{insert}"),
            Some((declare, run)) => {
                writeln!(
                    self.out,
                    "DECLARE\n{declare}BEGIN\n{run}  {insert}\nEND;\n/"
                )
            }
        }
        .map_err(io_error)?;
        self.rows += 1;
        Ok(())
    }

    /// Prepares MySQL's inserts of a whole table, after [`Exporter::columns`].
    /// The replaying session keeps a 0 in an `AUTO_INCREMENT` column and, with
    /// `utc`, reads times as they were written; its settings are put back.
    pub fn table_settings(&mut self, utc: bool, needs_names: bool) -> Result<()> {
        if needs_names && !self.options.column_names {
            return Err(DbError::new(
                ErrorKind::Other,
                "Include column names to export a table with generated or invisible columns",
            ));
        }
        writeln!(
            self.out,
            "SET @teiu_sql_mode = @@sql_mode;\n\
             SET sql_mode = 'NO_AUTO_VALUE_ON_ZERO,STRICT_ALL_TABLES';"
        )
        .map_err(io_error)?;
        self.footer = "SET sql_mode = @teiu_sql_mode;\n".into();
        if utc {
            writeln!(
                self.out,
                "SET @teiu_time_zone = @@time_zone;\nSET time_zone = '+00:00';"
            )
            .map_err(io_error)?;
            self.footer =
                "SET sql_mode = @teiu_sql_mode;\nSET time_zone = @teiu_time_zone;\n".into();
        }
        Ok(())
    }

    /// Prepares SQL Server's inserts of a whole table, after
    /// [`Exporter::columns`].
    pub fn mssql_table_settings(&mut self, identity: bool, needs_names: bool) -> Result<()> {
        if needs_names && !self.options.column_names {
            return Err(DbError::new(
                ErrorKind::Other,
                "Include column names to export a table with identity or computed columns",
            ));
        }
        if identity {
            writeln!(self.out, "SET IDENTITY_INSERT {} ON;", self.target).map_err(io_error)?;
            self.footer = format!("SET IDENTITY_INSERT {} OFF;\n", self.target);
        }
        Ok(())
    }

    pub fn row(&mut self, cells: &[Option<String>]) -> Result<()> {
        let values = cells.iter().map(Option::as_deref);
        match self.options.format {
            Format::Csv => {
                let guard = self.options.guard_formulas;
                let fields: Vec<_> = values.map(|v| csv_field(v, guard)).collect();
                write!(self.out, "{}\r\n", fields.join(","))
            }
            Format::Json => {
                let separator = if self.rows == 0 { "" } else { "," };
                let body = if self.options.column_names {
                    let pairs: Vec<_> = self
                        .keys
                        .iter()
                        .zip(values)
                        .map(|(key, v)| format!("{key}: {}", json_value(v)))
                        .collect();
                    format!("{{{}}}", pairs.join(", "))
                } else {
                    let items: Vec<_> = values.map(json_value).collect();
                    format!("[{}]", items.join(", "))
                };
                write!(self.out, "{separator}\n  {body}")
            }
            // The values arrive as CQL literals. Writing a null would leave
            // a tombstone, so its column is left out.
            Format::Sql if self.options.engine == Engine::Cassandra => {
                let (columns, literals): (Vec<&str>, Vec<&str>) = self
                    .keys
                    .iter()
                    .zip(values)
                    .filter_map(|(name, v)| Some((name.as_str(), v?)))
                    .unzip();
                writeln!(
                    self.out,
                    "INSERT INTO {} ({}) VALUES ({});",
                    self.target,
                    columns.join(", "),
                    literals.join(", ")
                )
            }
            Format::Sql => {
                let literals = match self.options.engine {
                    Engine::Mysql => values
                        .enumerate()
                        .map(|(at, v)| {
                            if self.binary.contains(&at) {
                                mysql_binary(v)
                            } else {
                                Ok(mysql_literal(v))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?,
                    Engine::SqlServer => values
                        .enumerate()
                        .map(|(at, v)| {
                            if self.binary.contains(&at) {
                                mssql_binary(v)
                            } else {
                                Ok(mssql_literal(v))
                            }
                        })
                        .collect::<Result<Vec<_>>>()?,
                    Engine::Oracle => {
                        if self.types.len() != cells.len() {
                            return Err(DbError::other("Run the query again to export it as SQL"));
                        }
                        self.types
                            .iter()
                            .zip(values)
                            .map(|(data_type, v)| result_literal(data_type, v))
                            .collect::<Result<Vec<_>>>()?
                    }
                    _ => values.map(sql_literal).collect(),
                };
                if self.options.engine == Engine::SqlServer
                    && self.rows > 0
                    && self.rows.is_multiple_of(BATCH_ROWS)
                {
                    writeln!(self.out, "GO").map_err(io_error)?;
                }
                writeln!(self.out, "{} ({});", self.insert, literals.join(", "))
            }
        }
        .map_err(io_error)?;
        self.rows += 1;
        Ok(())
    }

    /// Closes the document and returns how many rows it holds.
    pub fn finish(mut self) -> Result<u64> {
        if self.options.format == Format::Json {
            writeln!(self.out, "\n]").map_err(io_error)?;
        }
        write!(self.out, "{}", self.footer).map_err(io_error)?;
        self.out.flush().map_err(io_error)?;
        Ok(self.rows)
    }
}

/// The file being written. It takes the chosen name only when complete, so a
/// failed or cancelled export leaves nothing and keeps a file it would replace.
pub(crate) struct PartFile(pub(crate) PathBuf);

impl PartFile {
    /// A name of its own in the directory of `path`.
    pub(crate) fn beside(path: &Path) -> Self {
        Self(path.with_file_name(format!(".teiu-{}.part", uuid::Uuid::new_v4())))
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        // Gone already when the export succeeded.
        let _ = fs::remove_file(&self.0);
    }
}

mod documents;

/// Writes documents already in hand to a new file at `path`.
pub fn write_documents(
    path: &Path,
    options: ExportOptions,
    found: &[mongodb::bson::Document],
) -> Result<u64> {
    let part = PartFile::beside(path);
    let out = BufWriter::new(File::create_new(&part.0).map_err(io_error)?);
    let rows = documents::write_found(out, options, found)?;
    fs::rename(&part.0, path).map_err(io_error)?;
    Ok(rows)
}

/// Writes `source` to `path` and returns the number of rows written.
pub async fn export(
    path: &Path,
    source: ExportSource,
    options: ExportOptions,
    session: Option<Arc<dyn Session>>,
    cancel: watch::Receiver<bool>,
) -> Result<u64> {
    let part = PartFile::beside(path);
    let out = BufWriter::new(File::create_new(&part.0).map_err(io_error)?);
    let cancelled = || DbError::new(ErrorKind::Cancelled, "Export cancelled");

    let rows = match source {
        ExportSource::Documents { collection, query } => {
            let session =
                session.ok_or_else(|| DbError::new(ErrorKind::Connection, "Not connected"))?;
            documents::write(
                out,
                options,
                session.as_ref(),
                &collection,
                &query,
                cancel.clone(),
            )
            .await?
        }
        ExportSource::Results {
            columns,
            rows,
            binary,
            types,
            ..
        } => {
            let mut exporter = Exporter::new(out, options, QUERY_TABLE.into());
            exporter.binary_columns(binary);
            exporter.column_types(types);
            exporter.columns(&columns)?;
            for row in &rows {
                if *cancel.borrow() {
                    return Err(cancelled());
                }
                exporter.row(row)?;
            }
            exporter.finish()?
        }
        ExportSource::Table { schema, table } => {
            let session =
                session.ok_or_else(|| DbError::new(ErrorKind::Connection, "Not connected"))?;
            let target = match options.engine {
                Engine::Mysql => {
                    format!("{}.{}", mysql_identifier(&schema), mysql_identifier(&table))
                }
                Engine::SqlServer => {
                    format!("{}.{}", mssql_identifier(&schema), mssql_identifier(&table))
                }
                _ => qualified_name(&schema, &table),
            };
            let mut exporter = Exporter::new(out, options, target);
            let mut sink = |data| match data {
                ReadItem::Columns(names) => exporter.columns(&names),
                ReadItem::Row(cells) => exporter.row(&cells),
                ReadItem::InsertColumns {
                    binary,
                    utc,
                    needs_names,
                    identity,
                } => {
                    exporter.binary_columns(binary);
                    match options.engine {
                        Engine::SqlServer => exporter.mssql_table_settings(identity, needs_names),
                        Engine::Oracle => exporter.oracle_table_settings(needs_names),
                        _ => exporter.table_settings(utc, needs_names),
                    }
                }
                ReadItem::Written(row) => exporter.written(&row),
            };
            if options.format == Format::Sql {
                session
                    .read_table_for_inserts(&schema, &table, &mut sink, cancel.clone())
                    .await?;
            } else {
                session
                    .read_table(&schema, &table, &mut sink, cancel.clone())
                    .await?;
            }
            exporter.finish()?
        }
    };
    if *cancel.borrow() {
        return Err(cancelled());
    }
    fs::rename(&part.0, path).map_err(io_error)?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n...";

    fn target() -> PathBuf {
        std::env::temp_dir().join(format!("teiu-{}.png", uuid::Uuid::new_v4()))
    }

    #[test]
    fn writes_the_picture_to_the_chosen_path() {
        // Arrange
        let path = target();

        // Act
        write_png(&path, PNG).unwrap();

        // Assert
        let written = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(written, PNG);
    }

    #[test]
    fn refuses_to_write_what_is_not_a_png() {
        // Arrange
        let path = target();

        // Act
        let result = write_png(&path, b"#!/bin/sh");

        // Assert
        assert!(result.is_err() && !path.exists());
    }

    #[test]
    fn suggests_a_file_name_without_path_separators() {
        // Act
        let name = png_file_name("shop/dev-..\\public");

        // Assert
        assert_eq!(name, "shop_dev-.._public.png");
    }
}
