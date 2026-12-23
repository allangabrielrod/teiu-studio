//! Reads the tables and foreign keys of one schema, for the ER diagram.

use tokio_postgres::Client;

use super::{DiagramColumn, DiagramRelation, DiagramTable, SchemaDiagram};

/// The tables of the schema named by `$1`. Partitions are left out: their parent
/// stands for them.
macro_rules! tables {
    ($alias:literal) => {
        concat!(
            $alias,
            ".relkind IN ('r', 'p', 'f') AND NOT ",
            $alias,
            ".relispartition"
        )
    };
}

const COLUMNS: &str = concat!(
    "SELECT c.relname::text, a.attname::text, format_type(a.atttypid, a.atttypmod), \
            EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid AND i.indisprimary \
                    AND a.attnum = ANY((i.indkey::int2[])[0:i.indnkeyatts - 1])), \
            EXISTS (SELECT 1 FROM pg_constraint k WHERE k.conrelid = c.oid AND k.contype = 'f' \
                    AND a.attnum = ANY(k.conkey)) \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     LEFT JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
     WHERE n.nspname = $1 AND ",
    tables!("c"),
    " ORDER BY c.relname, a.attnum"
);

/// Foreign keys with both ends in the schema.
const RELATIONS: &str = concat!(
    "SELECT c.relname::text, \
            ARRAY(SELECT a.attname::text FROM unnest(k.conkey) WITH ORDINALITY AS u(attnum, ord) \
                  JOIN pg_attribute a ON a.attrelid = k.conrelid AND a.attnum = u.attnum \
                  ORDER BY u.ord), \
            f.relname::text, \
            ARRAY(SELECT a.attname::text FROM unnest(k.confkey) WITH ORDINALITY AS u(attnum, ord) \
                  JOIN pg_attribute a ON a.attrelid = k.confrelid AND a.attnum = u.attnum \
                  ORDER BY u.ord) \
     FROM pg_constraint k \
     JOIN pg_class c ON c.oid = k.conrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
     JOIN pg_class f ON f.oid = k.confrelid JOIN pg_namespace m ON m.oid = f.relnamespace \
     WHERE k.contype = 'f' AND n.nspname = $1 AND m.nspname = $1 AND ",
    tables!("c"),
    " AND ",
    tables!("f"),
    " ORDER BY c.relname, k.conname"
);

pub(super) async fn read(
    client: &Client,
    schema: &str,
) -> std::result::Result<SchemaDiagram, (tokio_postgres::Error, &'static str)> {
    let rows = client
        .query(COLUMNS, &[&schema])
        .await
        .map_err(|e| (e, COLUMNS))?;
    let mut tables: Vec<DiagramTable> = Vec::new();
    for row in &rows {
        let name: String = row.get(0);
        if tables.last().is_none_or(|table| table.name != name) {
            tables.push(DiagramTable {
                name,
                columns: Vec::new(),
            });
        }
        // Null for a table without columns.
        if let (Some(table), Some(column)) = (tables.last_mut(), row.get::<_, Option<String>>(1)) {
            table.columns.push(DiagramColumn {
                name: column,
                data_type: row.get(2),
                primary: row.get(3),
                foreign: row.get(4),
            });
        }
    }
    let relations = client
        .query(RELATIONS, &[&schema])
        .await
        .map_err(|e| (e, RELATIONS))?
        .iter()
        .map(|row| DiagramRelation {
            table: row.get(0),
            columns: row.get(1),
            target: row.get(2),
            target_columns: row.get(3),
        })
        .collect();
    Ok(SchemaDiagram { tables, relations })
}
