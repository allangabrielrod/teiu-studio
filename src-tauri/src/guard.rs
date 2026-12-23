//! Finds statements that destroy data, so the user can confirm them first.
//! It warns about mistakes; it does not try to stop a determined script, and it
//! cannot see inside functions or DO blocks.

use std::ops::ControlFlow;

use serde::Serialize;
use sqlparser::ast::{AlterTableOperation, FromTable, Statement, TableFactor, visit_statements};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskKind {
    DeleteAll,
    UpdateAll,
    Drop,
    Truncate,
    /// The script could not be parsed but names a destructive command.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Risk {
    pub kind: RiskKind,
    pub object: Option<String>,
}

fn table_name(factor: &TableFactor) -> Option<String> {
    match factor {
        TableFactor::Table { name, .. } => Some(name.to_string()),
        _ => None,
    }
}

fn risk_of(statement: &Statement) -> Option<Risk> {
    let risk = |kind, object| Some(Risk { kind, object });
    match statement {
        Statement::Delete(delete) if delete.selection.is_none() => {
            let (FromTable::WithFromKeyword(from) | FromTable::WithoutKeyword(from)) = &delete.from;
            risk(
                RiskKind::DeleteAll,
                from.first().and_then(|t| table_name(&t.relation)),
            )
        }
        Statement::Update(update) if update.selection.is_none() => {
            risk(RiskKind::UpdateAll, table_name(&update.table.relation))
        }
        Statement::Truncate(truncate) => risk(
            RiskKind::Truncate,
            truncate.table_names.first().map(|t| t.name.to_string()),
        ),
        Statement::Drop { names, .. } => {
            risk(RiskKind::Drop, names.first().map(ToString::to_string))
        }
        Statement::DropFunction(_)
        | Statement::DropProcedure { .. }
        | Statement::DropTrigger(_)
        | Statement::DropPolicy(_)
        | Statement::DropExtension(_) => risk(RiskKind::Drop, None),
        Statement::AlterTable(alter)
            if alter
                .operations
                .iter()
                .any(|o| matches!(o, AlterTableOperation::DropColumn { .. })) =>
        {
            risk(RiskKind::Drop, Some(alter.name.to_string()))
        }
        _ => None,
    }
}

fn mentions_destructive_command(sql: &str) -> bool {
    let dialect = PostgreSqlDialect {};
    let Ok(tokens) = Tokenizer::new(&dialect, sql).tokenize() else {
        return true;
    };
    tokens.iter().any(|token| match token {
        Token::Word(word) if word.quote_style.is_none() => ["DELETE", "UPDATE", "DROP", "TRUNCATE"]
            .iter()
            .any(|k| word.value.eq_ignore_ascii_case(k)),
        _ => false,
    })
}

/// How many statements the script holds, or `None` if it cannot be parsed.
pub fn statement_count(sql: &str) -> Option<usize> {
    Parser::parse_sql(&PostgreSqlDialect {}, sql)
        .ok()
        .map(|statements| statements.len())
}

pub fn analyze(sql: &str) -> Vec<Risk> {
    let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) else {
        return if mentions_destructive_command(sql) {
            vec![Risk {
                kind: RiskKind::Unknown,
                object: None,
            }]
        } else {
            Vec::new()
        };
    };
    let mut risks = Vec::new();
    let _ = visit_statements(&statements, |statement| {
        risks.extend(risk_of(statement));
        ControlFlow::<()>::Continue(())
    });
    risks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(sql: &str) -> Vec<RiskKind> {
        analyze(sql).into_iter().map(|r| r.kind).collect()
    }

    #[test]
    fn flags_delete_and_update_without_where() {
        assert_eq!(
            analyze("DELETE FROM public.orders"),
            vec![Risk {
                kind: RiskKind::DeleteAll,
                object: Some("public.orders".into())
            }]
        );
        assert_eq!(
            kinds("update orders set total = 0"),
            vec![RiskKind::UpdateAll]
        );
        assert_eq!(
            kinds("SELECT 1; DELETE FROM orders;"),
            vec![RiskKind::DeleteAll]
        );
    }

    #[test]
    fn allows_filtered_writes_and_reads() {
        assert!(kinds("DELETE FROM orders WHERE id = 1").is_empty());
        assert!(kinds("UPDATE orders SET total = 0 WHERE id = 1").is_empty());
        assert!(kinds("SELECT 'DELETE FROM orders' -- DROP TABLE x").is_empty());
    }

    #[test]
    fn flags_drop_truncate_and_drop_column() {
        assert_eq!(kinds("DROP TABLE orders"), vec![RiskKind::Drop]);
        assert_eq!(kinds("TRUNCATE orders"), vec![RiskKind::Truncate]);
        assert_eq!(
            kinds("ALTER TABLE orders DROP COLUMN total"),
            vec![RiskKind::Drop]
        );
    }

    #[test]
    fn looks_inside_common_table_expressions() {
        let sql = "WITH gone AS (DELETE FROM orders RETURNING *) SELECT * FROM gone";
        assert_eq!(kinds(sql), vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn asks_when_it_cannot_parse_a_destructive_script() {
        assert_eq!(kinds("DELETE FROM orders ???"), vec![RiskKind::Unknown]);
        assert!(kinds("SELEC id").is_empty());
    }

    #[test]
    fn counts_the_statements_of_a_script() {
        // Act
        let count = statement_count("SELECT ';'; DELETE FROM orders;");

        // Assert
        assert_eq!(count, Some(2));
    }
}
