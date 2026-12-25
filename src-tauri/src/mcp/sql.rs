//! What an assistant's query may be, for the engines that take SQL or CQL.
//!
//! This does not parse SQL. It reads tokens and accepts only what it knows:
//! one query, built-in functions from a list, no comments and nothing a server
//! could read in another way. With hidden columns the query must further fit a
//! small grammar, in which every name is a column that is not hidden. Anything
//! else is refused.

use std::collections::HashSet;

use super::hidden::Hidden;
use crate::drivers::Engine;

/// Why a query is refused, in the app's own words.
pub type Refused = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Word,
    /// A quoted name, without its quotes.
    Quoted,
    /// A string, without its quotes.
    Text,
    Number,
    Punct,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: Kind,
    pub text: String,
}

impl Token {
    fn is(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    fn punct(&self, punct: &str) -> bool {
        self.kind == Kind::Punct && self.text == punct
    }

    fn is_name(&self) -> bool {
        matches!(self.kind, Kind::Word | Kind::Quoted)
    }

    fn any(&self, words: &str) -> bool {
        self.kind == Kind::Word
            && words
                .split_ascii_whitespace()
                .any(|w| w.eq_ignore_ascii_case(&self.text))
    }
}

fn refuse<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(why.into())
}

const COMMENT: &str = "Remove the comments from the query";

fn uuid_at(rest: &[u8]) -> bool {
    rest.len() >= 36
        && rest[..36].iter().enumerate().all(|(at, b)| {
            if [8, 13, 18, 23].contains(&at) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && !rest
            .get(36)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

/// The tokens of a query, or why it cannot be read for certain.
pub fn lex(sql: &str, engine: Engine) -> Result<Vec<Token>, Refused> {
    let bytes = sql.as_bytes();
    let mut tokens = Vec::new();
    let mut at = 0;
    while at < sql.len() {
        let rest = &sql[at..];
        let c = rest.chars().next().unwrap_or_default();
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            at += 1;
            continue;
        }
        if rest.starts_with("--") || rest.starts_with("/*") || rest.starts_with("//") || c == '#' {
            return refuse(COMMENT);
        }
        let quote = match (c, engine) {
            ('\'', _) => Some(('\'', Kind::Text)),
            ('"', Engine::Postgres | Engine::Oracle | Engine::Cassandra) => {
                Some(('"', Kind::Quoted))
            }
            ('`', Engine::Mysql) => Some(('`', Kind::Quoted)),
            ('[', Engine::SqlServer) => Some((']', Kind::Quoted)),
            ('"' | '`' | '[', _) => {
                return refuse(format!("{c} is not accepted around names here"));
            }
            _ => None,
        };
        if let Some((close, kind)) = quote {
            let mut content = String::new();
            let mut chars = rest.char_indices().skip(1).peekable();
            let end = loop {
                let Some((offset, c)) = chars.next() else {
                    return refuse("A quote is not closed");
                };
                // MySQL takes a backslash to escape, and T-SQL one before a line
                // end to join the lines.
                if c == '\\'
                    && kind == Kind::Text
                    && (engine == Engine::Mysql
                        || chars.peek().is_some_and(|(_, n)| matches!(n, '\r' | '\n')))
                {
                    return refuse("A backslash in a string is not accepted");
                }
                if c == close {
                    if chars.peek().is_some_and(|(_, n)| *n == close) {
                        if kind == Kind::Quoted {
                            return refuse("A quote inside a name is not accepted");
                        }
                        chars.next();
                        content.push(c);
                        continue;
                    }
                    break offset + 1;
                }
                content.push(c);
            };
            tokens.push(Token {
                kind,
                text: content,
            });
            at += end;
            continue;
        }
        let (kind, length) = if engine == Engine::Cassandra && uuid_at(&bytes[at..]) {
            (Kind::Number, 36)
        } else if c.is_ascii_digit() {
            let mut length = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(rest.len());
            let tail = &rest[length..];
            if let Some(exponent) = tail.strip_prefix(['e', 'E']) {
                let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
                let count = digits
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(digits.len());
                if count > 0 {
                    length += tail.len() - digits.len() + count;
                }
            }
            if rest[length..]
                .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '\'' | '$'))
            {
                return refuse("A number runs into a word");
            }
            (Kind::Number, length)
        } else if c.is_ascii_alphabetic() || c == '_' {
            let length = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            let after = &rest[length..];
            // `E'…'`, `X'…'`, `q'…'` are read in ways of their own.
            if after.starts_with('\'') && !rest[..length].eq_ignore_ascii_case("n") {
                return refuse("This kind of string is not accepted");
            }
            if after.starts_with(|c: char| c.is_alphanumeric() || c == '$') {
                return refuse("Quote names that have other letters or signs");
            }
            (Kind::Word, length)
        } else if rest.starts_with("||") || rest.starts_with("::") && engine == Engine::Postgres {
            (Kind::Punct, 2)
        } else if "(),.;*=<>!+-/%~".contains(c) {
            (Kind::Punct, 1)
        } else {
            return refuse(format!(
                "The character {c:?} is not accepted outside quotes"
            ));
        };
        tokens.push(Token {
            kind,
            text: rest[..length].to_owned(),
        });
        at += length;
    }
    Ok(tokens)
}

/// Words that write, or run something else.
const WRITES: &str = "insert update delete merge drop alter create truncate grant revoke into \
    exec execute call copy lock nextval begin commit rollback declare";

/// T-SQL starts another statement without a `;`, so these are refused too.
const TSQL_STATEMENTS: &str = "kill shutdown use reconfigure dbcc backup restore waitfor disable \
    enable set checkpoint deny revert setuser readtext writetext updatetext bulk raiserror throw \
    print goto save";

/// Words after which a `(` calls nothing.
const BEFORE_GROUP: &str = "in as exists any all some from join where and or not on using over \
    filter values select with by case when then else union intersect except minus like between is \
    distinct lateral apply having recursive top ilike escape limit offset within rollup cube sets \
    materialized";

/// Built-in functions, and the types a cast names with a size. None writes,
/// reads a file, runs text or waits.
const FUNCTIONS: &str = "count sum avg min max coalesce nullif greatest least abs ceil ceiling \
    floor round trunc mod power sqrt exp ln log sign length char_length character_length \
    octet_length lower upper initcap trim ltrim rtrim btrim substring substr replace translate \
    position strpos instr left right lpad rpad concat concat_ws reverse split_part starts_with \
    ascii chr regexp_replace regexp_like regexp_matches regexp_substr regexp_instr regexp_count \
    md5 now date_trunc date_part extract age to_char to_date to_timestamp to_number make_date \
    cast array_agg string_agg json_agg jsonb_agg bool_and bool_or every stddev stddev_pop \
    stddev_samp variance var_pop var_samp corr median mode percentile_cont percentile_disc \
    row_number rank dense_rank percent_rank cume_dist ntile lag lead first_value last_value \
    nth_value jsonb_array_length json_array_length jsonb_typeof json_typeof array_length \
    cardinality unnest generate_series varchar char numeric decimal timestamp time float";

fn engine_functions(engine: Engine) -> &'static str {
    match engine {
        Engine::Mysql => {
            "date_format str_to_date datediff year month day hour minute second timestampdiff \
             date_add date_sub unix_timestamp from_unixtime curdate curtime convert ifnull if \
             group_concat std json_extract json_unquote json_length json_value locate"
        }
        Engine::SqlServer => {
            "datediff dateadd datepart datename year month day getdate sysdatetime getutcdate \
             eomonth len charindex patindex stuff isnull iif try_cast try_convert convert format \
             stdev stdevp varp count_big json_value json_query nvarchar nchar"
        }
        Engine::Oracle => {
            "nvl nvl2 decode listagg months_between add_months last_day json_value json_query \
             varchar2 nvarchar2 number"
        }
        Engine::Cassandra => {
            "token ttl writetime todate totimestamp tounixtimestamp mintimeuuid maxtimeuuid dateof"
        }
        _ => "",
    }
}

/// Names that lead to what the server keeps about itself: its users and their
/// password hashes, the statements and addresses of other sessions, connection
/// strings. `next` says whether a `.` follows.
fn system(engine: Engine, name: &str, next_is_dot: bool) -> bool {
    let name = name.to_ascii_lowercase();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
    let one_of = |names: &[&str]| names.contains(&name.as_str());
    match engine {
        Engine::Postgres => starts(&["pg_"]) || name == "information_schema",
        Engine::Mysql => {
            next_is_dot && one_of(&["mysql", "performance_schema", "information_schema", "sys"])
        }
        Engine::SqlServer => {
            next_is_dot
                && one_of(&[
                    "sys",
                    "information_schema",
                    "master",
                    "msdb",
                    "tempdb",
                    "model",
                ])
                || one_of(&[
                    "syslogins",
                    "sysprocesses",
                    "sysdatabases",
                    "sysobjects",
                    "syscolumns",
                    "sysusers",
                    "sysservers",
                ])
        }
        Engine::Oracle => {
            starts(&["dba_", "all_", "cdb_", "gv_", "user_db", "user_users"])
                || next_is_dot && one_of(&["sys", "system"])
        }
        Engine::Cassandra => next_is_dot && starts(&["system"]),
        Engine::MongoDb | Engine::Redis => false,
    }
}

/// What tells who and where the session is.
fn identity(engine: Engine, token: &Token) -> bool {
    token.any("current_user current_role session_user system_user")
        || matches!(
            engine,
            Engine::Postgres | Engine::SqlServer | Engine::Oracle
        ) && token.any("user")
}

fn closing(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        if token.punct("(") {
            depth += 1;
        } else if token.punct(")") {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// Whether `at` is in the list of a leading `WITH`, before the query it feeds.
/// Elsewhere `name(…) AS (…)` calls a function.
fn in_with_clause(tokens: &[Token], at: usize) -> bool {
    let mut depth = 0;
    for (index, token) in tokens[..at].iter().enumerate() {
        if token.punct("(") {
            // A parenthesized main query follows the `)` of the last one.
            if depth == 0 && index > 0 && tokens[index - 1].punct(")") {
                return false;
            }
            depth += 1;
        } else if token.punct(")") {
            depth -= 1;
        } else if depth == 0 && token.any("select from") {
            return false;
        }
    }
    depth == 0
}

/// Refuses what is not one query that only reads. `databases` are those of the
/// server other than the connection's, which a query may not reach into.
pub fn check_query(sql: &str, engine: Engine, databases: &[String]) -> Result<Vec<Token>, Refused> {
    let mut tokens = lex(sql, engine)?;
    while tokens.last().is_some_and(|t| t.punct(";")) {
        tokens.pop();
    }
    let Some(first) = tokens.first() else {
        return refuse("The query is empty");
    };
    let starts = if engine == Engine::Cassandra {
        first.is("select")
    } else {
        first.is("select") || first.is("with")
    };
    if !starts {
        return refuse("Only a SELECT can be read");
    }
    let with = first.is("with");
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1);
        if token.punct(";") {
            return refuse("Send one statement at a time");
        }
        if token.any(WRITES)
            || engine == Engine::SqlServer && token.any(TSQL_STATEMENTS)
            || token.is("for") && next.is_some_and(|n| n.any("share key no"))
        {
            return refuse(format!(
                "{} is not accepted in a read",
                token.text.to_uppercase()
            ));
        }
        if identity(engine, token) {
            return refuse("The connection's settings are not available");
        }
        if token.is_name() {
            let dot = next.is_some_and(|n| n.punct("."));
            if system(engine, &token.text, dot) {
                return refuse("The server's own catalogs are not available");
            }
            if dot
                && databases
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(&token.text))
            {
                return refuse("Only the database of this connection can be read");
            }
        }
        if token.punct("(") && at > 0 && tokens[at - 1].is_name() {
            let name = &tokens[at - 1];
            if name.any(BEFORE_GROUP) {
                continue;
            }
            let before = at.checked_sub(2).map(|i| &tokens[i]);
            // The column list of `WITH name (a, b) AS (…)`.
            let columns_of_with = with
                && in_with_clause(&tokens, at - 1)
                && before.is_some_and(|t| t.is("with") || t.is("recursive") || t.punct(","))
                && closing(&tokens, at).is_some_and(|end| {
                    tokens.get(end + 1).is_some_and(|t| t.is("as"))
                        && tokens.get(end + 2).is_some_and(|t| t.punct("("))
                });
            let built_in = name.kind == Kind::Word
                && (name.any(FUNCTIONS) || name.any(engine_functions(engine)))
                && !before.is_some_and(|t| t.punct("."));
            if !built_in && !columns_of_with {
                return refuse(format!(
                    "The function {} is not one a read may call",
                    name.text
                ));
            }
        }
    }
    Ok(tokens)
}

#[derive(Debug, Clone)]
pub struct CatalogColumn {
    pub name: String,
    /// It holds a document or a composite, whose fields the query could reach
    /// without naming a column.
    pub document: bool,
    /// Its value shows fields without their names, as a composite does, so it
    /// is left out whole while anything is hidden.
    pub opaque: bool,
}

#[derive(Debug, Clone)]
pub struct CatalogTable {
    pub schema: String,
    pub name: String,
    /// A view may show a column under its table's name.
    pub view: bool,
    /// Tables whose rows these are too, such as that of a partition.
    pub also: Vec<String>,
    pub columns: Vec<CatalogColumn>,
}

impl CatalogTable {
    pub fn hides(&self, hidden: &Hidden, column: &str) -> bool {
        if !hidden.is_empty() && self.columns.iter().any(|c| c.opaque && c.name == column) {
            return true;
        }
        if self.view {
            return hidden.names(column);
        }
        std::iter::once(&self.name)
            .chain(&self.also)
            .any(|table| hidden.in_table(table, column))
    }

    /// Whether only plain columns may be read from it.
    fn sensitive(&self, hidden: &Hidden) -> bool {
        self.view
            || self
                .columns
                .iter()
                .any(|c| c.document || self.hides(hidden, &c.name))
    }
}

/// The name an unquoted word stands for, compared with a name of the catalog.
fn matches(engine: Engine, token: &Token, name: &str) -> bool {
    match (engine, token.kind) {
        // Case does not tell names apart in these.
        (Engine::Mysql | Engine::SqlServer, _) => token.text.eq_ignore_ascii_case(name),
        (_, Kind::Quoted) => token.text == name,
        (Engine::Oracle, _) => token.text.to_uppercase() == name,
        _ => token.text.to_lowercase() == name,
    }
}

/// Words that shape a condition. A table or alias with such a name is refused,
/// since it would be skipped where it stands for a whole row.
const KEYWORDS: &str = "and or not is null in between like ilike escape asc desc nulls first last \
    true false case when then else end cast as distinct interval date timestamp time current_date \
    current_timestamp sysdate systimestamp rownum";

const CLAUSES: &str = "where group having order limit offset fetch allow for union intersect \
    except minus window pivot unpivot apply lateral tablesample with option qualify connect start \
    model sample partition straight_join use force ignore as select from per natural join inner \
    left right full cross outer on using";

struct Source<'a> {
    table: &'a CatalogTable,
    alias: Option<Token>,
}

struct Scope<'a> {
    engine: Engine,
    hidden: &'a Hidden,
    sources: Vec<Source<'a>>,
    sensitive: bool,
    /// Names given to items of the query, when it may give any.
    aliases: Vec<Token>,
}

const NOT_WITH_HIDDEN: &str = "This connection has hidden columns, so only a plain query is \
    accepted: SELECT columns or * FROM tables, with JOIN, WHERE, GROUP BY, ORDER BY and LIMIT";

fn plain<T>() -> Result<T, Refused> {
    refuse(NOT_WITH_HIDDEN)
}

impl<'a> Scope<'a> {
    fn source_named(&self, token: &Token) -> Option<&Source<'a>> {
        self.sources.iter().find(|source| match &source.alias {
            Some(alias) => matches(
                self.engine,
                token,
                &match (self.engine, alias.kind) {
                    (_, Kind::Quoted) => alias.text.clone(),
                    (Engine::Oracle, _) => alias.text.to_uppercase(),
                    _ => alias.text.to_lowercase(),
                },
            ),
            None => matches(self.engine, token, &source.table.name),
        })
    }

    /// The column that `name`, `table.name` or `schema.table.name` stands for.
    fn column(&self, parts: &[&Token]) -> Result<(), Refused> {
        let (column, qualifier) = parts.split_last().expect("a name has a part");
        let sources: Vec<&Source> = match qualifier {
            [] => self.sources.iter().collect(),
            [table] => self.source_named(table).into_iter().collect(),
            [schema, table] => self
                .sources
                .iter()
                .filter(|s| {
                    s.alias.is_none()
                        && matches(self.engine, schema, &s.table.schema)
                        && matches(self.engine, table, &s.table.name)
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut found = false;
        for source in sources {
            for candidate in &source.table.columns {
                if matches(self.engine, column, &candidate.name) {
                    if source.table.hides(self.hidden, &candidate.name) {
                        return refuse("The query names a hidden column");
                    }
                    found = true;
                }
            }
        }
        if found {
            Ok(())
        } else {
            refuse(format!(
                "{} is not a column of the tables read, and {}",
                column.text, "this connection has hidden columns"
            ))
        }
    }

    fn is_document(&self, column: &Token) -> bool {
        self.sources.iter().any(|source| {
            source
                .table
                .columns
                .iter()
                .any(|c| c.document && matches(self.engine, column, &c.name))
        })
    }

    /// The dotted name that starts at `at`, and where it ends.
    fn name_at(tokens: &[Token], at: usize) -> (Vec<&Token>, usize) {
        let mut parts = vec![&tokens[at]];
        let mut end = at + 1;
        while tokens.get(end).is_some_and(|t| t.punct("."))
            && tokens.get(end + 1).is_some_and(Token::is_name)
        {
            parts.push(&tokens[end + 1]);
            end += 2;
        }
        (parts, end)
    }

    /// A condition, or a list of what to group or order by.
    fn expression(&self, tokens: &[Token], ordering: bool) -> Result<(), Refused> {
        let mut at = 0;
        while at < tokens.len() {
            let token = &tokens[at];
            let next = tokens.get(at + 1);
            match token.kind {
                Kind::Text => at += 1,
                Kind::Number if ordering && self.sensitive => return plain(),
                Kind::Number => at += 1,
                Kind::Punct => {
                    let cast = token.punct("::") || token.punct("||") || token.punct("~");
                    if token.punct(".") || cast && self.sensitive {
                        return plain();
                    }
                    at += 1;
                    // The type of a cast.
                    if token.punct("::") {
                        if !next.is_some_and(|t| t.kind == Kind::Word) {
                            return plain();
                        }
                        at += 1;
                    }
                }
                Kind::Word if token.any(KEYWORDS) => {
                    if token.any("case when cast") && self.sensitive {
                        return plain();
                    }
                    at += 1;
                    if token.is("as") {
                        // Only the type of a cast may follow.
                        if self.sensitive || !next.is_some_and(|t| t.kind == Kind::Word) {
                            return plain();
                        }
                        at += 1;
                    }
                }
                Kind::Word if next.is_some_and(|t| t.punct("(")) => {
                    // `count(*)`, the only call where columns are hidden.
                    let count = token.is("count")
                        && tokens.get(at + 2).is_some_and(|t| t.punct("*"))
                        && tokens.get(at + 3).is_some_and(|t| t.punct(")"));
                    if count {
                        at += 4;
                    } else if self.sensitive {
                        return plain();
                    } else {
                        at += 1;
                    }
                }
                Kind::Word | Kind::Quoted => {
                    let (parts, end) = Self::name_at(tokens, at);
                    let named = parts.len() == 1
                        && self
                            .aliases
                            .iter()
                            .any(|a| a.text.eq_ignore_ascii_case(&token.text));
                    if !named {
                        self.column(&parts)?;
                        let last = parts[parts.len() - 1];
                        if self.sensitive && self.is_document(last) {
                            return refuse(
                                "A document column can be selected, but not used in a condition, \
                                 while this connection has hidden columns",
                            );
                        }
                    }
                    at = end;
                }
            }
        }
        Ok(())
    }

    /// One item of the `SELECT` list.
    fn item(&mut self, item: &[Token], distinct: bool) -> Result<(), Refused> {
        match item {
            [] => return plain(),
            [star] if star.punct("*") => {
                return if distinct && self.sensitive {
                    plain()
                } else {
                    Ok(())
                };
            }
            [table, dot, star] if table.is_name() && dot.punct(".") && star.punct("*") => {
                return match self.source_named(table) {
                    Some(_) => Ok(()),
                    None => plain(),
                };
            }
            [count, open, star, close]
                if count.is("count") && open.punct("(") && star.punct("*") && close.punct(")") =>
            {
                return Ok(());
            }
            _ => {}
        }
        if item[0].is_name() && !item[0].any(KEYWORDS) {
            let (parts, end) = Self::name_at(item, 0);
            if end == item.len() {
                return self.column(&parts);
            }
        }
        if self.sensitive {
            return plain();
        }
        // An expression, perhaps with a name for it.
        let mut body = item;
        if let [rest @ .., before, last] = item
            && last.is_name()
            && !last.any(KEYWORDS)
        {
            if before.is("as") {
                body = rest;
                self.aliases.push(last.clone());
            } else if before.kind != Kind::Punct && !before.any(KEYWORDS) || before.punct(")") {
                body = &item[..item.len() - 1];
                self.aliases.push(last.clone());
            }
        }
        self.expression(body, false)
    }
}

/// Splits at the commas outside parentheses.
fn list(tokens: &[Token]) -> Vec<&[Token]> {
    let mut depth = 0;
    tokens
        .split(|t| {
            if t.punct("(") {
                depth += 1;
            } else if t.punct(")") {
                depth -= 1;
            }
            depth == 0 && t.punct(",")
        })
        .collect()
}

/// Where each clause of the query starts, outside parentheses.
fn clauses(tokens: &[Token]) -> Vec<usize> {
    let mut depth = 0;
    let mut found = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        if token.punct("(") {
            depth += 1;
        } else if token.punct(")") {
            depth -= 1;
        } else if depth == 0 && token.any("where group having order limit offset fetch allow") {
            found.push(at);
        }
    }
    found
}

/// The table that `name` or `schema.name` stands for. A bare name must be that
/// of one table only, and where the server would look.
fn table<'a>(
    engine: Engine,
    catalog: &'a [CatalogTable],
    current: &str,
    parts: &[&Token],
) -> Result<&'a CatalogTable, Refused> {
    let found: Vec<&CatalogTable> = match parts {
        [name] => catalog
            .iter()
            .filter(|t| matches(engine, name, &t.name))
            // Elsewhere a bare name may be a synonym or another keyspace.
            .filter(|t| {
                !matches!(
                    engine,
                    Engine::Oracle | Engine::Cassandra | Engine::SqlServer
                ) || t.schema.eq_ignore_ascii_case(current)
            })
            .collect(),
        [schema, name] => catalog
            .iter()
            .filter(|t| matches(engine, schema, &t.schema) && matches(engine, name, &t.name))
            .collect(),
        _ => Vec::new(),
    };
    match found.as_slice() {
        [table] => Ok(table),
        [] => refuse(format!(
            "{} is not a known table, and this connection has hidden columns",
            parts.last().map_or("", |t| t.text.as_str())
        )),
        _ => refuse("Write the table with its schema"),
    }
}

/// A query on a connection with hidden columns. Returns the names whose result
/// columns must be left out.
pub fn check_hidden(
    tokens: &[Token],
    engine: Engine,
    catalog: &[CatalogTable],
    current: &str,
    hidden: &Hidden,
) -> Result<HashSet<String>, Refused> {
    for token in tokens {
        let named = match token.kind {
            Kind::Word | Kind::Quoted => hidden.names(&token.text),
            Kind::Text => hidden.mentioned(&token.text),
            _ => false,
        };
        if named {
            return refuse("The query names a hidden column");
        }
        // A server set to read it as an escape would end the string elsewhere.
        if token.kind == Kind::Text && token.text.contains('\\') {
            return refuse("A backslash is not accepted while columns are hidden");
        }
    }
    let mut at = 0;
    if !tokens.first().is_some_and(|t| t.is("select")) {
        return plain();
    }
    at += 1;
    let distinct = tokens.get(at).is_some_and(|t| t.is("distinct"));
    if distinct || tokens.get(at).is_some_and(|t| t.is("all")) {
        at += 1;
    }
    if engine == Engine::SqlServer && tokens.get(at).is_some_and(|t| t.is("top")) {
        at += 1;
        match &tokens[at..] {
            [n, ..] if n.kind == Kind::Number => at += 1,
            [open, n, close, ..]
                if open.punct("(") && n.kind == Kind::Number && close.punct(")") =>
            {
                at += 3;
            }
            _ => return plain(),
        }
    }
    if tokens
        .iter()
        .skip(1)
        .any(|t| t.any("select union intersect except minus natural"))
    {
        return plain();
    }
    let mut depth = 0;
    let Some(from) = tokens.iter().position(|t| {
        if t.punct("(") {
            depth += 1;
        } else if t.punct(")") {
            depth -= 1;
        }
        depth == 0 && t.is("from")
    }) else {
        return plain();
    };
    if from < at {
        return plain();
    }
    let items = &tokens[at..from];
    let rest = &tokens[from + 1..];
    let starts = clauses(rest);
    let tables = &rest[..starts.first().copied().unwrap_or(rest.len())];

    // The tables, and the conditions that join them.
    let mut sources = Vec::new();
    let mut conditions: Vec<(&[Token], bool)> = Vec::new();
    let mut at = 0;
    loop {
        if !tables.get(at).is_some_and(Token::is_name) {
            return plain();
        }
        let (parts, end) = Scope::name_at(tables, at);
        let table = table(engine, catalog, current, &parts)?;
        at = end;
        let explicit = tables.get(at).is_some_and(|t| t.is("as"));
        if explicit {
            at += 1;
        }
        let alias = tables
            .get(at)
            .filter(|t| t.is_name() && !(t.kind == Kind::Word && t.any(CLAUSES)))
            .cloned();
        match &alias {
            Some(alias) if alias.any(KEYWORDS) => return plain(),
            Some(_) => at += 1,
            None if explicit => return plain(),
            None => {}
        }
        if alias.is_none()
            && KEYWORDS
                .split_ascii_whitespace()
                .any(|k| table.name.eq_ignore_ascii_case(k))
        {
            return refuse("Give this table an alias: its name is a keyword");
        }
        sources.push(Source { table, alias });
        // What joins the next one.
        if tables.get(at).is_some_and(|t| t.is("on") || t.is("using")) {
            if sources.len() < 2 {
                return plain();
            }
            let using = tables[at].is("using");
            let start = at + 1;
            let mut depth = 0;
            at = start;
            while at < tables.len() {
                let token = &tables[at];
                if token.punct("(") {
                    depth += 1;
                } else if token.punct(")") {
                    depth -= 1;
                } else if depth == 0
                    && (token.punct(",") || token.any("join inner left right full cross"))
                    // `left(…)` and `right(…)` are functions.
                    && !tables.get(at + 1).is_some_and(|n| n.punct("("))
                {
                    break;
                }
                at += 1;
            }
            conditions.push((&tables[start..at], using));
        }
        match tables.get(at) {
            None => break,
            Some(token) if token.punct(",") => at += 1,
            Some(_) => {
                if tables[at].any("inner cross") {
                    at += 1;
                } else if tables[at].any("left right full") {
                    at += 1;
                    if tables.get(at).is_some_and(|t| t.is("outer")) {
                        at += 1;
                    }
                }
                if !tables.get(at).is_some_and(|t| t.is("join")) {
                    return plain();
                }
                at += 1;
            }
        }
    }

    let sensitive = sources.iter().any(|s| s.table.sensitive(hidden));
    let mut scope = Scope {
        engine,
        hidden,
        sources,
        sensitive,
        aliases: Vec::new(),
    };
    for item in list(items) {
        scope.item(item, distinct)?;
    }
    for (condition, using) in conditions {
        if using {
            let [open, names @ .., close] = condition else {
                return plain();
            };
            if !open.punct("(") || !close.punct(")") {
                return plain();
            }
            for name in list(names) {
                let [name] = name else { return plain() };
                scope.column(&[name])?;
            }
        } else {
            scope.expression(condition, false)?;
        }
    }
    for (index, &start) in starts.iter().enumerate() {
        let end = starts.get(index + 1).copied().unwrap_or(rest.len());
        let clause = &rest[start..end];
        let word = &clause[0];
        let body = &clause[1..];
        if word.is("where") || word.is("having") {
            scope.expression(body, false)?;
        } else if word.is("group") || word.is("order") {
            let Some((by, body)) = body.split_first() else {
                return plain();
            };
            if !by.is("by") {
                return plain();
            }
            scope.expression(body, true)?;
        } else if word.is("allow") {
            if !matches!(body, [filtering] if filtering.is("filtering")) {
                return plain();
            }
        } else if !body
            .iter()
            .all(|t| t.kind == Kind::Number || t.punct(",") || t.any("row rows first next only"))
        {
            return plain();
        }
    }

    Ok(scope
        .sources
        .iter()
        .flat_map(|source| {
            source
                .table
                .columns
                .iter()
                .filter(|c| source.table.hides(hidden, &c.name))
                .map(|c| c.name.to_lowercase())
        })
        .collect())
}

mod write;

pub use write::{check_hidden_write, plain_write};

#[cfg(test)]
mod tests;
