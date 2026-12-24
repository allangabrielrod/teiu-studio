//! Finds statements that destroy data, so the user can confirm them first.
//! It warns about mistakes; it does not try to stop a determined script, and it
//! cannot see inside functions or DO blocks.

use std::ops::ControlFlow;

use serde::Serialize;
use sqlparser::ast::{
    AlterColumnOperation, AlterTableOperation, FromTable, MergeAction, Statement, TableFactor,
    visit_statements,
};
use sqlparser::dialect::{Dialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

use crate::drivers::Engine;

/// How scripts of `engine` are read. Engines without a driver yet run nothing.
fn dialect(engine: Engine) -> &'static dyn Dialect {
    match engine {
        Engine::Mysql => &MySqlDialect {},
        _ => &PostgreSqlDialect {},
    }
}

/// Whether part of what the server runs is written as a comment: MySQL executes
/// what `/*! … */` holds, which no dialect here reads.
fn hides_code(engine: Engine, sql: &str) -> bool {
    engine == Engine::Mysql && sql.contains("/*!")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskKind {
    DeleteAll,
    UpdateAll,
    Drop,
    Truncate,
    /// A MERGE that deletes the rows it matches.
    MergeDelete,
    /// A column rewritten with an expression, which can lose what it held.
    Rewrite,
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
        Statement::AlterTable(alter)
            if alter.operations.iter().any(|o| {
                matches!(
                    o,
                    AlterTableOperation::AlterColumn {
                        op: AlterColumnOperation::SetDataType { using: Some(_), .. },
                        ..
                    }
                )
            }) =>
        {
            risk(RiskKind::Rewrite, Some(alter.name.to_string()))
        }
        Statement::Merge(merge)
            if merge
                .clauses
                .iter()
                .any(|c| matches!(c.action, MergeAction::Delete { .. })) =>
        {
            risk(RiskKind::MergeDelete, table_name(&merge.table))
        }
        _ => None,
    }
}

fn mentions_destructive_command(engine: Engine, sql: &str) -> bool {
    let Ok(tokens) = Tokenizer::new(dialect(engine), sql).tokenize() else {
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
pub fn statement_count(engine: Engine, sql: &str) -> Option<usize> {
    if hides_code(engine, sql) {
        return None;
    }
    Parser::parse_sql(dialect(engine), sql)
        .ok()
        .map(|statements| statements.len())
}

pub fn analyze(engine: Engine, sql: &str) -> Vec<Risk> {
    let unknown = || Risk {
        kind: RiskKind::Unknown,
        object: None,
    };
    // Asked about even when it looks harmless, since it cannot be read.
    if hides_code(engine, sql) {
        return vec![unknown()];
    }
    let Ok(statements) = Parser::parse_sql(dialect(engine), sql) else {
        return if mentions_destructive_command(engine, sql) {
            vec![unknown()]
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
        analyze(Engine::Postgres, sql)
            .into_iter()
            .map(|r| r.kind)
            .collect()
    }

    #[test]
    fn flags_delete_without_where() {
        // Act
        let found = kinds("DELETE FROM orders");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_update_without_where() {
        // Act
        let found = kinds("update orders set total = 0");

        // Assert
        assert_eq!(found, vec![RiskKind::UpdateAll]);
    }

    #[test]
    fn flags_a_delete_copied_from_the_history_of_the_planner() {
        // Act
        let found = kinds("EXPLAIN (ANALYZE, VERBOSE, FORMAT JSON) DELETE FROM orders");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_later_statement_of_a_script() {
        // Act
        let found = kinds("SELECT 1; DELETE FROM orders;");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn names_the_table_at_risk() {
        // Act
        let risks = analyze(Engine::Postgres, "DELETE FROM public.orders");

        // Assert
        assert_eq!(risks[0].object.as_deref(), Some("public.orders"));
    }

    #[test]
    fn allows_a_filtered_delete() {
        // Act
        let found = kinds("DELETE FROM orders WHERE id = 1");

        // Assert
        assert_eq!(found, vec![]);
    }

    #[test]
    fn allows_a_filtered_update() {
        // Act
        let found = kinds("UPDATE orders SET total = 0 WHERE id = 1");

        // Assert
        assert_eq!(found, vec![]);
    }

    #[test]
    fn ignores_commands_inside_text_and_comments() {
        // Act
        let found = kinds("SELECT 'DELETE FROM orders' -- DROP TABLE x");

        // Assert
        assert_eq!(found, vec![]);
    }

    #[test]
    fn flags_drop() {
        // Act
        let found = kinds("DROP TABLE orders");

        // Assert
        assert_eq!(found, vec![RiskKind::Drop]);
    }

    #[test]
    fn flags_truncate() {
        // Act
        let found = kinds("TRUNCATE orders");

        // Assert
        assert_eq!(found, vec![RiskKind::Truncate]);
    }

    #[test]
    fn flags_drop_column() {
        // Act
        let found = kinds("ALTER TABLE orders DROP COLUMN total");

        // Assert
        assert_eq!(found, vec![RiskKind::Drop]);
    }

    #[test]
    fn flags_a_merge_that_deletes() {
        // Act
        let found = kinds("MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN DELETE");

        // Assert
        assert_eq!(found, vec![RiskKind::MergeDelete]);
    }

    #[test]
    fn allows_a_merge_that_only_updates() {
        // Act
        let found = kinds("MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET n = 1");

        // Assert
        assert_eq!(found, vec![]);
    }

    #[test]
    fn flags_a_column_rewritten_by_an_expression() {
        // Act
        let found = kinds("ALTER TABLE t ALTER COLUMN c TYPE int USING NULL");

        // Assert
        assert_eq!(found, vec![RiskKind::Rewrite]);
    }

    #[test]
    fn allows_a_column_type_change_without_an_expression() {
        // Act
        let found = kinds("ALTER TABLE t ALTER COLUMN c TYPE bigint");

        // Assert
        assert_eq!(found, vec![]);
    }

    #[test]
    fn looks_inside_common_table_expressions() {
        // Act
        let sql = "WITH gone AS (DELETE FROM orders RETURNING *) SELECT * FROM gone";

        // Assert
        assert_eq!(kinds(sql), vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn asks_when_it_cannot_parse_a_destructive_script() {
        // Act
        let found = kinds("DELETE FROM orders ???");

        // Assert
        assert_eq!(found, vec![RiskKind::Unknown]);
    }

    #[test]
    fn does_not_ask_about_a_harmless_script_it_cannot_parse() {
        // Act
        let found = kinds("SELEC id");

        // Assert
        assert!(found.is_empty());
    }

    #[test]
    fn counts_the_statements_of_a_script() {
        // Act
        let count = statement_count(Engine::Postgres, "SELECT ';'; DELETE FROM orders;");

        // Assert
        assert_eq!(count, Some(2));
    }

    #[test]
    fn asks_about_a_statement_hidden_in_a_mysql_executable_comment() {
        // Act
        let found = analyze(Engine::Mysql, "SELECT 1 /*! ; DROP TABLE orders */");

        // Assert
        assert_eq!(found[0].kind, RiskKind::Unknown);
    }

    #[test]
    fn reads_the_same_comment_as_a_comment_for_postgres() {
        // Act
        let found = analyze(Engine::Postgres, "SELECT 1 /*! ; DROP TABLE orders */");

        // Assert
        assert_eq!(found, Vec::new());
    }

    #[test]
    fn reads_backquoted_names_of_mysql() {
        // Act
        let found = analyze(Engine::Mysql, "DELETE FROM `order items`");

        // Assert
        assert_eq!(found[0].kind, RiskKind::DeleteAll);
    }

    #[test]
    fn does_not_count_the_statements_of_a_script_with_hidden_code() {
        // Act
        let count = statement_count(Engine::Mysql, "SELECT 1 /*! ; SELECT 2 */");

        // Assert
        assert_eq!(count, None);
    }
}
