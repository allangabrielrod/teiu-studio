//! What an engine that stores documents offers besides [`super::Session`], and
//! the text form documents travel in: MongoDB's extended JSON.

use async_trait::async_trait;
use mongodb::bson::{Bson, Document};
use serde::{Deserialize, Serialize};

use tokio::sync::watch;

use super::{DbError, ErrorKind, Result, StatsSnapshot};
use crate::import::{Format, Imported};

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

/// What a find asks for, each as extended JSON; an empty one is left out.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct FindQuery {
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub sort: String,
    #[serde(default)]
    pub projection: String,
}

impl FindQuery {
    pub fn filtered(filter: &str) -> Self {
        Self {
            filter: filter.to_owned(),
            ..Self::default()
        }
    }

    /// The filter, sort and projection, checked.
    pub fn parse(&self) -> Result<(Document, Option<Document>, Option<Document>)> {
        Ok((
            parse_filter(&self.filter)?,
            parse_sort(&self.sort)?,
            parse_projection(&self.projection)?,
        ))
    }

    /// The text the history and the saved queries keep. `src/features/documents/find.ts`
    /// reads it back.
    pub fn text(&self, collection: &CollectionRef) -> String {
        let mut text = format!("find {}.{}", collection.database, collection.name);
        for (name, value) in [
            ("filter", &self.filter),
            ("sort", &self.sort),
            ("projection", &self.projection),
        ] {
            // One line each.
            let value = value.replace(['\r', '\n'], " ");
            if !value.trim().is_empty() {
                text.push_str(&format!("\n{name} {}", value.trim()));
            }
        }
        text
    }
}

/// A field of the documents sampled from a collection.
#[derive(Debug, Clone, Serialize)]
pub struct Field {
    /// Dot notation, as a filter names it.
    pub path: String,
    pub types: Vec<String>,
    /// Sampled documents that have it.
    pub count: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CollectionIndex {
    pub name: String,
    /// The key document, as extended JSON.
    pub keys: String,
    pub unique: bool,
    /// The other options, such as `sparse`, as extended JSON; empty without any.
    pub options: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CollectionStructure {
    /// Documents looked at.
    pub sampled: u64,
    pub fields: Vec<Field>,
    pub indexes: Vec<CollectionIndex>,
}

/// Told each document of an export, in order. An error stops the read.
pub type DocumentSink<'a> = &'a mut (dyn FnMut(&Document) -> Result<()> + Send);

/// `original` is always the text of a document as it was found: the write is
/// refused if the stored document no longer matches it.
#[async_trait]
pub trait DocumentStore: Send + Sync {
    async fn find(
        &self,
        collection: &CollectionRef,
        query: &FindQuery,
        skip: u64,
        limit: u32,
    ) -> Result<DocumentPage>;
    /// Runs the find under `explain`, which reads but writes nothing.
    async fn explain_documents(
        &self,
        collection: &CollectionRef,
        query: &FindQuery,
    ) -> Result<serde_json::Value>;
    /// Reads every document that matches, whole. Stops when `cancel` becomes true.
    async fn read(
        &self,
        collection: &CollectionRef,
        query: &FindQuery,
        sink: DocumentSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()>;
    /// Adds the documents of a CSV or JSON file.
    async fn add_from_file(
        &self,
        collection: &CollectionRef,
        format: Format,
        text: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported>;
    /// The fields of a sample of the documents, and the indexes.
    async fn structure(&self, collection: &CollectionRef) -> Result<CollectionStructure>;
    async fn create_index(
        &self,
        collection: &CollectionRef,
        keys: &str,
        unique: bool,
    ) -> Result<()>;
    async fn drop_index(&self, collection: &CollectionRef, name: &str) -> Result<()>;
    /// What the database's profiler holds.
    async fn statistics(&self, database: &str) -> Result<StatsSnapshot>;
    async fn profiling_level(&self, database: &str) -> Result<i32>;
    async fn set_profiling_level(&self, database: &str, level: i32) -> Result<()>;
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

/// The order of a find: each field is 1, -1 or a text score.
pub fn parse_sort(text: &str) -> Result<Option<Document>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let sort = parse(text)?;
    let ordered = |value: &Bson| match value {
        Bson::Int32(n) => n.unsigned_abs() == 1,
        Bson::Int64(n) => n.unsigned_abs() == 1,
        Bson::Double(n) => n.abs() == 1.0,
        Bson::Document(score) => {
            score.get_str("$meta").ok() == Some("textScore") && score.len() == 1
        }
        _ => false,
    };
    if !sort.values().all(ordered) {
        return Err(DbError::new(
            ErrorKind::Sql,
            "Sort each field by 1, ascending, or -1, descending",
        ));
    }
    Ok((!sort.is_empty()).then_some(sort))
}

/// The fields a find returns. It can hold expressions, so it is checked as a
/// filter is.
pub fn parse_projection(text: &str) -> Result<Option<Document>> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let projection = parse(text)?;
    if let Some(operator) = forbidden(&projection) {
        return Err(DbError::new(ErrorKind::ReadOnly, "A projection cannot use {0}").arg(operator));
    }
    Ok((!projection.is_empty()).then_some(projection))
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

/// The whole document as extended JSON that keeps its types.
pub fn extended(document: &Document) -> String {
    let mut text = String::new();
    write_document(document, 0, &mut text);
    text
}

/// As [`extended`], for one value on one line.
pub fn extended_value(value: &Bson) -> String {
    match value {
        Bson::Int64(number) => format!("{{\"$numberLong\":\"{number}\"}}"),
        Bson::Document(document) => {
            let fields: Vec<_> = document
                .iter()
                .map(|(key, value)| format!("{}:{}", quoted(key), extended_value(value)))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Bson::Array(values) => {
            let items: Vec<_> = values.iter().map(extended_value).collect();
            format!("[{}]", items.join(","))
        }
        other => other.clone().into_relaxed_extjson().to_string(),
    }
}

pub fn show(document: &Document) -> Shown {
    let mut text = extended(document);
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
    fn refuses_a_sort_that_is_not_a_direction() {
        // Act
        let result = parse_sort(r#"{"name": "up"}"#);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn reads_a_descending_sort() {
        // Act
        let sort = parse_sort(r#"{"stock": -1}"#).unwrap();

        // Assert
        assert_eq!(sort, Some(doc! { "stock": -1_i64 }));
    }

    #[test]
    fn refuses_a_projection_that_runs_javascript() {
        // Act
        let result =
            parse_projection(r#"{"x": {"$function": {"body": "1", "args": [], "lang": "js"}}}"#);

        // Assert
        assert_eq!(result.unwrap_err().values.args, ["$function"]);
    }

    #[test]
    fn writes_a_find_as_one_line_per_part() {
        // Arrange
        let collection = CollectionRef {
            database: "shop".into(),
            name: "a.b".into(),
        };
        let query = FindQuery {
            filter: r#"{"a": 1}"#.into(),
            sort: String::new(),
            projection: r#"{"a": 1}"#.into(),
        };

        // Act
        let text = query.text(&collection);

        // Assert
        assert_eq!(
            text,
            "find shop.a.b\nfilter {\"a\": 1}\nprojection {\"a\": 1}"
        );
    }

    #[test]
    fn refuses_a_filter_that_is_not_an_object() {
        // Act
        let result = parse_filter("[1]");

        // Assert
        assert!(result.is_err());
    }
}
