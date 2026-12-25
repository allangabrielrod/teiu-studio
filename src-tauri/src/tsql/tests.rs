use super::*;

fn texts(sql: &str) -> Vec<(String, u32)> {
    batches(sql)
        .into_iter()
        .map(|b| (b.sql, b.repeat))
        .collect()
}

fn refused(sql: &str) -> bool {
    batches(sql).iter().any(|b| reads_only(&b.sql).is_err())
}

fn kinds(sql: &str) -> Vec<RiskKind> {
    risks(sql).into_iter().map(|r| r.kind).collect()
}

/// One test for each way of writing from what looks like a query.
macro_rules! refuses {
    ($($name:ident: $sql:expr,)*) => {$(
        #[test]
        fn $name() {
            // Act
            let found = refused($sql);

            // Assert
            assert!(found, "{}", $sql);
        }
    )*};
}

macro_rules! allows {
    ($($name:ident: $sql:expr,)*) => {$(
        #[test]
        fn $name() {
            // Act
            let found = refused($sql);

            // Assert
            assert!(!found, "{}", $sql);
        }
    )*};
}

macro_rules! risk {
    ($($name:ident: $sql:expr => [$($kind:ident),*],)*) => {$(
        #[test]
        fn $name() {
            // Act
            let found = kinds($sql);

            // Assert
            assert_eq!(found, vec![$(RiskKind::$kind),*], "{}", $sql);
        }
    )*};
}

allows! {
    allows_a_select: "SELECT * FROM dbo.orders WHERE status = 'paid'",
    allows_a_common_table_expression: ";WITH x AS (SELECT 1 AS n) SELECT n FROM x",
    allows_queries_one_after_the_other: "SELECT 1; SELECT 2",
    allows_use: "USE shop_dev\nGO\nSELECT 1",
    allows_commands_inside_text: "SELECT 'DROP TABLE x', N'it''s; EXEC'",
    allows_commands_inside_names: "SELECT [update], \"delete\", [a]]drop] FROM t",
    allows_commands_inside_comments: "SELECT 1 -- DROP TABLE x\n/* /* nested */ DELETE FROM t */",
    allows_a_page_of_rows: "SELECT id FROM t ORDER BY id OFFSET 5 ROWS FETCH NEXT 10 ROWS ONLY",
    allows_a_case_expression: "SELECT CASE WHEN 1 = 1 THEN 'a' ELSE 'b' END",
    allows_accented_names: "SELECT preço, descrição FROM itens -- relatório",
    allows_a_table_hint: "SELECT * FROM t WITH (NOLOCK)",
}

refuses! {
    refuses_an_insert: "INSERT INTO t VALUES (1)",
    refuses_a_second_statement_without_a_semicolon: "SELECT 1 DROP TABLE t",
    refuses_a_statement_on_the_next_line: "SELECT 1\nDELETE FROM t",
    refuses_select_into: "SELECT * INTO copy FROM t",
    refuses_select_into_a_temporary_table: "SELECT * INTO #copy FROM t",
    refuses_a_write_behind_a_common_table_expression: "WITH x AS (SELECT 1 n) DELETE FROM t",
    refuses_a_procedure_called_without_exec: "sp_rename 't', 'u'",
    refuses_a_quoted_procedure_called_without_exec: "[sp_rename] 't', 'u'",
    refuses_a_procedure_after_a_semicolon: "SELECT 1; sp_rename 't', 'u'",
    refuses_exec: "SELECT 1 EXEC('DROP TABLE t')",
    refuses_exec_after_a_string: "SELECT 'a'EXEC sp_who",
    refuses_a_commit_that_would_end_the_guarding_transaction: "SELECT 1 COMMIT DROP TABLE t",
    refuses_a_setting: "SET IMPLICIT_TRANSACTIONS OFF",
    refuses_a_sequence_number: "SELECT NEXT VALUE FOR dbo.invoice_numbers",
    refuses_a_sequence_number_split_by_a_comment: "SELECT NEXT/**/VALUE FOR s",
    refuses_a_pass_through_query: "SELECT * FROM OPENQUERY(other, 'DELETE FROM t')",
    refuses_an_enabled_trigger: "SELECT 1 ENABLE TRIGGER a ON t",
    refuses_a_write_after_a_nested_comment: "SELECT 1 /* /* */ */ DROP TABLE t",
    refuses_a_write_after_a_comment_ended_by_a_carriage_return: "SELECT 1 -- x\rDROP TABLE t",
    refuses_a_write_after_a_number: "SELECT 1DROP TABLE t",
    refuses_a_write_after_an_exponent: "SELECT 1eDROP TABLE t",
    refuses_a_write_after_a_money_sign: "SELECT $DROP TABLE t",
    refuses_a_write_after_a_bracketed_name: "SELECT [a]DROP TABLE t",
    refuses_a_write_in_the_next_batch: "SELECT 1\nGO\nDROP TABLE t",
    refuses_a_blank_that_is_not_ascii: "SELECT 1\u{3000}x",
    refuses_look_alike_letters: "SELECT 1 ＤＲＯＰ",
    refuses_a_line_separator_in_a_comment: "SELECT 1 -- x\u{2028}y",
    refuses_an_unfinished_string: "SELECT '",
    refuses_an_unfinished_comment: "SELECT 1 /* /* */",
    refuses_ending_a_conversation: "SELECT 1 END CONVERSATION '6F9619FF-8B86-D011-B42D-00C04FC964FF'",
    refuses_a_message_written_to_the_server_log: "SELECT 1 RAISERROR('x', 10, 1) WITH LOG",
    refuses_waiting_for_a_queue: "SELECT 1 RECEIVE * FROM q",
}

risk! {
    asks_about_a_delete_without_where: "DELETE FROM orders" => [DeleteAll],
    asks_about_a_delete_without_from: "delete orders" => [DeleteAll],
    asks_about_an_update_without_where: "UPDATE orders SET total = 0" => [UpdateAll],
    allows_a_filtered_delete: "DELETE FROM orders WHERE id = 1" => [],
    allows_a_filtered_update: "UPDATE o SET total = CASE WHEN 1 = 1 THEN 0 ELSE 1 END FROM orders o WHERE o.id = 1" => [],
    allows_a_filtered_delete_with_a_hint: "DELETE FROM t WITH (ROWLOCK) WHERE id = 1" => [],
    does_not_take_the_where_of_the_next_statement: "DELETE FROM a SELECT * FROM b WHERE x = 1" => [DeleteAll],
    does_not_take_the_where_of_the_next_batch: "DELETE FROM a\nGO\nSELECT 1 WHERE 1 = 1" => [DeleteAll],
    does_not_take_the_where_of_a_subquery: "UPDATE t SET n = (SELECT 1 FROM u WHERE u.id = 1)" => [UpdateAll],
    asks_about_a_delete_after_a_common_table_expression: "WITH x AS (SELECT 1 n FROM t WHERE 1 = 1) DELETE FROM x" => [DeleteAll],
    asks_about_truncate: "TRUNCATE TABLE orders" => [Truncate],
    asks_about_drop: "DROP TABLE IF EXISTS dbo.orders" => [Drop],
    asks_about_a_dropped_column: "ALTER TABLE orders DROP COLUMN total" => [Drop],
    asks_about_a_merge_that_deletes: "MERGE t USING s ON t.id = s.id WHEN MATCHED THEN DELETE;" => [MergeDelete],
    allows_a_merge_that_updates: "MERGE t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET n = 1;" => [],
    asks_about_dynamic_sql_that_deletes: "EXEC ('DELETE FROM orders')" => [Unknown],
    asks_about_sp_executesql_that_drops: "sp_executesql N'DROP TABLE t'" => [Unknown],
    allows_exec_of_harmless_text: "EXEC sp_executesql N'SELECT 1'" => [],
    ignores_commands_inside_text_and_comments: "SELECT 'DELETE FROM t' -- DROP TABLE x" => [],
    allows_a_referential_action: "CREATE TABLE t (id INT REFERENCES u ON DELETE CASCADE ON UPDATE CASCADE)" => [],
    allows_granting_the_permission_to_delete: "GRANT DELETE, UPDATE ON t TO ana" => [],
    asks_about_a_script_it_cannot_read: "SELECT 'DROP" => [Unknown],
}

#[test]
fn names_the_table_at_risk() {
    // Act
    let found = risks("DELETE TOP (10) FROM [shop].dbo.[order items]");

    // Assert
    assert_eq!(found[0].object.as_deref(), Some("[shop].dbo.[order items]"));
}

#[test]
fn splits_batches_at_go() {
    // Act
    let found = texts("SELECT 1\nGO\n  go 3 -- again\nSELECT 2\nGo");

    // Assert
    assert_eq!(found, [("SELECT 1".into(), 1), ("SELECT 2".into(), 1)]);
}

#[test]
fn keeps_the_count_after_go() {
    // Act
    let found = texts("INSERT INTO t DEFAULT VALUES\nGO 5");

    // Assert
    assert_eq!(found, [("INSERT INTO t DEFAULT VALUES".into(), 5)]);
}

#[test]
fn keeps_go_inside_a_string() {
    // Act
    let found = texts("SELECT 'a\nGO\nb'");

    // Assert
    assert_eq!(found, [("SELECT 'a\nGO\nb'".into(), 1)]);
}

#[test]
fn keeps_go_inside_a_comment() {
    // Act
    let found = texts("/*\nGO\n*/ SELECT 1");

    // Assert
    assert_eq!(found, [("/*\nGO\n*/ SELECT 1".into(), 1)]);
}

#[test]
fn gives_each_batch_the_line_it_starts_on() {
    // Act
    let lines: Vec<u32> = batches("SELECT 1\nGO\n\nSELECT 2")
        .iter()
        .map(|b| b.line)
        .collect();

    // Assert
    assert_eq!(lines, [1, 4]);
}

#[test]
fn splits_a_name_into_its_parts() {
    // Act
    let parts = name_parts("[my.db]..[order]]s]");

    // Assert
    assert_eq!(parts, (Some("my.db".into()), None, "order]s".into()));
}
