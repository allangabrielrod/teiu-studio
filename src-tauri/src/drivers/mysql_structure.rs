//! The structure view of MySQL: reads a table from `information_schema` and
//! writes its `ADD COLUMN` statement. The type is the only part typed by the user
//! that is not quoted, so it is checked here.

use crate::drivers::Session as _;
use crate::versions::Feature;
use mysql_async::prelude::Queryable;
use mysql_async::{Conn, Row, Value};

use super::mysql::{MySqlSession, db_error, field, quote};
use super::{
    ColumnDefinition, DbError, Index, Result, ScriptSink, StructureColumn, TableRef, TableStructure,
};

/// In characters; the server refuses longer names.
const MAX_NAME_CHARS: usize = 64;

/// Seconds to wait for the table's lock. The server's own default is a year, and
/// every later query on the table would queue behind the waiting change.
const LOCK_WAIT: &str = "SET SESSION lock_wait_timeout = 10";

const NUMERIC: &[&str] = &[
    "tinyint",
    "smallint",
    "mediumint",
    "int",
    "integer",
    "bigint",
    "decimal",
    "dec",
    "numeric",
    "fixed",
    "float",
    "double",
    "real",
];

/// `serial` is left out: it also adds constraints.
const OTHER: &[&str] = &[
    "bit",
    "bool",
    "boolean",
    "date",
    "datetime",
    "timestamp",
    "time",
    "year",
    "char",
    "character",
    "varchar",
    "binary",
    "varbinary",
    "tinyblob",
    "blob",
    "mediumblob",
    "longblob",
    "tinytext",
    "text",
    "mediumtext",
    "longtext",
    "enum",
    "set",
    "json",
    "geometry",
    "point",
    "linestring",
    "polygon",
    "multipoint",
    "multilinestring",
    "multipolygon",
    "geometrycollection",
    "vector",
];

/// Types whose default the server only takes between parentheses.
const EXPRESSION_DEFAULT: &[&str] = &[
    "tinyblob",
    "blob",
    "mediumblob",
    "longblob",
    "tinytext",
    "text",
    "mediumtext",
    "longtext",
    "json",
];

/// Cuts a `'…'` string off the start of `text`. A backslash is refused, so that
/// the string ends in the same place whatever the server makes of it.
fn after_string(text: &str) -> Option<&str> {
    let mut rest = text.strip_prefix('\'')?;
    loop {
        let end = rest.find(['\'', '\\'])?;
        rest = rest[end..].strip_prefix('\'')?;
        match rest.strip_prefix('\'') {
            Some(after) => rest = after,
            None => return Some(rest),
        }
    }
}

/// Cuts what is between the parentheses of a type: the values of an `enum` or
/// `set`, or else one or two numbers.
fn after_arguments(mut text: &str, strings: bool) -> Option<&str> {
    let mut count = 0;
    loop {
        text = text.trim_start();
        text = if strings {
            after_string(text)?
        } else {
            let rest = text.trim_start_matches(|c: char| c.is_ascii_digit());
            (rest.len() < text.len()).then_some(rest)?
        };
        count += 1;
        text = text.trim_start();
        match text.strip_prefix(',') {
            Some(rest) if strings || count < 2 => text = rest,
            _ => return text.strip_prefix(')'),
        }
    }
}

fn word(text: &str) -> (String, &str) {
    let text = text.trim_start();
    let end = text
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    (text[..end].to_ascii_lowercase(), text[end..].trim_start())
}

/// Accepts one type and nothing else: no constraint, comment or second
/// statement. Returns it with its name in lower case.
fn data_type(text: &str) -> Result<(&str, String)> {
    let invalid = || DbError::other("This is not a valid column type");
    let text = text.trim();
    let (name, mut rest) = word(text);
    let numeric = NUMERIC.contains(&name.as_str());
    if !numeric && !OTHER.contains(&name.as_str()) {
        return Err(invalid());
    }
    let second = match name.as_str() {
        "double" => Some("precision"),
        "character" => Some("varying"),
        _ => None,
    };
    if let (next, after) = word(rest)
        && second == Some(next.as_str())
    {
        rest = after;
    }
    let listed = name == "enum" || name == "set";
    if let Some(arguments) = rest.strip_prefix('(') {
        rest = after_arguments(arguments, listed)
            .ok_or_else(invalid)?
            .trim_start();
    } else if listed {
        return Err(invalid());
    }
    while !rest.is_empty() {
        let (modifier, after) = word(rest);
        if !numeric || !["unsigned", "signed", "zerofill"].contains(&modifier.as_str()) {
            return Err(invalid());
        }
        rest = after;
    }
    Ok((text, name))
}

/// A string literal for a connection that reads backslashes as escapes, which
/// every connection of the app does.
fn literal(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('\'', "''")
        .replace('\0', "\\0");
    format!("'{escaped}'")
}

pub(super) fn add_column(table: &TableRef, column: &ColumnDefinition) -> Result<String> {
    if column.name.is_empty() {
        return Err(DbError::other("A column needs a name"));
    }
    if column.name.chars().count() > MAX_NAME_CHARS {
        return Err(DbError::other("This column name is too long"));
    }
    let (data_type, base) = data_type(&column.data_type)?;
    let mut sql = format!(
        "ALTER TABLE {}.{} ADD COLUMN {} {data_type} {}",
        quote(&table.schema),
        quote(&table.name),
        quote(&column.name),
        if column.nullable { "NULL" } else { "NOT NULL" },
    );
    // A default is a value, never an expression.
    if let Some(value) = &column.default {
        let value = literal(value);
        sql = if EXPRESSION_DEFAULT.contains(&base.as_str()) {
            format!("{sql} DEFAULT ({value})")
        } else {
            format!("{sql} DEFAULT {value}")
        };
    }
    sql.push(';');
    Ok(sql)
}

/// Runs the statement on a connection opened for it, so it never joins the
/// editor's transaction. It is prepared, so the server takes one command only.
pub(super) async fn run(conn: &mut Conn, sql: &str, sent: ScriptSink<'_>) -> Result<()> {
    conn.query_drop(LOCK_WAIT).await.map_err(db_error)?;
    sent(sql);
    conn.exec_drop(sql, ()).await.map_err(db_error)
}

fn optional(row: &Row, at: usize) -> Option<String> {
    match row.as_ref(at) {
        Some(Value::NULL) | None => None,
        Some(_) => Some(field(row, at)),
    }
}

/// The catalog writes the quotes of an expression with a backslash.
fn expression(text: &str) -> String {
    text.replace("\\'", "'")
}

/// The default of a column as a script would say it. `value` is the catalog's:
/// the text itself for a literal, the source for an expression.
fn default_text(
    value: Option<String>,
    data_type: &str,
    extra: &str,
    generation: &str,
) -> Option<String> {
    let extra = extra.to_ascii_lowercase();
    if extra.contains("auto_increment") {
        return Some("auto_increment".into());
    }
    if !generation.is_empty() {
        return Some(format!("GENERATED ALWAYS AS ({})", expression(generation)));
    }
    let value = value?;
    let text = if extra.contains("default_generated") {
        expression(&value)
    } else if NUMERIC.contains(&data_type) || data_type == "year" || data_type == "bit" {
        value
    } else {
        literal(&value)
    };
    Some(match extra.split_once("on update ") {
        Some((_, then)) => format!("{text} ON UPDATE {}", then.to_ascii_uppercase()),
        None => text,
    })
}

/// The columns and indexes of a table, from the catalog. Needs MySQL 8.0.13.
pub(super) async fn read(session: &MySqlSession, table: &TableRef) -> Result<TableStructure> {
    session.require(Feature::Structure).await?;
    let args = [table.schema.as_str(), table.name.as_str()];

    let sql = "SELECT column_name, column_type, is_nullable, column_default, data_type, extra, \
                      generation_expression \
               FROM information_schema.columns \
               WHERE table_schema = ? AND table_name = ? ORDER BY ordinal_position";
    let columns = session.catalog(sql, &args).await?;
    if columns.is_empty() {
        return Err(DbError::other("Table not found"));
    }

    // A key on part of a column, or on an expression, says so.
    let sql = "SELECT index_name, column_name, expression, non_unique, sub_part \
               FROM information_schema.statistics \
               WHERE table_schema = ? AND table_name = ? \
               ORDER BY index_name <> 'PRIMARY', index_name, seq_in_index";
    let mut indexes: Vec<Index> = Vec::new();
    // The column each part of an index names, for those on one column.
    let mut keyed: Vec<Vec<Option<String>>> = Vec::new();
    for row in session.catalog(sql, &args).await? {
        let name = field(&row, 0);
        let column = optional(&row, 1);
        let shown = match (&column, optional(&row, 4)) {
            (Some(column), Some(length)) => format!("{column}({length})"),
            (Some(column), None) => column.clone(),
            (None, _) => format!("({})", expression(&field(&row, 2))),
        };
        if indexes.last().is_none_or(|index| index.name != name) {
            indexes.push(Index {
                name,
                columns: Vec::new(),
                unique: field(&row, 3) == "0",
            });
            keyed.push(Vec::new());
        }
        if let (Some(index), Some(parts)) = (indexes.last_mut(), keyed.last_mut()) {
            index.columns.push(shown);
            parts.push(column);
        }
    }

    let sql = "SELECT column_name, referenced_table_schema, referenced_table_name, \
                      referenced_column_name \
               FROM information_schema.key_column_usage \
               WHERE table_schema = ? AND table_name = ? AND referenced_table_name IS NOT NULL \
               ORDER BY referenced_table_schema, referenced_table_name, referenced_column_name";
    let references: Vec<(String, String)> = session
        .catalog(sql, &args)
        .await?
        .iter()
        .map(|row| {
            let schema = field(row, 1);
            let target = format!("{}.{}", field(row, 2), field(row, 3));
            let target = if schema == table.schema {
                target
            } else {
                format!("{schema}.{target}")
            };
            (field(row, 0), target)
        })
        .collect();

    let columns = columns
        .iter()
        .map(|row| {
            let name = field(row, 0);
            let holds = |parts: &[Option<String>]| parts.iter().any(|p| p.as_ref() == Some(&name));
            let primary = indexes
                .iter()
                .zip(&keyed)
                .any(|(index, parts)| index.name == "PRIMARY" && holds(parts));
            let unique = indexes.iter().zip(&keyed).any(|(index, parts)| {
                index.name != "PRIMARY" && index.unique && parts.len() == 1 && holds(parts)
            });
            StructureColumn {
                data_type: field(row, 1),
                nullable: field(row, 2) == "YES",
                default: default_text(
                    optional(row, 3),
                    &field(row, 4),
                    &field(row, 5),
                    &field(row, 6),
                ),
                primary,
                unique,
                references: references
                    .iter()
                    .filter(|(column, _)| column == &name)
                    .map(|(_, target)| target.clone())
                    .collect(),
                name,
            }
        })
        .collect();

    Ok(TableStructure { columns, indexes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> TableRef {
        TableRef {
            database: "shop_dev".into(),
            schema: "shop_dev".into(),
            name: "orders".into(),
        }
    }

    fn column(name: &str, data_type: &str) -> ColumnDefinition {
        ColumnDefinition {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            default: None,
        }
    }

    fn with_default(data_type: &str, value: &str) -> ColumnDefinition {
        ColumnDefinition {
            default: Some(value.into()),
            ..column("note", data_type)
        }
    }

    #[test]
    fn writes_a_nullable_column_without_a_default() {
        // Act
        let sql = add_column(&table(), &column("note", "varchar(20)")).unwrap();

        // Assert
        assert_eq!(
            sql,
            "ALTER TABLE `shop_dev`.`orders` ADD COLUMN `note` varchar(20) NULL;"
        );
    }

    #[test]
    fn writes_the_default_as_a_quoted_value() {
        // Arrange
        let definition = ColumnDefinition {
            nullable: false,
            ..with_default("varchar(40)", r"x\'; DROP TABLE orders; --")
        };

        // Act
        let sql = add_column(&table(), &definition).unwrap();

        // Assert
        assert!(
            sql.ends_with(r"NOT NULL DEFAULT 'x\\''; DROP TABLE orders; --';"),
            "{sql}"
        );
    }

    #[test]
    fn puts_the_default_of_a_text_column_between_parentheses() {
        // Act
        let sql = add_column(&table(), &with_default("TEXT", "a")).unwrap();

        // Assert
        assert!(sql.ends_with("DEFAULT ('a');"), "{sql}");
    }

    #[test]
    fn quotes_the_column_name() {
        // Act
        let sql = add_column(&table(), &column("a` int, DROP COLUMN id; --", "int")).unwrap();

        // Assert
        assert!(sql.ends_with("ADD COLUMN `a`` int, DROP COLUMN id; --` int NULL;"));
    }

    #[test]
    fn accepts_the_types_of_the_server() {
        // Arrange
        let types = [
            "bigint",
            "INT UNSIGNED",
            "decimal(10, 2) unsigned zerofill",
            "double precision",
            "character varying(20)",
            "datetime(6)",
            "enum('new', 'it''s, (paid)')",
            "set('a','b')",
            "json",
        ];

        // Act
        let refused: Vec<_> = types.iter().filter(|t| data_type(t).is_err()).collect();

        // Assert
        assert!(refused.is_empty(), "{refused:?}");
    }

    #[test]
    fn refuses_anything_more_than_a_type() {
        // Arrange
        let types = [
            "",
            "int; DROP TABLE orders",
            "int, DROP COLUMN id",
            "int REFERENCES customers (id)",
            "int PRIMARY KEY",
            "int AUTO_INCREMENT",
            "int DEFAULT 1",
            "int NOT NULL",
            "int -- comment",
            "int # comment",
            "int /*! , DROP COLUMN id */",
            "varchar(20) COLLATE utf8mb4_bin",
            "varchar(20) unsigned",
            "int)",
            "int(1,2,3)",
            "serial",
            "enum",
            "enum('a') , DROP COLUMN id",
            r"enum('a\'), DROP COLUMN id; -- ')",
            "enum(\"a\")",
            "enum('a",
        ];

        // Act
        let accepted: Vec<_> = types.iter().filter(|t| data_type(t).is_ok()).collect();

        // Assert
        assert!(accepted.is_empty(), "{accepted:?}");
    }

    #[test]
    fn refuses_a_column_without_a_name() {
        // Act
        let result = add_column(&table(), &column("", "int"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn refuses_a_name_that_is_too_long() {
        // Act
        let result = add_column(&table(), &column(&"a".repeat(65), "int"));

        // Assert
        assert!(result.is_err());
    }

    #[test]
    fn counts_the_length_of_a_name_in_characters() {
        // Act
        let result = add_column(&table(), &column(&"é".repeat(64), "int"));

        // Assert
        assert!(result.is_ok());
    }

    #[test]
    fn shows_a_text_default_quoted() {
        // Act
        let text = default_text(Some(String::new()), "varchar", "", "");

        // Assert
        assert_eq!(text.as_deref(), Some("''"));
    }

    #[test]
    fn shows_an_expression_default_as_written() {
        // Act
        let text = default_text(
            Some("CURRENT_TIMESTAMP".into()),
            "datetime",
            "DEFAULT_GENERATED on update CURRENT_TIMESTAMP",
            "",
        );

        // Assert
        assert_eq!(
            text.as_deref(),
            Some("CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP")
        );
    }
}
