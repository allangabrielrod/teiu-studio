//! Writes the `ADD COLUMN` statement of the structure view. The type is the only
//! part typed by the user that is not quoted, so it is checked here.

use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::Token;

use super::postgres_edit::{identifier, literal, qualified};
use super::{ColumnDefinition, DbError, Result, TableRef};

/// Longer names are silently cut by the server.
const MAX_NAME_BYTES: usize = 63;

/// Accepts one type name and nothing else: no constraint, quote, comment or
/// second statement.
fn data_type(text: &str) -> Result<&str> {
    let text = text.trim();
    let plain = text
        .chars()
        .all(|c| c.is_alphanumeric() || "_ .,()[]".contains(c));
    let whole = plain
        && Parser::new(&PostgreSqlDialect {})
            .try_with_sql(text)
            .is_ok_and(|mut parser| {
                parser.parse_data_type().is_ok() && parser.peek_token().token == Token::EOF
            });
    if !whole {
        return Err(DbError::other("This is not a valid column type"));
    }
    Ok(text)
}

pub(super) fn add_column(table: &TableRef, column: &ColumnDefinition) -> Result<String> {
    if column.name.is_empty() {
        return Err(DbError::other("A column needs a name"));
    }
    if column.name.len() > MAX_NAME_BYTES {
        return Err(DbError::other("This column name is too long"));
    }
    let mut sql = format!(
        "ALTER TABLE {} ADD COLUMN {} {}",
        qualified(table)?,
        identifier(&column.name)?,
        data_type(&column.data_type)?
    );
    // A default is a value, never an expression.
    if let Some(value) = &column.default {
        sql = format!("{sql} DEFAULT {}", literal(Some(value))?);
    }
    if !column.nullable {
        sql.push_str(" NOT NULL");
    }
    sql.push(';');
    Ok(sql)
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

    fn column(name: &str, data_type: &str) -> ColumnDefinition {
        ColumnDefinition {
            name: name.into(),
            data_type: data_type.into(),
            nullable: true,
            default: None,
        }
    }

    #[test]
    fn writes_a_nullable_column_without_a_default() {
        // Act
        let sql = add_column(&table(), &column("note", "text")).unwrap();

        // Assert
        assert_eq!(
            sql,
            "ALTER TABLE \"public\".\"orders\" ADD COLUMN \"note\" text;"
        );
    }

    #[test]
    fn writes_the_default_as_a_quoted_value() {
        // Arrange
        let definition = ColumnDefinition {
            nullable: false,
            default: Some("x'; DROP TABLE orders; --".into()),
            ..column("note", "text")
        };

        // Act
        let sql = add_column(&table(), &definition).unwrap();

        // Assert
        assert_eq!(
            sql,
            "ALTER TABLE \"public\".\"orders\" ADD COLUMN \"note\" text \
             DEFAULT 'x''; DROP TABLE orders; --' NOT NULL;"
        );
    }

    #[test]
    fn quotes_the_column_name() {
        // Act
        let sql = add_column(&table(), &column("a\" int, DROP COLUMN id; --", "int")).unwrap();

        // Assert
        assert!(sql.ends_with("ADD COLUMN \"a\"\" int, DROP COLUMN id; --\" int;"));
    }

    #[test]
    fn accepts_the_types_of_the_server() {
        // Arrange
        let types = [
            "bigint",
            "numeric(10, 2)",
            "varchar(20)",
            "double precision",
            "timestamp with time zone",
            "text[]",
            "public.order_status",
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
            "int REFERENCES customers",
            "int PRIMARY KEY",
            "int DEFAULT 1",
            "int NOT NULL",
            "int -- comment",
            "int /* comment */",
            "text COLLATE \"C\"",
            "int)",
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
    fn refuses_a_name_the_server_would_cut() {
        // Act
        let result = add_column(&table(), &column(&"a".repeat(64), "int"));

        // Assert
        assert!(result.is_err());
    }
}
