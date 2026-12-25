//! What the import asks about a T-SQL batch.

use super::{STATEMENTS, Token, lex};
use crate::import::TRANSACTION;

const SESSION: &str = "The file changes a setting the import relies on (XACT_ABORT, IMPLICIT_TRANSACTIONS, NOEXEC, PARSEONLY, FMTONLY or SHOWPLAN). Remove that statement";
const SQLCMD: &str = "Commands of sqlcmd, which start with a colon, cannot be imported";

/// Statements that begin a batch without being a procedure call, beyond those
/// in [`STATEMENTS`].
const OTHER_STARTS: &[&str] = &[
    "bulk",
    "checkpoint",
    "close",
    "deallocate",
    "disable",
    "enable",
    "fetch",
    "open",
    "reconfigure",
    "revert",
    "with",
];

/// What is done outside the database, or is kept when a transaction rolls back.
const OUTSIDE: &[&str] = &[
    "checkpoint",
    "dbcc",
    "exec",
    "execute",
    "kill",
    "opendatasource",
    "openquery",
    "openrowset",
    "reconfigure",
    "shutdown",
];

/// Whether the batch only defines a procedure, function or trigger, whose body
/// does not run now.
fn defines_module(tokens: &[Token]) -> bool {
    let word = |at: usize, words: &[&str]| tokens.get(at).is_some_and(|t| t.is_any(words));
    let kind = if word(0, &["create"]) && word(1, &["or"]) && word(2, &["alter"]) {
        3
    } else if word(0, &["create", "alter"]) {
        1
    } else {
        return false;
    };
    word(kind, &["proc", "procedure", "function", "trigger"])
}

/// Whether a `SET` at `at` changes what the import relies on. Several options
/// may be set at once, separated by commas.
fn changes_session(tokens: &[Token], mut at: usize) -> bool {
    let mut names = Vec::new();
    loop {
        at += 1;
        let Some(name) = tokens.get(at) else {
            return false;
        };
        names.push(name);
        if !tokens.get(at + 1).is_some_and(|t| t.is_punct(",")) {
            break;
        }
        at += 1;
    }
    let off = tokens.get(at + 1).is_some_and(|t| t.is("off"));
    names.iter().any(|name| {
        name.is_any(&[
            "implicit_transactions",
            "noexec",
            "parseonly",
            "fmtonly",
            "showplan_all",
            "showplan_text",
            "showplan_xml",
        ]) || name.is("xact_abort") && off
    })
}

/// Why a batch of a file cannot be imported, with its line in the batch.
pub fn import_refusal(batch: &str) -> Option<(u32, &'static str)> {
    let tokens = lex(batch).tokens;
    let module = defines_module(&tokens);
    let mut line = 0;
    for (at, token) in tokens.iter().enumerate() {
        let first_of_line = token.line != line;
        line = token.line;
        if first_of_line && token.is_punct(":") {
            return Some((line, SQLCMD));
        }
        if module {
            continue;
        }
        let next = |words: &[&str]| tokens.get(at + 1).is_some_and(|t| t.is_any(words));
        if token.is_any(&["commit", "rollback"])
            || token.is("begin") && next(&["tran", "transaction", "distributed"])
            || token.is("save") && next(&["tran", "transaction"])
        {
            return Some((line, TRANSACTION));
        }
        if token.is("set") && changes_session(&tokens, at) {
            return Some((line, SESSION));
        }
    }
    None
}

/// Whether something the batch does may stay after a rollback: it calls a
/// procedure or runs text, which cannot be seen into, reaches another server,
/// takes a number from a sequence, or cannot be read with certainty.
pub fn outlives_rollback(batch: &str) -> bool {
    let lexed = lex(batch);
    if lexed.doubt.is_some() {
        return true;
    }
    let tokens = lexed.tokens;
    if defines_module(&tokens) {
        return false;
    }
    // A procedure is called without `EXEC` when it comes first.
    let calls = tokens.first().is_some_and(|t| {
        !(t.is_any(STATEMENTS) || t.is_any(OTHER_STARTS) || t.is_punct(";") || t.is_punct("("))
    });
    calls
        || tokens.iter().enumerate().any(|(at, t)| {
            t.is_any(OUTSIDE) || t.is("next") && tokens.get(at + 1).is_some_and(|n| n.is("value"))
        })
}

/// Whether every row count of the batch is of rows it added.
pub fn only_inserts(batch: &str) -> bool {
    let tokens = lex(batch).tokens;
    tokens.iter().any(|t| t.is("insert"))
        && !tokens
            .iter()
            .any(|t| t.is_any(&["delete", "update", "merge"]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_statements_that_control_the_transaction() {
        // Arrange
        let batches = [
            "COMMIT",
            "SELECT 1 rollback tran",
            "BEGIN TRANSACTION",
            "BEGIN DISTRIBUTED TRAN",
            "SAVE TRAN a",
        ];

        // Act
        let allowed: Vec<&str> = batches
            .into_iter()
            .filter(|sql| import_refusal(sql).is_none())
            .collect();

        // Assert
        assert_eq!(allowed, [""; 0]);
    }

    #[test]
    fn allows_blocks_and_quoted_names_that_look_like_transactions() {
        // Act
        let refusal = import_refusal("BEGIN TRY SELECT [commit], 'ROLLBACK' END TRY");

        // Assert
        assert_eq!(refusal, None);
    }

    #[test]
    fn allows_the_body_of_a_procedure_to_commit() {
        // Act
        let refusal = import_refusal("CREATE OR ALTER PROCEDURE p AS BEGIN TRAN; COMMIT");

        // Assert
        assert_eq!(refusal, None);
    }

    #[test]
    fn refuses_turning_off_the_abort_on_errors() {
        // Act
        let refusal = import_refusal("SET ANSI_NULLS, XACT_ABORT OFF");

        // Assert
        assert!(refusal.is_some());
    }

    #[test]
    fn refuses_commands_of_sqlcmd() {
        // Act
        let refusal = import_refusal("SELECT 1\n:r other.sql");

        // Assert
        assert_eq!(refusal.map(|(line, _)| line), Some(2));
    }

    #[test]
    fn finds_what_a_rollback_may_not_undo() {
        // Arrange
        let batches = [
            "EXEC p",
            "my_procedure 1",
            "SELECT NEXT VALUE FOR s",
            "DBCC CHECKIDENT ('t', RESEED, 0)",
            "INSERT INTO t SELECT * FROM OPENQUERY(x, 'y')",
        ];

        // Act
        let missed: Vec<&str> = batches
            .into_iter()
            .filter(|sql| !outlives_rollback(sql))
            .collect();

        // Assert
        assert_eq!(missed, [""; 0]);
    }

    #[test]
    fn finds_nothing_to_confirm_in_plain_ddl_and_row_changes() {
        // Arrange
        let sql = "SET NOCOUNT ON; CREATE TABLE t (n int); INSERT INTO t VALUES (1)";

        // Act
        let outlives = outlives_rollback(sql);

        // Assert
        assert!(!outlives);
    }
}
