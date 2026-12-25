//! The plan of a find, the fields of a sample of documents, and indexes.

use std::collections::{BTreeMap, BTreeSet};

use futures_util::TryStreamExt;
use mongodb::IndexModel;
use mongodb::bson::spec::ElementType;
use mongodb::bson::{Bson, Document, doc};
use mongodb::options::IndexOptions;

use super::documents::{
    CollectionIndex, CollectionRef, CollectionStructure, Field, FindQuery, extended_value, parse,
};
use super::mongo::MongoSession;
use super::{DbError, ErrorKind, Result};

/// Documents the structure view looks at.
const SAMPLE: i32 = 1000;
/// Fields listed; documents used as maps would otherwise list without end.
const MAX_FIELDS: usize = 500;

fn type_name(value: &Bson) -> &'static str {
    match value.element_type() {
        ElementType::Double => "double",
        ElementType::String => "string",
        ElementType::EmbeddedDocument => "object",
        ElementType::Array => "array",
        ElementType::Binary => "binData",
        ElementType::ObjectId => "objectId",
        ElementType::Boolean => "bool",
        ElementType::DateTime => "date",
        ElementType::Null => "null",
        ElementType::RegularExpression => "regex",
        ElementType::Int32 => "int",
        ElementType::Timestamp => "timestamp",
        ElementType::Int64 => "long",
        ElementType::Decimal128 => "decimal",
        _ => "other",
    }
}

/// Adds the paths of one value and of what it holds. An array's documents are
/// named as a filter names them, without their position.
fn walk(path: &str, value: &Bson, found: &mut BTreeMap<String, BTreeSet<&'static str>>) {
    found
        .entry(path.to_owned())
        .or_default()
        .insert(type_name(value));
    let documents: Vec<&Document> = match value {
        Bson::Document(document) => vec![document],
        Bson::Array(values) => values.iter().filter_map(Bson::as_document).collect(),
        _ => Vec::new(),
    };
    for document in documents {
        for (name, inner) in document {
            walk(&format!("{path}.{name}"), inner, found);
        }
    }
}

/// The fields of `documents`, `_id` first, the others by name.
fn fields(documents: &[Document]) -> Vec<Field> {
    let mut all: BTreeMap<String, (BTreeSet<&'static str>, u64)> = BTreeMap::new();
    for document in documents {
        let mut found = BTreeMap::new();
        for (name, value) in document {
            walk(name, value, &mut found);
        }
        for (path, types) in found {
            let (seen, count) = all.entry(path).or_default();
            seen.extend(types);
            *count += 1;
        }
    }
    let mut fields: Vec<Field> = all
        .into_iter()
        .map(|(path, (types, count))| Field {
            path,
            types: types.into_iter().map(str::to_owned).collect(),
            count,
        })
        .collect();
    fields.sort_by_key(|f| f.path != "_id");
    fields.truncate(MAX_FIELDS);
    fields
}

fn index_of(model: IndexModel) -> CollectionIndex {
    let options = model.options.unwrap_or_default();
    let name = options.name.clone().unwrap_or_default();
    let unique = options.unique.unwrap_or(false);
    let mut rest = mongodb::bson::serialize_to_document(&options).unwrap_or_default();
    // Shown in their own columns, or only the server's bookkeeping.
    for key in ["name", "unique", "v", "key", "ns", "background"] {
        rest.remove(key);
    }
    CollectionIndex {
        name,
        unique,
        keys: extended_value(&Bson::Document(model.keys)),
        options: if rest.is_empty() {
            String::new()
        } else {
            extended_value(&Bson::Document(rest))
        },
    }
}

impl MongoSession {
    /// `executionStats` runs the find, which only reads: the filter and the
    /// projection were checked, and `explain` of a `find` writes nothing.
    pub(super) async fn explain_find(
        &self,
        target: &CollectionRef,
        query: &FindQuery,
    ) -> Result<serde_json::Value> {
        let (filter, sort, projection) = query.parse()?;
        let mut find = doc! { "find": &target.name, "filter": filter };
        if let Some(sort) = sort {
            find.insert("sort", sort);
        }
        if let Some(projection) = projection {
            find.insert("projection", projection);
        }
        let mut reply = self
            .client
            .database(&target.database)
            .run_command(doc! {
                "explain": find,
                "verbosity": "executionStats",
                "maxTimeMS": self.max_time().as_millis() as i64,
            })
            .await
            .map_err(|e| self.failed(e))?;
        // About the server, not the query.
        reply.remove("serverInfo");
        reply.remove("serverParameters");
        Ok(Bson::Document(reply).into_relaxed_extjson())
    }

    pub(super) async fn sample_structure(
        &self,
        target: &CollectionRef,
    ) -> Result<CollectionStructure> {
        let collection = self.collection(target);
        let documents: Vec<Document> = collection
            .aggregate([doc! { "$sample": { "size": SAMPLE } }])
            .max_time(self.max_time())
            .await
            .map_err(|e| self.failed(e))?
            .try_collect()
            .await
            .map_err(|e| self.failed(e))?;
        // A view has no indexes, and the server refuses to list them.
        let indexes = match collection.list_indexes().await {
            Ok(cursor) => cursor
                .map_ok(index_of)
                .try_collect()
                .await
                .map_err(|e| self.failed(e))?,
            Err(error) => {
                let error = self.failed(error);
                if error.message.contains("is a view") {
                    Vec::new()
                } else {
                    return Err(error);
                }
            }
        };
        Ok(CollectionStructure {
            sampled: documents.len() as u64,
            fields: fields(&documents),
            indexes,
        })
    }

    pub(super) async fn add_index(
        &self,
        target: &CollectionRef,
        keys: &str,
        unique: bool,
    ) -> Result<()> {
        let collection = self.writing(target)?;
        let keys = parse(keys)?;
        if keys.is_empty() {
            return Err(DbError::new(ErrorKind::Sql, "Name the fields to index"));
        }
        let index = IndexModel::builder()
            .keys(keys)
            .options(IndexOptions::builder().unique(unique).build())
            .build();
        collection
            .create_index(index)
            .await
            .map_err(|e| self.failed(e))?;
        Ok(())
    }

    pub(super) async fn remove_index(&self, target: &CollectionRef, name: &str) -> Result<()> {
        let collection = self.writing(target)?;
        // `*` drops them all.
        if name == "_id_" || name == "*" {
            return Err(DbError::new(ErrorKind::Sql, "This index cannot be dropped"));
        }
        collection
            .drop_index(name)
            .await
            .map_err(|e| self.failed(e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_documents_that_have_a_field() {
        // Act
        let found = fields(&[doc! { "a": 1 }, doc! { "a": "x" }, doc! {}]);

        // Assert
        assert_eq!(found[0].count, 2);
    }

    #[test]
    fn lists_every_type_a_field_has() {
        // Act
        let found = fields(&[doc! { "a": 1 }, doc! { "a": "x" }]);

        // Assert
        assert_eq!(found[0].types, ["int", "string"]);
    }

    #[test]
    fn names_the_fields_of_documents_in_an_array_with_dots() {
        // Act
        let found = fields(&[doc! { "lines": [{ "sku": 1 }, { "sku": 2 }] }]);

        // Assert
        assert_eq!(
            found.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["lines", "lines.sku"]
        );
    }
}
