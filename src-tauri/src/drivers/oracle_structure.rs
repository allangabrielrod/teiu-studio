//! The structure view of Oracle: reads a table from the dictionary and writes
//! its `ALTER TABLE … ADD` statement. The type is the only part typed by the
//! user that is not quoted, so it is checked here.

use super::oracle::{COLUMN_TYPE, Link, OracleSession};
use super::oracle_edit::{identifier, qualified};
use super::oracle_literal::{Kind, kind_of, literal};
use super::{
    ColumnDefinition, DbError, Index, Result, ScriptSink, StructureColumn, TableRef, TableStructure,
};

/// In bytes; the server refuses longer names.
const MAX_NAME_BYTES: usize = 128;
/// Seconds to wait for the table. The server would fail at once otherwise.
const LOCK_WAIT: &str = "ALTER SESSION SET DDL_LOCK_TIMEOUT = 10";

/// Types that take nothing between parentheses.
const PLAIN: &[&str] = &[
    "BINARY_DOUBLE",
    "BINARY_FLOAT",
    "BLOB",
    "BOOLEAN",
    "CLOB",
    "DATE",
    "INT",
    "INTEGER",
    "JSON",
    "NCLOB",
    "SMALLINT",
    "XMLTYPE",
];

fn number(text: &str) -> bool {
    !text.is_empty() && text.len() < 6 && text.bytes().all(|b| b.is_ascii_digit())
}

fn invalid() -> DbError {
    DbError::other("This is not a valid column type")
}

/// The words of a type and what each `(…)` holds, with the words in upper case.
/// Words, and each parenthesized group with the number of words before it.
type Pieces = (Vec<String>, Vec<(usize, String)>);

fn pieces(text: &str) -> Result<Pieces> {
    let (mut words, mut arguments) = (Vec::new(), Vec::new());
    let mut rest = text.trim();
    while !rest.is_empty() {
        if let Some(inside) = rest.strip_prefix('(') {
            let (held, after) = inside.split_once(')').ok_or_else(invalid)?;
            if words.is_empty() {
                return Err(invalid());
            }
            arguments.push((words.len() - 1, held.trim().to_ascii_uppercase()));
            rest = after.trim_start();
            continue;
        }
        let end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if end == 0 {
            return Err(invalid());
        }
        words.push(rest[..end].to_ascii_uppercase());
        rest = rest[end..].trim_start();
    }
    Ok((words, arguments))
}

/// Accepts one type and nothing else: no constraint, comment or second
/// statement. Returns it with the name the catalog would give it.
fn data_type(text: &str) -> Result<(&str, String)> {
    let text = text.trim();
    let (words, arguments) = pieces(text)?;
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    // What the word at `at` holds, if anything.
    let at = |at: usize| {
        let mut found = arguments.iter().filter(|(word, _)| *word == at);
        let held = found.next().map(|(_, held)| held.as_str());
        match found.next() {
            Some(_) => Err(invalid()),
            None => Ok(held),
        }
    };
    let only = |allowed: &[usize]| arguments.iter().all(|(word, _)| allowed.contains(word));
    let digits = |held: Option<&str>| held.is_none_or(number);
    let sized = |held: Option<&str>, units: bool| {
        held.is_some_and(|held| match held.split_once(' ') {
            Some((size, unit)) => units && number(size) && matches!(unit.trim(), "BYTE" | "CHAR"),
            None => number(held),
        })
    };
    let name = match words.as_slice() {
        [name] if PLAIN.contains(name) && arguments.is_empty() => (*name).to_owned(),
        [name @ ("NUMBER" | "DECIMAL" | "NUMERIC")] if only(&[0]) => {
            let fits = at(0)?.is_none_or(|held| {
                let parts: Vec<&str> = held.split(',').map(str::trim).collect();
                let scale = |s: &str| number(s.strip_prefix('-').unwrap_or(s));
                match parts.as_slice() {
                    [p] => number(p),
                    [p, s] => (number(p) || *p == "*") && scale(s),
                    _ => false,
                }
            });
            if !fits {
                return Err(invalid());
            }
            (*name).to_owned()
        }
        [name @ "FLOAT"] if only(&[0]) && digits(at(0)?) => (*name).to_owned(),
        [name @ ("VARCHAR2" | "CHAR")] if only(&[0]) => {
            // `CHAR` alone is one character; `VARCHAR2` needs a size.
            if !sized(at(0)?, true) && (*name != "CHAR" || at(0)?.is_some()) {
                return Err(invalid());
            }
            (*name).to_owned()
        }
        [name @ ("NVARCHAR2" | "NCHAR" | "RAW")] if only(&[0]) => {
            if !sized(at(0)?, false) && (*name != "NCHAR" || at(0)?.is_some()) {
                return Err(invalid());
            }
            (*name).to_owned()
        }
        ["TIMESTAMP"] if only(&[0]) && digits(at(0)?) => "TIMESTAMP".to_owned(),
        ["TIMESTAMP", "WITH", "TIME", "ZONE"] if only(&[0]) && digits(at(0)?) => {
            "TIMESTAMP WITH TIME ZONE".to_owned()
        }
        ["TIMESTAMP", "WITH", "LOCAL", "TIME", "ZONE"] if only(&[0]) && digits(at(0)?) => {
            "TIMESTAMP WITH LOCAL TIME ZONE".to_owned()
        }
        ["INTERVAL", "YEAR", "TO", "MONTH"] if only(&[1]) && digits(at(1)?) => {
            "INTERVAL YEAR TO MONTH".to_owned()
        }
        ["INTERVAL", "DAY", "TO", "SECOND"]
            if only(&[1, 3]) && digits(at(1)?) && digits(at(3)?) =>
        {
            "INTERVAL DAY TO SECOND".to_owned()
        }
        _ => return Err(invalid()),
    };
    Ok((text, name))
}

/// The kind a default is written as.
fn kind_for(name: &str) -> Kind {
    match name {
        "INT" | "INTEGER" | "SMALLINT" | "DECIMAL" | "NUMERIC" => Kind::Number,
        "XMLTYPE" => Kind::Xml,
        _ => kind_of(name, false),
    }
}

/// As Oracle reads a name typed without quotes: one in lower case is meant in
/// upper case.
fn column_name(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_$#".contains(&b));
    if plain {
        name.to_ascii_uppercase()
    } else {
        name.to_owned()
    }
}

pub(super) fn add_column(table: &TableRef, column: &ColumnDefinition) -> Result<String> {
    if column.name.is_empty() {
        return Err(DbError::other("A column needs a name"));
    }
    if column.name.len() > MAX_NAME_BYTES {
        return Err(DbError::other("This column name is too long"));
    }
    let name = identifier(&column_name(&column.name))?;
    let (data_type, base) = data_type(&column.data_type)?;
    let mut sql = format!("ALTER TABLE {} ADD ({name} {data_type}", qualified(table)?);
    if let Some(value) = &column.default {
        let value = literal(kind_for(&base), "default", Some(value))?;
        sql = format!("{sql} DEFAULT {value}");
    }
    if !column.nullable {
        sql.push_str(" NOT NULL");
    }
    sql.push_str(");");
    Ok(sql)
}

/// The server takes a default too long for the column of an empty table and
/// fails each later insert, so the value is tried first.
async fn check_default(link: &mut Link, column: &ColumnDefinition) -> Result<()> {
    let Some(value) = &column.default else {
        return Ok(());
    };
    let (data_type, base) = data_type(&column.data_type)?;
    let kind = kind_for(&base);
    let value = literal(kind, "default", Some(value))?;
    let same = match kind {
        // A cast cuts what does not fit.
        Kind::Char { .. } => format!(
            "CASE WHEN {value} IS NULL OR RTRIM(CAST({value} AS {data_type})) = RTRIM({value}) \
             THEN 1 ELSE 0 END"
        ),
        Kind::Raw => format!(
            "CASE WHEN {value} IS NULL \
             OR UTL_RAW.LENGTH(CAST({value} AS {data_type})) >= UTL_RAW.LENGTH({value}) \
             THEN 1 ELSE 0 END"
        ),
        Kind::Number
        | Kind::BinaryFloat
        | Kind::BinaryDouble
        | Kind::Date
        | Kind::Timestamp
        | Kind::TimestampTz
        | Kind::TimestampLtz
        | Kind::IntervalYm
        | Kind::IntervalDs => {
            format!("CASE WHEN CAST({value} AS {data_type}) IS NULL THEN 0 ELSE 1 END")
        }
        _ => return Ok(()),
    };
    let found = link
        .rows(format!("SELECT {same} FROM dual"), Vec::new())
        .await?;
    if found.first().and_then(|row| row[0].as_deref()) != Some("1") {
        return Err(DbError::other("The default value does not fit this type"));
    }
    Ok(())
}

/// Runs the statement on a connection opened for it, so it never joins the
/// editor's transaction.
pub(super) async fn run(
    link: &mut Link,
    table: &TableRef,
    column: &ColumnDefinition,
    sent: ScriptSink<'_>,
) -> Result<()> {
    let sql = add_column(table, column)?;
    link.execute(LOCK_WAIT.into()).await?;
    check_default(link, column).await?;
    sent(&sql);
    link.execute(sql.trim_end_matches(';').to_owned())
        .await
        .map(drop)
}

/// The columns and indexes of a table, from the dictionary.
pub(super) async fn read(session: &OracleSession, table: &TableRef) -> Result<TableStructure> {
    let names = [table.schema.as_str(), table.name.as_str()];
    let sql = format!(
        "SELECT c.column_name, {COLUMN_TYPE}, c.nullable, c.data_default, c.virtual_column, \
           (SELECT i.generation_type FROM all_tab_identity_cols i WHERE i.owner = c.owner \
            AND i.table_name = c.table_name AND i.column_name = c.column_name) \
         FROM all_tab_cols c WHERE c.owner = :1 AND c.table_name = :2 \
           AND c.user_generated = 'YES' ORDER BY c.column_id, c.internal_column_id"
    );
    let columns = session.catalog(&sql, &names).await?;
    if columns.is_empty() {
        return Err(DbError::other("Table not found"));
    }

    let sql = "SELECT i.index_name, c.column_name, i.uniqueness, e.column_expression, \
                 (SELECT MIN(k.constraint_type) FROM all_constraints k WHERE k.owner = i.table_owner \
                  AND k.table_name = i.table_name AND k.index_name = i.index_name \
                  AND k.constraint_type = 'P') \
               FROM all_indexes i \
               JOIN all_ind_columns c ON c.index_owner = i.owner AND c.index_name = i.index_name \
               LEFT JOIN all_ind_expressions e ON e.index_owner = c.index_owner \
                 AND e.index_name = c.index_name AND e.column_position = c.column_position \
               WHERE i.table_owner = :1 AND i.table_name = :2 AND i.index_type <> 'LOB' \
               ORDER BY 5 NULLS LAST, i.index_name, c.column_position";
    let mut indexes: Vec<Index> = Vec::new();
    let mut primary_indexes = Vec::new();
    for row in session.catalog(sql, &names).await? {
        let value = |at: usize| row[at].clone().unwrap_or_default();
        let name = value(0);
        if indexes.last().is_none_or(|index| index.name != name) {
            primary_indexes.push(row[4].is_some());
            indexes.push(Index {
                name,
                columns: Vec::new(),
                unique: value(2) == "UNIQUE",
            });
        }
        if let Some(index) = indexes.last_mut() {
            // A function-based index has a name of the server's for a column.
            index
                .columns
                .push(row[3].clone().unwrap_or_else(|| value(1)));
        }
    }

    // The primary key and the unique constraints, which may share an index.
    let sql = "SELECT k.constraint_type, p.column_name, \
                 (SELECT COUNT(*) FROM all_cons_columns n WHERE n.owner = k.owner \
                  AND n.constraint_name = k.constraint_name) \
               FROM all_constraints k JOIN all_cons_columns p ON p.owner = k.owner \
                 AND p.constraint_name = k.constraint_name \
               WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type IN ('P', 'U') \
                 AND k.status = 'ENABLED'";
    let keys = session.catalog(sql, &names).await?;

    let sql = "SELECT p.column_name, r.owner, r.table_name, q.column_name \
               FROM all_constraints k \
               JOIN all_cons_columns p ON p.owner = k.owner \
                 AND p.constraint_name = k.constraint_name \
               JOIN all_constraints r ON r.owner = k.r_owner \
                 AND r.constraint_name = k.r_constraint_name \
               JOIN all_cons_columns q ON q.owner = r.owner \
                 AND q.constraint_name = r.constraint_name AND q.position = p.position \
               WHERE k.owner = :1 AND k.table_name = :2 AND k.constraint_type = 'R' \
               ORDER BY r.owner, r.table_name, q.column_name";
    let references: Vec<(String, String)> = session
        .catalog(sql, &names)
        .await?
        .into_iter()
        .map(|row| {
            let value = |at: usize| row[at].clone().unwrap_or_default();
            let target = format!("{}.{}", value(2), value(3));
            let target = if value(1) == table.schema {
                target
            } else {
                format!("{}.{target}", value(1))
            };
            (value(0), target)
        })
        .collect();

    let columns = columns
        .into_iter()
        .map(|row| {
            let value = |at: usize| row[at].clone().unwrap_or_default();
            let name = value(0);
            let default = row[3].as_deref().map(str::trim).filter(|d| !d.is_empty());
            let default = if row[5].is_some() {
                Some("identity".to_owned())
            } else if value(4) == "YES" {
                default.map(|d| format!("AS ({d})"))
            } else {
                default.map(str::to_owned)
            };
            let is = |kind: &str| {
                keys.iter()
                    .any(|k| k[0].as_deref() == Some(kind) && k[1].as_deref() == Some(&name))
            };
            let unique = keys.iter().any(|k| {
                k[0].as_deref() == Some("U")
                    && k[1].as_deref() == Some(&name)
                    && k[2].as_deref() == Some("1")
            }) || indexes.iter().zip(&primary_indexes).any(|(i, primary)| {
                !primary && i.unique && i.columns == std::slice::from_ref(&name)
            });
            StructureColumn {
                primary: is("P"),
                unique,
                data_type: value(1),
                nullable: value(2) == "Y",
                default,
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
            database: "FREEPDB1".into(),
            schema: "TEIU".into(),
            name: "ORDERS".into(),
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
    fn writes_a_name_typed_in_lower_case_in_upper_case() {
        // Act
        let sql = add_column(&table(), &column("note", "VARCHAR2(20)")).unwrap();

        // Assert
        assert_eq!(
            sql,
            "ALTER TABLE \"TEIU\".\"ORDERS\" ADD (\"NOTE\" VARCHAR2(20));"
        );
    }

    #[test]
    fn keeps_a_name_typed_in_mixed_case() {
        // Act
        let sql = add_column(&table(), &column("Note", "DATE")).unwrap();

        // Assert
        assert!(sql.contains("\"Note\""), "{sql}");
    }

    #[test]
    fn writes_the_default_as_a_value() {
        // Arrange
        let definition = ColumnDefinition {
            default: Some("x'); DROP TABLE orders; --".into()),
            nullable: false,
            ..column("note", "varchar2(40 char)")
        };

        // Act
        let sql = add_column(&table(), &definition).unwrap();

        // Assert
        assert!(
            sql.ends_with("DEFAULT 'x''); DROP TABLE orders; --' NOT NULL);"),
            "{sql}"
        );
    }

    #[test]
    fn accepts_the_types_of_the_server() {
        // Arrange
        let types = [
            "number",
            "NUMBER(10, 2)",
            "NUMBER(*,0)",
            "varchar2(20 byte)",
            "timestamp(3) with local time zone",
            "interval day(2) to second(6)",
            "interval year to month",
            "char",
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
            "varchar2",
            "number; DROP TABLE orders",
            "number, b number",
            "number REFERENCES customers (id)",
            "number GENERATED ALWAYS AS IDENTITY",
            "number DEFAULT 1",
            "number NOT NULL",
            "number -- comment",
            "number)",
            "date(1)",
            "number(1)(2)",
            "varchar2(20)) DROP TABLE x --(",
            "\"NUMBER\"",
            "email_address",
        ];

        // Act
        let accepted: Vec<_> = types.iter().filter(|t| data_type(t).is_ok()).collect();

        // Assert
        assert!(accepted.is_empty(), "{accepted:?}");
    }

    #[test]
    fn refuses_a_column_name_with_a_quote() {
        // Act
        let result = add_column(&table(), &column("a\" number)--", "number"));

        // Assert
        assert!(result.is_err());
    }
}
