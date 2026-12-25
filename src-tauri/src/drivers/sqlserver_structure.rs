//! The structure view of SQL Server: reads a table from the catalog views and
//! writes its `ALTER TABLE … ADD` statement. The type is the only part typed by
//! the user that is not quoted, so it is checked here.

use super::sqlserver::{Link, SqlServerSession, db_error, literal, quote, type_of};
use super::{
    ColumnDefinition, DbError, Index, Result, ScriptSink, StructureColumn, TableRef, TableStructure,
};

/// In characters; the server refuses longer names.
const MAX_NAME_CHARS: usize = 128;

/// Milliseconds to wait for the table's lock. The server waits forever on its
/// own, and every later query on the table would queue behind the waiting change.
const LOCK_WAIT: &str = "SET LOCK_TIMEOUT 10000";

/// Types that take nothing between parentheses.
const PLAIN: &[&str] = &[
    "bigint",
    "bit",
    "date",
    "datetime",
    "geography",
    "geometry",
    "hierarchyid",
    "image",
    "int",
    "json",
    "money",
    "ntext",
    "real",
    "rowversion",
    "smalldatetime",
    "smallint",
    "smallmoney",
    "sql_variant",
    "text",
    "tinyint",
    "uniqueidentifier",
    "xml",
];

/// Types that may take one number.
const SIZED: &[&str] = &[
    "binary",
    "char",
    "datetime2",
    "datetimeoffset",
    "float",
    "nchar",
    "nvarchar",
    "time",
    "varbinary",
    "varchar",
];

/// Types that may take `max`.
const UNBOUNDED: &[&str] = &["nvarchar", "varbinary", "varchar"];

/// Types that may take a precision and a scale.
const SCALED: &[&str] = &["decimal", "numeric"];

fn number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Accepts one type and nothing else: no constraint, comment or second
/// statement. Returns it with its name in lower case.
fn data_type(text: &str) -> Result<(&str, String)> {
    let invalid = || DbError::other("This is not a valid column type");
    let text = text.trim();
    let (name, arguments) = match text.split_once('(') {
        Some((name, rest)) => (
            name.trim_end(),
            Some(rest.strip_suffix(')').ok_or_else(invalid)?),
        ),
        None => (text, None),
    };
    let name = name.to_ascii_lowercase();
    let n = name.as_str();
    let known = PLAIN.contains(&n) || SIZED.contains(&n) || SCALED.contains(&n);
    let fits = match arguments.map(|a| a.split(',').map(str::trim).collect::<Vec<_>>()) {
        None => true,
        Some(a) => match a.as_slice() {
            [one] if one.eq_ignore_ascii_case("max") => UNBOUNDED.contains(&n),
            [one] => number(one) && (SIZED.contains(&n) || SCALED.contains(&n)),
            [precision, scale] => number(precision) && number(scale) && SCALED.contains(&n),
            _ => false,
        },
    };
    if !known || !fits {
        return Err(invalid());
    }
    Ok((text, name))
}

/// The literal of a default, which is a value and never an expression.
fn default_value(base: &str, value: &str) -> Result<String> {
    if !matches!(base, "binary" | "varbinary" | "image") {
        return Ok(literal(value));
    }
    value
        .strip_prefix("0x")
        .filter(|d| d.len() % 2 == 0 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|_| value.to_owned())
        .ok_or_else(|| DbError::other("{0} takes hexadecimal, such as 0x0A1B").arg("default"))
}

pub(super) fn add_column(table: &TableRef, column: &ColumnDefinition) -> Result<String> {
    if column.name.is_empty() {
        return Err(DbError::other("A column needs a name"));
    }
    if column.name.encode_utf16().count() > MAX_NAME_CHARS {
        return Err(DbError::other("This column name is too long"));
    }
    if column.name.contains('\0') {
        return Err(DbError::other("Text cannot contain the NUL character"));
    }
    // It would continue the line inside the literal, and be lost.
    if column
        .default
        .as_deref()
        .is_some_and(|d| d.contains("\\\n") || d.contains("\\\r"))
    {
        return Err(DbError::other(
            "A default cannot hold a backslash at the end of a line",
        ));
    }
    let (data_type, base) = data_type(&column.data_type)?;
    let mut sql = format!(
        "ALTER TABLE {}.{} ADD {} {data_type} {}",
        quote(&table.schema),
        quote(&table.name),
        quote(&column.name),
        if column.nullable { "NULL" } else { "NOT NULL" },
    );
    if let Some(value) = &column.default {
        sql = format!("{sql} DEFAULT {}", default_value(&base, value)?);
        // Without it, the rows already there would keep NULL.
        if column.nullable {
            sql = format!("{sql} WITH VALUES");
        }
    }
    sql.push(';');
    Ok(sql)
}

/// The server takes any default for an empty table and fails each later insert,
/// and cuts or replaces characters that do not fit, so the value is tried first.
async fn check_default(link: &mut Link, column: &ColumnDefinition) -> Result<()> {
    let Some(value) = &column.default else {
        return Ok(());
    };
    let (data_type, base) = data_type(&column.data_type)?;
    // Not a type a value can be converted to.
    if base == "rowversion" {
        return Ok(());
    }
    let value = default_value(&base, value)?;
    let same = match base.as_str() {
        "char" | "varchar" | "nchar" | "nvarchar" => format!(
            "IIF(RTRIM(CONVERT(nvarchar(max), CONVERT({data_type}, {value}))) \
             COLLATE Latin1_General_BIN2 = RTRIM({value}), 1, 0)"
        ),
        "binary" | "varbinary" => {
            format!("IIF(DATALENGTH(CONVERT({data_type}, {value})) >= DATALENGTH({value}), 1, 0)")
        }
        _ => format!("IIF(CONVERT({data_type}, {value}) IS NULL, 0, 1)"),
    };
    let found = link
        .rows(&format!("SELECT {same}"))
        .await
        .map_err(db_error)?;
    if found.first().and_then(|row| row[0].as_deref()) != Some("1") {
        return Err(DbError::other("The default value does not fit this type"));
    }
    Ok(())
}

/// Runs the statement on a connection opened for it, on the table's database, so
/// it never joins the editor's transaction.
pub(super) async fn run(
    link: &mut Link,
    table: &TableRef,
    column: &ColumnDefinition,
    sent: ScriptSink<'_>,
) -> Result<()> {
    let sql = add_column(table, column)?;
    link.run(LOCK_WAIT).await?;
    check_default(link, column).await?;
    sent(&sql);
    link.run(&sql).await
}

/// The columns and indexes of a table, from the catalog.
pub(super) async fn read(session: &SqlServerSession, table: &TableRef) -> Result<TableStructure> {
    let db = quote(&table.database);
    let object = literal(&format!(
        "{db}.{}.{}",
        quote(&table.schema),
        quote(&table.name)
    ));
    let object = format!("OBJECT_ID({object}, 'U')");
    let data_type = type_of(&db);

    let sql = format!(
        "SELECT c.name, {data_type}, c.is_nullable, \
           CASE WHEN c.is_identity = 1 THEN 'identity' \
                WHEN m.definition IS NOT NULL THEN 'AS ' + m.definition \
                ELSE d.definition END \
         FROM {db}.sys.columns c \
         LEFT JOIN {db}.sys.default_constraints d ON d.object_id = c.default_object_id \
         LEFT JOIN {db}.sys.computed_columns m \
           ON m.object_id = c.object_id AND m.column_id = c.column_id \
         WHERE c.object_id = {object} ORDER BY c.column_id"
    );
    let columns = session.catalog(&sql).await?;
    if columns.is_empty() {
        return Err(DbError::other("Table not found"));
    }

    // A columnstore index has no key columns: all of them are listed.
    let sql = format!(
        "SELECT i.name, c.name, i.is_unique, i.is_primary_key, i.has_filter \
         FROM {db}.sys.indexes i \
         JOIN {db}.sys.index_columns k ON k.object_id = i.object_id AND k.index_id = i.index_id \
         JOIN {db}.sys.columns c ON c.object_id = k.object_id AND c.column_id = k.column_id \
         WHERE i.object_id = {object} AND i.name IS NOT NULL \
           AND (k.key_ordinal > 0 OR i.type IN (5, 6)) \
         ORDER BY i.is_primary_key DESC, i.name, k.key_ordinal, k.index_column_id"
    );
    let mut indexes: Vec<Index> = Vec::new();
    // Whether each is the primary key, or covers only some rows.
    let mut kinds: Vec<(bool, bool)> = Vec::new();
    for row in session.catalog(&sql).await? {
        let text = |at: usize| row[at].clone().unwrap_or_default();
        let name = text(0);
        if indexes.last().is_none_or(|index| index.name != name) {
            indexes.push(Index {
                name,
                columns: Vec::new(),
                unique: text(2) == "1",
            });
            kinds.push((text(3) == "1", text(4) == "1"));
        }
        if let Some(index) = indexes.last_mut() {
            index.columns.push(text(1));
        }
    }

    let sql = format!(
        "SELECT c.name, s.name, t.name, r.name \
         FROM {db}.sys.foreign_key_columns k \
         JOIN {db}.sys.columns c \
           ON c.object_id = k.parent_object_id AND c.column_id = k.parent_column_id \
         JOIN {db}.sys.objects t ON t.object_id = k.referenced_object_id \
         JOIN {db}.sys.schemas s ON s.schema_id = t.schema_id \
         JOIN {db}.sys.columns r \
           ON r.object_id = k.referenced_object_id AND r.column_id = k.referenced_column_id \
         WHERE k.parent_object_id = {object} ORDER BY s.name, t.name, r.name"
    );
    let references: Vec<(String, String)> = session
        .catalog(&sql)
        .await?
        .into_iter()
        .map(|row| {
            let text = |at: usize| row[at].clone().unwrap_or_default();
            let schema = text(1);
            let target = format!("{}.{}", text(2), text(3));
            let target = if schema == table.schema {
                target
            } else {
                format!("{schema}.{target}")
            };
            (text(0), target)
        })
        .collect();

    let columns = columns
        .into_iter()
        .map(|row| {
            let name = row[0].clone().unwrap_or_default();
            let keys = || indexes.iter().zip(&kinds);
            let primary = keys().any(|(i, k)| k.0 && i.columns.contains(&name));
            let unique = keys()
                .any(|(i, k)| !k.0 && !k.1 && i.unique && i.columns == std::slice::from_ref(&name));
            StructureColumn {
                data_type: row[1].clone().unwrap_or_default(),
                nullable: row[2].as_deref() == Some("1"),
                default: row[3].clone(),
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
            schema: "dbo".into(),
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
        let sql = add_column(&table(), &column("note", "nvarchar(20)")).unwrap();

        // Assert
        assert_eq!(
            sql,
            "ALTER TABLE [dbo].[orders] ADD [note] nvarchar(20) NULL;"
        );
    }

    #[test]
    fn writes_the_default_as_a_value_for_the_rows_already_there() {
        // Arrange
        let definition = ColumnDefinition {
            default: Some("x'; DROP TABLE orders; --".into()),
            ..column("note", "varchar(40)")
        };

        // Act
        let sql = add_column(&table(), &definition).unwrap();

        // Assert
        assert!(
            sql.ends_with("NULL DEFAULT N'x''; DROP TABLE orders; --' WITH VALUES;"),
            "{sql}"
        );
    }

    #[test]
    fn quotes_the_column_name() {
        // Act
        let sql = add_column(&table(), &column("a] int; DROP TABLE x; --", "int")).unwrap();

        // Assert
        assert!(sql.ends_with("ADD [a]] int; DROP TABLE x; --] int NULL;"));
    }

    #[test]
    fn accepts_the_types_of_the_server() {
        // Arrange
        let types = [
            "bigint",
            "INT",
            "decimal(10, 2)",
            "numeric(5)",
            "nvarchar(MAX)",
            "datetime2(3)",
            "uniqueidentifier",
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
            "int, b int",
            "int REFERENCES customers (id)",
            "int IDENTITY",
            "int DEFAULT 1",
            "int NOT NULL",
            "int -- comment",
            "int)",
            "int(1)",
            "char(max)",
            "decimal(1,2,3)",
            "varchar(20) COLLATE Latin1_General_BIN2",
            "varchar(20)) DROP TABLE x --(",
            "[int]",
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
}
