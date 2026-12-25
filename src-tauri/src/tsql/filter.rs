//! Whether a table editor's filter is a condition and nothing more.
//!
//! The filter goes between the parentheses of a `WHERE`. SQL Server has no
//! read-only transaction and needs no `;` between statements, so this refuses
//! anything that could close the parentheses, begin another statement or write.

use super::{Kind, WRITES, lex};

/// Statements the read-only list leaves out because they change no data.
const OTHER_STATEMENTS: &[&str] = &[
    "break",
    "continue",
    "print",
    "reconfigure",
    "throw",
    "use",
    "waitfor",
];

/// The error is the line of the filter that says otherwise.
pub fn is_condition(filter: &str) -> Result<(), u32> {
    // A comment may or may not end at a carriage return that is not part of a
    // line break.
    if let Some(at) = filter.replace("\r\n", "\n").find('\r') {
        return Err(1 + filter[..at].matches('\n').count() as u32);
    }
    let lexed = lex(filter);
    if let Some(line) = lexed.doubt {
        return Err(line);
    }
    if lexed.batches.len() != 1 {
        return Err(1);
    }
    let mut depth = 0u32;
    let mut last = 1;
    for (at, token) in lexed.tokens.iter().enumerate() {
        last = token.line;
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth = depth.checked_sub(1).ok_or(token.line)?;
        } else if token.is_punct(";") || token.is_punct("\\") {
            return Err(token.line);
        }
        if token.kind != Kind::Word {
            continue;
        }
        let bare = token.text.trim_start_matches(['@', '#']);
        let listed = |words: &[&str]| words.iter().any(|w| bare.eq_ignore_ascii_case(w));
        let next = lexed.tokens.get(at + 1);
        if listed(WRITES)
            || listed(OTHER_STATEMENTS)
            || depth == 0 && listed(&["select", "with"])
            // Uses up a sequence number, which no rollback returns.
            || token.is("next") && next.is_some_and(|n| n.is("value"))
            || token.is("end") && next.is_some_and(|n| n.is("conversation"))
        {
            return Err(token.line);
        }
    }
    if depth != 0 {
        return Err(last);
    }
    Ok(())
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
        allows_commands_inside_names: "[update] = 1 AND \"delete\" = 2",
        allows_a_subquery: "id IN (SELECT customer_id FROM dbo.orders WHERE total > 1)",
        allows_a_case_expression: "CASE WHEN id = 1 THEN 1 ELSE 0 END = 1",
        allows_a_trailing_comment: "id = 1 -- the first",
        allows_windows_line_breaks: "id = 1\r\nOR id = 2",
    }

    refuses! {
        refuses_a_second_statement_after_a_semicolon: "1 = 1; DELETE FROM t",
        refuses_a_parenthesis_that_closes_the_condition: "1 = 1) SELECT (1",
        refuses_an_open_parenthesis: "(id = 1",
        refuses_a_select_outside_parentheses: "1 = 1 SELECT 2",
        refuses_a_write_inside_a_subquery: "id IN (DELETE FROM t OUTPUT deleted.id)",
        refuses_a_commit: "1 = 1 COMMIT",
        refuses_another_database: "1 = 1 USE master",
        refuses_a_wait: "1 = 1 WAITFOR DELAY '01:00'",
        refuses_a_sequence_number: "id = NEXT VALUE FOR dbo.invoice_numbers",
        refuses_a_remote_query: "id IN (SELECT 1 FROM OPENQUERY(x, 'DELETE FROM t'))",
        refuses_an_open_string: "name = 'a",
        refuses_an_open_comment: "id = 1 /*",
        refuses_a_line_with_go: "id = 1\nGO\nid = 2",
        refuses_a_lone_carriage_return: "id = 1 --\r(\n)",
        refuses_a_backslash_outside_text: "name = 'a'\\\n'b'",
        refuses_an_unusual_blank: "id = 1\u{3000}OR 1 = 1",
    }
}
