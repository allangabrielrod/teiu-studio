//! Writes query results and tables as CSV, JSON or SQL inserts.
//!
//! Values are the server's text, so nothing is rounded on the way out.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use tokio::sync::watch;

use crate::drivers::postgres::qualified_name;
use crate::drivers::{DbError, ErrorKind, ReadItem, Result, Session};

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
    pub fn extension(self) -> &'static str {
        match self {
            Format::Csv => "csv",
            Format::Json => "json",
            Format::Sql => "sql",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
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
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ExportSource {
    /// Rows the interface already holds. The query is not run again.
    Results {
        name: String,
        columns: Vec<String>,
        rows: Vec<Vec<Option<String>>>,
    },
    /// Every row of a table or view, read from the server.
    Table { schema: String, table: String },
}

impl ExportSource {
    /// The name the save dialog starts with.
    pub fn file_name(&self, format: Format) -> String {
        let name = match self {
            ExportSource::Results { name, .. } => name.strip_suffix(".sql").unwrap_or(name),
            ExportSource::Table { table, .. } => table,
        };
        format!("{}.{}", safe_name(name), format.extension())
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
    DbError::new(
        ErrorKind::Other,
        format!("Could not write the file: {error}"),
    )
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

/// Writes one result, row by row.
pub struct Exporter<W: Write> {
    out: W,
    options: ExportOptions,
    /// The quoted table name of SQL inserts.
    target: String,
    /// What precedes the values of each row, set from the column names.
    keys: Vec<String>,
    insert: String,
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
            Format::Sql => {
                let mut columns = String::new();
                if named {
                    if unique_names(names) != names {
                        return Err(DbError::new(
                            ErrorKind::Other,
                            "SQL inserts need columns with different names",
                        ));
                    }
                    let quoted: Vec<_> = names.iter().map(|n| sql_identifier(n)).collect();
                    columns = format!(" ({})", quoted.join(", "));
                }
                self.insert = format!("INSERT INTO {}{columns} VALUES", self.target);
            }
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
            Format::Sql => {
                let literals: Vec<_> = values.map(sql_literal).collect();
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
        self.out.flush().map_err(io_error)?;
        Ok(self.rows)
    }
}

/// The file being written. It takes the chosen name only when complete, so a
/// failed or cancelled export leaves nothing and keeps a file it would replace.
struct PartFile(PathBuf);

impl PartFile {
    /// A name of its own in the directory of `path`.
    fn beside(path: &Path) -> Self {
        Self(path.with_file_name(format!(".teiu-{}.part", uuid::Uuid::new_v4())))
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        // Gone already when the export succeeded.
        let _ = fs::remove_file(&self.0);
    }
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
        ExportSource::Results { columns, rows, .. } => {
            let mut exporter = Exporter::new(out, options, QUERY_TABLE.into());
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
            let mut exporter = Exporter::new(out, options, qualified_name(&schema, &table));
            let mut sink = |data| match data {
                ReadItem::Columns(names) => exporter.columns(&names),
                ReadItem::Row(cells) => exporter.row(&cells),
            };
            session
                .read_table(&schema, &table, &mut sink, cancel.clone())
                .await?;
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
