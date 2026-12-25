//! Reads CQL scripts for the driver, `guard.rs` and `redact.rs`: where statements
//! end, which of them only read, which destroy data and which table they name.
//! It lexes CQL without parsing it.

use crate::guard::{Risk, RiskKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// An unquoted word: a keyword, a name or a number.
    Word,
    /// A name between double quotes.
    Quoted,
    /// A string between single quotes or `$$`.
    Text,
    Punct,
    Comment,
    /// Blanks, kept so that a script can be put back together.
    Blank,
}

#[derive(Debug, Clone, Copy)]
struct Token<'a> {
    kind: Kind,
    text: &'a str,
    /// Byte offset in the script.
    at: usize,
    /// A string, name or comment that never ends.
    open: bool,
}

impl Token<'_> {
    fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    /// The name this token writes, as the server stores it.
    fn name(&self) -> Option<String> {
        match self.kind {
            Kind::Word => Some(self.text.to_ascii_lowercase()),
            Kind::Quoted if !self.open => {
                Some(self.text[1..self.text.len() - 1].replace("\"\"", "\""))
            }
            _ => None,
        }
    }
}

/// The bytes of a quoted run, a doubled quote standing for itself.
fn quoted(rest: &str, quote: char) -> (usize, bool) {
    let mut chars = rest.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        if c == quote {
            if chars.peek().is_some_and(|&(_, next)| next == quote) {
                chars.next();
            } else {
                return (at + 1, false);
            }
        }
    }
    (rest.len(), true)
}

fn lex(script: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(c) = script[at..].chars().next() {
        let rest = &script[at..];
        let (kind, len, open) = if rest.starts_with("--") || rest.starts_with("//") {
            (
                Kind::Comment,
                rest.find(['\n', '\r']).unwrap_or(rest.len()),
                false,
            )
        } else if let Some(body) = rest.strip_prefix("/*") {
            match body.find("*/") {
                Some(end) => (Kind::Comment, end + 4, false),
                None => (Kind::Comment, rest.len(), true),
            }
        } else if let Some(body) = rest.strip_prefix("$$") {
            match body.find("$$") {
                Some(end) => (Kind::Text, end + 4, false),
                None => (Kind::Text, rest.len(), true),
            }
        } else if c == '\'' || c == '"' {
            let (len, open) = quoted(rest, c);
            let kind = if c == '\'' { Kind::Text } else { Kind::Quoted };
            (kind, len, open)
        } else if c.is_ascii_alphanumeric() || c == '_' {
            let len = rest
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(rest.len());
            (Kind::Word, len, false)
        } else if c.is_ascii_whitespace() {
            (Kind::Blank, 1, false)
        } else {
            (Kind::Punct, c.len_utf8(), false)
        };
        tokens.push(Token {
            kind,
            text: &rest[..len],
            at,
            open,
        });
        at += len;
    }
    tokens
}

/// One statement of a script, without the `;` that ends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Statement {
    pub sql: String,
    /// 1-based line of the script where it starts.
    pub line: u32,
}

/// The tokens that carry meaning.
fn words(sql: &str) -> Vec<Token<'_>> {
    lex(sql)
        .into_iter()
        .filter(|t| !matches!(t.kind, Kind::Blank | Kind::Comment))
        .collect()
}

/// Splits at `;`. A batch is one statement up to its `APPLY BATCH`, whatever
/// semicolons it holds.
pub fn split(script: &str) -> Vec<Statement> {
    let tokens = words(script);
    let mut statements = Vec::new();
    let mut first = 0;
    let mut in_batch = false;
    for (at, token) in tokens.iter().enumerate() {
        if at == first {
            in_batch = token.is("BEGIN");
        }
        if in_batch && token.is("BATCH") && at > first && tokens[at - 1].is("APPLY") {
            in_batch = false;
        }
        let ends = token.kind == Kind::Punct && token.text == ";" && !in_batch;
        if !ends && at + 1 < tokens.len() {
            continue;
        }
        let last = if ends { at } else { at + 1 };
        if last > first {
            let start = tokens[first].at;
            let end = tokens[last - 1].at + tokens[last - 1].text.len();
            statements.push(Statement {
                sql: script[start..end].to_owned(),
                line: 1 + script[..start].matches('\n').count() as u32,
            });
        }
        first = at + 1;
    }
    statements
}

/// Whether a statement may run on a read-only connection. Only those listed here
/// may; batches, writes, schema and permission changes are all left out.
pub fn reads_only(sql: &str) -> bool {
    let tokens = words(sql);
    let listed = tokens.first().is_some_and(|first| {
        ["SELECT", "USE", "LIST", "DESCRIBE", "DESC"]
            .iter()
            .any(|word| first.is(word))
    });
    listed && !tokens.iter().any(|t| t.open)
}

/// A table filter: its condition, and whether it ends in `ALLOW FILTERING`,
/// which has to follow the `LIMIT`. `None` when it is more than a condition.
pub fn filter_parts(filter: &str) -> Option<(&str, bool)> {
    let tokens = words(filter);
    if tokens.iter().any(|t| t.open || t.text == ";") {
        return None;
    }
    match tokens.as_slice() {
        [.., allow, filtering] if allow.is("ALLOW") && filtering.is("FILTERING") => {
            Some((&filter[..allow.at], true))
        }
        _ => Some((filter, false)),
    }
}

/// Whether a text is one CQL literal and nothing else, so it can be put in a
/// statement without changing what the statement does.
pub fn is_literal(text: &str) -> bool {
    literal_end(text.trim_start(), 0).is_some_and(|rest| rest.trim().is_empty())
}

/// What follows the literal that `text` starts with.
fn literal_end(text: &str, depth: u8) -> Option<&str> {
    // Deeper than any column is, and short of the end of the stack.
    if depth > 32 {
        return None;
    }
    let text = text.trim_start();
    let first = text.chars().next()?;
    let close = match first {
        '\'' => {
            let (len, open) = quoted(text, first);
            return (!open).then(|| &text[len..]);
        }
        '[' => ']',
        '{' => '}',
        '(' => ')',
        _ => {
            let len = text
                .find(|c: char| !c.is_ascii_alphanumeric() && !"_.+-".contains(c))
                .unwrap_or(text.len());
            let (atom, rest) = text.split_at(len);
            // `--` would start a comment.
            return (is_atom(atom) && !atom.contains("--")).then_some(rest);
        }
    };
    let mut rest = text[1..].trim_start();
    if let Some(after) = rest.strip_prefix(close) {
        return Some(after);
    }
    loop {
        // A field name of a user type, bare or quoted, is only read before a `:`.
        let name = if rest.starts_with('"') {
            let (len, open) = quoted(rest, '"');
            (!open).then_some(len)
        } else {
            rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        };
        rest = match name {
            Some(len) if first == '{' && len > 0 && rest[len..].trim_start().starts_with(':') => {
                &rest[len..]
            }
            _ => literal_end(rest, depth + 1)?,
        }
        .trim_start();
        if first == '{'
            && let Some(value) = rest.strip_prefix(':')
        {
            rest = literal_end(value, depth + 1)?.trim_start();
        }
        if let Some(after) = rest.strip_prefix(close) {
            return Some(after);
        }
        rest = rest.strip_prefix(',')?.trim_start();
    }
}

/// A number, UUID, blob, duration or one of the words that are values.
fn is_atom(atom: &str) -> bool {
    let digits = atom.strip_prefix('-').unwrap_or(atom);
    let uuid = atom.len() == 36
        && atom.char_indices().all(|(at, c)| {
            if [8, 13, 18, 23].contains(&at) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    uuid || digits.starts_with(|c: char| c.is_ascii_digit())
        || ["true", "false", "null", "nan", "infinity"]
            .iter()
            .any(|word| digits.eq_ignore_ascii_case(word))
}

/// The keyspace a `USE` statement names.
pub fn used_keyspace(sql: &str) -> Option<String> {
    match words(sql).as_slice() {
        [first, name] if first.is("USE") => name.name(),
        _ => None,
    }
}

/// `keyspace.name` starting at `tokens[0]`.
fn qualified(tokens: &[Token]) -> Option<(Option<String>, String)> {
    let first = tokens.first()?.name()?;
    match tokens.get(1..3) {
        Some([dot, second]) if dot.text == "." => Some((Some(first), second.name()?)),
        _ => Some((None, first)),
    }
}

fn shown(name: Option<(Option<String>, String)>) -> Option<String> {
    name.map(|(keyspace, name)| match keyspace {
        Some(keyspace) => format!("{keyspace}.{name}"),
        None => name,
    })
}

/// Where the first `word` outside strings is.
fn after<'t, 'a>(tokens: &'t [Token<'a>], word: &str) -> Option<&'t [Token<'a>]> {
    let at = tokens.iter().position(|t| t.is(word))?;
    Some(&tokens[at + 1..])
}

fn risks_of(sql: &str) -> Vec<Risk> {
    let tokens = words(sql);
    let risk = |kind, object| Risk { kind, object };
    let Some(first) = tokens.first() else {
        return Vec::new();
    };
    let skip = |from: usize, kinds: &[&str]| {
        let mut at = from;
        while tokens
            .get(at)
            .is_some_and(|t| kinds.iter().any(|k| t.is(k)))
        {
            at += 1;
        }
        shown(qualified(tokens.get(at..).unwrap_or_default()))
    };
    if first.is("DROP") {
        let kinds = [
            "KEYSPACE",
            "SCHEMA",
            "TABLE",
            "COLUMNFAMILY",
            "MATERIALIZED",
            "VIEW",
            "TYPE",
            "FUNCTION",
            "AGGREGATE",
            "INDEX",
            "TRIGGER",
            "ROLE",
            "USER",
            "IF",
            "EXISTS",
        ];
        vec![risk(RiskKind::Drop, skip(1, &kinds))]
    } else if first.is("TRUNCATE") {
        vec![risk(
            RiskKind::Truncate,
            skip(1, &["TABLE", "COLUMNFAMILY"]),
        )]
    } else if first.is("ALTER") && tokens.iter().any(|t| t.is("DROP")) {
        vec![risk(
            RiskKind::Drop,
            skip(1, &["TABLE", "COLUMNFAMILY", "TYPE", "IF", "EXISTS"]),
        )]
    } else if first.is("DELETE") || first.is("BEGIN") {
        // CQL requires a WHERE, which can still name a whole partition or range,
        // and the key cannot be told from the text, so every DELETE asks.
        tokens
            .iter()
            .enumerate()
            .filter(|(_, t)| t.is("DELETE"))
            .map(|(at, _)| {
                let from = after(&tokens[at..], "FROM");
                risk(RiskKind::Delete, shown(from.and_then(qualified)))
            })
            .collect()
    } else {
        Vec::new()
    }
}

/// The destructive statements of a script.
pub fn risks(script: &str) -> Vec<Risk> {
    split(script)
        .iter()
        .flat_map(|s| risks_of(&s.sql))
        .collect()
}

/// The first table a script reads or writes, with its keyspace when written.
pub fn table_named(script: &str) -> Option<(Option<String>, String)> {
    split(script).iter().find_map(|statement| {
        let tokens = words(&statement.sql);
        let first = tokens.first()?;
        let rest = if first.is("SELECT") || first.is("DELETE") {
            after(&tokens, "FROM")
        } else if first.is("INSERT") || first.is("BEGIN") {
            after(&tokens, "INTO")
        } else if first.is("UPDATE") {
            Some(&tokens[1..])
        } else {
            None
        };
        qualified(rest?)
    })
}

/// A script with the strings masked and the comments dropped in each statement
/// that `secret` says mentions one.
pub fn masked(script: &str, mask: &str, secret: impl Fn(&str) -> bool) -> String {
    let tokens = lex(script);
    if tokens.iter().any(|t| t.open) {
        return mask.to_owned();
    }
    let mut out = String::new();
    let mut in_batch = false;
    let mut start = 0;
    let mut meaning: Vec<&str> = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if !matches!(token.kind, Kind::Blank | Kind::Comment) {
            if meaning.is_empty() {
                in_batch = token.is("BEGIN");
            } else if in_batch
                && token.is("BATCH")
                && meaning
                    .last()
                    .is_some_and(|w| w.eq_ignore_ascii_case("APPLY"))
            {
                in_batch = false;
            }
            meaning.push(token.text);
        }
        let ends = token.text == ";" && token.kind == Kind::Punct && !in_batch;
        if !ends && at + 1 < tokens.len() {
            continue;
        }
        let statement = &tokens[start..=at];
        let hide = statement.iter().any(|t| secret(t.text));
        for token in statement {
            match token.kind {
                Kind::Text if hide => out.push_str(mask),
                Kind::Comment if hide => {}
                _ => out.push_str(token.text),
            }
        }
        start = at + 1;
        meaning.clear();
    }
    out
}

#[cfg(test)]
mod tests;
