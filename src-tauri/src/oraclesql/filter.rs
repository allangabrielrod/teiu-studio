//! Whether a table editor's filter is a condition and nothing more.
//!
//! The filter goes between the parentheses of a `WHERE`. It must not close
//! them, start another statement, or write or call a user's code. The last two
//! are what [`reads_only`](super::reads_only) refuses; the driver also looks up
//! its names in the dictionary and reads in a read-only session.

use super::{Kind, lex, reads_only};

/// The error is the line of the filter that says otherwise.
pub fn is_condition(filter: &str) -> Result<(), u32> {
    // A comment may or may not end at a carriage return that is not part of a
    // line break.
    if let Some(at) = filter.replace("\r\n", "\n").find('\r') {
        return Err(1 + filter[..at].matches('\n').count() as u32);
    }
    let (tokens, doubt) = lex(filter);
    if let Some(line) = doubt {
        return Err(line);
    }
    let mut depth = 0u32;
    let mut last = 1;
    for (at, token) in tokens.iter().enumerate() {
        last = token.line;
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth = depth.checked_sub(1).ok_or(token.line)?;
        }
        // The server may split `1q'…'` otherwise than the lexer does.
        let glued = tokens.get(at + 1).is_some_and(|next| {
            token.kind == Kind::Number
                && next.at == token.end()
                && matches!(next.kind, Kind::Text | Kind::Word | Kind::Quoted)
        });
        if glued {
            return Err(token.line);
        }
    }
    if depth != 0 {
        return Err(last);
    }
    // On its own lines, so a trailing comment cannot swallow the parenthesis.
    reads_only(&format!("SELECT 1 FROM dual WHERE (\n{filter}\n)"))
        .map_err(|line| line.saturating_sub(1).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! refuses {
        ($($name:ident: $filter:expr,)*) => {$(
            #[test]
            fn $name() {
                // Act
                let result = is_condition($filter);

                // Assert
                assert!(result.is_err(), "{}", $filter);
            }
        )*};
    }

    macro_rules! allows {
        ($($name:ident: $filter:expr,)*) => {$(
            #[test]
            fn $name() {
                // Act
                let result = is_condition($filter);

                // Assert
                assert!(result.is_ok(), "{}", $filter);
            }
        )*};
    }

    allows! {
        allows_a_comparison: "status = 'paid' AND total > 10",
        allows_commands_inside_text: "name = 'x); DROP TABLE t --'",
        allows_an_alternative_quoted_string: "name = q'[a'); DELETE FROM t --]'",
        allows_a_subquery: "id IN (SELECT customer_id FROM orders WHERE total > 1)",
        allows_a_built_in_function: "UPPER(name) = 'ANA'",
        allows_a_trailing_comment: "id = 1 -- the first",
        allows_a_hint_comment: "id = 1 /*+ nothing */",
    }

    refuses! {
        refuses_a_second_statement: "1 = 1; DELETE FROM t",
        refuses_a_parenthesis_that_closes_the_condition: "1 = 1) UNION SELECT * FROM t WHERE (1 = 1",
        refuses_an_open_parenthesis: "(id = 1",
        refuses_a_write_in_a_subquery: "id IN (DELETE FROM t)",
        refuses_a_call_of_a_user_function: "w_total(1) = 1",
        refuses_a_qualified_call: "billing.tax(total) > 1",
        refuses_a_supplied_package: "DBMS_RANDOM.VALUE() > 0",
        refuses_a_sequence_value: "id = numbers.NEXTVAL",
        refuses_a_database_link: "id IN (SELECT id FROM t@other)",
        refuses_pl_sql_inside_a_query: "id IN (WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END f)",
        refuses_a_locking_clause: "id IN (SELECT id FROM t FOR UPDATE)",
        refuses_an_open_string: "name = 'a",
        refuses_an_open_comment: "id = 1 /*",
        refuses_a_lone_carriage_return: "1 = 1 --\r AND f = 1",
        refuses_a_string_glued_to_a_number: "id = 1q'[x]'",
        refuses_a_line_with_a_slash_that_is_a_statement: "1 = 1;\n/",
    }
}
