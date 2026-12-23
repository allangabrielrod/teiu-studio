//! Writes the statements of the table editor. What is reviewed is what runs, so
//! the values are written into the SQL as quoted literals.

use super::{Change, ColumnValue, DbError, Result, TableRef};
use crate::import::Value;

fn checked(text: &str) -> Result<&str> {
    if text.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    Ok(text)
}

pub(super) fn identifier(name: &str) -> Result<String> {
    Ok(format!("\"{}\"", checked(name)?.replace('"', "\"\"")))
}

pub(super) fn qualified(table: &TableRef) -> Result<String> {
    Ok(format!(
        "{}.{}",
        identifier(&table.schema)?,
        identifier(&table.name)?
    ))
}

/// The server converts the literal to the column's type. A backslash needs the
/// `E''` form, which reads the same whatever `standard_conforming_strings` says.
pub(super) fn literal(value: Option<&str>) -> Result<String> {
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    let quoted = checked(value)?.replace('\'', "''");
    Ok(if quoted.contains('\\') {
        format!("E'{}'", quoted.replace('\\', "\\\\"))
    } else {
        format!("'{quoted}'")
    })
}

fn assignments(values: &[ColumnValue], separator: &str) -> Result<String> {
    let parts = values
        .iter()
        .map(|v| {
            Ok(format!(
                "{} = {}",
                identifier(&v.column)?,
                literal(v.value.as_deref())?
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(parts.join(separator))
}

/// The `WHERE` of one row. A statement is never written without it.
fn row_filter(key: &[ColumnValue]) -> Result<String> {
    if key.is_empty() || key.iter().any(|v| v.value.is_none()) {
        return Err(DbError::other("A row needs its whole primary key"));
    }
    assignments(key, " AND ")
}

/// The key, then what the row must still hold, so that a change made by someone
/// else in the meantime is not overwritten. Compared as the text that was loaded.
fn unchanged_row(key: &[ColumnValue], old: &[ColumnValue]) -> Result<String> {
    let mut filter = row_filter(key)?;
    for value in old
        .iter()
        .filter(|o| key.iter().all(|k| k.column != o.column))
    {
        filter.push_str(&format!(
            " AND {}::text IS NOT DISTINCT FROM {}",
            identifier(&value.column)?,
            literal(value.value.as_deref())?
        ));
    }
    Ok(filter)
}

fn statement(table: &str, change: &Change) -> Result<String> {
    Ok(match change {
        Change::Delete { key, old } => {
            format!("DELETE FROM {table} WHERE {};", unchanged_row(key, old)?)
        }
        Change::Update { key, values, old } => {
            if values.is_empty() {
                return Err(DbError::other("Nothing to change"));
            }
            format!(
                "UPDATE {table} SET {} WHERE {};",
                assignments(values, ", ")?,
                unchanged_row(key, old)?
            )
        }
        Change::Insert { values } if values.is_empty() => {
            format!("INSERT INTO {table} DEFAULT VALUES;")
        }
        Change::Insert { values } => {
            let columns = values
                .iter()
                .map(|v| identifier(&v.column))
                .collect::<Result<Vec<_>>>()?;
            let literals = values
                .iter()
                .map(|v| literal(v.value.as_deref()))
                .collect::<Result<Vec<_>>>()?;
            format!(
                "INSERT INTO {table} ({}) VALUES ({});",
                columns.join(", "),
                literals.join(", ")
            )
        }
    })
}

/// One `INSERT` of several rows. A missing value takes the column's default.
pub(super) fn insert(
    schema: &str,
    table: &str,
    columns: &[String],
    rows: &[Vec<Value>],
) -> Result<String> {
    let names = columns
        .iter()
        .map(|c| identifier(c))
        .collect::<Result<Vec<_>>>()?;
    let tuples = rows
        .iter()
        .map(|row| {
            let values = row
                .iter()
                .map(|value| match value {
                    Some(value) => literal(value.as_deref()),
                    None => Ok("DEFAULT".into()),
                })
                .collect::<Result<Vec<_>>>()?;
            Ok(format!("({})", values.join(", ")))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "INSERT INTO {}.{} ({}) VALUES {}",
        identifier(schema)?,
        identifier(table)?,
        names.join(", "),
        tuples.join(", ")
    ))
}

/// One statement per change: deletes first and inserts last, so a removed row
/// frees its unique values for the others.
pub(super) fn statements(table: &TableRef, changes: &[Change]) -> Result<Vec<String>> {
    let table = qualified(table)?;
    let mut ordered: Vec<&Change> = changes.iter().collect();
    ordered.sort_by_key(|change| match change {
        Change::Delete { .. } => 0,
        Change::Update { .. } => 1,
        Change::Insert { .. } => 2,
    });
    ordered.iter().map(|c| statement(&table, c)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> TableRef {
        TableRef {
            database: "shop_dev".into(),
            schema: "public".into(),
            name: "orders".into(),
        }
    }

    fn value(column: &str, value: Option<&str>) -> ColumnValue {
        ColumnValue {
            column: column.into(),
            value: value.map(str::to_owned),
        }
    }

    #[test]
    fn doubles_quotes_in_identifiers() {
        // Act
        let quoted = identifier("a\"; DROP TABLE x; --").unwrap();

        // Assert
        assert_eq!(quoted, "\"a\"\"; DROP TABLE x; --\"");
    }

    #[test]
    fn doubles_quotes_in_values() {
        // Act
        let quoted = literal(Some("O'Brien'; DROP TABLE x; --")).unwrap();

        // Assert
        assert_eq!(quoted, "'O''Brien''; DROP TABLE x; --'");
    }

    #[test]
    fn escapes_backslashes_so_the_server_setting_does_not_matter() {
        // Act
        let quoted = literal(Some("\\'")).unwrap();

        // Assert
        assert_eq!(quoted, "E'\\\\'''");
    }

    #[test]
    fn writes_null_without_quotes() {
        // Act
        let quoted = literal(None).unwrap();

        // Assert
        assert_eq!(quoted, "NULL");
    }

    #[test]
    fn refuses_the_nul_character() {
        // Act
        let result = literal(Some("a\0b"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_delete_without_a_key() {
        // Act
        let result = statements(
            &table(),
            &[Change::Delete {
                key: vec![],
                old: vec![],
            }],
        );

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_null_key_value() {
        // Arrange
        let change = Change::Delete {
            old: vec![],
            key: vec![value("id", None)],
        };

        // Act
        let result = statements(&table(), &[change]);

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn filters_an_update_by_every_key_column() {
        // Arrange
        let change = Change::Update {
            old: vec![],
            key: vec![value("order_id", Some("1")), value("line", Some("2"))],
            values: vec![value("qty", Some("3"))],
        };

        // Act
        let sql = statements(&table(), &[change]).unwrap();

        // Assert
        assert_eq!(
            sql,
            [
                "UPDATE \"public\".\"orders\" SET \"qty\" = '3' WHERE \"order_id\" = '1' AND \"line\" = '2';"
            ]
        );
    }

    #[test]
    fn inserts_defaults_when_no_value_was_typed() {
        // Act
        let sql = statements(&table(), &[Change::Insert { values: vec![] }]).unwrap();

        // Assert
        assert_eq!(sql, ["INSERT INTO \"public\".\"orders\" DEFAULT VALUES;"]);
    }

    #[test]
    fn orders_deletes_before_updates_and_inserts() {
        // Arrange
        let key = vec![value("id", Some("1"))];
        let changes = [
            Change::Insert { values: vec![] },
            Change::Update {
                old: vec![],
                key: key.clone(),
                values: vec![value("total", Some("1"))],
            },
            Change::Delete { key, old: vec![] },
        ];

        // Act
        let sql = statements(&table(), &changes).unwrap();

        // Assert
        let commands: Vec<&str> = sql.iter().map(|s| &s[..6]).collect();
        assert_eq!(commands, ["DELETE", "UPDATE", "INSERT"]);
    }
}
