//! PostgreSQL, MySQL, SQL Server, Oracle and Cassandra. The query runs on a
//! session opened read-only, so the engine's own guard applies besides the
//! checks of [`crate::mcp::sql`].

use std::collections::HashSet;
use std::path::Path;

use async_trait::async_trait;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::{
    EngineTools, ExportArgs, Exported, Failure, ImportArgs, Load, MAX_ANSWER, Plan, ReadArgs,
    Reading, SampleArgs, SchemaArgs, Target, Write, WriteArgs, export_format, export_options,
    file_text, profiled,
};
use crate::drivers::{
    Engine, NodeRef, QueryEvent, Session, TableColumns, mysql_import, oracle_import,
    sqlserver_import,
};
use crate::export::{self, ExportSource, Format};
use crate::import::{self, ImportData, Statement};
use crate::mcp::files::Source;
use crate::mcp::hidden::Hidden;
use crate::mcp::sql::{
    CatalogColumn, CatalogTable, Kind, check_hidden, check_hidden_write, check_query, lex,
    plain_write,
};
use crate::mcp::text::{readable, scrub_plan};
use crate::{cql, drivers::cassandra, guard, mysql_script, oraclesql, tsql};

/// Tables described in one answer.
const MAX_TABLES: usize = 500;
/// A longer statement could not be read whole by the user who approves it.
const MAX_STATEMENT: usize = 20_000;
/// Characters of a script shown with the file that holds it.
const SHOWN_SCRIPT: usize = 20_000;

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
    /// Positions of the columns that hold binary data.
    binary: Vec<usize>,
    /// Oracle's type of each column.
    types: Vec<String>,
    truncated: bool,
    /// A value was cut.
    clipped: bool,
}

/// What is collected of a result. More than an answer takes, as hidden columns are
/// still to be dropped from it.
const MAX_COLLECTED: usize = 8 * MAX_ANSWER;

/// Runs a query and keeps its last result.
async fn run(session: &dyn Session, sql: &str, limit: usize) -> Result<Answer, Failure> {
    let mut answer = Answer::default();
    let mut size = 0;
    session
        .execute(sql, limit, &mut |event| match event {
            QueryEvent::Columns { names } => {
                answer = Answer {
                    columns: names,
                    ..Answer::default()
                };
                size = 0;
            }
            QueryEvent::ColumnTypes { types } => answer.types = types,
            QueryEvent::BinaryColumns { columns } => answer.binary = columns,
            // Without a row limit, only this keeps a whole table out of memory.
            QueryEvent::Rows { rows } => {
                for row in rows {
                    if size > MAX_COLLECTED {
                        answer.truncated = true;
                        break;
                    }
                    size += row.iter().flatten().map(String::len).sum::<usize>();
                    answer.rows.push(row);
                }
            }
            QueryEvent::StatementEnd {
                truncated, clipped, ..
            } => {
                answer.truncated |= truncated;
                answer.clipped |= clipped;
            }
        })
        .await?;
    Ok(answer)
}

/// Takes out the hidden columns and cuts the answer to size.
fn filtered(answer: Answer, drop: &HashSet<String>, hidden: &Hidden) -> Answer {
    let keep: Vec<usize> = answer
        .columns
        .iter()
        .enumerate()
        .filter(|(_, name)| !drop.contains(&name.to_lowercase()))
        .map(|(at, _)| at)
        .collect();
    let columns = keep.iter().map(|&at| answer.columns[at].clone()).collect();
    let binary = (0..keep.len())
        .filter(|&at| answer.binary.contains(&keep[at]))
        .collect();
    let types = keep
        .iter()
        .filter_map(|&at| answer.types.get(at).cloned())
        .collect();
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
    Answer {
        columns,
        rows,
        binary,
        types,
        truncated,
        clipped: answer.clipped,
    }
}

fn reading(answer: Answer) -> Reading {
    Reading {
        rows: answer.rows.len() as u64,
        content: json!({
            "columns": answer.columns,
            "rows": answer.rows,
            "truncated": answer.truncated || answer.clipped,
        }),
    }
}

/// Where the server looks for a bare name.
fn current_schema<'a>(engine: Engine, target: &Target<'a>) -> &'a str {
    match engine {
        Engine::Oracle => &target.profile.user,
        Engine::SqlServer => "dbo",
        _ => &target.profile.database,
    }
}

/// The one table, among those the connection reaches, that a request names.
fn find_table<'a>(
    tables: &'a [TableColumns],
    schema: Option<&str>,
    name: &str,
) -> Result<&'a TableColumns, Failure> {
    let matching: Vec<&TableColumns> = tables
        .iter()
        .filter(|t| t.table.eq_ignore_ascii_case(name))
        .filter(|t| schema.is_none_or(|s| t.schema.eq_ignore_ascii_case(s)))
        .collect();
    let exact: Vec<&&TableColumns> = matching
        .iter()
        .filter(|t| t.table == name && schema.is_none_or(|s| t.schema == s))
        .collect();
    match (exact.as_slice(), matching.as_slice()) {
        ([table], _) => Ok(table),
        (_, [table]) => Ok(table),
        (_, []) => Err(format!("There is no table {name}").into()),
        _ => Err(format!("Name the schema of {name} in `schema`").into()),
    }
}

fn quoted(engine: Engine, name: &str) -> String {
    match engine {
        Engine::Mysql => format!("`{}`", name.replace('`', "``")),
        Engine::SqlServer => format!("[{}]", name.replace(']', "]]")),
        _ => format!("\"{}\"", name.replace('"', "\"\"")),
    }
}

/// The first `rows` rows of a table, without its hidden columns. The names come
/// from the catalog, never from the request.
async fn sample(
    engine: Engine,
    target: &Target<'_>,
    schema: Option<&str>,
    table: &str,
    rows: usize,
) -> Result<Answer, Failure> {
    let tables = tables(target).await?;
    let found = find_table(&tables, schema, table)?;
    let columns = if target.hidden.is_empty() {
        "*".to_owned()
    } else {
        let catalog = catalog(target, engine).await?;
        let rules = catalog
            .iter()
            .find(|t| t.schema == found.schema && t.name == found.table)
            .ok_or_else(|| "The table could not be read".to_owned())?;
        let visible: Vec<String> = found
            .columns
            .iter()
            .filter(|c| !rules.hides(target.hidden, &c.name))
            .map(|c| quoted(engine, &c.name))
            .collect();
        if visible.is_empty() {
            return Err("Every column of this table is hidden".to_owned().into());
        }
        visible.join(", ")
    };
    let name = match found.schema.as_str() {
        "" => quoted(engine, &found.table),
        schema => format!(
            "{}.{}",
            quoted(engine, schema),
            quoted(engine, &found.table)
        ),
    };
    // One more, to know whether there are more.
    let limit = rows + 1;
    let sql = match engine {
        Engine::SqlServer => format!("SELECT TOP ({limit}) {columns} FROM {name}"),
        Engine::Oracle => {
            format!("SELECT {columns} FROM {name} FETCH FIRST {limit} ROWS ONLY")
        }
        _ => format!("SELECT {columns} FROM {name} LIMIT {limit}"),
    };
    let answer = run(target.session, &sql, rows).await?;
    Ok(filtered(answer, &HashSet::new(), target.hidden))
}

/// What `run_read` answers.
async fn read(
    engine: Engine,
    target: &Target<'_>,
    sql: &str,
    rows: usize,
) -> Result<Answer, Failure> {
    let databases = other_databases(engine, target.session, &target.profile.database).await?;
    let tokens = check_query(sql, engine, &databases)?;
    let drop = if target.hidden.is_empty() {
        HashSet::new()
    } else {
        let catalog = catalog(target, engine).await?;
        let current = current_schema(engine, target);
        check_hidden(&tokens, engine, &catalog, current, target.hidden)?
    };
    let answer = run(target.session, sql, rows).await?;
    Ok(filtered(answer, &drop, target.hidden))
}

/// The statements in a script, split as its driver splits them.
fn statement_count(engine: Engine, sql: &str) -> usize {
    match engine {
        Engine::Mysql => mysql_script::split(sql).len(),
        Engine::SqlServer => tsql::batches(sql).len(),
        Engine::Oracle => oraclesql::split(sql).len(),
        Engine::Cassandra => cql::split(sql).len(),
        _ => import::split(sql).len(),
    }
}

/// Whether a statement may remove something. When in doubt, it may.
fn destructive(engine: Engine, sql: &str) -> bool {
    plain_write(sql, engine).is_none() || !guard::analyze(engine, sql).is_empty()
}

/// The statements of a script file, checked as the import screen checks them.
fn script(engine: Engine, text: &str) -> Result<Vec<Statement>, Failure> {
    Ok(match engine {
        Engine::Mysql => mysql_import::statements(text)?,
        Engine::SqlServer => sqlserver_import::statements(text)?,
        Engine::Cassandra => cassandra::import::statements(text)?,
        Engine::Oracle => oracle_import::statements(text)?,
        _ => {
            let statements = import::split(text);
            import::refuse(&statements)?;
            statements
        }
    })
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
        let answer = read(self.0, &target, query(args)?, rows).await?;
        Ok(reading(answer))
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

    async fn sample_rows(
        &self,
        target: Target<'_>,
        args: &SampleArgs,
        rows: usize,
    ) -> Result<Reading, Failure> {
        let table = args
            .table
            .as_deref()
            .ok_or_else(|| "Name the table in `table`".to_owned())?;
        let answer = sample(self.0, &target, args.schema.as_deref(), table, rows).await?;
        Ok(reading(answer))
    }

    async fn er_diagram(&self, target: Target<'_>, args: &SchemaArgs) -> Result<Value, Failure> {
        let tables = tables(&target).await?;
        let wanted = args.schema.clone().unwrap_or_else(|| match self.0 {
            Engine::Postgres => "public".into(),
            _ => current_schema(self.0, &target).to_owned(),
        });
        // Only a schema whose tables the connection shows, under its own name.
        let schema = tables
            .iter()
            .map(|t| t.schema.as_str())
            .find(|s| *s == wanted)
            .or_else(|| {
                tables
                    .iter()
                    .map(|t| t.schema.as_str())
                    .find(|s| s.eq_ignore_ascii_case(&wanted))
            })
            .ok_or_else(|| format!("There are no tables in the schema {wanted}"))?;
        let diagram = target
            .session
            .schema_diagram(&target.profile.database, schema)
            .await?;
        let catalog = if target.hidden.is_empty() {
            Vec::new()
        } else {
            catalog(&target, self.0).await?
        };
        let hides = |table: &str, column: &str| {
            !target.hidden.is_empty()
                && catalog
                    .iter()
                    .find(|t| t.schema == schema && t.name == table)
                    .is_none_or(|t| t.hides(target.hidden, column))
        };
        let truncated = diagram.tables.len() > MAX_TABLES;
        let described: Vec<Value> = diagram
            .tables
            .iter()
            .take(MAX_TABLES)
            .map(|table| {
                let columns: Vec<Value> = table
                    .columns
                    .iter()
                    .filter(|c| !hides(&table.name, &c.name))
                    .map(|c| {
                        json!({
                            "name": c.name,
                            "type": target.hidden.cell(c.data_type.clone()),
                            "primary": c.primary,
                            "foreign": c.foreign,
                        })
                    })
                    .collect();
                json!({ "name": table.name, "columns": columns })
            })
            .collect();
        let relations: Vec<_> = diagram
            .relations
            .iter()
            .filter(|r| {
                !r.columns.iter().any(|c| hides(&r.table, c))
                    && !r.target_columns.iter().any(|c| hides(&r.target, c))
            })
            .collect();
        Ok(json!({
            "schema": schema,
            "tables": described,
            "relations": relations,
            "truncated": truncated,
        }))
    }

    async fn explain(&self, target: Target<'_>, args: &ReadArgs) -> Result<Value, Failure> {
        let sql = query(args)?;
        let databases = other_databases(self.0, target.session, &target.profile.database).await?;
        check_query(sql, self.0, &databases)?;
        let mut plan = target.session.explain(sql, &mut |_| {}).await?;
        scrub_plan(&mut plan, target.profile);
        if plan.to_string().len() > MAX_ANSWER {
            return Err("The plan is too long to return".to_owned().into());
        }
        Ok(json!({ "plan": plan }))
    }

    async fn profile(
        &self,
        target: Target<'_>,
        _database: Option<&str>,
        rows: usize,
    ) -> Result<Value, Failure> {
        let snapshot = target.session.statement_stats().await?;
        profiled(snapshot, &target, rows)
    }

    fn check_write(&self, args: &WriteArgs, hidden: &Hidden) -> Result<Write, String> {
        let (Some(sql), None) = (&args.query, &args.change) else {
            return Err("Give the statement to run in `query`".into());
        };
        if sql.len() > MAX_STATEMENT || !readable(sql) {
            return Err("Send a shorter statement, without control or invisible characters".into());
        }
        if statement_count(self.0, sql) != 1 {
            return Err("Send one statement at a time".into());
        }
        if !hidden.is_empty() {
            let named = lex(sql, self.0)?.iter().any(|token| match token.kind {
                Kind::Word | Kind::Quoted => hidden.names(&token.text),
                Kind::Text => hidden.mentioned(&token.text),
                _ => false,
            });
            if named {
                return Err("The statement names a hidden column".into());
            }
        }
        Ok(Write {
            statement: sql.clone(),
            destructive: destructive(self.0, sql),
            rows: plain_write(sql, self.0).flatten(),
        })
    }

    async fn run_write(&self, target: Target<'_>, args: &WriteArgs) -> Result<Value, Failure> {
        let sql = self.check_write(args, target.hidden)?.statement;
        // A statement that cannot be read is left to the user who approved it.
        if let Ok(tokens) = lex(&sql, self.0) {
            let databases =
                other_databases(self.0, target.session, &target.profile.database).await?;
            let reaches = tokens.windows(2).any(|pair| {
                pair[1].text == "."
                    && databases
                        .iter()
                        .any(|d| d.eq_ignore_ascii_case(&pair[0].text))
            });
            if reaches {
                return Err("Only the database of this connection can be written"
                    .to_owned()
                    .into());
            }
        }
        if !target.hidden.is_empty() {
            let catalog = catalog(&target, self.0).await?;
            let current = current_schema(self.0, &target);
            check_hidden_write(&sql, self.0, &catalog, current, target.hidden)?;
        }
        let mut affected = 0;
        target
            .session
            .execute(&sql, 1, &mut |event| {
                if let QueryEvent::StatementEnd { affected: n, .. } = event {
                    affected += n;
                }
            })
            .await?;
        // Oracle keeps the change until it is committed.
        if self.0 == Engine::Oracle {
            target.session.execute("COMMIT", 1, &mut |_| {}).await?;
        }
        // Never the rows a statement may return: they could hold anything.
        Ok(json!({ "done": true, "affected": affected }))
    }

    fn check_export(&self, args: &ExportArgs, hidden: &Hidden) -> Result<(), String> {
        export_format(args, true)?;
        match (&args.table, &args.query, &args.find, &args.pattern) {
            (Some(_), None, None, None) => Ok(()),
            (None, Some(query), None, None) if args.schema.is_none() => {
                let args = ReadArgs {
                    query: Some(query.clone()),
                    find: None,
                };
                self.check_read(&args, hidden).map(|_| ())
            }
            _ => Err("Give either `table` or `query`".into()),
        }
    }

    async fn export(
        &self,
        target: Target<'_>,
        args: &ExportArgs,
        rows: usize,
        path: &Path,
        cancel: watch::Receiver<bool>,
    ) -> Result<Exported, Failure> {
        let format = export_format(args, true)?;
        let answer = match (&args.table, &args.query) {
            (Some(table), None) => {
                sample(self.0, &target, args.schema.as_deref(), table, rows).await?
            }
            (None, Some(query)) => read(self.0, &target, query, rows).await?,
            _ => return Err("Give either `table` or `query`".to_owned().into()),
        };
        if answer.clipped && format == Format::Sql {
            return Err("A value is too long to be written as SQL".to_owned().into());
        }
        let truncated = answer.truncated || answer.clipped;
        let source = ExportSource::Results {
            name: String::new(),
            columns: answer.columns,
            rows: answer.rows,
            binary: answer.binary,
            types: answer.types,
        };
        let rows =
            export::export(path, source, export_options(format, self.0), None, cancel).await?;
        Ok(Exported { rows, truncated })
    }

    async fn plan_import(
        &self,
        target: Target<'_>,
        args: &ImportArgs,
        file: &Source,
    ) -> Result<Plan, Failure> {
        let text = file_text(file)?;
        let format = import::Format::of(&file.path)
            .ok_or_else(|| "Only CSV, JSON, SQL and CQL files can be imported".to_owned())?;
        if args.database.is_some() || args.collection.is_some() {
            return Err("Name a table, not a collection".to_owned().into());
        }
        if format == import::Format::Sql {
            if !target.hidden.is_empty() {
                return Err(
                    "This connection has hidden columns, so no script is imported: only CSV or \
                     JSON rows"
                        .to_owned()
                        .into(),
                );
            }
            let statements = script(self.0, text)?;
            let removing = statements
                .iter()
                .filter(|s| destructive(self.0, &s.sql))
                .count();
            let mut shown = format!(
                "run {} statements, {removing} of which may remove data. Where the server cannot \
                 undo a statement, it stays done if a later one fails.\n\n{text}",
                statements.len()
            );
            if let Some((end, _)) = shown.char_indices().nth(SHOWN_SCRIPT) {
                shown.truncate(end);
                shown.push_str("\n… (the rest of the file is not shown)");
            }
            return Ok(Plan {
                load: Load::Sql(ImportData::Script(statements)),
                summary: shown,
                destructive: removing > 0,
                rows: None,
            });
        }
        let table = args
            .table
            .as_deref()
            .ok_or_else(|| "Name the table in `table`".to_owned())?;
        let tables = tables(&target).await?;
        let found = find_table(&tables, args.schema.as_deref(), table)?;
        let rows = if format == import::Format::Csv {
            import::parse_csv(text)?
        } else {
            import::parse_json(text)?
        };
        if !target.hidden.is_empty() {
            let catalog = catalog(&target, self.0).await?;
            let rules = catalog
                .iter()
                .find(|t| t.schema == found.schema && t.name == found.table);
            let hidden = rows.columns.iter().any(|column| {
                target.hidden.names(column)
                    && rules.is_none_or(|t| {
                        t.columns
                            .iter()
                            .filter(|c| c.name.eq_ignore_ascii_case(column))
                            .any(|c| t.hides(target.hidden, &c.name))
                    })
            });
            if hidden {
                return Err("The file writes a hidden column".to_owned().into());
            }
        }
        let count = rows.rows.len() as u64;
        Ok(Plan {
            summary: format!(
                "add {count} rows to {}.{} (columns: {})",
                found.schema,
                found.table,
                rows.columns.join(", ")
            ),
            load: Load::Sql(ImportData::Rows {
                schema: found.schema.clone(),
                table: found.table.clone(),
                rows,
            }),
            destructive: false,
            rows: Some(count),
        })
    }

    async fn import(
        &self,
        target: Target<'_>,
        load: Load,
        cancel: watch::Receiver<bool>,
    ) -> Result<Value, Failure> {
        let Load::Sql(data) = load else {
            return Err("This file is not for an SQL engine".to_owned().into());
        };
        let done = target.session.import(&data, cancel).await?;
        Ok(json!({ "rows": done.rows, "statements": done.statements }))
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
            ..Answer::default()
        };
        let drop = HashSet::from(["password_hash".to_owned()]);

        // Act
        let kept = filtered(answer, &drop, &Hidden::default());

        // Assert
        assert_eq!(kept.rows, [[Some("1".into())]]);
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
