//! Reads the scripts of the Redis console: one command per line, its words
//! quoted as `redis-cli` quotes them. A line that begins with `#` is a comment.

/// The words of one command.
pub type Words = Vec<Vec<u8>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// 1-based, in the script.
    pub number: u32,
    /// The line as it was written.
    pub text: String,
    /// `None` when a quote is not closed, or is followed by more text.
    pub words: Option<Words>,
}

/// The lines of `script` that hold a command.
pub fn lines(script: &str) -> Vec<Line> {
    (1..)
        .zip(script.lines())
        .filter(|(_, text)| !matches!(text.trim_start().bytes().next(), None | Some(b'#')))
        .map(|(number, text)| Line {
            number,
            text: text.to_owned(),
            words: words(text),
        })
        .collect()
}

/// A word as it can be typed back.
pub fn quoted(word: &[u8]) -> String {
    let plain = !word.is_empty()
        && !word.iter().any(|&b| {
            b.is_ascii_whitespace() || b.is_ascii_control() || matches!(b, b'"' | b'\'' | b'\\')
        });
    if plain && let Ok(text) = std::str::from_utf8(word) {
        return text.to_owned();
    }
    let mut text = String::from("\"");
    for chunk in word.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '"' | '\\' => text.extend(['\\', c]),
                '\n' => text.push_str("\\n"),
                '\r' => text.push_str("\\r"),
                '\t' => text.push_str("\\t"),
                c if c.is_ascii_control() => text.push_str(&format!("\\x{:02x}", c as u32)),
                c => text.push(c),
            }
        }
        for byte in chunk.invalid() {
            text.push_str(&format!("\\x{byte:02x}"));
        }
    }
    text + "\""
}

fn hex(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|d| d as u8)
}

/// What `\…` stands for between double quotes, and how much of `rest` it took.
fn escaped(rest: &[u8]) -> Option<(u8, usize)> {
    if let [b'x', high, low, ..] = rest
        && let (Some(high), Some(low)) = (hex(*high), hex(*low))
    {
        return Some((high * 16 + low, 3));
    }
    let byte = match *rest.first()? {
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'b' => 8,
        b'a' => 7,
        other => other,
    };
    Some((byte, 1))
}

fn words(line: &str) -> Option<Words> {
    let bytes = line.as_bytes();
    let mut words = Vec::new();
    let mut at = 0;
    loop {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if at == bytes.len() {
            return Some(words);
        }
        let mut word = Vec::new();
        let mut quote = None;
        loop {
            let Some(&byte) = bytes.get(at) else {
                if quote.is_some() {
                    return None;
                }
                break;
            };
            at += 1;
            match (quote, byte) {
                (None, b'"' | b'\'') => quote = Some(byte),
                (None, b) if b.is_ascii_whitespace() => break,
                (Some(open), b) if b == open => {
                    if bytes.get(at).is_some_and(|b| !b.is_ascii_whitespace()) {
                        return None;
                    }
                    break;
                }
                (Some(b'"'), b'\\') => {
                    let (byte, taken) = escaped(&bytes[at..])?;
                    word.push(byte);
                    at += taken;
                }
                (Some(b'\''), b'\\') if bytes.get(at) == Some(&b'\'') => {
                    word.push(b'\'');
                    at += 1;
                }
                _ => word.push(byte),
            }
        }
        words.push(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Option<Vec<String>> {
        words(line).map(|words| {
            words
                .iter()
                .map(|w| String::from_utf8_lossy(w).into_owned())
                .collect()
        })
    }

    #[test]
    fn reads_back_a_word_it_quoted() {
        // Arrange
        let word = b"a \"b\"\n\xff".to_vec();

        // Act
        let read = words(&quoted(&word));

        // Assert
        assert_eq!(read.unwrap(), [word]);
    }

    #[test]
    fn keeps_a_quoted_word_whole() {
        // Act
        let words = read(r#"SET k "a b" 'it\'s'"#);

        // Assert
        assert_eq!(words.unwrap(), ["SET", "k", "a b", "it's"]);
    }

    #[test]
    fn reads_the_escapes_of_double_quotes() {
        // Act
        let words = words(r#""\x00\n\"""#);

        // Assert
        assert_eq!(words.unwrap(), [b"\x00\n\"".to_vec()]);
    }

    #[test]
    fn does_not_read_a_quote_left_open() {
        // Act
        let words = read("SET k \"a");

        // Assert
        assert_eq!(words, None);
    }

    #[test]
    fn skips_comments_and_empty_lines() {
        // Act
        let found = lines("# note\n\n  PING\n");

        // Assert
        assert_eq!(found.iter().map(|l| l.number).collect::<Vec<_>>(), [3]);
    }
}
