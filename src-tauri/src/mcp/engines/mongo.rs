//! MongoDB: `run_read` is a find, which cannot write. Its operators that run
//! JavaScript are refused as on the documents screen.

use async_trait::async_trait;
use mongodb::bson::{Bson, Document};
use serde_json::{Value, json};

use super::{EngineTools, Failure, FindArgs, MAX_ANSWER, ReadArgs, Reading, SchemaArgs, Target};
use crate::drivers::documents::{self, CollectionRef, FindQuery};
use crate::drivers::{DbError, NodeRef};
use crate::mcp::hidden::{HIDDEN, Hidden};

pub struct Mongo;

/// Databases of the server's own: users and their password hashes, the
/// cluster's addresses.
fn check_place(database: &str, collection: Option<&str>) -> Result<(), String> {
    if ["admin", "config", "local"]
        .iter()
        .any(|d| d.eq_ignore_ascii_case(database))
        || collection.is_some_and(|c| c.starts_with("system."))
    {
        return Err("The server's own databases and collections are not available".into());
    }
    if database.is_empty() || collection == Some("") {
        return Err("Name the database and the collection".into());
    }
    Ok(())
}

fn find_args(args: &ReadArgs) -> Result<&FindArgs, String> {
    match (&args.find, &args.query) {
        (Some(find), None) => Ok(find),
        _ => Err("MongoDB is read with `find`, not with `query`".into()),
    }
}

fn find_query(find: &FindArgs) -> FindQuery {
    FindQuery {
        filter: find.filter.clone(),
        sort: find.sort.clone(),
        projection: find.projection.clone(),
    }
}

/// Whether a part of the find names a hidden field, or could reach one without
/// naming it.
fn reaches_hidden(value: &Bson, hidden: &Hidden) -> Result<(), String> {
    let named = || "The find names a hidden field".to_owned();
    match value {
        Bson::Document(document) => {
            for (key, value) in document {
                if matches!(key.as_str(), "$expr" | "$jsonSchema" | "$text") {
                    return Err(format!(
                        "{key} is not accepted while this connection has hidden columns"
                    ));
                }
                if key.split('.').any(|part| hidden.names(part)) {
                    return Err(named());
                }
                reaches_hidden(value, hidden)?;
            }
            Ok(())
        }
        Bson::Array(items) => items.iter().try_for_each(|v| reaches_hidden(v, hidden)),
        // `$field` and `$$ROOT` read a value under another name.
        Bson::String(text) if text.starts_with('$') => Err(
            "A value that starts with $ is not accepted while this connection has hidden columns"
                .into(),
        ),
        Bson::String(text) if hidden.mentioned(text) => Err(named()),
        Bson::RegularExpression(regex) if hidden.mentioned(regex.pattern.as_str()) => Err(named()),
        _ => Ok(()),
    }
}

/// Removes hidden fields from a document, at any depth.
fn strip(document: &Document, hidden: &Hidden) -> Document {
    fn value(value: &Bson, hidden: &Hidden) -> Bson {
        match value {
            Bson::Document(document) => Bson::Document(strip(document, hidden)),
            Bson::Array(items) => Bson::Array(items.iter().map(|v| value_of(v, hidden)).collect()),
            Bson::String(text) => Bson::String(hidden.cell(text.clone())),
            Bson::JavaScriptCode(code) if hidden.mentioned(code) => Bson::String(HIDDEN.into()),
            Bson::JavaScriptCodeWithScope(_) => Bson::String(HIDDEN.into()),
            other => other.clone(),
        }
    }
    fn value_of(v: &Bson, hidden: &Hidden) -> Bson {
        value(v, hidden)
    }
    document
        .iter()
        .filter(|(key, _)| !key.split('.').any(|part| hidden.names(part)))
        .map(|(key, v)| (key.clone(), value(v, hidden)))
        .collect()
}

/// A document as the assistant may see it, or `None` if it cannot be cleaned.
fn shown(text: &str, hidden: &Hidden) -> Option<String> {
    if hidden.is_empty() {
        return Some(text.to_owned());
    }
    // One too long to be shown whole cannot be read back.
    let document = documents::parse(text).ok()?;
    Some(documents::extended(&strip(&document, hidden)))
}

fn child(kind: &str, database: Option<&str>) -> NodeRef {
    NodeRef {
        kind: kind.into(),
        database: database.map(str::to_owned),
        ..Default::default()
    }
}

fn unavailable() -> Failure {
    Failure::Database(DbError::other("This connection does not store documents"))
}

#[async_trait]
impl EngineTools for Mongo {
    fn check_read(&self, args: &ReadArgs, hidden: &Hidden) -> Result<String, String> {
        let find = find_args(args)?;
        check_place(&find.database, Some(&find.collection))?;
        let query = find_query(find);
        let (filter, sort, projection) = query.parse().map_err(|e| {
            // The message is the app's own; it may hold the operator it names.
            e.values
                .args
                .first()
                .map_or(e.message.clone(), |a| e.message.replace("{0}", a))
        })?;
        if !hidden.is_empty() {
            for document in [Some(&filter), sort.as_ref(), projection.as_ref()]
                .into_iter()
                .flatten()
            {
                reaches_hidden(&Bson::Document(document.clone()), hidden)?;
            }
            // Only which fields to keep, never a new one made of others.
            let chooses = |v: &Bson| {
                matches!(
                    v,
                    Bson::Int32(_) | Bson::Int64(_) | Bson::Double(_) | Bson::Boolean(_)
                )
            };
            if projection.is_some_and(|p| !p.values().all(chooses)) {
                return Err(
                    "While this connection has hidden columns, a projection only says \
                            which fields to keep, with 1 or 0"
                        .into(),
                );
            }
        }
        let mut statement = query.text(&CollectionRef {
            database: find.database.clone(),
            name: find.collection.clone(),
        });
        // What the user is asked to approve says where the reading starts.
        if find.skip > 0 {
            statement.push_str(&format!("\nskip {}", find.skip));
        }
        Ok(statement)
    }

    async fn run_read(
        &self,
        target: Target<'_>,
        args: &ReadArgs,
        rows: usize,
    ) -> Result<Reading, Failure> {
        self.check_read(args, target.hidden)?;
        let find = find_args(args)?;
        let store = target.session.documents().ok_or_else(unavailable)?;
        let collection = CollectionRef {
            database: find.database.clone(),
            name: find.collection.clone(),
        };
        let page = store
            .find(&collection, &find_query(find), find.skip, rows as u32)
            .await?;
        let mut size = 0;
        let mut truncated = false;
        let mut found = Vec::new();
        let mut withheld = 0;
        for document in page.documents {
            let Some(text) = shown(&document.text, target.hidden) else {
                withheld += 1;
                continue;
            };
            size += text.len();
            if size > MAX_ANSWER {
                truncated = true;
                break;
            }
            found.push(text);
        }
        Ok(Reading {
            rows: found.len() as u64,
            content: json!({
                "documents": found,
                "total": page.total,
                "withheld": withheld,
                "truncated": truncated,
            }),
        })
    }

    async fn describe_schema(
        &self,
        target: Target<'_>,
        args: &SchemaArgs,
    ) -> Result<Value, Failure> {
        let hidden = target.hidden;
        let visible = |path: &str| !path.split('.').any(|part| hidden.names(part));
        if let Some(collection) = &args.collection {
            let database = args.database.as_deref().unwrap_or_default();
            check_place(database, Some(collection))?;
            let store = target.session.documents().ok_or_else(unavailable)?;
            let structure = store
                .structure(&CollectionRef {
                    database: database.to_owned(),
                    name: collection.clone(),
                })
                .await?;
            let fields: Vec<_> = structure
                .fields
                .iter()
                .filter(|f| visible(&f.path))
                .map(|f| json!({ "path": f.path, "types": f.types, "count": f.count }))
                .collect();
            let indexes: Vec<_> = structure
                .indexes
                .iter()
                .filter(|i| {
                    !hidden.mentioned(&i.name)
                        && !hidden.mentioned(&i.keys)
                        && !hidden.mentioned(&i.options)
                })
                .map(|i| json!({ "name": i.name, "keys": i.keys, "unique": i.unique }))
                .collect();
            return Ok(json!({
                "database": database,
                "collection": collection,
                "sampled": structure.sampled,
                "fields": fields,
                "indexes": indexes,
            }));
        }
        let databases = match &args.database {
            Some(database) => {
                check_place(database, None)?;
                vec![database.clone()]
            }
            None => target
                .session
                .children(&child("databases", None))
                .await?
                .into_iter()
                .map(|n| n.label)
                .filter(|name| check_place(name, None).is_ok())
                .collect(),
        };
        let mut described = Vec::new();
        for database in databases {
            let names = |nodes: Vec<crate::drivers::Node>| -> Vec<String> {
                nodes.into_iter().map(|n| n.label).collect()
            };
            let collections = target
                .session
                .children(&child("collections", Some(&database)))
                .await?;
            let views = target
                .session
                .children(&child("views", Some(&database)))
                .await?;
            described.push(json!({
                "database": database,
                "collections": names(collections),
                "views": names(views),
            }));
        }
        Ok(json!({ "databases": described }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden() -> Hidden {
        Hidden::new(&["*.password_hash".into()])
    }

    fn read(filter: &str, projection: &str) -> ReadArgs {
        ReadArgs {
            query: None,
            find: Some(FindArgs {
                database: "shop".into(),
                collection: "users".into(),
                filter: filter.into(),
                projection: projection.into(),
                ..FindArgs::default()
            }),
        }
    }

    /// Those of `finds` that were not refused.
    fn accepted<'a>(finds: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        finds
            .iter()
            .copied()
            .filter(|(filter, projection)| {
                Mongo
                    .check_read(&read(filter, projection), &hidden())
                    .is_ok()
            })
            .collect()
    }

    #[test]
    fn says_how_many_documents_a_find_skips() {
        // Arrange
        let mut args = read("", "");
        args.find.as_mut().unwrap().skip = 40;

        // Act
        let statement = Mongo.check_read(&args, &Hidden::default());

        // Assert
        assert_eq!(statement.as_deref(), Ok("find shop.users\nskip 40"));
    }

    #[test]
    fn refuses_a_find_that_names_or_copies_a_hidden_field() {
        // Arrange
        let finds = [
            (r#"{"password_hash": {"$regex": "^a"}}"#, ""),
            (r#"{"auth.PASSWORD_HASH": 1}"#, ""),
            (r#"{"\u0070assword_hash": 1}"#, ""),
            (r#"{"$expr": {"$eq": [1, 1]}}"#, ""),
            (r#"{"$text": {"$search": "a"}}"#, ""),
            ("", r#"{"x": "$password_hash"}"#),
            ("", r#"{"x": "$$ROOT"}"#),
            ("", r#"{"x": {"$objectToArray": "$$ROOT"}}"#),
        ];

        // Act
        let accepted = accepted(&finds);

        // Assert
        assert_eq!(accepted, Vec::<(&str, &str)>::new());
    }

    #[test]
    fn refuses_a_filter_that_runs_javascript() {
        // Act
        let result = Mongo.check_read(&read(r#"{"$where": "true"}"#, ""), &Hidden::default());

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_the_users_of_the_server() {
        // Arrange
        let mut args = read("", "");
        args.find.as_mut().unwrap().database = "admin".into();
        args.find.as_mut().unwrap().collection = "system.users".into();

        // Act
        let result = Mongo.check_read(&args, &Hidden::default());

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn removes_hidden_fields_at_any_depth() {
        // Arrange
        let document = r#"{"a": [{"password_hash": "s3cret", "b": 1}], "password_hash": "s3cret"}"#;

        // Act
        let shown = shown(document, &hidden()).unwrap();

        // Assert
        assert!(!shown.contains("s3cret"), "{shown}");
    }

    #[test]
    fn withholds_a_document_it_cannot_read_back() {
        // Act
        let shown = shown(r#"{"a": "cut…"#, &hidden());

        // Assert
        assert!(shown.is_none());
    }
}
