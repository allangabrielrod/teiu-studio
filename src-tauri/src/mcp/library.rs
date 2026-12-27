//! The history and the saved queries of one connection, and saving a query.
//! Those of other connections are never looked at.

use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};

use super::engines::ReadArgs;
use super::engines::{FindArgs, first_word, tools_for};
use super::hidden::{HIDDEN, Hidden};
use super::sql::{Kind, lex};
use super::text::{SHOWN_CHARS, cut, readable, scrub};
use crate::drivers::documents::{CollectionRef, FindQuery};
use crate::drivers::{Engine, Profile, redis_gate};
use crate::history::History;
use crate::redact::redact_for;
use crate::redis_script;
use crate::saved::{SavedQueries, SavedQuery};

/// A query longer than this is not saved.
const MAX_SAVED: usize = 20_000;

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchArgs {
    /// Only what holds this text, in what is shown.
    pub search: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SaveArgs {
    pub name: String,
    pub folder: String,
    pub query: Option<String>,
    /// For MongoDB, instead of `query`.
    pub find: Option<FindArgs>,
}

/// A query without its strings and numbers, which may be values of hidden
/// columns that were typed in.
fn masked(text: &str, engine: Engine) -> Option<String> {
    let tokens = lex(text, engine).ok()?;
    let words: Vec<String> = tokens
        .into_iter()
        .map(|token| match token.kind {
            Kind::Text => "'?'".to_owned(),
            Kind::Number => "?".to_owned(),
            Kind::Quoted => match engine {
                Engine::Mysql => format!("`{}`", token.text),
                Engine::SqlServer => format!("[{}]", token.text),
                _ => format!("\"{}\"", token.text),
            },
            Kind::Word | Kind::Punct => token.text,
        })
        .collect();
    Some(words.join(" "))
}

/// A command and its key, without its other arguments.
fn redis_shape(script: &str, hidden: &Hidden) -> String {
    let shaped: Vec<String> = redis_script::lines(script)
        .into_iter()
        .map(|line| {
            let Some(words) = line.words else {
                return HIDDEN.to_owned();
            };
            if redis_gate::classify(&words).is_err() {
                return HIDDEN.to_owned();
            }
            let name = String::from_utf8_lossy(&words[0]).to_ascii_uppercase();
            let key = words
                .get(1)
                .filter(|_| !matches!(name.as_str(), "PING" | "ECHO"))
                .filter(|key| !hidden.mentioned(&String::from_utf8_lossy(key)))
                .map(|key| format!(" {}", redis_script::quoted(key)))
                .unwrap_or_default();
            format!("{name}{key} {HIDDEN}")
        })
        .collect();
    shaped.join("\n")
}

/// A stored script as an assistant may see it: never with a password, and while
/// columns are hidden without a single value.
fn shown(profile: &Profile, text: &str, hidden: &Hidden) -> String {
    let engine = profile.engine;
    let redacted = redact_for(engine, text);
    let shown = if hidden.is_empty() {
        redacted
    } else {
        match engine {
            Engine::Redis => redis_shape(&redacted, hidden),
            Engine::MongoDb => redacted
                .lines()
                .next()
                .filter(|line| line.starts_with("find ") && !hidden.mentioned(line))
                .map_or_else(|| first_word(&redacted, hidden), str::to_owned),
            // Only what would pass as a read, which names no hidden column.
            _ => {
                let args = ReadArgs {
                    query: Some(redacted.clone()),
                    find: None,
                };
                tools_for(engine)
                    .check_read(&args, hidden)
                    .ok()
                    .and_then(|sql| masked(&sql, engine))
                    .unwrap_or_else(|| first_word(&redacted, hidden))
            }
        }
    };
    cut(scrub(&shown, profile), SHOWN_CHARS)
}

fn holds(search: &Option<String>, texts: &[&str]) -> bool {
    search.as_ref().is_none_or(|wanted| {
        let wanted = wanted.to_lowercase();
        texts.iter().any(|t| t.to_lowercase().contains(&wanted))
    })
}

fn unreadable(what: &str) -> String {
    format!("{what} could not be read")
}

pub fn history(
    dir: &Path,
    profile: &Profile,
    hidden: &Hidden,
    args: &SearchArgs,
    rows: usize,
) -> Result<(Value, u64), String> {
    let entries = History::new(dir.to_path_buf())
        .list()
        .map_err(|_| unreadable("The history"))?;
    let mut found = entries
        .into_iter()
        .filter(|entry| entry.connection_id == profile.id)
        .filter_map(|entry| {
            let sql = shown(profile, &entry.sql, hidden);
            holds(&args.search, &[&sql]).then(|| {
                json!({
                    "startedAt": entry.started_at,
                    "durationMs": entry.duration_ms,
                    "query": sql,
                })
            })
        });
    let listed: Vec<Value> = found.by_ref().take(rows).collect();
    let count = listed.len() as u64;
    let truncated = found.next().is_some();
    Ok((json!({ "history": listed, "truncated": truncated }), count))
}

pub fn saved_queries(
    dir: &Path,
    profile: &Profile,
    hidden: &Hidden,
    args: &SearchArgs,
    rows: usize,
) -> Result<(Value, u64), String> {
    let library = SavedQueries::new(dir.to_path_buf())
        .list()
        .map_err(|_| unreadable("The saved queries"))?;
    let mut found = library
        .queries
        .into_iter()
        .filter(|query| query.connection_id == profile.id)
        .filter_map(|query| {
            let name = hidden.cell(query.name);
            let folder = hidden.cell(query.folder);
            let sql = shown(profile, &query.sql, hidden);
            holds(&args.search, &[&name, &folder, &sql]).then(|| {
                json!({
                    "name": name,
                    "folder": folder,
                    "favorite": query.favorite,
                    "query": sql,
                })
            })
        });
    let listed: Vec<Value> = found.by_ref().take(rows).collect();
    let count = listed.len() as u64;
    let truncated = found.next().is_some();
    Ok((json!({ "queries": listed, "truncated": truncated }), count))
}

fn title(text: &str) -> bool {
    text.chars().count() <= 100 && readable(text) && !text.contains(['\n', '\r', '\t'])
}

/// The query to save, checked, and what the user is asked about it.
pub fn draft(profile: &Profile, args: SaveArgs) -> Result<(SavedQuery, String), String> {
    let name = args.name.trim().to_owned();
    let folder = args.folder.trim().to_owned();
    if name.is_empty() || !title(&name) || !title(&folder) {
        return Err("Give a name, and a folder if any, of one line of up to 100 characters".into());
    }
    let sql = match (args.query, args.find) {
        (Some(query), None) if profile.engine != Engine::MongoDb => query,
        (None, Some(find)) if profile.engine == Engine::MongoDb => FindQuery {
            filter: find.filter,
            sort: find.sort,
            projection: find.projection,
        }
        .text(&CollectionRef {
            database: find.database,
            name: find.collection,
        }),
        _ => return Err("Give `query`, or for MongoDB `find`".into()),
    };
    if sql.trim().is_empty() || sql.len() > MAX_SAVED || !readable(&sql) {
        return Err("Send a shorter query, without control or invisible characters".into());
    }
    let place = match folder.as_str() {
        "" => String::new(),
        folder => format!(" in the folder {folder}"),
    };
    let statement = format!("save the query \"{name}\"{place}:\n{sql}");
    let query = SavedQuery {
        id: String::new(),
        name,
        folder,
        connection_id: profile.id.clone(),
        connection_name: profile.name.clone(),
        sql,
        favorite: false,
        last_run_at: None,
    };
    Ok((query, statement))
}

pub fn save(dir: &Path, engine: Engine, query: SavedQuery) -> Result<Value, String> {
    SavedQueries::new(dir.to_path_buf())
        .save_for(Some(engine), query)
        // The app's own words, which hold nothing of the query.
        .map(|saved| json!({ "saved": saved.name }))
        .map_err(|error| error.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_no_value_in_a_masked_query() {
        // Act
        let masked = masked(
            "SELECT id FROM t WHERE a = 's3cret' AND b = 42",
            Engine::Postgres,
        );

        // Assert
        assert_eq!(
            masked.as_deref(),
            Some("SELECT id FROM t WHERE a = '?' AND b = ?")
        );
    }

    #[test]
    fn keeps_only_the_command_and_key_of_a_redis_line() {
        // Arrange
        let hidden = Hidden::new(&["*.password_hash".into()]);

        // Act
        let shape = redis_shape("SET user:1 s3cret\nAUTH s3cret", &hidden);

        // Assert
        assert!(!shape.contains("s3cret"), "{shape}");
    }
}
