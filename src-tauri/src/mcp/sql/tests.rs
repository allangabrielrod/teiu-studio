use super::*;

const POSTGRES: Engine = Engine::Postgres;

fn column(name: &str) -> CatalogColumn {
    CatalogColumn {
        name: name.into(),
        document: false,
        opaque: false,
    }
}

fn catalog() -> Vec<CatalogTable> {
    let table = |name: &str, columns: &[&str]| CatalogTable {
        schema: "public".into(),
        name: name.into(),
        view: false,
        also: Vec::new(),
        columns: columns.iter().map(|c| column(c)).collect(),
    };
    let mut events = table("events", &["id"]);
    events.columns.push(CatalogColumn {
        name: "data".into(),
        document: true,
        opaque: false,
    });
    let mut view = table("people", &["id", "password_hash"]);
    view.view = true;
    let mut part = table("users_2026", &["id", "secret"]);
    part.also = vec!["users".into()];
    vec![
        table("users", &["id", "name", "password_hash"]),
        table("orders", &["id", "user_id", "total"]),
        events,
        view,
        part,
    ]
}

fn hidden() -> Hidden {
    Hidden::new(&["*.password_hash".into(), "users.secret".into()])
}

fn check(sql: &str) -> Result<HashSet<String>, Refused> {
    let tokens = check_query(sql, POSTGRES, &[])?;
    check_hidden(&tokens, POSTGRES, &catalog(), "public", &hidden())
}

/// Those of `queries` that were not refused.
fn accepted<'a>(queries: &[&'a str], engine: Engine) -> Vec<&'a str> {
    queries
        .iter()
        .copied()
        .filter(|sql| check_query(sql, engine, &[]).is_ok())
        .collect()
}

fn accepted_with_hidden<'a>(queries: &[&'a str]) -> Vec<&'a str> {
    queries
        .iter()
        .copied()
        .filter(|sql| check(sql).is_ok())
        .collect()
}

#[test]
fn accepts_reads_with_joins_functions_and_subqueries() {
    // Arrange
    let queries = [
        "SELECT 1",
        "select name, upper(name) as shout from users where id in (select user_id from orders);",
        "WITH t (a) AS (SELECT count(*) FROM orders) SELECT a FROM t",
        "SELECT round(avg(total)::numeric, 2) FROM orders GROUP BY user_id HAVING sum(total) > 1",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, queries);
}

#[test]
fn refuses_anything_but_one_read() {
    // Arrange
    let queries = [
        "",
        "DELETE FROM users",
        "SELECT 1; DELETE FROM users",
        "SELECT 1; COMMIT; DROP TABLE users",
        "WITH d AS (DELETE FROM users RETURNING id) SELECT id FROM d",
        "SELECT id INTO copy FROM users",
        "SELECT id FROM users FOR UPDATE",
        "SELECT id FROM users FOR SHARE",
        "EXPLAIN ANALYZE SELECT 1",
        "SET transaction_read_only = off",
        "COPY (SELECT 1) TO PROGRAM 'x'",
        "CALL wipe()",
        "DO $$ BEGIN END $$",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_comments_and_what_could_be_read_another_way() {
    // Arrange
    let queries = [
        "SELECT 1 -- ; DROP TABLE t",
        "SELECT /* x */ 1",
        "SELECT /*! 1, */ 2",
        "SELECT 1 # x",
        "SELECT E'a\\'b'",
        "SELECT $$a$$",
        "SELECT U&\"\\0070\" FROM users",
        "SELECT 'open",
        "SELECT \"a\"\"b\" FROM t",
        "SELECT 1\u{a0}FROM t",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_functions_that_are_not_on_the_list() {
    // Arrange
    let queries = [
        "SELECT wipe()",
        "SELECT public.lower(name) FROM users",
        "SELECT \"lower\"(name) FROM users",
        "SELECT set_config('transaction_read_only', 'off', true)",
        "SELECT dblink_exec('dbname=shop', 'DELETE FROM users')",
        "SELECT query_to_xml('SELECT 1', true, false, '')",
        "SELECT pg_terminate_backend(1)",
        "SELECT pg_read_file('/etc/passwd')",
        "SELECT lo_export(1, '/tmp/x')",
        "SELECT pg_sleep(100)",
        "SELECT current_setting('data_directory')",
        "SELECT inet_server_addr()",
        "SELECT * FROM users AS u(a, b, c)",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_the_catalogs_that_tell_about_the_server() {
    // Arrange
    let queries = [
        "SELECT * FROM pg_stat_activity",
        "SELECT * FROM pg_user_mappings",
        "SELECT * FROM \"pg_authid\"",
        "SELECT * FROM information_schema.user_mapping_options",
        "SELECT current_user",
        "SELECT current_role",
        "SELECT user",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_the_system_databases_of_mysql() {
    // Arrange
    let queries = [
        "SELECT * FROM mysql.user",
        "SELECT * FROM `mysql` . `user`",
        "SELECT sql_text FROM performance_schema.events_statements_history",
        "SELECT * FROM information_schema.processlist",
        "SELECT @@hostname",
        "SELECT user()",
        "SELECT load_file('/etc/passwd')",
        "SELECT sleep(10)",
        "SELECT 1 INTO OUTFILE '/tmp/x'",
        "SELECT 'a\\' , load_file(1) , '",
    ];

    // Act
    let accepted = accepted(&queries, Engine::Mysql);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_a_read_of_another_database() {
    // Act
    let result = check_query(
        "SELECT * FROM [payroll]..salaries",
        Engine::SqlServer,
        &["payroll".into()],
    );

    // Assert
    assert!(result.is_err());
}

#[test]
fn takes_a_uuid_of_cql_as_a_value() {
    // Act
    let result = check_query(
        "SELECT * FROM t WHERE id = ab62dd1f-3f90-4c93-8f61-eabfa4a803e2",
        Engine::Cassandra,
        &[],
    );

    // Assert
    assert!(result.is_ok(), "{result:?}");
}

#[test]
fn accepts_plain_queries_on_a_table_with_hidden_columns() {
    // Arrange
    let queries = [
        "SELECT * FROM users",
        "SELECT id, name FROM users WHERE name LIKE 'a%' ORDER BY name DESC LIMIT 5 OFFSET 1",
        "SELECT u.*, o.total FROM users AS u LEFT OUTER JOIN orders o ON o.user_id = u.id",
        "SELECT public.users.id FROM public.users",
        "SELECT name, count(*) FROM users GROUP BY name HAVING count(*) > 1",
        "SELECT o.id FROM orders o, users u WHERE o.user_id = u.id AND u.id IN (1, 2)",
        "SELECT id, data FROM events WHERE id = 1",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, queries);
}

#[test]
fn leaves_expressions_to_tables_without_hidden_columns() {
    // Arrange
    let queries = [
        "SELECT total * 2 AS double, upper('x') FROM orders ORDER BY double",
        "SELECT sum(total) total_sum FROM orders WHERE coalesce(total, 0) > 1",
        "SELECT CASE WHEN total > 1 THEN 'big' ELSE 'small' END, id::text FROM orders",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, queries);
}

#[test]
fn refuses_a_hidden_column_named_anywhere() {
    // Arrange
    let queries = [
        "SELECT password_hash FROM users",
        "SELECT PASSWORD_HASH AS x FROM users",
        "SELECT \"password_hash\" FROM users",
        "SELECT id FROM users WHERE password_hash LIKE 'a%'",
        "SELECT id FROM users ORDER BY password_hash",
        "SELECT total AS password_hash FROM orders",
        "SELECT 'password_hash' FROM orders",
        "SELECT users.secret FROM users",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_aliases_and_expressions_over_a_table_with_hidden_columns() {
    // Arrange
    let queries = [
        "SELECT name AS n FROM users",
        "SELECT name n FROM users",
        "SELECT upper(name) FROM users",
        "SELECT name || 'x' FROM users",
        "SELECT name::text FROM users",
        "SELECT CASE WHEN id = 1 THEN name END FROM users",
        "SELECT max(name) FROM users",
        "SELECT id FROM users WHERE upper(name) = 'A'",
        "SELECT id + 1 FROM users",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_whole_rows_of_a_table_with_hidden_columns() {
    // Arrange
    let queries = [
        "SELECT u FROM users u",
        "SELECT users FROM users",
        "SELECT (u.*)::text FROM users u",
        "SELECT row_to_json(u) FROM users u",
        "SELECT to_jsonb(u.*) FROM users u",
        "SELECT json_agg(u) FROM users u",
        "SELECT count(u) FROM users u",
        "SELECT u.to_json FROM users u",
        "SELECT ctid FROM users",
        "SELECT id FROM users u WHERE u > '(1,a,b)'",
        "SELECT id FROM users u WHERE u::text LIKE '%$2b%'",
        "SELECT id FROM users u WHERE (u.*) IS NOT NULL",
        "SELECT nulls FROM users nulls",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_forms_that_rename_or_combine_results() {
    // Arrange
    let queries = [
        "SELECT 1, 'a', 'b' UNION SELECT * FROM users",
        "SELECT id FROM orders EXCEPT SELECT id FROM users",
        "WITH t (a, b, c) AS (SELECT * FROM users) SELECT c FROM t",
        "SELECT c FROM (SELECT * FROM users) t (a, b, c)",
        "SELECT * FROM users AS t (a, b, c)",
        "SELECT (SELECT max(name) FROM users) FROM orders",
        "SELECT id FROM orders WHERE user_id IN (SELECT id FROM users)",
        "SELECT * FROM users NATURAL JOIN orders",
        "SELECT * FROM users ORDER BY 3",
        "SELECT DISTINCT * FROM users",
        "SELECT * FROM generate_series(1, 2)",
        "SELECT 1",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_a_document_column_in_a_condition() {
    // Arrange
    let queries = [
        "SELECT id FROM events WHERE data = '{}'",
        "SELECT id FROM events ORDER BY data",
        "SELECT data->>'a' FROM events",
    ];

    // Act
    let accepted = accepted_with_hidden(&queries);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_a_table_it_does_not_know() {
    // Act
    let result = check("SELECT * FROM archive");

    // Assert
    assert!(result.is_err());
}

#[test]
fn leaves_out_the_hidden_columns_of_a_star() {
    // Act
    let dropped = check("SELECT * FROM users").unwrap();

    // Assert
    assert!(dropped.contains("password_hash"));
}

#[test]
fn hides_from_a_view_every_hidden_name() {
    // Arrange
    let view = &catalog()[3];

    // Act
    let hides = view.hides(
        &Hidden::new(&["users.password_hash".into()]),
        "password_hash",
    );

    // Assert
    assert!(hides);
}

#[test]
fn hides_from_a_partition_what_is_hidden_in_its_table() {
    // Act
    let dropped = check("SELECT * FROM users_2026").unwrap();

    // Assert
    assert!(dropped.contains("secret"));
}

#[test]
fn leaves_out_a_composite_column_whole() {
    // Arrange
    let mut table = catalog().remove(0);
    table.columns[1].opaque = true;

    // Act
    let hides = table.hides(&hidden(), "name");

    // Assert
    assert!(hides);
}

#[test]
fn refuses_a_column_definition_list_outside_the_with_clause() {
    // Arrange
    let queries = [
        "WITH q AS (SELECT 1) SELECT * FROM q, dblink('dbname=x', 'DELETE FROM t') AS (a int)",
        "WITH q AS (SELECT 1) (SELECT * FROM q, dblink('a', 'b') AS (a int))",
    ];

    // Act
    let accepted = accepted(&queries, POSTGRES);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_a_second_statement_of_t_sql_without_a_semicolon() {
    // Arrange
    let queries = [
        "SELECT 1 KILL 55",
        "SELECT 1 SHUTDOWN",
        "SELECT 1 USE master",
        "SELECT 1 DBCC DROPCLEANBUFFERS",
        "SELECT 1 BACKUP DATABASE shop TO DISK = 'x'",
        "SELECT 1 WAITFOR DELAY '01:00'",
        "SELECT 1 SET NOCOUNT ON",
        "SELECT 1 DISABLE TRIGGER a ON b",
    ];

    // Act
    let accepted = accepted(&queries, Engine::SqlServer);

    // Assert
    assert_eq!(accepted, Vec::<&str>::new());
}

#[test]
fn refuses_a_backslash_while_columns_are_hidden() {
    // Act
    let result = check("SELECT id FROM users WHERE name = 'a\\'");

    // Assert
    assert!(result.is_err());
}
