//! Reads the tables and foreign keys of one Oracle schema, for the ER diagram.

use super::oracle::{COLUMN_TYPE, OracleSession};
use super::{DiagramColumn, DiagramRelation, DiagramTable, Result, SchemaDiagram};

/// Tables as the tree lists them, without what was dropped into the recycle bin.
fn columns_query() -> String {
    format!(
        "SELECT c.table_name, c.column_name, {COLUMN_TYPE}, \
           CASE WHEN EXISTS (SELECT 1 FROM all_constraints k \
             JOIN all_cons_columns p ON p.owner = k.owner AND p.constraint_name = k.constraint_name \
             WHERE k.constraint_type = 'P' AND k.owner = c.owner AND k.table_name = c.table_name \
               AND p.column_name = c.column_name) THEN 1 ELSE 0 END, \
           CASE WHEN EXISTS (SELECT 1 FROM all_constraints k \
             JOIN all_cons_columns p ON p.owner = k.owner AND p.constraint_name = k.constraint_name \
             WHERE k.constraint_type = 'R' AND k.owner = c.owner AND k.table_name = c.table_name \
               AND p.column_name = c.column_name) THEN 1 ELSE 0 END \
         FROM all_tab_columns c \
         JOIN all_tables t ON t.owner = c.owner AND t.table_name = c.table_name \
         WHERE c.owner = :1 AND t.nested = 'NO' AND t.secondary = 'N' AND t.dropped = 'NO' \
           AND NOT EXISTS (SELECT 1 FROM all_mviews m \
             WHERE m.owner = t.owner AND m.mview_name = t.table_name) \
         ORDER BY c.table_name, c.column_id"
    )
}

/// The foreign keys whose two tables are in the schema, a row for each column.
const KEYS: &str = "SELECT k.table_name, k.constraint_name, p.column_name, r.table_name, \
      q.column_name \
    FROM all_constraints k \
    JOIN all_cons_columns p ON p.owner = k.owner AND p.constraint_name = k.constraint_name \
    JOIN all_constraints r ON r.owner = k.r_owner AND r.constraint_name = k.r_constraint_name \
    JOIN all_cons_columns q ON q.owner = r.owner AND q.constraint_name = r.constraint_name \
      AND q.position = p.position \
    WHERE k.owner = :1 AND r.owner = k.owner AND k.constraint_type = 'R' \
    ORDER BY k.table_name, k.constraint_name, p.position";

pub(super) async fn read(session: &OracleSession, schema: &str) -> Result<SchemaDiagram> {
    let mut tables: Vec<DiagramTable> = Vec::new();
    for row in session.catalog(&columns_query(), &[schema]).await? {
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
    for row in session.catalog(KEYS, &[schema]).await? {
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
