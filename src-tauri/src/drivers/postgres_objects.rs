//! Definitions and `DROP` statements of the objects of the tree, written from the
//! catalog so that the server quotes every name.

use tokio_postgres::Client;

use super::postgres::db_error;
use super::{DbError, NodeRef, Result};

/// The `pg_class.relkind`s a node of the tree can stand for.
fn relation_kinds(kind: &str) -> Option<&'static str> {
    match kind {
        "table" => Some("rpf"),
        "view" => Some("v"),
        "matview" => Some("m"),
        "sequence" => Some("S"),
        _ => None,
    }
}

const RELATION: &str = "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE n.nspname = $1 AND c.relname = $2 AND strpos($3, c.relkind::text) > 0";

/// A function is named in the tree by its identity signature, which tells overloads apart.
const FUNCTION: &str = "FROM pg_proc p JOIN pg_namespace n ON n.oid = p.pronamespace \
     WHERE n.nspname = $1 AND p.prokind IN ('f', 'p') \
     AND p.proname || '(' || pg_get_function_identity_arguments(p.oid) || ')' = $2";

const TYPE: &str = "FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
     WHERE n.nspname = $1 AND t.typname = $2";

async fn texts(client: &Client, sql: &str, args: &[&str]) -> Result<Vec<String>> {
    let args: Vec<&(dyn tokio_postgres::types::ToSql + Sync)> =
        args.iter().map(|a| a as _).collect();
    let rows = client
        .query(sql, &args)
        .await
        .map_err(|e| db_error(e, sql))?;
    Ok(rows.iter().map(|row| row.get(0)).collect())
}

async fn text(client: &Client, sql: &str, args: &[&str]) -> Result<String> {
    texts(client, sql, args)
        .await?
        .pop()
        .ok_or_else(|| DbError::other("This object no longer exists"))
}

fn parts(object: &NodeRef) -> Result<(&str, &str)> {
    match (&object.schema, &object.name) {
        (Some(schema), Some(name)) => Ok((schema, name)),
        _ => Err(DbError::other("This object no longer exists")),
    }
}

pub(super) async fn drop_statement(client: &Client, object: &NodeRef) -> Result<String> {
    let (schema, name) = parts(object)?;
    if let Some(kinds) = relation_kinds(&object.kind) {
        let sql = format!(
            "SELECT format('DROP %s %I.%I;', CASE c.relkind WHEN 'v' THEN 'VIEW' \
             WHEN 'm' THEN 'MATERIALIZED VIEW' WHEN 'S' THEN 'SEQUENCE' \
             WHEN 'f' THEN 'FOREIGN TABLE' ELSE 'TABLE' END, n.nspname, c.relname) {RELATION}"
        );
        return text(client, &sql, &[schema, name, kinds]).await;
    }
    let sql = match object.kind.as_str() {
        "function" => format!(
            "SELECT format('DROP %s %I.%I(%s);', CASE p.prokind WHEN 'p' THEN 'PROCEDURE' \
             ELSE 'FUNCTION' END, n.nspname, p.proname, \
             pg_get_function_identity_arguments(p.oid)) {FUNCTION}"
        ),
        "type" => format!(
            "SELECT format('DROP %s %I.%I;', CASE t.typtype WHEN 'd' THEN 'DOMAIN' \
             ELSE 'TYPE' END, n.nspname, t.typname) {TYPE}"
        ),
        other => return Err(DbError::other("Unknown tree node: {0}").arg(other)),
    };
    text(client, &sql, &[schema, name]).await
}

pub(super) async fn definition(client: &Client, object: &NodeRef) -> Result<String> {
    let (schema, name) = parts(object)?;
    match object.kind.as_str() {
        "table" => table(client, schema, name).await,
        "view" | "matview" => {
            let sql = format!(
                "SELECT format(E'CREATE %s %I.%I AS\\n%s', CASE c.relkind WHEN 'm' \
                 THEN 'MATERIALIZED VIEW' ELSE 'VIEW' END, n.nspname, c.relname, \
                 pg_get_viewdef(c.oid, true)) {RELATION}"
            );
            let kinds = relation_kinds(&object.kind).unwrap_or_default();
            text(client, &sql, &[schema, name, kinds]).await
        }
        "function" => {
            let sql = format!("SELECT pg_get_functiondef(p.oid) {FUNCTION}");
            text(client, &sql, &[schema, name]).await
        }
        "sequence" => {
            let sql = "SELECT format(E'CREATE SEQUENCE %I.%I\\n    AS %s\\n    INCREMENT BY %s\\n    \
                 MINVALUE %s\\n    MAXVALUE %s\\n    START WITH %s\\n    CACHE %s%s;', \
                 n.nspname, c.relname, format_type(s.seqtypid, NULL), s.seqincrement, s.seqmin, \
                 s.seqmax, s.seqstart, s.seqcache, CASE WHEN s.seqcycle THEN E'\\n    CYCLE' ELSE '' END) \
                 FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid \
                 JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.nspname = $1 AND c.relname = $2";
            text(client, sql, &[schema, name]).await
        }
        "type" => {
            let sql = format!(
                "SELECT CASE t.typtype \
                 WHEN 'e' THEN format('CREATE TYPE %I.%I AS ENUM (%s);', n.nspname, t.typname, \
                     (SELECT string_agg(quote_literal(e.enumlabel), ', ' ORDER BY e.enumsortorder) \
                      FROM pg_enum e WHERE e.enumtypid = t.oid)) \
                 WHEN 'd' THEN format('CREATE DOMAIN %I.%I AS %s%s%s%s;', n.nspname, t.typname, \
                     format_type(t.typbasetype, t.typtypmod), \
                     CASE WHEN t.typnotnull THEN ' NOT NULL' ELSE '' END, \
                     ' DEFAULT ' || t.typdefault, \
                     (SELECT string_agg(format(E'\\n    CONSTRAINT %I %s', k.conname, \
                             pg_get_constraintdef(k.oid)), '' ORDER BY k.conname) \
                      FROM pg_constraint k WHERE k.contypid = t.oid AND k.contype = 'c')) \
                 ELSE format(E'CREATE TYPE %I.%I AS (\\n%s\\n);', n.nspname, t.typname, \
                     (SELECT string_agg(format('    %I %s', a.attname, \
                             format_type(a.atttypid, a.atttypmod)), E',\\n' ORDER BY a.attnum) \
                      FROM pg_attribute a WHERE a.attrelid = t.typrelid AND a.attnum > 0 \
                      AND NOT a.attisdropped)) \
                 END {TYPE}"
            );
            text(client, &sql, &[schema, name]).await
        }
        other => Err(DbError::other("Unknown tree node: {0}").arg(other)),
    }
}

/// Columns, constraints and indexes. Triggers, grants and comments are left out.
async fn table(client: &Client, schema: &str, name: &str) -> Result<String> {
    let args = [schema, name, "rpf"];
    let sql = format!(
        "SELECT format('CREATE %sTABLE %I.%I', CASE WHEN c.relkind = 'f' THEN 'FOREIGN ' \
         WHEN c.relpersistence = 'u' THEN 'UNLOGGED ' ELSE '' END, n.nspname, c.relname) {RELATION}"
    );
    let head = text(client, &sql, &args).await?;

    let sql = format!(
        "SELECT COALESCE((SELECT format(' PARTITION OF %s %s', i.inhparent::regclass, \
                 pg_get_expr(c.relpartbound, c.oid)) \
             FROM pg_inherits i WHERE i.inhrelid = c.oid AND c.relispartition), '') {RELATION}"
    );
    let partition_of = text(client, &sql, &args).await?;

    let sql = format!(
        "SELECT COALESCE(' PARTITION BY ' || pg_get_partkeydef(c.oid), '') \
         || COALESCE((SELECT format(' SERVER %I', s.srvname) FROM pg_foreign_table f \
             JOIN pg_foreign_server s ON s.oid = f.ftserver WHERE f.ftrelid = c.oid), '') {RELATION}"
    );
    let tail = text(client, &sql, &args).await?;

    let mut body = Vec::new();
    // A partition takes its columns and constraints from its parent.
    if partition_of.is_empty() {
        let sql = format!(
            "SELECT format('%I %s%s%s', a.attname, format_type(a.atttypid, a.atttypmod), \
             CASE WHEN a.attgenerated = 's' THEN format(' GENERATED ALWAYS AS (%s) STORED', \
                      pg_get_expr(d.adbin, d.adrelid)) \
                  WHEN a.attgenerated = 'v' THEN format(' GENERATED ALWAYS AS (%s) VIRTUAL', \
                      pg_get_expr(d.adbin, d.adrelid)) \
                  WHEN a.attidentity = 'a' THEN ' GENERATED ALWAYS AS IDENTITY' \
                  WHEN a.attidentity = 'd' THEN ' GENERATED BY DEFAULT AS IDENTITY' \
                  ELSE COALESCE(' DEFAULT ' || pg_get_expr(d.adbin, d.adrelid), '') END, \
             CASE WHEN a.attnotnull THEN ' NOT NULL' ELSE '' END) \
             FROM pg_attribute a \
             LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
             WHERE a.attrelid = (SELECT c.oid {RELATION}) AND a.attnum > 0 \
             AND NOT a.attisdropped ORDER BY a.attnum"
        );
        body = texts(client, &sql, &args).await?;
        let sql = format!(
            "SELECT format('CONSTRAINT %I %s', k.conname, pg_get_constraintdef(k.oid)) \
             FROM pg_constraint k WHERE k.conrelid = (SELECT c.oid {RELATION}) \
             AND k.contype IN ('p', 'u', 'f', 'c', 'x') \
             ORDER BY strpos('pufcx', k.contype::text), k.conname"
        );
        body.extend(texts(client, &sql, &args).await?);
    }

    let mut script = head + &partition_of;
    if partition_of.is_empty() {
        script = format!("{script} (\n    {}\n)", body.join(",\n    "));
    }
    script = format!("{script}{tail};");

    let sql = format!(
        "SELECT pg_get_indexdef(i.indexrelid) || ';' FROM pg_index i \
         WHERE i.indrelid = (SELECT c.oid {RELATION}) AND NOT EXISTS \
         (SELECT 1 FROM pg_constraint k WHERE k.conindid = i.indexrelid AND k.conrelid = i.indrelid) \
         ORDER BY 1"
    );
    for index in texts(client, &sql, &args).await? {
        script = format!("{script}\n\n{index}");
    }
    Ok(script)
}
