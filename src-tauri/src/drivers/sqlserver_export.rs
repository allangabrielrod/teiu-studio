//! What SQL inserts can give back to a SQL Server table: which columns, which of
//! them hold binary data and whether the identity values go with them.

use super::sqlserver::{SqlServerSession, literal, quote};
use super::{DbError, Result};

/// Types whose values are read as bytes and written back as `0x…`.
const BINARY: &[&str] = &[
    "binary",
    "varbinary",
    "image",
    "hierarchyid",
    "geometry",
    "geography",
];

#[derive(Debug, Default, PartialEq)]
pub(super) struct InsertPlan {
    /// The columns to read, quoted and separated by commas.
    pub select: String,
    /// Positions among them of the binary ones.
    pub binary: Vec<usize>,
    /// Some value goes into an identity column.
    pub identity: bool,
    /// Columns are left out, so the inserts must name the others.
    pub needs_names: bool,
}

struct CatalogColumn {
    name: String,
    type_name: String,
    identity: bool,
    /// Computed or filled by the server, which refuses a value for it.
    generated: bool,
}

fn plan_of(columns: Vec<CatalogColumn>) -> Result<InsertPlan> {
    let mut plan = InsertPlan::default();
    let mut names = Vec::new();
    for column in columns {
        if column.generated || column.type_name == "timestamp" {
            plan.needs_names = true;
            continue;
        }
        // The base type of each value would be lost.
        if column.type_name == "sql_variant" {
            return Err(DbError::other(
                "SQL inserts cannot keep the types of the sql_variant column {0}",
            )
            .arg(column.name));
        }
        if BINARY.contains(&column.type_name.as_str()) {
            plan.binary.push(names.len());
        }
        plan.identity |= column.identity;
        names.push(quote(&column.name));
    }
    if names.is_empty() {
        return Err(DbError::other(
            "This table has no column that takes a value",
        ));
    }
    // `IDENTITY_INSERT` is refused without a column list.
    plan.needs_names |= plan.identity;
    plan.select = names.join(", ");
    Ok(plan)
}

pub(super) async fn insert_plan(
    session: &SqlServerSession,
    schema: &str,
    table: &str,
) -> Result<InsertPlan> {
    let object = literal(&format!("{}.{}", quote(schema), quote(table)));
    // A view shows a column as identity, but takes no `IDENTITY_INSERT`.
    let sql = format!(
        "SELECT c.name, ISNULL(TYPE_NAME(c.system_type_id), t.name), \
           IIF(c.is_identity = 1 AND o.type = 'U', 1, 0), \
           IIF(c.is_computed = 1 AND o.type = 'U' OR c.generated_always_type <> 0, 1, 0) \
         FROM sys.columns c \
         JOIN sys.objects o ON o.object_id = c.object_id \
         JOIN sys.types t ON t.user_type_id = c.user_type_id \
         WHERE c.object_id = OBJECT_ID({object}) ORDER BY c.column_id"
    );
    let columns = session
        .catalog(&sql)
        .await?
        .into_iter()
        .map(|row| {
            let mut fields = row.into_iter().map(Option::unwrap_or_default);
            let mut field = || fields.next().unwrap_or_default();
            CatalogColumn {
                name: field(),
                type_name: field(),
                identity: field() == "1",
                generated: field() == "1",
            }
        })
        .collect();
    plan_of(columns)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, type_name: &str) -> CatalogColumn {
        CatalogColumn {
            name: name.into(),
            type_name: type_name.into(),
            identity: false,
            generated: false,
        }
    }

    #[test]
    fn leaves_out_a_rowversion_column() {
        // Arrange
        let columns = vec![column("id", "int"), column("version", "timestamp")];

        // Act
        let plan = plan_of(columns).unwrap();

        // Assert
        assert_eq!(plan.select, "[id]");
    }

    #[test]
    fn refuses_a_sql_variant_column() {
        // Arrange
        let columns = vec![column("any", "sql_variant")];

        // Act
        let result = plan_of(columns);

        // Assert
        assert!(result.is_err());
    }
}
