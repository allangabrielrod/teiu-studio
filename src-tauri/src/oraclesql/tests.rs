use super::*;

fn statements(sql: &str) -> Vec<String> {
    split(sql).into_iter().map(|s| s.sql).collect()
}

fn kinds(sql: &str) -> Vec<RiskKind> {
    risks(sql).into_iter().map(|r| r.kind).collect()
}

#[test]
fn splits_statements_at_semicolons_and_drops_them() {
    // Act
    let found = statements("SELECT 1 FROM dual;\nSELECT 2 FROM dual;");

    // Assert
    assert_eq!(found, ["SELECT 1 FROM dual", "SELECT 2 FROM dual"]);
}

#[test]
fn keeps_a_semicolon_inside_a_string() {
    // Act
    let found = statements("SELECT q'[a;'b]', 'c;d' FROM dual");

    // Assert
    assert_eq!(found, ["SELECT q'[a;'b]', 'c;d' FROM dual"]);
}

#[test]
fn keeps_a_block_whole_up_to_its_slash() {
    // Act
    let found = statements("BEGIN\n  NULL;\nEND;\n/\nSELECT 1 FROM dual;");

    // Assert
    assert_eq!(found, ["BEGIN\n  NULL;\nEND;", "SELECT 1 FROM dual"]);
}

#[test]
fn keeps_a_function_definition_whole() {
    // Act
    let found =
        statements("CREATE OR REPLACE FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END;\n/\n");

    // Assert
    assert_eq!(found.len(), 1);
}

#[test]
fn ends_a_plain_statement_at_a_slash() {
    // Act
    let found = statements("SELECT 1 FROM dual\n/\nSELECT 2 FROM dual\n/");

    // Assert
    assert_eq!(found, ["SELECT 1 FROM dual", "SELECT 2 FROM dual"]);
}

#[test]
fn reads_a_slash_between_values_as_a_division() {
    // Act
    let found = statements("SELECT 4\n/ 2 FROM dual");

    // Assert
    assert_eq!(found.len(), 1);
}

#[test]
fn says_the_line_each_statement_starts_on() {
    // Act
    let found = split("-- one\nSELECT 1 FROM dual;\n\nSELECT 2 FROM dual");

    // Assert
    assert_eq!(found.iter().map(|s| s.line).collect::<Vec<_>>(), [2, 4]);
}

#[test]
fn allows_a_query_with_built_in_functions() {
    // Act
    let result = reads_only(
        "WITH t (a) AS (SELECT COUNT(*) FROM orders) \
         SELECT NVL(MAX(a), 0), CAST(1 AS VARCHAR2(10)) FROM t \
         WHERE a IN (1) AND EXISTS (SELECT 1 FROM dual)",
    );

    // Assert
    assert_eq!(result, Ok(()));
}

#[test]
fn refuses_what_is_not_a_query() {
    // Arrange
    let statements = [
        "DELETE FROM orders",
        "COMMIT",
        "ALTER SESSION SET READ_ONLY = FALSE",
        "SET TRANSACTION READ WRITE",
        "BEGIN NULL; END;",
        "CALL p()",
        "EXPLAIN PLAN FOR SELECT 1 FROM dual",
        "LOCK TABLE orders IN EXCLUSIVE MODE",
        "/* SELECT */ DROP TABLE orders",
    ];

    // Act
    let allowed: Vec<_> = statements
        .iter()
        .filter(|s| reads_only(s).is_ok())
        .collect();

    // Assert
    assert!(allowed.is_empty(), "{allowed:?}");
}

#[test]
fn refuses_a_query_that_could_write() {
    // Arrange
    let statements = [
        "SELECT write_it() FROM dual",
        "SELECT teiu.write_it() FROM dual",
        "SELECT \"write_it\"() FROM dual",
        "SELECT \"ABS\"(1) FROM dual",
        "SELECT pkg.abs(1) FROM dual",
        "SELECT 1, write_it(1) AS x FROM dual",
        "SELECT invoice_numbers.NEXTVAL FROM dual",
        "SELECT invoice_numbers.\"NEXTVAL\" FROM dual",
        "SELECT * FROM orders FOR UPDATE",
        "SELECT * FROM orders@remote",
        "WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
        "SELECT dbms_random.value FROM dual",
        "SELECT * FROM TABLE(write_it())",
        "SELECT 1 FROM dual; DROP TABLE orders",
        "SELECT 'unclosed FROM dual",
        "SELECT 1\u{a0}FROM dual",
    ];

    // Act
    let allowed: Vec<_> = statements
        .iter()
        .filter(|s| reads_only(s).is_ok())
        .collect();

    // Assert
    assert!(allowed.is_empty(), "{allowed:?}");
}

#[test]
fn warns_about_a_delete_without_where() {
    // Act
    let found = risks("DELETE FROM teiu.orders");

    // Assert
    assert_eq!(
        found,
        [Risk {
            kind: RiskKind::DeleteAll,
            object: Some("teiu.orders".into())
        }]
    );
}

#[test]
fn warns_about_each_destructive_statement_of_a_script() {
    // Act
    let found = kinds(
        "DELETE orders;\nUPDATE orders SET total = 0;\nTRUNCATE TABLE orders;\n\
         DROP TABLE orders;\nALTER TABLE orders DROP COLUMN total",
    );

    // Assert
    assert_eq!(
        found,
        [
            RiskKind::DeleteAll,
            RiskKind::UpdateAll,
            RiskKind::Truncate,
            RiskKind::Drop,
            RiskKind::Drop
        ]
    );
}

#[test]
fn warns_about_a_block_that_builds_a_destructive_statement() {
    // Act
    let found = kinds("BEGIN EXECUTE IMMEDIATE 'DROP TABLE orders'; END;");

    // Assert
    assert_eq!(found, [RiskKind::Unknown]);
}

#[test]
fn accepts_a_delete_with_a_where() {
    // Act
    let found = kinds("DELETE FROM orders WHERE id = 1");

    // Assert
    assert!(found.is_empty());
}

#[test]
fn masks_an_unquoted_password() {
    // Act
    let stored = redact(
        "ALTER USER ana IDENTIFIED BY hunter2 REPLACE hunter1",
        "<redacted>",
    );

    // Assert
    assert_eq!(
        stored,
        "ALTER USER ana IDENTIFIED BY <redacted> REPLACE <redacted>"
    );
}
