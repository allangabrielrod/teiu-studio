//! Reading every document of a find for an export, and adding the documents of a
//! JSON or CSV file.
//!
//! An import is one transaction where the server has transactions (a replica set
//! or a sharded cluster). A standalone server has none, so a failure there leaves
//! the documents added before it, and the error says so.

use futures_util::TryStreamExt;
use mongodb::bson::{Bson, Document, doc};
use mongodb::error::ErrorKind as Failure;
use tokio::sync::watch;

use super::documents::{CollectionRef, DocumentSink, FindQuery};
use super::mongo::MongoSession;
use super::{DbError, ErrorKind, Result, Session};
use crate::import::{Format, Imported, parse_csv};

/// Documents sent in one insert.
const BATCH: usize = 1000;

fn invalid(message: &str) -> DbError {
    DbError::new(ErrorKind::Other, message)
}

/// An array of documents, or one document after another, as `mongoexport` writes.
fn from_json(text: &str) -> Result<Vec<Document>> {
    let failed = |e: serde_json::Error| invalid("The file must hold JSON documents: {0}").arg(e);
    let values: Vec<Bson> = if text.trim_start().starts_with('[') {
        serde_json::from_str(text).map_err(failed)?
    } else {
        serde_json::Deserializer::from_str(text)
            .into_iter::<Bson>()
            .collect::<std::result::Result<_, _>>()
            .map_err(failed)?
    };
    values
        .into_iter()
        .map(|value| match value {
            Bson::Document(document) => Ok(document),
            other => Err(invalid("The file must hold JSON documents: {0}").arg(other)),
        })
        .collect()
}

/// An empty field leaves the field out. A field that reads as JSON is that value,
/// so numbers, `true`, `null` and extended JSON keep their type; the rest is text.
fn from_csv(text: &str) -> Result<Vec<Document>> {
    let rows = parse_csv(text)?;
    Ok(rows
        .rows
        .into_iter()
        .map(|row| {
            rows.columns
                .iter()
                .zip(row)
                .filter_map(|(column, value)| {
                    let text = value.flatten()?;
                    let value = serde_json::from_str::<Bson>(&text).unwrap_or(Bson::String(text));
                    Some((column.clone(), value))
                })
                .collect()
        })
        .collect())
}

/// How many documents of a failed batch the server had added. `None` when it did
/// not say.
fn added_before(error: &mongodb::error::Error) -> Option<u64> {
    match error.kind.as_ref() {
        Failure::InsertMany(failed) => failed
            .write_errors
            .as_ref()?
            .first()
            .map(|first| first.index as u64),
        _ => None,
    }
}

impl MongoSession {
    pub(super) async fn read_documents(
        &self,
        target: &CollectionRef,
        query: &FindQuery,
        sink: DocumentSink<'_>,
        cancel: watch::Receiver<bool>,
    ) -> Result<()> {
        let (filter, sort, projection) = query.parse()?;
        let collection = self.collection(target);
        // No time limit: the whole collection is read.
        let mut find = collection.find(filter);
        if let Some(sort) = sort {
            find = find.sort(sort).allow_disk_use(true);
        }
        if let Some(projection) = projection {
            find = find.projection(projection);
        }
        let mut cursor = find.await.map_err(|e| self.failed(e))?;
        while let Some(document) = cursor.try_next().await.map_err(|e| self.failed(e))? {
            if *cancel.borrow() {
                return Err(DbError::new(ErrorKind::Cancelled, "Export cancelled"));
            }
            sink(&document)?;
        }
        Ok(())
    }

    /// Whether the server has transactions: a replica set member or `mongos`.
    async fn has_transactions(&self) -> Result<bool> {
        let hello = self
            .client
            .database("admin")
            .run_command(doc! { "hello": 1 })
            .await
            .map_err(|e| self.failed(e))?;
        Ok(hello.contains_key("setName") || hello.get_str("msg").ok() == Some("isdbgrid"))
    }

    pub(super) async fn import_documents(
        &self,
        target: &CollectionRef,
        format: Format,
        text: &str,
        cancel: watch::Receiver<bool>,
    ) -> Result<Imported> {
        let collection = self.writing(target)?;
        // All of the file is read before anything is written.
        let documents = match format {
            Format::Json => from_json(text)?,
            Format::Csv => from_csv(text)?,
            Format::Sql => return Err(invalid("Documents are imported from JSON or CSV")),
        };
        // A view would refuse, and a mistyped name would create a collection.
        let exists = self
            .client
            .database(&target.database)
            .list_collection_names()
            .await
            .map_err(|e| self.failed(e))?
            .contains(&target.name);
        if !exists {
            return Err(invalid("Choose a table to import into"));
        }
        let mut transaction = None;
        if self.has_transactions().await? {
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|e| self.failed(e))?;
            session
                .start_transaction()
                .await
                .map_err(|e| self.failed(e))?;
            transaction = Some(session);
        }
        let mut added = 0;
        let mut failed = None;
        for batch in documents.chunks(BATCH) {
            if *cancel.borrow() || !self.writable() {
                let mut error = DbError::new(ErrorKind::Cancelled, "Import cancelled");
                error.values.partial = added > 0;
                failed = Some(error);
                break;
            }
            let insert = collection.insert_many(batch);
            let sent = match &mut transaction {
                Some(session) => insert.session(session).await,
                None => insert.await,
            };
            if let Err(error) = sent {
                let in_batch = added_before(&error);
                let mut error = self.failed(error);
                // Without an answer the batch may have been added, in whole or part.
                error.values.partial = added > 0 || in_batch != Some(0);
                if in_batch.is_some_and(|in_batch| added + in_batch > 0) {
                    error.hint = Some(
                        "This server has no transactions, so the documents before the failure stay"
                            .to_owned(),
                    );
                }
                failed = Some(error);
                break;
            }
            added += batch.len() as u64;
        }
        if let Some(mut session) = transaction {
            match failed {
                Some(mut error) => {
                    // The server also drops it when the session ends.
                    let _ = session.abort_transaction().await;
                    error.values.partial = false;
                    error.hint = None;
                    return Err(error);
                }
                None => session
                    .commit_transaction()
                    .await
                    .map_err(|e| self.failed(e))?,
            }
        } else if let Some(error) = failed {
            return Err(error);
        }
        Ok(Imported {
            rows: added,
            statements: 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_one_document_per_line() {
        // Act
        let documents = from_json("{\"a\": 1}\n{\"a\": 2}\n").unwrap();

        // Assert
        assert_eq!(documents, [doc! { "a": 1 }, doc! { "a": 2 }]);
    }

    #[test]
    fn refuses_a_file_that_holds_something_else() {
        // Act
        let result = from_json("[{\"a\": 1}, 2]");

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn reads_csv_values_that_are_json_with_their_type() {
        // Act
        let documents = from_csv("n,ok,name,code\n5,true,lamp,\"\"\"007\"\"\"\n").unwrap();

        // Assert
        assert_eq!(
            documents,
            [doc! { "n": 5, "ok": true, "name": "lamp", "code": "007" }]
        );
    }

    #[test]
    fn leaves_out_the_field_of_an_empty_csv_value() {
        // Act
        let documents = from_csv("a,b\n1,\n").unwrap();

        // Assert
        assert_eq!(documents, [doc! { "a": 1 }]);
    }
}
