//! Reads T-SQL scripts: its tokens, the batches that `GO` separates, what a
//! read-only connection may send and what destroys data.
//!
//! SQL Server has no read-only session or transaction, so the read-only check is
//! made of this: each batch must begin as a query and name no command that
//! writes, anywhere. The driver also rolls back every read-only batch. Both
//! refuse when in doubt.

use crate::guard::{Risk, RiskKind};

mod filter;
pub use filter::is_condition;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A keyword or an unquoted name, variables and temporary names included.
    Word,
    /// A `[…]` or `"…"` name.
    Quoted,
    /// A `'…'` string.
    Text,
    Number,
    Punct,
}

#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
    line: u32,
}

impl Token<'_> {
    fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn is_any(&self, words: &[&str]) -> bool {
        words.iter().any(|word| self.is(word))
    }

    fn is_punct(&self, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text == punct
    }
}

/// What is sent to the server at once.
#[derive(Debug, PartialEq, Eq)]
pub struct Batch {
    pub sql: String,
    /// The line of the script the batch starts on.
    pub line: u32,
    /// The number after `GO`.
    pub repeat: u32,
}

struct Lexed<'a> {
    tokens: Vec<Token<'a>>,
    /// Byte ranges of the batches and the number after the `GO` that ends each.
    batches: Vec<(usize, usize, u32)>,
    /// The line of the first thing the server might not read as it is read here.
    doubt: Option<u32>,
}

/// Letters outside ASCII that are safe to take as part of a name. Others may be
/// blanks or look-alikes for the server.
fn is_plain_letter(c: char) -> bool {
    c.is_ascii() || (('\u{c0}'..='\u{ff}').contains(&c) && c != '×' && c != '÷')
}

fn is_word_start(c: char) -> bool {
    c.is_alphabetic() || matches!(c, '_' | '@' | '#')
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '@' | '#' | '$')
}

/// Characters some readers take as the end of a line and others do not.
fn is_odd_break(c: char) -> bool {
    matches!(c, '\u{85}' | '\u{2028}' | '\u{2029}')
}

fn is_odd_control(c: char) -> bool {
    c.is_control() && !matches!(c, '\t' | '\n' | '\r')
}

/// The count of a `GO` line: `GO`, `GO 3`, either with a `--` comment after.
fn go_line(line: &str) -> Option<u32> {
    let line = line.split("--").next().unwrap_or_default().trim();
    let mut words = line.split_ascii_whitespace();
    if !words.next()?.eq_ignore_ascii_case("go") {
        return None;
    }
    let count = match words.next() {
        None => 1,
        Some(count) => count.parse().ok()?,
    };
    words.next().is_none().then_some(count)
}

/// Where the quoted text that starts at `from` ends, and whether it is closed.
/// A doubled closing mark stands for itself.
fn quoted_end(sql: &str, from: usize, close: char) -> (usize, bool) {
    let mut chars = sql[from + 1..].char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == close {
            if chars.peek().is_some_and(|&(_, next)| next == close) {
                chars.next();
            } else {
                return (from + 1 + at + c.len_utf8(), true);
            }
        }
    }
    (sql.len(), false)
}

/// Where the block comment at `from` ends. They nest.
fn comment_end(sql: &[u8], from: usize) -> (usize, bool) {
    let (mut at, mut depth) = (from + 2, 1);
    while at + 1 < sql.len() {
        match &sql[at..at + 2] {
            b"*/" => {
                at += 2;
                depth -= 1;
                if depth == 0 {
                    return (at, true);
                }
            }
            b"/*" => {
                at += 2;
                depth += 1;
            }
            _ => at += 1,
        }
    }
    (sql.len(), false)
}

fn number_end(sql: &[u8], from: usize) -> usize {
    let digits = |mut at: usize, hex: bool| {
        while at < sql.len() && (sql[at].is_ascii_digit() || hex && sql[at].is_ascii_hexdigit()) {
            at += 1;
        }
        at
    };
    if sql[from] == b'0'
        && sql
            .get(from + 1)
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'x'))
    {
        return digits(from + 2, true);
    }
    let mut at = digits(from, false);
    if sql.get(at) == Some(&b'.') {
        at = digits(at + 1, false);
    }
    if sql.get(at).is_some_and(|b| b.eq_ignore_ascii_case(&b'e')) {
        at += 1;
        if matches!(sql.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        at = digits(at, false);
    }
    at
}

fn lex(sql: &str) -> Lexed<'_> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut batches = Vec::new();
    let mut doubt = None;
    let (mut at, mut line, mut start) = (0, 1u32, 0);
    let mut line_start = true;
    while at < bytes.len() {
        let rest = &sql[at..];
        let c = rest.chars().next().unwrap_or_default();
        if line_start {
            let end = rest.find('\n').map_or(sql.len(), |n| at + n);
            if let Some(count) = go_line(&sql[at..end]) {
                batches.push((start, at, count));
                (at, start) = (end, end);
                line_start = false;
                continue;
            }
        }
        if is_odd_control(c) || is_odd_break(c) {
            doubt.get_or_insert(line);
        }
        let mut kind = None;
        let end = if c == '\n' {
            at + 1
        } else if c.is_ascii_whitespace() || is_odd_control(c) || is_odd_break(c) {
            at + c.len_utf8()
        } else if rest.starts_with("--") {
            let end = rest.find(['\n', '\r']).map_or(sql.len(), |n| at + n);
            if sql[at..end]
                .chars()
                .any(|c| is_odd_break(c) || is_odd_control(c))
            {
                doubt.get_or_insert(line);
            }
            end
        } else if rest.starts_with("/*") {
            let (end, closed) = comment_end(bytes, at);
            if !closed {
                doubt.get_or_insert(line);
            }
            end
        } else if let '\'' | '"' | '[' = c {
            let (end, closed) = quoted_end(sql, at, if c == '[' { ']' } else { c });
            if !closed {
                doubt.get_or_insert(line);
            }
            kind = Some(if c == '\'' { Kind::Text } else { Kind::Quoted });
            end
        } else if c.is_ascii_digit()
            || c == '.' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit)
        {
            kind = Some(Kind::Number);
            let end = number_end(bytes, at);
            // `1DROP` is two things to the server; which two is not certain.
            if sql[end..].chars().next().is_some_and(is_word) {
                doubt.get_or_insert(line);
            }
            end
        } else if is_word_start(c) {
            kind = Some(Kind::Word);
            let end = rest
                .find(|c: char| !is_word(c))
                .map_or(sql.len(), |n| at + n);
            if !sql[at..end].chars().all(is_plain_letter) {
                doubt.get_or_insert(line);
            }
            end
        } else {
            // `$` included: the server reads `$DROP` as money and then `DROP`.
            kind = Some(Kind::Punct);
            if !c.is_ascii() {
                doubt.get_or_insert(line);
            }
            at + c.len_utf8()
        };
        if let Some(kind) = kind {
            tokens.push(Token {
                kind,
                text: &sql[at..end],
                line,
            });
        }
        line += bytes[at..end].iter().filter(|&&b| b == b'\n').count() as u32;
        line_start = c == '\n' || line_start && (c == ' ' || c == '\t' || c == '\r');
        at = end;
    }
    batches.push((start, sql.len(), 1));
    Lexed {
        tokens,
        batches,
        doubt,
    }
}

/// The batches of a script that hold something to run.
pub fn batches(sql: &str) -> Vec<Batch> {
    let lexed = lex(sql);
    lexed
        .batches
        .iter()
        .filter_map(|&(from, to, repeat)| {
            let text = &sql[from..to];
            let body = text.trim_start();
            // Lines count from the first that is not blank, as the server is
            // sent the batch from there.
            let skipped = &sql[..from + text.len() - body.len()];
            (!lex(body).tokens.is_empty() || lex(body).doubt.is_some()).then(|| Batch {
                sql: body.trim_end().to_owned(),
                line: 1 + skipped.matches('\n').count() as u32,
                repeat,
            })
        })
        .collect()
}

/// Commands that write, change the session or the server, or reach outside the
/// database. None may appear unquoted anywhere in a read-only batch, since T-SQL
/// needs no `;` between statements.
const WRITES: &[&str] = &[
    "add",
    "alter",
    "backup",
    "begin",
    "bulk",
    "checkpoint",
    "close",
    "commit",
    "create",
    "dbcc",
    "deallocate",
    "declare",
    "delete",
    "deny",
    "disable",
    "disk",
    "drop",
    "dump",
    "enable",
    "exec",
    "execute",
    "get",
    "goto",
    "grant",
    "if",
    "insert",
    "into",
    "kill",
    "load",
    "merge",
    "move",
    "open",
    "opendatasource",
    "openquery",
    "openrowset",
    "raiserror",
    "readtext",
    "receive",
    "reconfigure",
    "restore",
    "return",
    "revert",
    "revoke",
    "rollback",
    "save",
    "send",
    "set",
    "setuser",
    "shutdown",
    "tran",
    "transaction",
    "truncate",
    "update",
    "updatetext",
    "while",
    "writetext",
];

/// Whether a read-only connection may send this batch: it must be queries and
/// `USE` only. The error is the line of the batch that says otherwise.
pub fn reads_only(batch: &str) -> Result<(), u32> {
    let lexed = lex(batch);
    if let Some(line) = lexed.doubt {
        return Err(line);
    }
    // At the start and after each `;`, only a query may follow: a procedure is
    // called without `EXEC` when it comes first.
    let mut first = true;
    for (at, token) in lexed.tokens.iter().enumerate() {
        if token.is_punct(";") {
            first = true;
            continue;
        }
        if first && !(token.is_any(&["select", "with", "use"]) || token.is_punct("(")) {
            return Err(token.line);
        }
        first = false;
        if token.kind != Kind::Word {
            continue;
        }
        let bare = token.text.trim_start_matches(['@', '#']);
        if WRITES.iter().any(|w| bare.eq_ignore_ascii_case(w)) {
            return Err(token.line);
        }
        let next = lexed.tokens.get(at + 1);
        // `NEXT VALUE FOR` uses up a sequence number, which no rollback returns.
        if token.is("next") && next.is_some_and(|n| n.is("value"))
            || token.is("end") && next.is_some_and(|n| n.is("conversation"))
        {
            return Err(token.line);
        }
    }
    Ok(())
}

/// Words that begin another statement, so a `WHERE` after them is not this one's.
const STATEMENTS: &[&str] = &[
    "alter",
    "backup",
    "begin",
    "break",
    "commit",
    "continue",
    "create",
    "dbcc",
    "declare",
    "delete",
    "deny",
    "drop",
    "else",
    "end",
    "exec",
    "execute",
    "goto",
    "grant",
    "if",
    "insert",
    "kill",
    "merge",
    "print",
    "raiserror",
    "restore",
    "return",
    "revoke",
    "rollback",
    "save",
    "select",
    "set",
    "throw",
    "truncate",
    "update",
    "use",
    "waitfor",
    "while",
];

/// The name starting at `at`, such as `dbo.[order items]`, as written.
fn name_at(tokens: &[Token], mut at: usize) -> Option<String> {
    let mut name = String::new();
    loop {
        let token = tokens.get(at)?;
        match token.kind {
            Kind::Word | Kind::Quoted => name.push_str(token.text),
            _ => break,
        }
        at += 1;
        let mut dotted = false;
        while tokens.get(at).is_some_and(|t| t.is_punct(".")) {
            name.push('.');
            at += 1;
            dotted = true;
        }
        if !dotted {
            break;
        }
    }
    (!name.is_empty()).then_some(name)
}

/// The index after the parentheses that open at `at`, if any do.
fn skip_group(tokens: &[Token], at: usize) -> usize {
    if !tokens.get(at).is_some_and(|t| t.is_punct("(")) {
        return at;
    }
    let mut depth = 0;
    for (offset, token) in tokens[at..].iter().enumerate() {
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
            if depth == 0 {
                return at + offset + 1;
            }
        }
    }
    tokens.len()
}

/// The table of the `DELETE` or `UPDATE` at `at`, and where it is named.
fn target(tokens: &[Token], at: usize) -> (Option<String>, usize) {
    let mut at = at + 1;
    if tokens.get(at).is_some_and(|t| t.is("top")) {
        at = skip_group(tokens, at + 1);
    }
    if tokens.get(at).is_some_and(|t| t.is("from")) {
        at += 1;
    }
    (name_at(tokens, at), at)
}

/// Whether the `DELETE` or `UPDATE` whose target is at `at` has a `WHERE` of its
/// own before the next statement.
fn filtered(tokens: &[Token], at: usize, update: bool) -> bool {
    let (mut depth, mut cases, mut set) = (0, 0, update);
    for (offset, token) in tokens[at..].iter().enumerate() {
        if token.is_punct("(") {
            depth += 1;
        } else if token.is_punct(")") {
            depth -= 1;
        } else if depth > 0 {
            continue;
        } else if token.is_punct(";") {
            return false;
        } else if token.is("where") {
            return true;
        } else if token.is("case") {
            cases += 1;
        } else if token.is("end") && cases > 0 {
            cases -= 1;
        } else if token.is("else") && cases > 0 {
        } else if set && token.is("set") {
            set = false;
        } else if token.is_any(STATEMENTS)
            // `WITH (…)` is a table hint.
            || token.is("with") && !tokens.get(at + offset + 1).is_some_and(|t| t.is_punct("("))
        {
            return false;
        }
    }
    false
}

/// What the `DROP` at `at` removes.
fn dropped(tokens: &[Token], at: usize) -> Option<String> {
    let mut at = at + 1;
    while tokens.get(at).is_some_and(|t| {
        t.is_any(&[
            "table",
            "view",
            "database",
            "schema",
            "index",
            "procedure",
            "proc",
            "function",
            "trigger",
            "sequence",
            "synonym",
            "type",
            "user",
            "login",
            "role",
            "if",
            "exists",
        ])
    }) {
        at += 1;
    }
    name_at(tokens, at)
}

/// Whether a text names a command that destroys data.
pub(crate) fn mentions_destructive(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphabetic()).any(|word| {
        ["delete", "update", "drop", "truncate"]
            .iter()
            .any(|k| word.eq_ignore_ascii_case(k))
    })
}

fn risks_of(tokens: &[Token], risks: &mut Vec<Risk>) {
    let mut add = |kind, object| risks.push(Risk { kind, object });
    // The table of the last `ALTER TABLE` and the target of the last `MERGE`.
    let (mut altered, mut merged) = (None, None);
    let mut permissions = false;
    // Statements that run text, which cannot be seen into.
    let mut runs_text = tokens
        .first()
        .is_some_and(|t| !t.is_any(STATEMENTS) && !t.is("with") && !t.is_punct(";"));
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1);
        let prev = at.checked_sub(1).and_then(|p| tokens.get(p));
        let after = |words: &[&str]| prev.is_some_and(|p| p.is_any(words));
        if permissions {
            // `GRANT DELETE, UPDATE ON t` names permissions.
            permissions = !token.is_any(&["on", "to", "from"]) && !token.is_punct(";");
            continue;
        }
        if token.is_any(&["grant", "deny", "revoke"]) {
            permissions = true;
        } else if token.is("merge") {
            let into = usize::from(next.is_some_and(|n| n.is("into")));
            merged = name_at(tokens, at + 1 + into);
        } else if token.is_any(&["delete", "update"]) {
            let update = token.is("update");
            // `ON DELETE CASCADE`, a trigger's events, `FOR UPDATE`,
            // `UPDATE(column)` and `UPDATE STATISTICS` change no rows.
            if after(&["on", "for", "after", "of"])
                || next
                    .is_some_and(|n| n.is("as") || n.is_punct(",") || update && n.is("statistics"))
                || update && next.is_some_and(|n| n.is_punct("("))
            {
                continue;
            }
            if after(&["then"]) {
                if !update {
                    add(RiskKind::MergeDelete, merged.clone());
                }
                continue;
            }
            let (name, target_at) = target(tokens, at);
            if !filtered(tokens, target_at, update) {
                let kind = if update {
                    RiskKind::UpdateAll
                } else {
                    RiskKind::DeleteAll
                };
                add(kind, name);
            }
        } else if token.is("drop") {
            let object = if next.is_some_and(|n| n.is_any(&["column", "constraint"])) {
                altered.clone()
            } else {
                dropped(tokens, at)
            };
            add(RiskKind::Drop, object);
        } else if token.is("truncate") {
            let table = usize::from(next.is_some_and(|n| n.is("table")));
            add(RiskKind::Truncate, name_at(tokens, at + 1 + table));
        } else if token.is("alter") && next.is_some_and(|n| n.is("table")) {
            altered = name_at(tokens, at + 2);
        } else if token.is_any(&["restore", "writetext", "updatetext"]) {
            add(RiskKind::Unknown, None);
        } else if token.is_any(&["exec", "execute"]) || token.is("sp_executesql") {
            runs_text = true;
        }
    }
    if runs_text
        && tokens
            .iter()
            .any(|t| t.kind == Kind::Text && mentions_destructive(t.text))
    {
        add(RiskKind::Unknown, None);
    }
}

/// The destructive statements of a script, to be confirmed before it runs.
pub fn risks(sql: &str) -> Vec<Risk> {
    let mut risks = Vec::new();
    for batch in batches(sql) {
        let lexed = lex(&batch.sql);
        let before = risks.len();
        risks_of(&lexed.tokens, &mut risks);
        if lexed.doubt.is_some() && risks.len() == before && mentions_destructive(&batch.sql) {
            risks.push(Risk {
                kind: RiskKind::Unknown,
                object: None,
            });
        }
    }
    risks
}

/// The database, schema and object of a name as written in a script. Missing
/// parts are `None`.
pub fn name_parts(name: &str) -> (Option<String>, Option<String>, String) {
    let lexed = lex(name);
    let mut parts = vec![String::new()];
    for token in lexed.tokens {
        let text = match (token.kind, token.text.chars().next()) {
            (Kind::Punct, _) if token.text == "." => {
                parts.push(String::new());
                continue;
            }
            (Kind::Quoted, Some('[')) => token.text[1..token.text.len() - 1].replace("]]", "]"),
            (Kind::Quoted, _) => token.text[1..token.text.len() - 1].replace("\"\"", "\""),
            _ => token.text.to_owned(),
        };
        if let Some(part) = parts.last_mut() {
            part.push_str(&text);
        }
    }
    let mut parts = parts.into_iter().rev();
    let object = parts.next().unwrap_or_default();
    let mut next = || parts.next().filter(|p| !p.is_empty());
    let schema = next();
    (next(), schema, object)
}

mod tools;
pub use tools::{import_refusal, only_inserts, outlives_rollback};

#[cfg(test)]
mod tests;
