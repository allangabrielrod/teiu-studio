//! PostgreSQL, MySQL, SQL Server, Oracle and Cassandra. The query runs on a
//! session opened read-only, so the engine's own guard applies besides the
//! checks of [`crate::mcp::sql`].

use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::{Value, json};

use super::{EngineTools, Failure, MAX_ANSWER, ReadArgs, Reading, SchemaArgs, Target};
use crate::drivers::{Engine, NodeRef, QueryEvent, Session, TableColumns};
use crate::mcp::hidden::Hidden;
use crate::mcp::sql::{CatalogColumn, CatalogTable, Kind, check_hidden, check_query, lex};

/// Tables described in one answer.
const MAX_TABLES: usize = 500;

pub struct Sql(pub Engine);

fn query(args: &ReadArgs) -> Result<&str, String> {
    match (&args.query, &args.find) {
        (Some(query), None) => Ok(query),
        _ => Err("Give the query to run in `query`".into()),
    }
}

/// The databases a query of this connection may not reach into.
async fn other_databases(
    engine: Engine,
    session: &dyn Session,
    current: &str,
) -> Result<Vec<String>, Failure> {
    // PostgreSQL keeps a session to one database and Oracle has one.
    let separate = matches!(
        engine,
        Engine::Mysql | Engine::SqlServer | Engine::Cassandra
    );
    if !separate || current.is_empty() {
        return Ok(Vec::new());
    }
    let node = NodeRef {
        kind: "databases".into(),
        ..Default::default()
    };
    Ok(session
        .children(&node)
        .await?
        .into_iter()
        .map(|node| node.label)
        .filter(|name| !name.eq_ignore_ascii_case(current))
        .collect())
}

/// The tables the connection reaches.
async fn tables(target: &Target<'_>) -> Result<Vec<TableColumns>, Failure> {
    let mut tables = target.session.completion().await?;
    let current = &target.profile.database;
    if matches!(target.session.engine(), Engine::Mysql | Engine::Cassandra) && !current.is_empty() {
        tables.retain(|t| t.schema.eq_ignore_ascii_case(current));
    }
    Ok(tables)
}

/// Whether a value of the type can hold fields of its own.
fn is_document(engine: Engine, data_type: &str) -> bool {
    let data_type = data_type.to_ascii_lowercase();
    if ["json", "xml", "hstore", "sql_variant"]
        .iter()
        .any(|t| data_type.contains(t))
    {
        return true;
    }
    // Cassandra has collections and types of the user's own.
    engine == Engine::Cassandra
        && !"ascii bigint blob boolean counter date decimal double duration float inet int \
             smallint text time timestamp timeuuid tinyint uuid varchar varint"
            .split_ascii_whitespace()
            .any(|native| native == data_type)
}

/// Whether a value of the type shows fields without their names: an object of
/// Oracle's, a tuple or a type of the user's own in Cassandra.
fn is_opaque(engine: Engine, data_type: &str) -> bool {
    let data_type = data_type.to_ascii_lowercase();
    let plain = |names: &str, word: &str| names.split_ascii_whitespace().any(|n| n == word);
    match engine {
        Engine::Oracle => {
            let name = data_type.split(['(', ' ']).next().unwrap_or_default();
            !plain(
                "varchar2 nvarchar2 char nchar number float binary_float binary_double date \
                 timestamp interval raw long clob nclob blob bfile rowid urowid boolean json \
                 xmltype vector",
                name,
            )
        }
        Engine::Cassandra => !data_type
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .filter(|word| !word.is_empty() && !word.chars().all(|c| c.is_ascii_digit()))
            .all(|word| {
                plain(
                    "ascii bigint blob boolean counter date decimal double duration float inet \
                     int smallint text time timestamp timeuuid tinyint uuid varchar varint list \
                     set map frozen vector",
                    word,
                )
            }),
        // PostgreSQL's composites are asked for by name.
        _ => false,
    }
}

/// What PostgreSQL's columns do not say: which hold a composite, and which
/// tables hold the rows of another, as partitions do.
const POSTGRES_SHAPES: &str = "\
    WITH RECURSIVE parts(child, parent) AS (\
        SELECT inhrelid, inhparent FROM pg_inherits \
        UNION SELECT parts.child, i.inhparent FROM parts JOIN pg_inherits i ON i.inhrelid = parts.parent\
    ) \
    SELECT 'part', n.nspname::text, c.relname::text, p.relname::text FROM parts \
    JOIN pg_class c ON c.oid = parts.child JOIN pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_class p ON p.oid = parts.parent \
    UNION ALL \
    SELECT 'composite', n.nspname::text, c.relname::text, a.attname::text FROM pg_attribute a \
    JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
    JOIN pg_type t ON t.oid = a.atttypid \
    JOIN pg_type b ON b.oid = CASE WHEN t.typtype = 'd' THEN t.typbasetype ELSE t.oid END \
    LEFT JOIN pg_type e ON e.oid = b.typelem \
    WHERE a.attnum > 0 AND n.nspname !~ '^pg_' AND (b.typtype = 'c' OR e.typtype = 'c')";

async fn catalog(target: &Target<'_>, engine: Engine) -> Result<Vec<CatalogTable>, Failure> {
    let mut catalog: Vec<CatalogTable> = tables(target)
        .await?
        .into_iter()
        .map(|table| CatalogTable {
            schema: table.schema,
            name: table.table,
            view: table.view,
            also: Vec::new(),
            columns: table
                .columns
                .into_iter()
                .map(|c| CatalogColumn {
                    document: is_document(engine, &c.data_type),
                    opaque: is_opaque(engine, &c.data_type),
                    name: c.name,
                })
                .collect(),
        })
        .collect();
    if engine == Engine::Postgres {
        let answer = run(target.session, POSTGRES_SHAPES, 100_000).await?;
        for row in answer.rows {
            let [Some(kind), Some(schema), Some(name), Some(other)] =
                <[_; 4]>::try_from(row).map_err(|_| "The tables could not be read".to_owned())?
            else {
                continue;
            };
            let Some(table) = catalog
                .iter_mut()
                .find(|t| t.schema == schema && t.name == name)
            else {
                continue;
            };
            if kind == "part" {
                table.also.push(other);
            } else {
                for column in table.columns.iter_mut().filter(|c| c.name == other) {
                    column.document = true;
                    column.opaque = true;
                }
            }
        }
    }
    Ok(catalog)
}

#[derive(Default)]
struct Answer {
    columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    truncated: bool,
}

/// Runs a query and keeps its last result.
async fn run(session: &dyn Session, sql: &str, limit: usize) -> Result<Answer, Failure> {
    let mut answer = Answer::default();
    session
        .execute(sql, limit, &mut |event| match event {
            QueryEvent::Columns { names } => {
                answer = Answer {
                    columns: names,
                    ..Answer::default()
                };
            }
            QueryEvent::Rows { rows } => answer.rows.extend(rows),
            QueryEvent::StatementEnd {
                truncated, clipped, ..
            } => answer.truncated |= truncated || clipped,
            _ => {}
        })
        .await?;
    Ok(answer)
}

/// Takes out the hidden columns and cuts the answer to size.
fn filtered(answer: Answer, drop: &HashSet<String>, hidden: &Hidden) -> Reading {
    let keep: Vec<usize> = answer
        .columns
        .iter()
        .enumerate()
        .filter(|(_, name)| !drop.contains(&name.to_lowercase()))
        .map(|(at, _)| at)
        .collect();
    let columns: Vec<&String> = keep.iter().map(|&at| &answer.columns[at]).collect();
    let mut size = 0;
    let mut truncated = answer.truncated;
    let mut rows = Vec::new();
    for mut row in answer.rows {
        let row: Vec<Option<String>> = keep
            .iter()
            .filter_map(|&at| row.get_mut(at).map(Option::take))
            .map(|cell| cell.map(|text| hidden.cell(text)))
            .collect();
        size += row.iter().flatten().map(String::len).sum::<usize>();
        if size > MAX_ANSWER {
            truncated = true;
            break;
        }
        rows.push(row);
    }
    Reading {
        rows: rows.len() as u64,
        content: json!({ "columns": columns, "rows": rows, "truncated": truncated }),
    }
}

#[async_trait]
impl EngineTools for Sql {
    fn check_read(&self, args: &ReadArgs, hidden: &Hidden) -> Result<String, String> {
        let sql = query(args)?;
        check_query(sql, self.0, &[])?;
        if !hidden.is_empty() {
            for token in lex(sql, self.0)? {
                let named = match token.kind {
                    Kind::Word | Kind::Quoted => hidden.names(&token.text),
                    Kind::Text => hidden.mentioned(&token.text),
                    _ => false,
                };
                if named {
                    return Err("The query names a hidden column".into());
                }
            }
        }
        Ok(sql.to_owned())
    }

    async fn run_read(
        &self,
        target: Target<'_>,
        args: &ReadArgs,
        rows: usize,
    ) -> Result<Reading, Failure> {
        let sql = query(args)?;
        let profile = target.profile;
        let databases = other_databases(self.0, target.session, &profile.database).await?;
        let tokens = check_query(sql, self.0, &databases)?;
        let drop = if target.hidden.is_empty() {
            HashSet::new()
        } else {
            // Where the server looks for a bare name.
            let current = match self.0 {
                Engine::Oracle => profile.user.as_str(),
                Engine::SqlServer => "dbo",
                _ => profile.database.as_str(),
            };
            let catalog = catalog(&target, self.0).await?;
            check_hidden(&tokens, self.0, &catalog, current, target.hidden)?
        };
        let answer = run(target.session, sql, rows).await?;
        Ok(filtered(answer, &drop, target.hidden))
    }

    async fn describe_schema(
        &self,
        target: Target<'_>,
        args: &SchemaArgs,
    ) -> Result<Value, Failure> {
        let wanted = |filter: &Option<String>, name: &str| {
            filter
                .as_deref()
                .is_none_or(|f| f.eq_ignore_ascii_case(name))
        };
        let catalog = catalog(&target, self.0).await?;
        let types = tables(&target).await?;
        let mut described = Vec::new();
        let mut truncated = false;
        for table in &types {
            if !wanted(&args.schema, &table.schema) || !wanted(&args.table, &table.table) {
                continue;
            }
            if described.len() == MAX_TABLES {
                truncated = true;
                break;
            }
            let rules = catalog
                .iter()
                .find(|t| t.schema == table.schema && t.name == table.table);
            let hidden = |column: &str| {
                rules.is_none_or(|t| t.hides(target.hidden, column)) && !target.hidden.is_empty()
            };
            let columns: Vec<Value> = table
                .columns
                .iter()
                .filter(|c| !hidden(&c.name))
                .map(|c| json!({ "name": c.name, "type": target.hidden.cell(c.data_type.clone()) }))
                .collect();
            described.push(json!({
                "schema": table.schema,
                "name": table.table,
                "kind": if table.view { "view" } else { "table" },
                "hasHiddenColumns": columns.len() < table.columns.len(),
                "columns": columns,
            }));
        }
        Ok(json!({ "tables": described, "truncated": truncated }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_out_a_dropped_column_whatever_its_case() {
        // Arrange
        let answer = Answer {
            columns: vec!["ID".into(), "PASSWORD_HASH".into()],
            rows: vec![vec![Some("1".into()), Some("s3cret".into())]],
            truncated: false,
        };
        let drop = HashSet::from(["password_hash".to_owned()]);

        // Act
        let reading = filtered(answer, &drop, &Hidden::default());

        // Assert
        assert_eq!(reading.content["rows"], json!([["1"]]));
    }

    #[test]
    fn takes_a_cassandra_user_type_for_a_document() {
        // Act
        let document = is_document(Engine::Cassandra, "address");

        // Assert
        assert!(document);
    }

    #[test]
    fn takes_a_cassandra_tuple_for_opaque() {
        // Act
        let opaque = is_opaque(Engine::Cassandra, "frozen<tuple<text, int>>");

        // Assert
        assert!(opaque);
    }

    #[test]
    fn takes_an_oracle_object_type_for_opaque() {
        // Act
        let opaque = is_opaque(Engine::Oracle, "LOGIN_T");

        // Assert
        assert!(opaque);
    }

    #[test]
    fn takes_a_postgres_enum_for_a_plain_value() {
        // Act
        let document = is_document(Engine::Postgres, "order_status");

        // Assert
        assert!(!document);
    }
}
