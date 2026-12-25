//! Which writes are known to remove nothing. The rule is an allow-list: a
//! statement is destructive unless it is read, token by token, as a plain
//! `INSERT … VALUES` or an `UPDATE … SET … WHERE`. Anything else, what cannot
//! be read included, is treated as if it could delete, drop or truncate.
//!
//! Triggers, rules and cascades of the database are not seen.

use super::{
    BEFORE_GROUP, CatalogTable, FUNCTIONS, Kind, NOT_WITH_HIDDEN, Refused, Scope, Source,
    TSQL_STATEMENTS, Token, WRITES, clauses, closing, engine_functions, lex, list, matches, refuse,
};
use crate::drivers::Engine;
use crate::mcp::hidden::Hidden;

/// Words that have no place in a value or a condition.
const NOT_IN_AN_EXPRESSION: &str = "select union intersect except minus replace_into returning \
    output purge go if while open close return send receive deallocate using ttl timestamp_ttl";

/// The tokens of one statement, without its closing `;`. `None` when they
/// cannot be told for certain.
fn statement(sql: &str, engine: Engine) -> Option<Vec<Token>> {
    let mut tokens = lex(sql, engine).ok()?;
    if tokens.last().is_some_and(|t| t.punct(";")) {
        tokens.pop();
    }
    // A server set to read a backslash as an escape would end a string elsewhere.
    let escaped = tokens
        .iter()
        .any(|t| t.kind == Kind::Text && t.text.contains('\\'));
    (!escaped && !tokens.iter().any(|t| t.punct(";"))).then_some(tokens)
}

/// One value written out: a string, a number, `NULL`, `TRUE` or `FALSE`. In CQL
/// a `NULL` deletes what the column held.
fn is_value(tokens: &[Token], engine: Engine) -> bool {
    match tokens {
        [t] if t.is("null") => engine != Engine::Cassandra,
        [t] => matches!(t.kind, Kind::Text | Kind::Number) || t.any("true false"),
        [sign, n] if sign.punct("-") => n.kind == Kind::Number,
        [kind, t] => kind.any("n date timestamp time") && t.kind == Kind::Text,
        _ => false,
    }
}

/// Whether a value or a condition only reads the row and calls built-ins.
fn is_expression(tokens: &[Token], engine: Engine) -> bool {
    if tokens.is_empty() {
        return false;
    }
    let mut depth = 0i32;
    for (at, token) in tokens.iter().enumerate() {
        if token.punct("(") {
            depth += 1;
            let Some(name) = at.checked_sub(1).map(|i| &tokens[i]) else {
                continue;
            };
            if !name.is_name() || name.any(BEFORE_GROUP) {
                continue;
            }
            let built_in = name.kind == Kind::Word
                && (name.any(FUNCTIONS) || name.any(engine_functions(engine)))
                && !(at >= 2 && tokens[at - 2].punct("."));
            if !built_in {
                return false;
            }
        } else if token.punct(")") {
            depth -= 1;
            if depth < 0 {
                return false;
            }
        } else if token.any(WRITES)
            || token.any(NOT_IN_AN_EXPRESSION)
            || engine == Engine::SqlServer && token.any(TSQL_STATEMENTS)
            // A CQL `IF` or `USING` changes what the statement does.
            || engine == Engine::Cassandra && token.any("null")
        {
            return false;
        }
    }
    depth == 0
}

/// The end of the name, or `schema.name`, that starts at `at`.
fn name_end(tokens: &[Token], at: usize) -> Option<usize> {
    let plain = |t: &Token| t.is_name() && !t.any(WRITES) && !t.any("set values where from");
    if !tokens.get(at).is_some_and(plain) {
        return None;
    }
    let mut end = at + 1;
    if tokens.get(end).is_some_and(|t| t.punct(".")) {
        if !tokens.get(end + 1).is_some_and(plain) {
            return None;
        }
        end += 2;
    }
    Some(end)
}

/// The parts of a plain write.
struct Parts<'a> {
    table: &'a [Token],
    /// Columns written.
    columns: Vec<&'a Token>,
    values: Vec<&'a [Token]>,
    condition: Option<&'a [Token]>,
    /// Rows an `INSERT` adds.
    rows: Option<u64>,
}

fn insert(tokens: &[Token]) -> Option<Parts<'_>> {
    if !(tokens.first()?.is("insert") && tokens.get(1)?.is("into")) {
        return None;
    }
    let end = name_end(tokens, 2)?;
    let table = &tokens[2..end];
    let mut at = end;
    let mut columns = Vec::new();
    if tokens.get(at)?.punct("(") {
        let close = closing(tokens, at)?;
        for name in list(&tokens[at + 1..close]) {
            let [name] = name else { return None };
            if !name.is_name() {
                return None;
            }
            columns.push(name);
        }
        at = close + 1;
    }
    if !tokens.get(at)?.is("values") {
        return None;
    }
    at += 1;
    let (mut values, mut rows) = (Vec::new(), 0);
    loop {
        if !tokens.get(at)?.punct("(") {
            return None;
        }
        let close = closing(tokens, at)?;
        values.extend(list(&tokens[at + 1..close]));
        rows += 1;
        at = close + 1;
        match tokens.get(at) {
            None => break,
            Some(comma) if comma.punct(",") => at += 1,
            Some(_) => return None,
        }
    }
    Some(Parts {
        table,
        columns,
        values,
        condition: None,
        rows: Some(rows),
    })
}

/// `name = value, …`, up to `where`.
fn assignments<'a>(tokens: &'a [Token], parts: &mut Parts<'a>) -> Option<()> {
    for assignment in list(tokens) {
        let [column, equals, value @ ..] = assignment else {
            return None;
        };
        if !column.is_name() || !equals.punct("=") {
            return None;
        }
        parts.columns.push(column);
        parts.values.push(value);
    }
    Some(())
}

/// An `UPDATE` that has a `WHERE`.
fn update(tokens: &[Token]) -> Option<Parts<'_>> {
    if !tokens.first()?.is("update") {
        return None;
    }
    let end = name_end(tokens, 1)?;
    if !tokens.get(end)?.is("set") {
        return None;
    }
    let mut depth = 0;
    let filter = tokens.iter().position(|t| {
        if t.punct("(") {
            depth += 1;
        } else if t.punct(")") {
            depth -= 1;
        }
        depth == 0 && t.is("where")
    })?;
    let mut parts = Parts {
        table: &tokens[1..end],
        columns: Vec::new(),
        values: Vec::new(),
        condition: Some(tokens.get(filter + 1..)?),
        rows: None,
    };
    assignments(tokens.get(end + 1..filter)?, &mut parts)?;
    Some(parts)
}

/// `DELETE FROM … [WHERE …]`, which is destructive but may still be run where
/// columns are hidden, if the user allows it.
fn delete(tokens: &[Token]) -> Option<Parts<'_>> {
    if !(tokens.first()?.is("delete") && tokens.get(1)?.is("from")) {
        return None;
    }
    let end = name_end(tokens, 2)?;
    let condition = match tokens.get(end) {
        None => None,
        Some(t) if t.is("where") => Some(&tokens[end + 1..]),
        Some(_) => return None,
    };
    Some(Parts {
        table: &tokens[2..end],
        columns: Vec::new(),
        values: Vec::new(),
        condition,
        rows: None,
    })
}

/// Whether the script is one statement that can remove nothing, and then the
/// rows it adds, if it says.
pub fn plain_write(sql: &str, engine: Engine) -> Option<Option<u64>> {
    let tokens = statement(sql, engine)?;
    let parts = insert(&tokens).or_else(|| update(&tokens))?;
    let values = parts.values.iter().all(|value| {
        is_value(value, engine) || engine != Engine::Cassandra && is_expression(value, engine)
    });
    // CQL takes a `WHERE` of its keys only; the check is the same.
    let condition = parts.condition.is_none_or(|c| is_expression(c, engine));
    (values && condition).then_some(parts.rows)
}

/// The only writes accepted while columns are hidden: written-out values into
/// named columns, and conditions that could be those of a read. Nothing copies
/// a row, renames anything or changes a table.
pub fn check_hidden_write(
    sql: &str,
    engine: Engine,
    catalog: &[CatalogTable],
    current: &str,
    hidden: &Hidden,
) -> Result<(), Refused> {
    const ONLY: &str = "This connection has hidden columns, so only a plain write is accepted: \
        INSERT INTO table (columns) VALUES (values), UPDATE table SET column = value WHERE …, \
        or DELETE FROM table WHERE …";
    let Some(tokens) = statement(sql, engine) else {
        return refuse(ONLY);
    };
    for token in &tokens {
        let named = match token.kind {
            Kind::Word | Kind::Quoted => hidden.names(&token.text),
            Kind::Text => hidden.mentioned(&token.text),
            _ => false,
        };
        if named {
            return refuse("The statement names a hidden column");
        }
    }
    let Some(parts) = insert(&tokens)
        .or_else(|| update(&tokens))
        .or_else(|| delete(&tokens))
    else {
        return refuse(ONLY);
    };
    if parts.rows.is_some() && parts.columns.is_empty() {
        return refuse("Name the columns of the INSERT, since this connection has hidden columns");
    }
    let written_out = |value: &&[Token]| is_value(value, engine);
    if !parts.values.iter().all(written_out) {
        return refuse(ONLY);
    }
    let name: Vec<&Token> = parts.table.iter().filter(|t| !t.punct(".")).collect();
    let table = super::table(engine, catalog, current, &name)?;
    let scope = Scope {
        engine,
        hidden,
        sources: vec![Source { table, alias: None }],
        sensitive: true,
        aliases: Vec::new(),
    };
    for column in &parts.columns {
        if !table
            .columns
            .iter()
            .any(|c| matches(engine, column, &c.name))
        {
            return refuse(NOT_WITH_HIDDEN);
        }
        scope.column(&[column])?;
    }
    if let Some(condition) = parts.condition {
        // Nothing of another clause may follow.
        if !clauses(condition).is_empty() || condition.iter().any(|t| t.any("select")) {
            return refuse(ONLY);
        }
        scope.expression(condition, false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_rows_of_a_plain_insert() {
        // Act
        let rows = plain_write("INSERT INTO t (a) VALUES (1), (2);", Engine::Postgres);

        // Assert
        assert_eq!(rows, Some(Some(2)));
    }

    #[test]
    fn takes_an_update_with_a_condition_and_a_built_in_as_plain() {
        // Act
        let rows = plain_write(
            "UPDATE s.t SET a = upper(a) WHERE id IN (1, 2)",
            Engine::Postgres,
        );

        // Assert
        assert_eq!(rows, Some(None));
    }

    #[test]
    fn takes_a_null_written_by_cql_as_destructive() {
        // Act
        let rows = plain_write(
            "INSERT INTO ks.t (id, a) VALUES (1, NULL)",
            Engine::Cassandra,
        );

        // Assert
        assert_eq!(rows, None);
    }

    #[test]
    fn takes_what_it_does_not_know_as_destructive() {
        // Arrange
        let statements = [
            "UPDATE t SET a = 1",
            "UPDATE t SET a = f(1) WHERE id = 1",
            "UPDATE t SET a = 1 WHERE id = 1; DROP TABLE t",
            "UPDATE t SET a = (SELECT 1) WHERE id = 1",
            "INSERT INTO t SELECT * FROM u",
            "INSERT INTO t (a) VALUES (1) ON CONFLICT DO NOTHING",
            "GRANT ALL ON t TO PUBLIC",
        ];

        // Act
        let plain: Vec<_> = statements
            .into_iter()
            .filter(|sql| plain_write(sql, Engine::Postgres).is_some())
            .collect();

        // Assert
        assert_eq!(plain, Vec::<&str>::new());
    }
}
