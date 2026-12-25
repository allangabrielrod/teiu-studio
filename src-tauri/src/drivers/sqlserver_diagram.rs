//! Reads the tables and foreign keys of one SQL Server schema, for the ER diagram.

use super::sqlserver::{SqlServerSession, literal, quote, type_of};
use super::{DiagramColumn, DiagramRelation, DiagramTable, Result, SchemaDiagram};

fn columns_query(database: &str, schema: &str) -> String {
    let data_type = type_of(database);
    format!(
        "SELECT o.name, c.name, {data_type}, \
           CASE WHEN EXISTS (SELECT 1 FROM {database}.sys.indexes i \
             JOIN {database}.sys.index_columns k \
               ON k.object_id = i.object_id AND k.index_id = i.index_id \
             WHERE i.is_primary_key = 1 AND k.object_id = c.object_id \
               AND k.column_id = c.column_id) THEN 1 ELSE 0 END, \
           CASE WHEN EXISTS (SELECT 1 FROM {database}.sys.foreign_key_columns f \
             WHERE f.parent_object_id = c.object_id \
               AND f.parent_column_id = c.column_id) THEN 1 ELSE 0 END \
         FROM {database}.sys.tables o \
         JOIN {database}.sys.schemas s ON s.schema_id = o.schema_id \
         JOIN {database}.sys.columns c ON c.object_id = o.object_id \
         WHERE s.name = {schema} AND o.is_ms_shipped = 0 \
         ORDER BY o.name, c.column_id"
    )
}

/// The foreign keys whose two tables are in the schema, a row for each column.
fn keys_query(database: &str, schema: &str) -> String {
    format!(
        "SELECT o.name, f.object_id, c.name, t.name, tc.name \
         FROM {database}.sys.foreign_keys f \
         JOIN {database}.sys.foreign_key_columns k ON k.constraint_object_id = f.object_id \
         JOIN {database}.sys.tables o ON o.object_id = f.parent_object_id \
         JOIN {database}.sys.tables t ON t.object_id = f.referenced_object_id \
         JOIN {database}.sys.schemas s ON s.schema_id = o.schema_id \
         JOIN {database}.sys.columns c \
           ON c.object_id = k.parent_object_id AND c.column_id = k.parent_column_id \
         JOIN {database}.sys.columns tc \
           ON tc.object_id = k.referenced_object_id AND tc.column_id = k.referenced_column_id \
         WHERE s.name = {schema} AND t.schema_id = o.schema_id \
         ORDER BY o.name, f.name, k.constraint_column_id"
    )
}

pub(super) async fn read(
    session: &SqlServerSession,
    database: &str,
    schema: &str,
) -> Result<SchemaDiagram> {
    let (database, schema) = (quote(database), literal(schema));
    let mut tables: Vec<DiagramTable> = Vec::new();
    for row in session.catalog(&columns_query(&database, &schema)).await? {
        let mut fields = row.into_iter().map(Option::unwrap_or_default);
        let mut field = || fields.next().unwrap_or_default();
        let (table, name, data_type) = (field(), field(), field());
        let (primary, foreign) = (field() == "1", field() == "1");
        if tables.last().is_none_or(|t| t.name != table) {
            tables.push(DiagramTable {
                name: table,
                columns: Vec::new(),
            });
        }
        if let Some(last) = tables.last_mut() {
            last.columns.push(DiagramColumn {
                name,
                data_type,
                primary,
                foreign,
            });
        }
    }

    let mut relations: Vec<DiagramRelation> = Vec::new();
    // The foreign key the last relation was made from.
    let mut last = None;
    for row in session.catalog(&keys_query(&database, &schema)).await? {
        let mut fields = row.into_iter().map(Option::unwrap_or_default);
        let mut field = || fields.next().unwrap_or_default();
        let (table, key, column, target, target_column) =
            (field(), field(), field(), field(), field());
        if last.as_ref() != Some(&key) {
            relations.push(DiagramRelation {
                table,
                columns: Vec::new(),
                target,
                target_columns: Vec::new(),
            });
            last = Some(key);
        }
        if let Some(relation) = relations.last_mut() {
            relation.columns.push(column);
            relation.target_columns.push(target_column);
        }
    }
    Ok(SchemaDiagram { tables, relations })
}
