//! Text on its way to or from an assistant: what is taken out of it, and what
//! it may not hold.

use serde_json::Value;

use crate::drivers::Profile;

/// Characters of one statement an assistant is shown.
pub const SHOWN_CHARS: usize = 4_000;

/// Whether the user would read the text as it is: no control characters and
/// none that reorder or hide what is around them.
pub fn readable(text: &str) -> bool {
    !text.chars().any(|c| {
        c.is_control() && !matches!(c, '\n' | '\r' | '\t')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
            || matches!(c, '\u{2060}'..='\u{2069}' | '\u{feff}')
    })
}

/// The text, cut when it is long.
pub fn cut(mut text: String, chars: usize) -> String {
    if let Some((end, _)) = text.char_indices().nth(chars) {
        text.truncate(end);
        text.push('…');
    }
    text
}

/// Takes out of a message what would tell how the app connects.
pub fn scrub(message: &str, profile: &Profile) -> String {
    let mut text = message.to_owned();
    let ssh = profile.ssh.iter().flat_map(|s| [&s.host, &s.user]);
    let hosts = profile.host.split([',', '/']).map(str::trim);
    for secret in hosts.chain(ssh.map(String::as_str)) {
        if secret.len() >= 3 {
            text = text.replace(secret, "…");
        }
    }
    if !profile.user.is_empty() {
        for quote in ['\'', '"'] {
            text = text.replace(
                &format!("{quote}{}{quote}", profile.user),
                &format!("{quote}…{quote}"),
            );
        }
    }
    // MySQL names the client's address: `'user'@'10.0.0.1'`.
    while let Some(at) = text.find("@'") {
        let end = text[at + 2..].find('\'').map_or(text.len(), |n| at + n + 3);
        text.replace_range(at..end, "@…");
    }
    scrub_addresses(&text)
}

/// Replaces IPv4 addresses.
fn scrub_addresses(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let trimmed = run.trim_end_matches('.');
        let address = trimmed.split('.').count() == 4
            && trimmed.split('.').all(|part| part.parse::<u8>().is_ok());
        if address {
            out.push('…');
            out.push_str(&run[trimmed.len()..]);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_digit() || c == '.' {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// What a plan of a server holds about the machines, not the query.
const ABOUT_SERVERS: [&str; 8] = [
    "serverInfo",
    "serverParameters",
    "coordinator",
    "source",
    "thread",
    "host",
    "port",
    "shardName",
];

/// Scrubs every string of a plan, and removes what names a machine.
pub fn scrub_plan(value: &mut Value, profile: &Profile) {
    match value {
        Value::String(text) => *text = scrub(text, profile),
        Value::Array(items) => items.iter_mut().for_each(|v| scrub_plan(v, profile)),
        Value::Object(fields) => {
            fields.retain(|key, _| !ABOUT_SERVERS.contains(&key.as_str()));
            fields.values_mut().for_each(|v| scrub_plan(v, profile));
        }
        _ => {}
    }
}
