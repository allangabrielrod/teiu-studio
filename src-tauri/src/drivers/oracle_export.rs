//! SQL inserts that give an Oracle table's values back, whatever the settings of
//! the session that replays them.

use std::fmt::Write as _;

use super::oracle::{Link, quote};
use super::oracle_literal::{
    Kind, MOST_RAW_BYTES, chunks, is_hex, kind_of, literal, presence, raw, selected, with_empty,
};
use super::{DbError, Result, WrittenRow};

/// The most bytes a PL/SQL variable binds to a `LONG`.
const MOST_LONG_BYTES: usize = 32_000;
/// The most of one large value written into a PL/SQL block, which the server
/// refuses when it grows too large.
const MOST_LOB_BYTES: usize = 1_000_000;
/// Longer large objects are put together in a PL/SQL variable.
const MOST_INLINE_BYTES: usize = 8000;

pub(super) struct Column {
    name: String,
    data_type: String,
    kind: Kind,
}

#[derive(Default)]
pub(super) struct Plan {
    columns: Vec<Column>,
    /// Columns are left out or invisible, so the inserts must name the others.
    pub needs_names: bool,
}

impl Plan {
    /// The query of the values, each as the text its literal is written from.
    pub fn select(&self, schema: &str, table: &str) -> String {
        let names: Vec<String> = self.columns.iter().map(|c| quote(&c.name)).collect();
        let mut columns: Vec<String> = self
            .columns
            .iter()
            .zip(&names)
            .map(|(c, name)| selected(c.kind, name, &c.data_type))
            .collect();
        let kinds = self.columns.iter().map(|c| c.kind);
        columns.extend(presence(kinds.zip(names.iter().map(String::as_str))));
        format!(
            "SELECT {} FROM {}.{}",
            columns.join(", "),
            quote(schema),
            quote(table)
        )
    }

    pub fn names(&self) -> Vec<String> {
        self.columns.iter().map(|c| c.name.clone()).collect()
    }

    /// The row of values as [`Plan::select`] read them.
    pub fn row(&self, cells: Vec<Option<String>>) -> Result<WrittenRow> {
        let cells = with_empty(self.columns.iter().map(|c| c.kind), cells);
        let mut row = WrittenRow::default();
        for (at, (column, cell)) in self.columns.iter().zip(&cells).enumerate() {
            row.values
                .push(written(column, cell.as_deref(), at, &mut row.setup)?);
        }
        Ok(row)
    }
}

fn too_long(name: &str) -> DbError {
    DbError::other("A value of {0} is too long to write as SQL").arg(name)
}

/// The literal of one value, or the variable of a PL/SQL block that holds it.
fn written(
    column: &Column,
    value: Option<&str>,
    at: usize,
    setup: &mut Option<(String, String)>,
) -> Result<String> {
    let Column { name, kind, .. } = column;
    let Some(value) = value else {
        return Ok("NULL".into());
    };
    let variable = format!("v{}", at + 1);
    let mut declare = |of: &str, body: String| {
        let (declared, run) = setup.get_or_insert_with(Default::default);
        let _ = writeln!(declared, "  {variable} {of};");
        run.push_str(&body);
    };
    Ok(match kind {
        // `HEXTORAW` takes 2000 bytes in SQL.
        Kind::Blob if value.len() > MOST_RAW_BYTES * 2 => {
            if !is_hex(value) || value.len() > MOST_LOB_BYTES * 2 {
                return Err(too_long(name));
            }
            let mut body = format!("  DBMS_LOB.CREATETEMPORARY({variable}, TRUE);\n");
            for part in value.as_bytes().chunks(MOST_RAW_BYTES * 2) {
                let _ = writeln!(
                    body,
                    "  DBMS_LOB.WRITEAPPEND({variable}, {},\n{});",
                    part.len() / 2,
                    raw(&String::from_utf8_lossy(part))
                );
            }
            declare("BLOB", body);
            variable
        }
        Kind::LongRaw if value.len() > MOST_RAW_BYTES * 2 => {
            if !is_hex(value) || value.len() > MOST_LONG_BYTES * 2 {
                return Err(too_long(name));
            }
            let mut body = String::new();
            for part in value.as_bytes().chunks(MOST_RAW_BYTES * 2) {
                let _ = writeln!(
                    body,
                    "  {variable} := UTL_RAW.CONCAT({variable},\n{});",
                    raw(&String::from_utf8_lossy(part))
                );
            }
            declare("LONG RAW", body);
            variable
        }
        Kind::Long | Kind::Clob { .. } | Kind::Json | Kind::Xml | Kind::Vector
            if value.len() > MOST_INLINE_BYTES =>
        {
            let most = match kind {
                Kind::Long => MOST_LONG_BYTES,
                _ => MOST_LOB_BYTES,
            };
            if value.len() > most {
                return Err(too_long(name));
            }
            let national = matches!(kind, Kind::Clob { national: true });
            let mut body = String::new();
            for (at, part) in chunks(value, national).iter().enumerate() {
                let before = match at {
                    0 => String::new(),
                    _ => format!("{variable} || "),
                };
                let _ = writeln!(body, "  {variable} := {before}{part};");
            }
            let of = match kind {
                Kind::Long => "LONG",
                _ if national => "NCLOB",
                _ => "CLOB",
            };
            let value = match kind {
                Kind::Json => format!("JSON({variable} EXTENDED)"),
                Kind::Xml => format!("XMLTYPE({variable})"),
                Kind::Vector => format!("TO_VECTOR({variable})"),
                _ => variable.clone(),
            };
            declare(of, body);
            value
        }
        Kind::Raw | Kind::LongRaw | Kind::Blob if value.len() > MOST_RAW_BYTES * 2 => {
            return Err(too_long(name));
        }
        _ => literal(*kind, name, Some(value))?,
    })
}

/// The columns SQL inserts can give back to the table.
pub(super) async fn plan(link: &mut Link, schema: &str, table: &str) -> Result<Plan> {
    // A view shows a column as identity, and takes what its query allows.
    let rows = link
        .rows(
            "SELECT c.column_name, c.data_type, c.data_type_owner, c.virtual_column, \
               c.hidden_column, \
               (SELECT i.generation_type FROM all_tab_identity_cols i WHERE i.owner = c.owner \
                AND i.table_name = c.table_name AND i.column_name = c.column_name) \
             FROM all_tab_cols c WHERE c.owner = :1 AND c.table_name = :2 \
               AND c.user_generated = 'YES' ORDER BY c.column_id, c.internal_column_id",
            vec![schema.to_owned(), table.to_owned()],
        )
        .await?;
    let mut plan = Plan::default();
    for row in rows {
        let value = |at: usize| row[at].clone().unwrap_or_default();
        let (name, data_type) = (value(0), value(1));
        if value(3) == "YES" {
            plan.needs_names = true;
            continue;
        }
        // `SELECT *` would leave it out, and lose its values.
        plan.needs_names |= value(4) == "YES";
        if value(5) == "ALWAYS" {
            return Err(DbError::other(
                "SQL inserts cannot keep the values of {0}, an identity column generated always",
            )
            .arg(name));
        }
        let kind = kind_of(&data_type, row[2].is_some());
        if kind == Kind::Other {
            return Err(DbError::other("SQL inserts cannot keep the {0} column {1}")
                .arg(data_type)
                .arg(name));
        }
        plan.columns.push(Column {
            name,
            data_type,
            kind,
        });
    }
    if plan.columns.is_empty() {
        return Err(DbError::other(
            "This table has no column that takes a value",
        ));
    }
    Ok(plan)
}

/// The literal of a value of a query result, by the type the driver names. The
/// grid's text does not say all that some types hold, so they are refused.
pub(crate) fn result_literal(data_type: &str, value: Option<&str>) -> Result<String> {
    let kind = match data_type {
        "NUMBER" | "BINARY_INTEGER" => Kind::Number,
        "BINARY_FLOAT" => Kind::BinaryFloat,
        "BINARY_DOUBLE" => Kind::BinaryDouble,
        "CHAR" | "VARCHAR" | "VARCHAR2" => Kind::Char { national: false },
        "NCHAR" | "NVARCHAR" | "NVARCHAR2" => Kind::Char { national: true },
        "CLOB" => Kind::Clob { national: false },
        "NCLOB" => Kind::Clob { national: true },
        "DATE" => Kind::Date,
        "TIMESTAMP" => Kind::Timestamp,
        "RAW" | "BLOB" => Kind::Blob,
        "BOOLEAN" => Kind::Boolean,
        _ => Kind::Other,
    };
    if value.is_some() && kind == Kind::Other {
        return Err(DbError::other(
            "A query result does not keep all of a {0} value. To export it as SQL, choose the table as the source",
        )
        .arg(data_type));
    }
    literal(kind, data_type, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(kind: Kind) -> Plan {
        Plan {
            columns: vec![Column {
                name: "c".into(),
                data_type: String::new(),
                kind,
            }],
            needs_names: false,
        }
    }

    #[test]
    fn writes_a_long_binary_value_through_a_variable() {
        // Arrange
        let value = Some("AB".repeat(3000));

        // Act
        let row = column(Kind::Blob)
            .row(vec![value, Some("1".into())])
            .unwrap();

        // Assert
        assert_eq!(row.values, ["v1"]);
    }

    #[test]
    fn refuses_a_result_value_that_lost_its_time_zone() {
        // Act
        let result = result_literal("TIMESTAMP_TZ", Some("2026-01-31 10:20:30"));

        // Assert
        assert!(result.is_err());
    }
}
