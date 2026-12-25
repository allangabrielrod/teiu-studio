//! The structure of a table, Add column and the diagram of a keyspace.

use std::sync::atomic::Ordering;

use super::{CATALOG_TIMEOUT, CassandraSession, SchemaColumn, quote};
use crate::drivers::{
    ColumnDefinition, DbError, DiagramColumn, DiagramTable, ErrorKind, Index, Result,
    SchemaDiagram, ScriptSink, StructureColumn, TableRef, TableStructure,
};

/// A type name, with what it holds between `<` and `>`.
fn is_type(text: &str) -> bool {
    let mut depth = 0u32;
    // Whether a name may follow: at the start, after `<` and after `,`.
    let mut wants_name = true;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_ascii_alphanumeric() || c == '_' => {
                if !wants_name {
                    return false;
                }
                while chars
                    .next_if(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .is_some()
                {}
                wants_name = false;
            }
            '<' if !wants_name => (depth, wants_name) = (depth + 1, true),
            ',' if !wants_name && depth > 0 => wants_name = true,
            '>' if !wants_name && depth > 0 => depth -= 1,
            // Blanks go between parts, never inside `text static`.
            ' ' => {
                while chars.next_if_eq(&' ').is_some() {}
                if !wants_name && !matches!(chars.peek(), Some('<' | ',' | '>')) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    depth == 0 && !wants_name
}

/// Cassandra adds a column empty in every row: it has no default and no
/// `NOT NULL`.
pub(super) fn add_column_statement(table: &TableRef, column: &ColumnDefinition) -> Result<String> {
    if column.default.is_some() || !column.nullable {
        return Err(DbError::other(
            "A Cassandra column has no default and cannot be required",
        ));
    }
    if column.name.is_empty() {
        return Err(DbError::other("Enter the column's name"));
    }
    if !is_type(&column.data_type) {
        return Err(DbError::other("Enter one CQL type, such as list<text>"));
    }
    Ok(format!(
        "ALTER TABLE {}.{} ADD {} {}",
        quote(&table.schema),
        quote(&table.name),
        quote(&column.name),
        column.data_type.trim()
    ))
}

/// The column an index is on, from its options written as
/// `{'target': 'path'}`.
fn target(options: &str) -> Option<String> {
    let (_, rest) = options.split_once("'target': '")?;
    let (target, _) = rest.split_once('\'')?;
    Some(target.to_owned())
}

/// How the type of a column reads in the diagram: with `↑` or `↓` for the order
/// of a clustering column, and `static` for one of the whole partition.
fn drawn(column: &SchemaColumn) -> String {
    match (column.kind.as_str(), column.order.as_str()) {
        ("clustering", "desc") => format!("{} ↓", column.data_type),
        ("clustering", _) => format!("{} ↑", column.data_type),
        ("static", _) => format!("{} static", column.data_type),
        _ => column.data_type.clone(),
    }
}

impl CassandraSession {
    pub(super) async fn structure(&self, table: &TableRef) -> Result<TableStructure> {
        let mut tables = self.columns(&table.schema, Some(&table.name)).await?;
        let columns = tables
            .remove(&table.name)
            .ok_or_else(|| DbError::other("The table no longer exists"))?;
        let rows = self
            .rows(
                "SELECT index_name, options FROM system_schema.indexes \
                 WHERE keyspace_name = ? AND table_name = ?",
                (table.schema.as_str(), table.name.as_str()),
            )
            .await?;
        Ok(TableStructure {
            columns: columns
                .into_iter()
                .map(|c| StructureColumn {
                    primary: c.rank().0 < 2,
                    nullable: c.rank().0 == 2,
                    data_type: match c.kind.as_str() {
                        "static" => format!("{} static", c.data_type),
                        _ => c.data_type,
                    },
                    name: c.name,
                    default: None,
                    unique: false,
                    references: Vec::new(),
                })
                .collect(),
            indexes: rows
                .into_iter()
                .map(|row| {
                    let mut fields = row.into_iter().map(Option::unwrap_or_default);
                    Index {
                        name: fields.next().unwrap_or_default(),
                        columns: target(&fields.next().unwrap_or_default())
                            .into_iter()
                            .collect(),
                        unique: false,
                    }
                })
                .collect(),
        })
    }

    pub(super) async fn alter_add(
        &self,
        table: &TableRef,
        column: &ColumnDefinition,
        sent: ScriptSink<'_>,
    ) -> Result<()> {
        if !self.writable.load(Ordering::SeqCst) {
            return Err(DbError::new(
                ErrorKind::ReadOnly,
                "This connection is read-only",
            ));
        }
        let sql = add_column_statement(table, column)?;
        sent(&sql);
        tokio::time::timeout(CATALOG_TIMEOUT, self.write(&sql))
            .await
            .map_err(|_| {
                DbError::new(ErrorKind::Connection, "The server did not answer in time")
            })??;
        Ok(())
    }

    /// The tables of a keyspace. Cassandra has no foreign keys, so no lines.
    pub(super) async fn diagram(&self, keyspace: &str) -> Result<SchemaDiagram> {
        let views = self
            .names(
                "SELECT view_name FROM system_schema.views WHERE keyspace_name = ?",
                (keyspace,),
            )
            .await?;
        let tables = self
            .columns(keyspace, None)
            .await?
            .into_iter()
            .filter(|(name, _)| !views.contains(name))
            .map(|(name, columns)| DiagramTable {
                name,
                columns: columns
                    .iter()
                    .map(|c| DiagramColumn {
                        name: c.name.clone(),
                        data_type: drawn(c),
                        primary: c.rank().0 < 2,
                        foreign: false,
                    })
                    .collect(),
            })
            .collect();
        Ok(SchemaDiagram {
            tables,
            relations: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_a_nested_collection_as_a_type() {
        // Act
        let one = is_type("map<text, frozen<list<int>>>");

        // Assert
        assert!(one);
    }

    #[test]
    fn does_not_take_a_modifier_after_a_type() {
        // Act
        let one = is_type("text static");

        // Assert
        assert!(!one);
    }

    #[test]
    fn does_not_take_a_second_column_as_a_type() {
        // Act
        let one = is_type("text, other int");

        // Assert
        assert!(!one);
    }
}
