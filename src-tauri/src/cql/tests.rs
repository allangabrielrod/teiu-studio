use super::*;

fn sqls(script: &str) -> Vec<String> {
    split(script).into_iter().map(|s| s.sql).collect()
}

fn kinds(script: &str) -> Vec<RiskKind> {
    risks(script).into_iter().map(|r| r.kind).collect()
}

fn object(script: &str) -> Option<String> {
    risks(script).into_iter().next()?.object
}

#[test]
fn splits_statements_at_semicolons() {
    // Act
    let statements = sqls("SELECT 1; SELECT 2;");

    // Assert
    assert_eq!(statements, ["SELECT 1", "SELECT 2"]);
}

#[test]
fn keeps_a_semicolon_inside_a_string() {
    // Act
    let statements = sqls("INSERT INTO t (a) VALUES ('x; DROP TABLE t')");

    // Assert
    assert_eq!(statements.len(), 1);
}

#[test]
fn keeps_a_batch_whole() {
    // Act
    let statements = sqls(
        "BEGIN UNLOGGED BATCH INSERT INTO t (a) VALUES (1); DELETE FROM t WHERE a = 2; APPLY BATCH; SELECT 1",
    );

    // Assert
    assert_eq!(statements.len(), 2);
}

#[test]
fn does_not_split_at_a_semicolon_in_a_slash_comment() {
    // Act
    let statements = sqls("SELECT 1 // ; DROP TABLE t\n");

    // Assert
    assert_eq!(statements, ["SELECT 1"]);
}

#[test]
fn counts_the_line_a_statement_starts_on() {
    // Act
    let statements = split("SELECT 1;\n-- next\nSELECT 2");

    // Assert
    assert_eq!(statements[1].line, 3);
}

#[test]
fn lets_a_select_run_read_only() {
    // Act
    let reads = reads_only("/* c */ select * from t");

    // Assert
    assert!(reads);
}

#[test]
fn refuses_an_insert_read_only() {
    // Act
    let reads = reads_only("INSERT INTO t (a) VALUES (1)");

    // Assert
    assert!(!reads);
}

#[test]
fn refuses_a_batch_read_only() {
    // Act
    let reads = reads_only("BEGIN BATCH INSERT INTO t (a) VALUES (1) APPLY BATCH");

    // Assert
    assert!(!reads);
}

#[test]
fn refuses_a_write_hidden_behind_a_comment_read_only() {
    // Act
    let reads = reads_only("-- SELECT\nUPDATE t SET b = 1 WHERE a = 1");

    // Assert
    assert!(!reads);
}

#[test]
fn refuses_an_unfinished_string_read_only() {
    // Act
    let reads = reads_only("SELECT * FROM t WHERE a = 'x");

    // Assert
    assert!(!reads);
}

#[test]
fn refuses_granting_permissions_read_only() {
    // Act
    let reads = reads_only("GRANT ALL ON ALL KEYSPACES TO bob");

    // Assert
    assert!(!reads);
}

#[test]
fn reads_the_keyspace_of_a_use_statement() {
    // Act
    let keyspace = used_keyspace("USE \"Events\"");

    // Assert
    assert_eq!(keyspace.as_deref(), Some("Events"));
}

#[test]
fn asks_before_any_delete() {
    // Act
    let found = kinds("DELETE FROM ks.t WHERE day = '2026-12-22'");

    // Assert
    assert_eq!(found, [RiskKind::Delete]);
}

#[test]
fn names_the_table_a_delete_in_a_batch_touches() {
    // Act
    let found = object("BEGIN BATCH DELETE a FROM ks.t WHERE k = 1; APPLY BATCH");

    // Assert
    assert_eq!(found.as_deref(), Some("ks.t"));
}

#[test]
fn names_what_a_drop_removes() {
    // Act
    let found = object("DROP MATERIALIZED VIEW IF EXISTS events.by_user");

    // Assert
    assert_eq!(found.as_deref(), Some("events.by_user"));
}

#[test]
fn asks_before_a_truncate() {
    // Act
    let found = kinds("truncate table page_views");

    // Assert
    assert_eq!(found, [RiskKind::Truncate]);
}

#[test]
fn asks_before_dropping_a_column() {
    // Act
    let found = kinds("ALTER TABLE t DROP path");

    // Assert
    assert_eq!(found, [RiskKind::Drop]);
}

#[test]
fn does_not_ask_for_a_word_inside_a_string() {
    // Act
    let found = kinds("INSERT INTO t (a) VALUES ('DELETE; DROP TABLE t')");

    // Assert
    assert_eq!(found, []);
}

#[test]
fn finds_the_table_a_select_reads() {
    // Act
    let found = table_named("SELECT * FROM Events.\"PageViews\" WHERE day = 'x'");

    // Assert
    assert_eq!(found, Some((Some("events".into()), "PageViews".into())));
}

#[test]
fn masks_the_password_of_a_role() {
    // Act
    let stored = masked("CREATE ROLE ana WITH PASSWORD = 'hunter2'", "?", |w| {
        w.eq_ignore_ascii_case("password")
    });

    // Assert
    assert_eq!(stored, "CREATE ROLE ana WITH PASSWORD = ?");
}

#[test]
fn drops_a_comment_next_to_a_password() {
    // Act
    let stored = masked("SELECT 1 // password: hunter2", "?", |w| {
        w.contains("password")
    });

    // Assert
    assert!(!stored.contains("hunter2"));
}

#[test]
fn reads_nested_collections_as_one_literal() {
    // Act
    let literal = is_literal("{'a': [1, -2.5E3], 'b,}': []}");

    // Assert
    assert!(literal);
}

#[test]
fn reads_a_user_type_value_as_one_literal() {
    // Act
    let literal = is_literal("{kind: 'it''s', \"Os\": null}");

    // Assert
    assert!(literal);
}

#[test]
fn does_not_take_more_than_a_literal() {
    // Act
    let literal = is_literal("1 IF EXISTS");

    // Assert
    assert!(!literal);
}

#[test]
fn does_not_take_a_comment_as_part_of_a_number() {
    // Act
    let literal = is_literal("1--");

    // Assert
    assert!(!literal);
}

#[test]
fn does_not_take_a_column_name_as_a_literal() {
    // Act
    let literal = is_literal("password");

    // Assert
    assert!(!literal);
}

#[test]
fn moves_allow_filtering_apart_from_the_condition() {
    // Act
    let parts = filter_parts("user_id = 1 ALLOW FILTERING");

    // Assert
    assert_eq!(parts, Some(("user_id = 1 ", true)));
}

#[test]
fn refuses_a_filter_with_a_second_statement() {
    // Act
    let parts = filter_parts("k = 1; TRUNCATE t");

    // Assert
    assert_eq!(parts, None);
}

#[test]
fn does_not_take_a_quoted_name_as_a_value() {
    // Act
    let literal = is_literal("\"password\"");

    // Assert
    assert!(!literal);
}
