//! Writes the documents of a collection as JSON or CSV. MongoDB's extended JSON
//! keeps the types, so a file imports as what it was.

use std::collections::HashSet;
use std::io::Write;

use tokio::sync::watch;

use super::{ExportOptions, Exporter, Format, io_error};
use crate::drivers::documents::{CollectionRef, FindQuery, extended, extended_value};
use crate::drivers::{DbError, ErrorKind, Result, Session};
use mongodb::bson::{Bson, Document};

/// A CSV cell that the import reads back as `value`: text stays as it is unless
/// it would read as JSON, and everything else is written as JSON.
fn cell(value: &Bson) -> String {
    match value {
        Bson::String(text) if !text.is_empty() && serde_json::from_str::<Bson>(text).is_err() => {
            text.clone()
        }
        // An empty string is a quoted empty field, which the CSV writer makes.
        Bson::String(text) if text.is_empty() => String::new(),
        other => extended_value(other),
    }
}

/// Writes documents that were already read, as JSON or CSV.
pub(super) fn write_found<W: Write>(
    mut out: W,
    options: ExportOptions,
    documents: &[Document],
) -> Result<u64> {
    match options.format {
        Format::Json => {
            write!(out, "[").map_err(io_error)?;
            for (at, document) in documents.iter().enumerate() {
                let separator = if at == 0 { "" } else { "," };
                write!(out, "{separator}\n{}", extended(document)).map_err(io_error)?;
            }
            writeln!(out, "\n]").map_err(io_error)?;
            out.flush().map_err(io_error)?;
            Ok(documents.len() as u64)
        }
        Format::Csv => {
            let mut columns: Vec<String> = Vec::new();
            let mut known = HashSet::new();
            for name in documents.iter().flat_map(Document::keys) {
                if known.insert(name.clone()) {
                    columns.push(name.clone());
                }
            }
            let mut exporter = Exporter::new(out, options, String::new());
            exporter.columns(&columns)?;
            for document in documents {
                let cells: Vec<_> = columns.iter().map(|c| document.get(c).map(cell)).collect();
                exporter.row(&cells)?;
            }
            exporter.finish()
        }
        Format::Sql => Err(DbError::new(
            ErrorKind::Other,
            "Documents are exported as JSON or CSV",
        )),
    }
}

pub(super) async fn write<W: Write + Send>(
    mut out: W,
    options: ExportOptions,
    session: &dyn Session,
    collection: &CollectionRef,
    query: &FindQuery,
    cancel: watch::Receiver<bool>,
) -> Result<u64> {
    let documents = session.documents().ok_or_else(|| {
        DbError::other("{0} does not store documents").arg(session.engine().name())
    })?;
    let mut rows = 0;
    match options.format {
        Format::Json => {
            write!(out, "[").map_err(io_error)?;
            documents
                .read(
                    collection,
                    query,
                    &mut |document| {
                        let separator = if rows == 0 { "" } else { "," };
                        rows += 1;
                        write!(out, "{separator}\n{}", extended(document)).map_err(io_error)
                    },
                    cancel,
                )
                .await?;
            writeln!(out, "\n]").map_err(io_error)?;
            out.flush().map_err(io_error)?;
        }
        Format::Csv => {
            // The header needs every field, so the documents are read twice.
            let mut columns: Vec<String> = Vec::new();
            let mut known = HashSet::new();
            documents
                .read(
                    collection,
                    query,
                    &mut |document| {
                        for name in document.keys() {
                            if known.insert(name.clone()) {
                                columns.push(name.clone());
                            }
                        }
                        Ok(())
                    },
                    cancel.clone(),
                )
                .await?;
            let mut exporter = Exporter::new(out, options, String::new());
            exporter.columns(&columns)?;
            documents
                .read(
                    collection,
                    query,
                    &mut |document| {
                        if document.keys().any(|name| !known.contains(name)) {
                            return Err(DbError::other(
                                "The documents changed while they were exported. Export again",
                            ));
                        }
                        let cells: Vec<_> =
                            columns.iter().map(|c| document.get(c).map(cell)).collect();
                        exporter.row(&cells)
                    },
                    cancel,
                )
                .await?;
            rows = exporter.finish()?;
        }
        Format::Sql => {
            return Err(DbError::new(
                ErrorKind::Other,
                "Documents are exported as JSON or CSV",
            ));
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use mongodb::bson::{doc, oid::ObjectId};

    use super::*;

    #[test]
    fn writes_text_as_it_is() {
        // Act
        let written = cell(&Bson::from("Desk lamp"));

        // Assert
        assert_eq!(written, "Desk lamp");
    }

    #[test]
    fn quotes_text_that_would_read_as_a_number() {
        // Act
        let written = cell(&Bson::from("123"));

        // Assert
        assert_eq!(written, "\"123\"");
    }

    #[test]
    fn keeps_the_types_of_nested_values() {
        // Arrange
        let id = ObjectId::parse_str("65a0f1c2e4b0f1c2e4b0f1c2").unwrap();

        // Act
        let written = cell(&Bson::Document(doc! { "id": id, "n": 5_i64 }));

        // Assert
        assert_eq!(
            written,
            r#"{"id":{"$oid":"65a0f1c2e4b0f1c2e4b0f1c2"},"n":{"$numberLong":"5"}}"#
        );
    }
}
