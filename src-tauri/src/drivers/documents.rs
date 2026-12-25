//! What an engine that stores documents offers besides [`super::Session`], and
//! the text form documents travel in: MongoDB's extended JSON.

use async_trait::async_trait;
use mongodb::bson::{Bson, Document};
use serde::{Deserialize, Serialize};

use super::{DbError, ErrorKind, Result};

/// Operators that run JavaScript on the server, or write what a query reads.
const FORBIDDEN: [&str; 5] = ["$where", "$function", "$accumulator", "$out", "$merge"];

/// A longer document is shown cut, and cannot be edited.
const SHOWN: usize = 100_000;

#[derive(Debug, Clone, Deserialize)]
pub struct CollectionRef {
    pub database: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    /// Extended JSON.
    pub text: String,
    /// Whether the text gives back exactly the stored document, so that it can
    /// be edited or deleted.
    pub editable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DocumentPage {
    pub documents: Vec<Shown>,
    /// Documents that match the filter; absent when counting them took too long.
    pub total: Option<u64>,
}

/// `original` is always the text of a document as it was found: the write is
/// refused if the stored document no longer matches it.
#[async_trait]
pub trait DocumentStore: Send + Sync {
    async fn find(
        &self,
        collection: &CollectionRef,
        filter: &str,
        skip: u64,
        limit: u32,
    ) -> Result<DocumentPage>;
    async fn insert(&self, collection: &CollectionRef, text: &str) -> Result<()>;
    async fn replace(&self, collection: &CollectionRef, original: &str, text: &str) -> Result<()>;
    async fn delete(&self, collection: &CollectionRef, original: &str) -> Result<()>;
}

/// Reads one document written as extended JSON, keeping the order of its fields.
pub fn parse(text: &str) -> Result<Document> {
    let invalid = |detail: String| {
        let mut error = DbError::new(ErrorKind::Sql, "This is not a valid JSON document");
        error.detail = Some(detail);
        error
    };
    match serde_json::from_str::<Bson>(text) {
        Ok(Bson::Document(document)) => Ok(document),
        Ok(other) => Err(invalid(other.to_string())),
        Err(error) => Err(invalid(error.to_string())),
    }
}

/// The filter of a find; an empty one matches everything.
pub fn parse_filter(text: &str) -> Result<Document> {
    if text.trim().is_empty() {
        return Ok(Document::new());
    }
    let filter = parse(text)?;
    match forbidden(&filter) {
        Some(operator) => {
            Err(DbError::new(ErrorKind::ReadOnly, "A filter cannot use {0}").arg(operator))
        }
        None => Ok(filter),
    }
}

fn forbidden(document: &Document) -> Option<&str> {
    fn within(value: &Bson) -> Option<&str> {
        match value {
            Bson::Document(document) => forbidden(document),
            Bson::Array(values) => values.iter().find_map(within),
            _ => None,
        }
    }
    document.iter().find_map(|(key, value)| {
        if FORBIDDEN.contains(&key.as_str()) {
            Some(key.as_str())
        } else {
            within(value)
        }
    })
}

pub fn show(document: &Document) -> Shown {
    let mut text = String::new();
    write_document(document, 0, &mut text);
    if text.len() > SHOWN {
        let end = (0..=SHOWN).rev().find(|&i| text.is_char_boundary(i));
        text.truncate(end.unwrap_or(0));
        text.push('…');
        return Shown {
            text,
            editable: false,
        };
    }
    // Compared as bytes, which tell apart types, field order and NaN.
    let editable = parse(&text).is_ok_and(|read| read.to_vec().ok() == document.to_vec().ok());
    Shown { text, editable }
}

fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

fn write_document(document: &Document, depth: usize, out: &mut String) {
    write_items(
        '{',
        '}',
        document.iter(),
        depth,
        out,
        |(key, value), out| {
            out.push_str(&quoted(key));
            out.push_str(": ");
            write_value(value, depth + 1, out);
        },
    );
}

fn write_items<T>(
    open: char,
    close: char,
    items: impl Iterator<Item = T>,
    depth: usize,
    out: &mut String,
    mut write: impl FnMut(T, &mut String),
) {
    out.push(open);
    let mut any = false;
    for item in items {
        if any {
            out.push(',');
        }
        any = true;
        out.push('\n');
        out.push_str(&"  ".repeat(depth + 1));
        write(item, out);
    }
    if any {
        out.push('\n');
        out.push_str(&"  ".repeat(depth));
    }
    out.push(close);
}

fn write_value(value: &Bson, depth: usize, out: &mut String) {
    match value {
        Bson::Document(document) => write_document(document, depth, out),
        Bson::Array(values) => write_items('[', ']', values.iter(), depth, out, |value, out| {
            write_value(value, depth + 1, out);
        }),
        // A plain number would come back as a 32 bit one, or lose digits in the
        // interface.
        Bson::Int64(number) => {
            out.push_str(&format!("{{\"$numberLong\": \"{number}\"}}"));
        }
        other => out.push_str(&other.clone().into_relaxed_extjson().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use mongodb::bson::{DateTime, doc, oid::ObjectId};

    use super::*;

    #[test]
    fn keeps_the_types_of_a_document_through_its_text() {
        // Arrange
        let document = doc! {
            "_id": ObjectId::new(), "z": 1_i32, "a": 5_i64, "price": 12.0, "when": DateTime::now(),
            "nested": { "list": [1, "two", null, true] },
            "exact": "0.10".parse::<mongodb::bson::Decimal128>().unwrap(),
        };

        // Act
        let shown = show(&document);

        // Assert
        assert!(shown.editable, "{}", shown.text);
    }

    #[test]
    fn keeps_the_order_of_fields() {
        // Act
        let document = parse(r#"{"b": 1, "a": 2}"#).unwrap();

        // Assert
        assert_eq!(document.keys().collect::<Vec<_>>(), ["b", "a"]);
    }

    #[test]
    fn reads_an_object_id_written_as_extended_json() {
        // Act
        let document = parse(r#"{"_id": {"$oid": "65a0f1c2e4b0f1c2e4b0f1c2"}}"#).unwrap();

        // Assert
        assert!(document.get_object_id("_id").is_ok());
    }

    #[test]
    fn marks_a_document_too_long_to_show_as_not_editable() {
        // Arrange
        let document = doc! { "text": "é".repeat(SHOWN) };

        // Act
        let shown = show(&document);

        // Assert
        assert!(!shown.editable);
    }

    #[test]
    fn refuses_a_filter_that_runs_javascript() {
        // Act
        let result = parse_filter(r#"{"$or": [{"$where": "sleep(1)"}]}"#);

        // Assert
        assert_eq!(result.unwrap_err().values.args, ["$where"]);
    }

    #[test]
    fn refuses_a_function_inside_an_expression() {
        // Act
        let result =
            parse_filter(r#"{"$expr": {"$function": {"body": "1", "args": [], "lang": "js"}}}"#);

        // Assert
        assert_eq!(result.unwrap_err().values.args, ["$function"]);
    }

    #[test]
    fn matches_everything_with_an_empty_filter() {
        // Act
        let filter = parse_filter("  ").unwrap();

        // Assert
        assert!(filter.is_empty());
    }

    #[test]
    fn refuses_a_filter_that_is_not_an_object() {
        // Act
        let result = parse_filter("[1]");

        // Assert
        assert!(result.is_err());
    }
}
