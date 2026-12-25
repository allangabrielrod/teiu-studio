//! Reads the tables and foreign keys of one MySQL database, for the ER diagram.
//! A database is what MySQL calls a schema: there is nothing below it.

use super::mysql::{MySqlSession, field};
use super::{DiagramColumn, DiagramRelation, DiagramTable, Result, SchemaDiagram};

/// Views are left out. A partitioned table is listed once.
const COLUMNS: &str = "SELECT c.table_name, c.column_name, c.column_type \
     FROM information_schema.tables t \
     JOIN information_schema.columns c \
       ON c.table_schema = t.table_schema AND c.table_name = t.table_name \
     WHERE t.table_schema = ? AND t.table_type = 'BASE TABLE' \
     ORDER BY c.table_name, c.ordinal_position";

/// The columns of every primary and foreign key. A primary key is found by its
/// name: `column_key` also says `PRI` of a unique index that stands in for one.
const KEYS: &str = "SELECT table_name, constraint_name, column_name, referenced_table_name, \
            referenced_column_name, referenced_table_schema = table_schema \
     FROM information_schema.key_column_usage \
     WHERE table_schema = ? \
       AND (constraint_name = 'PRIMARY' OR referenced_table_name IS NOT NULL) \
     ORDER BY table_name, constraint_name, ordinal_position";

pub(super) async fn read(session: &MySqlSession, database: &str) -> Result<SchemaDiagram> {
    let mut tables: Vec<DiagramTable> = Vec::new();
    for row in session.catalog(COLUMNS, &[database]).await? {
        let name = field(&row, 0);
        if tables.last().is_none_or(|table| table.name != name) {
            tables.push(DiagramTable {
                name,
                columns: Vec::new(),
            });
        }
        if let Some(table) = tables.last_mut() {
            table.columns.push(DiagramColumn {
                name: field(&row, 1),
                data_type: field(&row, 2),
                primary: false,
                foreign: false,
            });
        }
    }

    let mut relations: Vec<DiagramRelation> = Vec::new();
    // The foreign key the last relation was made from.
    let mut last = None;
    for row in session.catalog(KEYS, &[database]).await? {
        let (table, column, target) = (field(&row, 0), field(&row, 2), field(&row, 3));
        let found = tables
            .iter_mut()
            .find(|t| t.name == table)
            .and_then(|t| t.columns.iter_mut().find(|c| c.name == column));
        // Null, read as empty, for a primary key.
        if target.is_empty() {
            if let Some(found) = found {
                found.primary = true;
            }
            continue;
        }
        if let Some(found) = found {
            found.foreign = true;
        }
        // Lines join only tables of this diagram.
        if field(&row, 5) != "1" || !tables.iter().any(|t| t.name == target) {
            continue;
        }
        let key = (table.clone(), field(&row, 1));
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
            relation.target_columns.push(field(&row, 4));
        }
    }
    Ok(SchemaDiagram { tables, relations })
}
