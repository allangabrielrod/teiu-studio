//! Removes passwords from SQL before it is written to disk.
//! It errs on the side of hiding: a statement that merely names a password column
//! loses its literals too. It cannot recognize a secret in a statement that names
//! none of the usual words for one.

use sqlparser::dialect::{Dialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect};
use sqlparser::tokenizer::{Token, Tokenizer, Whitespace};

use crate::cql;
use crate::drivers::Engine;
use crate::oraclesql;

/// Left unquoted on purpose: a masked statement is a syntax error if run again,
/// so it can never set a password to the placeholder.
const MASK: &str = "<redacted>";

fn mentions_secret(engine: Engine, text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    // How SQL Server's connection strings write a password.
    if engine == Engine::SqlServer && text.contains("pwd") {
        return true;
    }
    // The last test is a connection URI, which may carry `user:password@`.
    // The last name is MySQL's `IDENTIFIED BY 'password'`.
    const NAMES: [&str; 10] = [
        "identified",
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "api_key",
        "apikey",
        "private_key",
        "credential",
    ];
    NAMES.iter().any(|name| text.contains(name)) || (text.contains("://") && text.contains('@'))
}

fn is_literal(engine: Engine, token: &Token) -> bool {
    // With `QUOTED_IDENTIFIER` off, SQL Server reads `"…"` as a string.
    if engine == Engine::SqlServer
        && matches!(token, Token::Word(word) if word.quote_style == Some('"'))
    {
        return true;
    }
    // Only MySQL's dialect reads `"…"` as a string; for PostgreSQL it is a name.
    matches!(
        token,
        Token::DollarQuotedString(_) | Token::DoubleQuotedString(_)
    ) || token.to_string().ends_with('\'')
}

fn is_comment(token: &Token) -> bool {
    matches!(
        token,
        Token::Whitespace(Whitespace::SingleLineComment { .. } | Whitespace::MultiLineComment(_))
    )
}

/// `text` with every JSON string that is a value masked; field names stay. A
/// string left open is masked to the end.
fn masked_json(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        out.push_str(&rest[..start]);
        let mut escaped = false;
        let end = rest[start + 1..].char_indices().find(|&(_, c)| {
            let closes = c == '"' && !escaped;
            escaped = c == '\\' && !escaped;
            closes
        });
        let Some((length, _)) = end else {
            out.push_str(MASK);
            return out;
        };
        let after = start + 1 + length + 1;
        if rest[after..].trim_start().starts_with(':') {
            out.push_str(&rest[start..after]);
        } else {
            out.push_str(MASK);
        }
        rest = &rest[after..];
    }
    out.push_str(rest);
    out
}

/// As [`redact_for`], for a PostgreSQL script.
pub fn redact(sql: &str) -> String {
    redact_for(Engine::Postgres, sql)
}

/// `sql` as it may be stored: in each statement that mentions a password, every
/// string literal is masked and comments are dropped.
pub fn redact_for(engine: Engine, sql: &str) -> String {
    if !mentions_secret(engine, sql) {
        return sql.to_owned();
    }
    // MongoDB's finds are JSON, whose double quotes are strings.
    if engine == Engine::MongoDb {
        return masked_json(sql);
    }
    if engine == Engine::Cassandra {
        return cql::masked(sql, MASK, |text| mentions_secret(engine, text));
    }
    // Oracle takes a password as a name, after `IDENTIFIED BY`.
    if engine == Engine::Oracle {
        return oraclesql::redact(sql, MASK);
    }
    let dialect: &dyn Dialect = match engine {
        Engine::Mysql => &MySqlDialect {},
        Engine::SqlServer => &MsSqlDialect {},
        _ => &PostgreSqlDialect {},
    };
    let Ok(tokens) = Tokenizer::new(dialect, sql).with_unescape(false).tokenize() else {
        return MASK.to_owned();
    };
    tokens
        // T-SQL needs no `;`, so there the whole script is one piece.
        .split_inclusive(|token| engine != Engine::SqlServer && *token == Token::SemiColon)
        .map(|statement| {
            let text: String = statement.iter().map(ToString::to_string).collect();
            if !mentions_secret(engine, &text) {
                return text;
            }
            statement
                .iter()
                .map(|token| {
                    if is_literal(engine, token) {
                        MASK.to_owned()
                    } else if is_comment(token) {
                        "\n".to_owned()
                    } else {
                        token.to_string()
                    }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_script_without_passwords_as_typed() {
        // Arrange
        let sql = "SELECT 'it''s' -- note\nFROM t;";

        // Act
        let stored = redact(sql);

        // Assert
        assert_eq!(stored, sql);
    }

    #[test]
    fn masks_the_password_of_a_role() {
        // Act
        let stored = redact("CREATE ROLE ana LOGIN PASSWORD 'hunter2';");

        // Assert
        assert_eq!(stored, "CREATE ROLE ana LOGIN PASSWORD <redacted>;");
    }

    #[test]
    fn masks_a_dollar_quoted_password() {
        // Act
        let stored = redact("ALTER USER ana WITH ENCRYPTED PASSWORD $x$hunter2$x$");

        // Assert
        assert_eq!(stored, "ALTER USER ana WITH ENCRYPTED PASSWORD <redacted>");
    }

    #[test]
    fn masks_an_escape_string_password() {
        // Act
        let stored = redact(r"ALTER ROLE ana PASSWORD E'hun\'ter2'");

        // Assert
        assert!(!stored.contains("ter2"), "{stored}");
    }

    #[test]
    fn masks_a_password_inside_a_function_body() {
        // Act
        let stored = redact("DO $$ BEGIN ALTER ROLE ana PASSWORD 'hunter2'; END $$");

        // Assert
        assert_eq!(stored, "DO <redacted>");
    }

    #[test]
    fn masks_a_password_in_a_connection_string() {
        // Act
        let stored = redact("SELECT dblink_connect('host=db password=hunter2')");

        // Assert
        assert_eq!(stored, "SELECT dblink_connect(<redacted>)");
    }

    #[test]
    fn masks_a_password_in_a_connection_uri() {
        // Act
        let stored = redact("CREATE SUBSCRIPTION s CONNECTION 'postgres://u:hunter2@db/x'");

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn drops_comments_that_mention_a_password() {
        // Act
        let stored = redact("-- password: hunter2\nSELECT 1");

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn leaves_other_statements_of_the_script_alone() {
        // Act
        let stored = redact("SELECT 'keep';ALTER ROLE ana PASSWORD 'hunter2'");

        // Assert
        assert_eq!(stored, "SELECT 'keep';ALTER ROLE ana PASSWORD <redacted>");
    }

    #[test]
    fn hides_everything_when_a_password_script_cannot_be_read() {
        // Act
        let stored = redact("ALTER ROLE ana PASSWORD 'hunter2");

        // Assert
        assert_eq!(stored, "<redacted>");
    }

    #[test]
    fn masks_a_secret_that_is_not_called_a_password() {
        // Act
        let stored = redact("INSERT INTO keys (api_key) VALUES ('sk-123')");

        // Assert
        assert_eq!(stored, "INSERT INTO keys (api_key) VALUES (<redacted>)");
    }

    #[test]
    fn masks_a_mysql_password_set_by_identified_by() {
        // Act
        let stored = redact_for(Engine::Mysql, "CREATE USER ana IDENTIFIED BY 'hunter2'");

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn masks_a_double_quoted_mysql_password() {
        // Act
        let stored = redact_for(Engine::Mysql, r#"ALTER USER ana IDENTIFIED BY "hunter2""#);

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn masks_a_mysql_password_with_an_escaped_quote() {
        // Act
        let stored = redact_for(Engine::Mysql, r"SET PASSWORD = 'x\'hunter2'");

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn drops_a_mysql_hash_comment_that_mentions_a_password() {
        // Act
        let stored = redact_for(Engine::Mysql, "SELECT 1 # password: hunter2");

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn masks_the_password_of_a_sql_server_login() {
        // Act
        let stored = redact_for(
            Engine::SqlServer,
            "CREATE LOGIN ana WITH PASSWORD = N'hunter2'",
        );

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn masks_a_password_that_follows_without_a_semicolon() {
        // Act
        let stored = redact_for(
            Engine::SqlServer,
            "PRINT 'password'\nEXEC sp_addlogin 'ana', 'hunter2'",
        );

        // Assert
        assert!(!stored.contains("hunter2"), "{stored}");
    }

    #[test]
    fn masks_the_password_oracle_takes_as_a_name() {
        // Act
        let stored = redact_for(Engine::Oracle, "CREATE USER ana IDENTIFIED BY hunter2");

        // Assert
        assert_eq!(stored, "CREATE USER ana IDENTIFIED BY <redacted>");
    }

    #[test]
    fn masks_the_values_of_a_find_that_names_a_password() {
        // Act
        let text = redact_for(
            Engine::MongoDb,
            "find app.users\nfilter {\"password\": \"hun\\\"ter2\", \"name\": {\"$in\": [\"ana\"]}}",
        );

        // Assert
        assert_eq!(
            text,
            "find app.users\nfilter {\"password\": <redacted>, \"name\": {\"$in\": [<redacted>]}}"
        );
    }
}
