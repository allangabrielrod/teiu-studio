//! Finds statements that destroy data, so the user can confirm them first.
//! It warns about mistakes; it does not try to stop a determined script, and it
//! cannot see inside functions, procedures or DO blocks.

use std::ops::ControlFlow;

use serde::Serialize;
use sqlparser::ast::{
    AlterColumnOperation, AlterTableOperation, FromTable, MergeAction, Statement, TableFactor,
    visit_statements,
};
use sqlparser::dialect::{Dialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::parser::Parser;
use sqlparser::tokenizer::{Token, Tokenizer};

use crate::cql;
use crate::drivers::Engine;
use crate::drivers::redis_gate::{self, Class};
use crate::mysql_script;
use crate::oraclesql;
use crate::redis_script;
use crate::tsql;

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
    engine == Engine::Mysql && (sql.contains("/*!") || sql.contains("/*M!"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RiskKind {
    DeleteAll,
    /// A CQL DELETE, which can take a whole partition despite its WHERE.
    Delete,
    UpdateAll,
    Drop,
    Truncate,
    /// A MERGE that deletes the rows it matches.
    MergeDelete,
    /// MySQL's REPLACE, which deletes the row it collides with.
    Replace,
    /// A column rewritten with an expression, which can lose what it held.
    Rewrite,
    /// A Redis command that replaces whatever another key held.
    Overwrite,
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
            // MySQL's `DELETE a, b FROM …` names what it deletes before the joins.
            let named = delete.tables.first().map(ToString::to_string);
            risk(
                RiskKind::DeleteAll,
                named.or_else(|| from.first().and_then(|t| table_name(&t.relation))),
            )
        }
        Statement::Insert(insert) if insert.replace_into => {
            risk(RiskKind::Replace, Some(insert.table.to_string()))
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
        // MariaDB's, which drops the table that was there.
        Statement::CreateTable(create) if create.or_replace => {
            risk(RiskKind::Drop, Some(create.name.to_string()))
        }
        Statement::DropDomain(domain) => risk(RiskKind::Drop, Some(domain.name.to_string())),
        Statement::AlterTable(alter)
            if alter.operations.iter().any(|o| {
                matches!(
                    o,
                    AlterTableOperation::DropColumn { .. }
                        | AlterTableOperation::DropPartitions { .. }
                )
            }) =>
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
        // Every other kind of DROP, those a newer parser learns to read included.
        other if other.to_string().starts_with("DROP ") => risk(RiskKind::Drop, None),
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

/// Whether a MySQL script runs text as SQL, with `PREPARE` or MariaDB's `EXECUTE
/// IMMEDIATE`, and a string of it names a destructive command. The string may be
/// set in a variable before, so those of every statement count.
fn runs_destructive_text(statements: &[crate::import::Statement]) -> bool {
    let runs_text = statements.iter().any(|statement| {
        let words = mysql_script::leading_words(&statement.sql, 2);
        match words.first().map(String::as_str) {
            Some("PREPARE") => true,
            Some("EXECUTE") => words.get(1).is_some_and(|word| word == "IMMEDIATE"),
            _ => false,
        }
    });
    runs_text
        && statements.iter().any(|statement| {
            mysql_script::texts(&statement.sql)
                .iter()
                .any(|text| tsql::mentions_destructive(text))
        })
}

/// The risks of one statement, or of a whole script of an engine that needs no
/// splitting of its own.
fn risks_of(engine: Engine, sql: &str) -> Vec<Risk> {
    let unknown = || Risk {
        kind: RiskKind::Unknown,
        object: None,
    };
    // Asked about even when it looks harmless, since it cannot be read.
    if hides_code(engine, sql) {
        return vec![unknown()];
    }
    let Ok(statements) = Parser::parse_sql(dialect(engine), sql) else {
        let replaces = engine == Engine::Mysql
            && mysql_script::leading_words(sql, 1)
                .first()
                .is_some_and(|w| w == "REPLACE" || w == "LOAD");
        return if replaces || mentions_destructive_command(engine, sql) {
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

/// The commands of a console script that remove or replace data. A line that
/// cannot be read is refused before anything runs, so it is no risk.
fn redis_risks(script: &str) -> Vec<Risk> {
    let text = |key: &[u8]| String::from_utf8_lossy(key).into_owned();
    redis_script::lines(script)
        .iter()
        .filter_map(|line| redis_gate::classify(line.words.as_ref()?).ok())
        .filter_map(|class| match class {
            Class::Removes(keys) => Some(Risk {
                kind: RiskKind::Delete,
                object: Some(keys.iter().map(|k| text(k)).collect::<Vec<_>>().join(", ")),
            }),
            Class::Overwrites(key) => Some(Risk {
                kind: RiskKind::Overwrite,
                object: Some(text(&key)),
            }),
            Class::Read | Class::Write => None,
        })
        .collect()
}

/// How many statements the script holds, or `None` if it cannot be parsed.
pub fn statement_count(engine: Engine, sql: &str) -> Option<usize> {
    if matches!(
        engine,
        Engine::SqlServer | Engine::Oracle | Engine::Cassandra
    ) || hides_code(engine, sql)
    {
        return None;
    }
    Parser::parse_sql(dialect(engine), sql)
        .ok()
        .map(|statements| statements.len())
}

pub fn analyze(engine: Engine, sql: &str) -> Vec<Risk> {
    if engine == Engine::Redis {
        return redis_risks(sql);
    }
    // T-SQL needs no `;` between statements, which the parser here expects.
    if engine == Engine::SqlServer {
        return tsql::risks(sql);
    }
    // PL/SQL and `/` are not read by the parser here.
    if engine == Engine::Oracle {
        return oraclesql::risks(sql);
    }
    if engine == Engine::Cassandra {
        return cql::risks(sql);
    }
    // MySQL is split as the driver splits it, `DELIMITER` included.
    if engine == Engine::Mysql {
        let statements = mysql_script::split(sql);
        let mut risks: Vec<Risk> = statements
            .iter()
            .flat_map(|statement| risks_of(engine, &statement.sql))
            .collect();
        if risks.is_empty() && runs_destructive_text(&statements) {
            risks.push(Risk {
                kind: RiskKind::Unknown,
                object: None,
            });
        }
        return risks;
    }
    risks_of(engine, sql)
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

    fn mysql(sql: &str) -> Vec<RiskKind> {
        analyze(Engine::Mysql, sql)
            .into_iter()
            .map(|r| r.kind)
            .collect()
    }

    #[test]
    fn flags_a_multi_table_delete_without_where() {
        // Act
        let found = mysql(r"DELETE o, c FROM orders o JOIN customers c ON c.id = o.customer_id");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_multi_table_delete_using_joins() {
        // Act
        let found = mysql(r"DELETE FROM o USING orders o JOIN customers c ON c.id = o.customer_id");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_multi_table_update_of_joins_without_where() {
        // Act
        let found =
            mysql(r"UPDATE orders o JOIN customers c ON c.id = o.customer_id SET o.total = 0");

        // Assert
        assert_eq!(found, vec![RiskKind::UpdateAll]);
    }

    #[test]
    fn asks_about_an_update_of_a_table_list() {
        // Act
        let found = mysql(r"UPDATE orders, customers SET orders.total = 0");

        // Assert
        assert_eq!(found, vec![RiskKind::Unknown]);
    }

    #[test]
    fn flags_replace() {
        // Act
        let found = mysql(r"REPLACE INTO orders (id, total) VALUES (1, 2)");

        // Assert
        assert_eq!(found, vec![RiskKind::Replace]);
    }

    #[test]
    fn flags_a_delete_whose_where_is_behind_a_hash_comment() {
        // Act
        let found = mysql(r"DELETE FROM orders # WHERE id = 1");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_an_update_whose_where_is_inside_an_escaped_string() {
        // Act
        let found = mysql(r"UPDATE orders SET status = 'x\' WHERE '");

        // Assert
        assert_eq!(found, vec![RiskKind::UpdateAll]);
    }

    #[test]
    fn flags_a_delete_after_two_dashes_read_as_arithmetic() {
        // Act
        let found = mysql(r"SELECT 1 --1; DELETE FROM orders");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_delete_between_delimiters() {
        // Act
        let found = mysql("DELIMITER $$\nDELETE FROM orders$$");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_delete_with_a_limit_and_no_where() {
        // Act
        let found = mysql(r"DELETE FROM orders ORDER BY id LIMIT 1");

        // Assert
        assert_eq!(found, vec![RiskKind::DeleteAll]);
    }

    #[test]
    fn flags_a_dropped_column_without_the_column_keyword() {
        // Act
        let found = mysql(r"ALTER TABLE orders DROP total");

        // Assert
        assert_eq!(found, vec![RiskKind::Drop]);
    }

    #[test]
    fn flags_a_dropped_database() {
        // Act
        let found = mysql(r"DROP DATABASE shop_dev");

        // Assert
        assert_eq!(found, vec![RiskKind::Drop]);
    }

    #[test]
    fn allows_an_insert_that_updates_on_a_duplicate_key() {
        // Act
        let found = mysql(r"INSERT INTO t (id) VALUES (1) ON DUPLICATE KEY UPDATE id = 1");

        // Assert
        assert_eq!(found, Vec::<RiskKind>::new());
    }

    #[test]
    fn allows_a_filtered_multi_table_delete() {
        // Act
        let found = mysql(
            r"DELETE o FROM orders o JOIN customers c ON c.id = o.customer_id WHERE c.id = 1",
        );

        // Assert
        assert_eq!(found, Vec::<RiskKind>::new());
    }

    #[test]
    fn asks_about_a_routine_that_deletes() {
        // Act
        let found = mysql("DELIMITER $$\nCREATE PROCEDURE p() BEGIN DELETE FROM orders; END$$");

        // Assert
        assert!(!found.is_empty());
    }

    #[test]
    fn names_the_table_of_a_backquoted_multi_table_delete() {
        // Act
        let risks = analyze(Engine::Mysql, "DELETE `o` FROM `orders` AS `o`");

        // Assert
        assert_eq!(risks[0].object.as_deref(), Some("`o`"));
    }

    #[test]
    fn flags_a_dropped_domain() {
        // Act
        let risks = analyze(Engine::Postgres, "DROP DOMAIN email CASCADE");

        // Assert
        assert_eq!(risks[0].object.as_deref(), Some("email"));
    }

    #[test]
    fn flags_a_kind_of_drop_it_has_no_rule_for() {
        // Act
        let found = kinds("DROP OPERATOR + (int, int)");

        // Assert
        assert_eq!(found, [RiskKind::Drop]);
    }

    #[test]
    fn flags_a_dropped_partition() {
        // Act
        let found = mysql("ALTER TABLE sales DROP PARTITION (p0)");

        // Assert
        assert_eq!(found, [RiskKind::Drop]);
    }

    #[test]
    fn flags_a_table_created_over_another() {
        // Act
        let found = mysql("CREATE OR REPLACE TABLE orders (id INT)");

        // Assert
        assert_eq!(found, [RiskKind::Drop]);
    }

    #[test]
    fn allows_a_new_table() {
        // Act
        let found = mysql("CREATE TABLE orders (id INT)");

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn asks_about_a_prepared_text_that_drops() {
        // Act
        let found = mysql("PREPARE s FROM 'DROP TABLE orders'; EXECUTE s");

        // Assert
        assert_eq!(found, [RiskKind::Unknown]);
    }

    #[test]
    fn asks_about_a_prepared_variable_that_drops() {
        // Act
        let found = mysql("SET @sql = 'DROP TABLE orders'; PREPARE s FROM @sql");

        // Assert
        assert_eq!(found, [RiskKind::Unknown]);
    }

    #[test]
    fn asks_about_text_executed_at_once_that_deletes() {
        // Act
        let found = mysql("EXECUTE IMMEDIATE 'DELETE FROM orders'");

        // Assert
        assert_eq!(found, [RiskKind::Unknown]);
    }

    #[test]
    fn allows_a_prepared_text_that_only_reads() {
        // Act
        let found = mysql("PREPARE s FROM 'SELECT 1'");

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn allows_a_destructive_word_in_text_that_is_not_run() {
        // Act
        let found = mysql("INSERT INTO notes VALUES ('drop the old table')");

        // Assert
        assert_eq!(found, []);
    }

    #[test]
    fn reads_tsql_statements_that_need_no_semicolon() {
        // Act
        let found = analyze(Engine::SqlServer, "SELECT 1 DELETE FROM orders");

        // Assert
        assert_eq!(found[0].kind, RiskKind::DeleteAll);
    }

    #[test]
    fn reads_an_oracle_script_past_a_block() {
        // Act
        let found = analyze(Engine::Oracle, "BEGIN NULL; END;\n/\nDELETE orders");

        // Assert
        assert_eq!(found[0].kind, RiskKind::DeleteAll);
    }
}
