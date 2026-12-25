//! Reads Oracle scripts: its tokens, the statements that `;` and `/` separate,
//! what a read-only connection may send and what destroys data.
//!
//! It does not parse SQL or PL/SQL. A read-only statement must be a query that
//! calls nothing but the built-in functions listed here. The driver also checks
//! the names against the server's dictionary, since a function without
//! arguments is called without parentheses, and runs each query in a read-only
//! transaction. Everything here refuses when in doubt.

use crate::guard::{Risk, RiskKind};

mod filter;
pub use filter::is_condition;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A keyword or an unquoted name.
    Word,
    /// A `"…"` name.
    Quoted,
    /// A string: `'…'`, `n'…'` or `q'[…]'`.
    Text,
    Number,
    Punct,
}

#[derive(Debug, Clone, Copy)]
pub struct Token<'a> {
    pub kind: Kind,
    pub text: &'a str,
    /// Byte offset in what was read.
    pub at: usize,
    pub line: u32,
}

impl Token<'_> {
    pub fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn is_any(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(word))
    }

    fn is_punct(&self, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text == punct
    }

    /// The name the server reads: folded to upper case unless quoted.
    pub fn name(&self) -> Option<String> {
        match self.kind {
            Kind::Word => Some(self.text.to_uppercase()),
            Kind::Quoted => Some(self.text.trim_matches('"').to_owned()),
            _ => None,
        }
    }

    fn end(&self) -> usize {
        self.at + self.text.len()
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

/// Where the text that starts at `from` and ends at `close` ends. `None` when
/// it is not closed.
fn end_of(sql: &str, from: usize, close: &str) -> Option<usize> {
    sql[from..].find(close).map(|at| from + at + close.len())
}

/// Where the string or name quoted by `mark` at `from` ends. A doubled mark
/// stands for itself.
fn quoted_end(sql: &str, from: usize, mark: u8) -> Option<usize> {
    let bytes = sql.as_bytes();
    let mut at = from + 1;
    while at < bytes.len() {
        if bytes[at] == mark {
            if bytes.get(at + 1) == Some(&mark) {
                at += 2;
                continue;
            }
            return Some(at + 1);
        }
        at += 1;
    }
    None
}

/// Where the `q'…'` string whose quote is at `from` ends.
fn alternative_end(sql: &str, from: usize) -> Option<usize> {
    let mut chars = sql[from + 1..].chars();
    let open = chars.next()?;
    let close = match open {
        '[' => ']',
        '{' => '}',
        '<' => '>',
        '(' => ')',
        ' ' | '\t' | '\r' | '\n' => return None,
        other => other,
    };
    end_of(sql, from + 1 + open.len_utf8(), &format!("{close}'"))
}

/// The tokens of a script, comments left out, and the line of the first thing
/// that could not be read for certain.
pub fn lex(sql: &str) -> (Vec<Token<'_>>, Option<u32>) {
    let mut tokens = Vec::new();
    let mut doubt = None;
    let (mut at, mut line) = (0, 1);
    while at < sql.len() {
        let rest = &sql[at..];
        let c = rest.chars().next().unwrap_or_default();
        let next = rest.chars().nth(1);
        let (kind, end) = match c {
            '-' if next == Some('-') => (None, rest.find('\n').map_or(sql.len(), |n| at + n)),
            '/' if next == Some('*') => (None, end_of(sql, at + 2, "*/").unwrap_or(0)),
            '\'' => (Some(Kind::Text), quoted_end(sql, at, b'\'').unwrap_or(0)),
            '"' => (Some(Kind::Quoted), quoted_end(sql, at, b'"').unwrap_or(0)),
            c if c.is_ascii_digit() => {
                let length = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                    .unwrap_or(rest.len());
                (Some(Kind::Number), at + length)
            }
            c if c.is_alphabetic() || c == '_' => {
                let length = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
                let word = &rest[..length];
                let quoted = rest[length..].starts_with('\'');
                if quoted && (word.eq_ignore_ascii_case("q") || word.eq_ignore_ascii_case("nq")) {
                    (
                        Some(Kind::Text),
                        alternative_end(sql, at + length).unwrap_or(0),
                    )
                } else if quoted && word.eq_ignore_ascii_case("n") {
                    (
                        Some(Kind::Text),
                        quoted_end(sql, at + length, b'\'').unwrap_or(0),
                    )
                } else {
                    (Some(Kind::Word), at + length)
                }
            }
            c if c.is_ascii_whitespace() => (None, at + 1),
            c => {
                // A blank or a control the server may read otherwise.
                if c.is_whitespace() || c.is_control() {
                    doubt.get_or_insert(line);
                }
                (Some(Kind::Punct), at + c.len_utf8())
            }
        };
        // Zero stands for something not closed: the rest belongs to it.
        let end = if end == 0 {
            doubt.get_or_insert(line);
            sql.len()
        } else {
            end
        };
        if let Some(kind) = kind {
            tokens.push(Token {
                kind,
                text: &sql[at..end],
                at,
                line,
            });
        }
        line += sql[at..end].matches('\n').count() as u32;
        at = end;
    }
    (tokens, doubt)
}

/// One statement as the server receives it: without the `;` of plain SQL, and
/// with the one that ends PL/SQL.
#[derive(Debug, PartialEq, Eq)]
pub struct Statement {
    pub sql: String,
    /// The line of the script it starts on.
    pub line: u32,
}

/// What may follow `CREATE` before the kind of object.
const CREATE_WORDS: [&str; 6] = [
    "OR",
    "REPLACE",
    "EDITIONABLE",
    "NONEDITIONABLE",
    "AND",
    "RESOLVE",
];

/// Whether the statement these tokens start holds PL/SQL, whose `;` do not end
/// it.
fn starts_plsql(tokens: &[Token]) -> bool {
    let Some(first) = tokens.first() else {
        return false;
    };
    if first.is_any(&["BEGIN", "DECLARE"]) || first.is_punct("<") {
        return true;
    }
    if first.is("WITH") {
        return tokens
            .get(1)
            .is_some_and(|t| t.is_any(&["FUNCTION", "PROCEDURE"]));
    }
    first.is("CREATE")
        && tokens[1..]
            .iter()
            .find(|t| !t.is_any(&CREATE_WORDS))
            .is_some_and(|t| {
                t.is_any(&[
                    "FUNCTION",
                    "PROCEDURE",
                    "PACKAGE",
                    "TRIGGER",
                    "TYPE",
                    "LIBRARY",
                    "JAVA",
                ])
            })
}

/// Whether the token is a `/` alone on its line, which ends a statement.
fn is_terminator(sql: &str, token: &Token) -> bool {
    if !token.is_punct("/") {
        return false;
    }
    let before = sql[..token.at].rsplit('\n').next().unwrap_or_default();
    let after = sql[token.end()..].split('\n').next().unwrap_or_default();
    before.trim().is_empty() && after.trim().is_empty()
}

/// The statements of a script, ended by `;` or a line with `/`. PL/SQL ends
/// only at such a line, or at the end of the script.
pub fn split(sql: &str) -> Vec<Statement> {
    let (tokens, _) = lex(sql);
    let mut statements = Vec::new();
    let mut from = 0;
    while from < tokens.len() {
        let plsql = starts_plsql(&tokens[from..]);
        let end = (from..tokens.len())
            .find(|&i| is_terminator(sql, &tokens[i]) || (!plsql && tokens[i].is_punct(";")))
            .unwrap_or(tokens.len());
        if end > from {
            let start = tokens[from].at;
            let stop = tokens.get(end).map_or(sql.len(), |t| t.at);
            // What follows the last token, such as a comment, goes along.
            let stop = if end == tokens.len() { sql.len() } else { stop };
            statements.push(Statement {
                sql: sql[start..stop].trim_end().to_owned(),
                line: tokens[from].line,
            });
        }
        from = end + 1;
    }
    statements
}

/// Built-in SQL functions, and the types `CAST` and the like name with a size.
/// None of them writes. A name not listed is taken for a function of a user.
const BUILT_IN: &str = "\
    ABS ACOS ADD_MONTHS ANY_VALUE APPROX_COUNT APPROX_COUNT_DISTINCT APPROX_MEDIAN \
    APPROX_PERCENTILE APPROX_SUM ASCII ASCIISTR ASIN ATAN ATAN2 AVG BIN_TO_NUM BITAND \
    BITMAP_BIT_POSITION BITMAP_BUCKET_NUMBER BITMAP_CONSTRUCT_AGG BITMAP_COUNT BOOLEAN_AND_AGG \
    BOOLEAN_OR_AGG CARDINALITY CAST CEIL CHARTOROWID CHECKSUM CHR COALESCE COLLECT COMPOSE CONCAT \
    CONVERT CORR COS COSH COUNT COVAR_POP COVAR_SAMP CUME_DIST CURRENT_DATE CURRENT_TIMESTAMP \
    DECODE DECOMPOSE DENSE_RANK DUMP EMPTY_BLOB EMPTY_CLOB EXP EXTRACT EXTRACTVALUE FIRST_VALUE \
    FLOOR FROM_TZ FROM_VECTOR GREATEST GROUP_ID GROUPING GROUPING_ID HEXTORAW INITCAP INSTR \
    INSTRB JSON JSON_ARRAY JSON_ARRAYAGG JSON_DATAGUIDE JSON_EXISTS JSON_MERGEPATCH JSON_OBJECT \
    JSON_OBJECTAGG JSON_QUERY JSON_SCALAR JSON_SERIALIZE JSON_TABLE JSON_TRANSFORM JSON_VALUE LAG \
    LAST_DAY LAST_VALUE LEAD LEAST LENGTH LENGTHB LISTAGG LN LNNVL LOCALTIMESTAMP LOG LOWER LPAD \
    LTRIM MAX MEDIAN MIN MOD MONTHS_BETWEEN NANVL NCHR NEW_TIME NEXT_DAY NTH_VALUE NTILE NULLIF \
    NUMTODSINTERVAL NUMTOYMINTERVAL NVL NVL2 ORA_HASH PERCENT_RANK PERCENTILE_CONT \
    PERCENTILE_DISC POWER RANK RATIO_TO_REPORT RAWTOHEX RAWTONHEX REGEXP_COUNT REGEXP_INSTR \
    REGEXP_LIKE REGEXP_REPLACE REGEXP_SUBSTR REGR_AVGX REGR_AVGY REGR_COUNT REGR_INTERCEPT \
    REGR_R2 REGR_SLOPE REGR_SXX REGR_SXY REGR_SYY REMAINDER REPLACE ROUND ROUND_TIES_TO_EVEN \
    ROW_NUMBER ROWIDTOCHAR ROWIDTONCHAR ROWNUM RPAD RTRIM SCN_TO_TIMESTAMP SESSIONTIMEZONE SIGN \
    SIN SINH SKEWNESS_POP SKEWNESS_SAMP SOUNDEX SQRT STANDARD_HASH STATS_MODE STDDEV STDDEV_POP \
    STDDEV_SAMP SUBSTR SUBSTRB SUM SYS_CONNECT_BY_PATH SYS_CONTEXT SYS_EXTRACT_UTC SYS_GUID \
    SYSDATE SYSTIMESTAMP TAN TANH TIMESTAMP_TO_SCN TO_BINARY_DOUBLE TO_BINARY_FLOAT TO_BLOB \
    TO_BOOLEAN TO_CHAR TO_CLOB TO_DATE TO_DSINTERVAL TO_LOB TO_MULTI_BYTE TO_NCHAR TO_NCLOB \
    TO_NUMBER TO_SINGLE_BYTE TO_TIMESTAMP TO_TIMESTAMP_TZ TO_VECTOR TO_YMINTERVAL TRANSLATE TRIM \
    TRUNC TZ_OFFSET UID UNISTR UPPER USER USERENV VALIDATE_CONVERSION VAR_POP VAR_SAMP VARIANCE \
    VECTOR VECTOR_DISTANCE VSIZE WIDTH_BUCKET XMLAGG XMLCAST XMLCOLATTVAL XMLCONCAT XMLELEMENT \
    XMLEXISTS XMLFOREST XMLPARSE XMLPI XMLQUERY XMLROOT XMLSEQUENCE XMLSERIALIZE XMLTABLE \
    CHAR VARCHAR VARCHAR2 NCHAR NVARCHAR2 NUMBER NUMERIC DECIMAL DEC FLOAT REAL RAW TIMESTAMP \
    INTERVAL DAY YEAR SECOND";

/// Keywords a `(` may follow without calling anything.
const BEFORE_GROUP: &str = "\
    ALL AND ANY APPLY AS BETWEEN BY CASE CUBE DISTINCT ELSE EXCEPT EXISTS FROM GROUP HAVING IN \
    INTERSECT IS JOIN KEEP LATERAL LIKE MINUS MODEL NOT OF ON OR OVER PARTITION PIVOT PRIOR \
    ROLLUP SELECT SETS SOME TABLE THEN THE UNION UNIQUE UNPIVOT USING VALUES WHEN WHERE WITH \
    WITHIN OFFSET FETCH CONNECT START ORDER FOR TO";

fn listed(list: &str, token: &Token) -> bool {
    token.kind == Kind::Word
        && list
            .split_ascii_whitespace()
            .any(|word| word.eq_ignore_ascii_case(token.text))
}

/// The token after the group that opens at `open`.
fn after_group(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
            if depth == 0 {
                return at + 1;
            }
        }
    }
    tokens.len()
}

/// Whether one statement is a query that writes nothing, as far as its text
/// tells. The error is the line of the statement that says otherwise.
pub fn reads_only(sql: &str) -> Result<(), u32> {
    let (tokens, doubt) = lex(sql);
    if let Some(line) = doubt {
        return Err(line);
    }
    let Some(first) = tokens.iter().find(|t| !t.is_punct("(")) else {
        return match tokens.first() {
            Some(token) => Err(token.line),
            None => Ok(()),
        };
    };
    if !first.is_any(&["SELECT", "WITH"]) {
        return Err(first.line);
    }
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1);
        let refused = match token.kind {
            // `@` reaches another database; `;` would start another statement.
            Kind::Punct => token.text == "@" || token.text == ";",
            Kind::Word | Kind::Quoted => {
                let name = token.name().unwrap_or_default().to_uppercase();
                // Advancing a sequence writes, however its name is written.
                name == "NEXTVAL"
                    // Oracle's own packages write, send mail and call out.
                    || ["DBMS_", "UTL_"].iter().any(|p| name.starts_with(p))
                    // Locks rows.
                    || (token.is("FOR") && next.is_some_and(|t| t.is("UPDATE")))
                    // PL/SQL declared inside a query.
                    || (token.is("WITH")
                        && next.is_some_and(|t| t.is_any(&["FUNCTION", "PROCEDURE"])))
                    || token.is_any(&["INSERT", "DELETE", "MERGE", "EXECUTE", "COMMIT"])
                    || (next.is_some_and(|t| t.is_punct("(")) && calls(&tokens, at))
            }
            _ => false,
        };
        if refused {
            return Err(token.line);
        }
    }
    Ok(())
}

/// Whether the name at `at`, which a `(` follows, may call a user's code.
fn calls(tokens: &[Token], at: usize) -> bool {
    let token = &tokens[at];
    let qualified = at > 0 && tokens[at - 1].is_punct(".");
    if !qualified && (listed(BEFORE_GROUP, token) || listed(BUILT_IN, token)) {
        return false;
    }
    // The column list of a `WITH name (a, b) AS (…)`.
    let after = after_group(tokens, at + 1);
    let column_list = !qualified
        && tokens.get(after).is_some_and(|t| t.is("AS"))
        && tokens.get(after + 1).is_some_and(|t| t.is_punct("("));
    !column_list
}

/// Every name a statement mentions, as the server reads them.
pub fn names(sql: &str) -> Vec<String> {
    let mut names: Vec<String> = lex(sql).0.iter().filter_map(Token::name).collect();
    names.sort();
    names.dedup();
    names
}

/// `name`, `schema.name` or with quotes, as the server reads each part.
pub fn name_parts(name: &str) -> (Option<String>, String) {
    let mut parts: Vec<String> = lex(name).0.iter().filter_map(Token::name).collect();
    let object = parts.pop().unwrap_or_default();
    (parts.pop(), object)
}

/// The name written at `tokens[at]`, qualified or not, as typed.
fn object_at(tokens: &[Token], mut at: usize) -> Option<String> {
    let first = tokens.get(at)?;
    if !matches!(first.kind, Kind::Word | Kind::Quoted) {
        return None;
    }
    let mut object = first.text.to_owned();
    while tokens.get(at + 1).is_some_and(|t| t.is_punct(".")) {
        let part = tokens.get(at + 2)?;
        object = format!("{object}.{}", part.text);
        at += 2;
    }
    Some(object)
}

/// Whether there is a `WHERE` outside any parentheses.
fn has_where(tokens: &[Token]) -> bool {
    let mut depth = 0i32;
    tokens.iter().any(|token| {
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
        }
        depth == 0 && token.is("WHERE")
    })
}

const DESTRUCTIVE: [&str; 5] = ["DELETE", "UPDATE", "DROP", "TRUNCATE", "PURGE"];

fn risk_of(statement: &str) -> Option<Risk> {
    let (tokens, doubt) = lex(statement);
    let risk = |kind, object| Some(Risk { kind, object });
    if doubt.is_some() {
        return risk(RiskKind::Unknown, None);
    }
    let first = tokens.first()?;
    let word_at = |at: usize, word: &str| tokens.get(at).is_some_and(|t| t.is(word));
    if starts_plsql(&tokens) || first.is_any(&["CALL", "EXPLAIN"]) {
        // What a block does cannot be followed: any such word, even in a
        // string that `EXECUTE IMMEDIATE` may run, asks.
        let mentions = tokens.iter().any(|t| {
            let text = t.text.to_ascii_uppercase();
            match t.kind {
                Kind::Word => DESTRUCTIVE.contains(&text.as_str()),
                Kind::Text => DESTRUCTIVE.iter().any(|w| text.contains(w)),
                _ => false,
            }
        });
        // `CREATE TRIGGER … AFTER DELETE` only declares when it runs.
        let creates = first.is("CREATE");
        return if mentions && !creates {
            risk(RiskKind::Unknown, None)
        } else {
            None
        };
    }
    if first.is("DELETE") {
        let at = if word_at(1, "FROM") { 2 } else { 1 };
        return if has_where(&tokens) {
            None
        } else {
            risk(RiskKind::DeleteAll, object_at(&tokens, at))
        };
    }
    if first.is("UPDATE") {
        return if has_where(&tokens) {
            None
        } else {
            risk(RiskKind::UpdateAll, object_at(&tokens, 1))
        };
    }
    if first.is("TRUNCATE") {
        return risk(RiskKind::Truncate, object_at(&tokens, 2));
    }
    if first.is("DROP") {
        let long = word_at(1, "MATERIALIZED") || word_at(1, "PUBLIC") || word_at(2, "BODY");
        let at = if long { 3 } else { 2 };
        return risk(RiskKind::Drop, object_at(&tokens, at));
    }
    if first.is("PURGE") {
        return risk(RiskKind::Drop, None);
    }
    if first.is("ALTER") && word_at(1, "TABLE") {
        let drops = tokens.iter().any(|t| t.is_any(&["DROP", "TRUNCATE"]));
        return if drops {
            risk(RiskKind::Drop, object_at(&tokens, 2))
        } else {
            None
        };
    }
    if first.is("MERGE") {
        let deletes = tokens.iter().any(|t| t.is("DELETE"));
        let at = tokens.iter().position(|t| t.is("INTO"));
        return if deletes {
            risk(
                RiskKind::MergeDelete,
                at.and_then(|at| object_at(&tokens, at + 1)),
            )
        } else {
            None
        };
    }
    None
}

/// The destructive statements of a script.
pub fn risks(sql: &str) -> Vec<Risk> {
    split(sql).iter().filter_map(|s| risk_of(&s.sql)).collect()
}

/// The statement as history may keep it when it sets a password: strings and
/// what follows `IDENTIFIED BY` or `REPLACE` are masked, comments dropped.
pub fn redact(sql: &str, mask: &str) -> String {
    let (tokens, doubt) = lex(sql);
    if doubt.is_some() {
        return mask.to_owned();
    }
    let mut out = String::new();
    let mut end = 0;
    let mut identified = false;
    for (at, token) in tokens.iter().enumerate() {
        let gap = &sql[end..token.at];
        // Only comments and blanks lie between tokens.
        out.push_str(if gap.trim().is_empty() { gap } else { "\n" });
        let before = |n: usize| at.checked_sub(n).map(|i| tokens[i]);
        identified |= token.is("IDENTIFIED");
        if token.is_punct(";") {
            identified = false;
        }
        let password = identified
            && (before(1).is_some_and(|t| t.is("BY") || t.is("VALUES") || t.is("REPLACE")))
            && !token.is("VALUES");
        out.push_str(if password || token.kind == Kind::Text {
            mask
        } else {
            token.text
        });
        end = token.end();
    }
    let rest = &sql[end..];
    if rest.trim().is_empty() {
        out.push_str(rest);
    }
    out
}

#[cfg(test)]
mod tests;
