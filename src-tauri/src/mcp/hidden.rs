//! Hidden columns: which names are hidden, and what is taken out of anything
//! that goes to an assistant. A name is compared without regard to case, which
//! hides more, never less.

use serde_json::Value;

/// What stands for a value that may hold something hidden.
pub const HIDDEN: &str = "<hidden>";

#[derive(Debug, Clone, Default)]
pub struct Hidden {
    /// Table, or `*`, and column, both in lower case.
    rules: Vec<(String, String)>,
}

impl Hidden {
    /// From patterns as a grant keeps them: `table.column` or `*.column`.
    pub fn new(patterns: &[String]) -> Self {
        let rules = patterns
            .iter()
            .map(|pattern| {
                let (table, column) = pattern.rsplit_once('.').unwrap_or(("*", pattern));
                (table.to_lowercase(), column.to_lowercase())
            })
            .collect();
        Self { rules }
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Whether the column is hidden in this table.
    pub fn in_table(&self, table: &str, column: &str) -> bool {
        let (table, column) = (table.to_lowercase(), column.to_lowercase());
        self.rules
            .iter()
            .any(|(t, c)| *c == column && (t == "*" || *t == table))
    }

    /// Whether the name is a hidden column of any table.
    pub fn names(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.rules.iter().any(|(_, column)| *column == name)
    }

    /// Whether the text holds the name of a hidden column anywhere.
    pub fn mentioned(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.rules.iter().any(|(_, column)| text.contains(column))
    }

    /// Removes hidden fields at any depth.
    pub fn strip(&self, value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|key, _| {
                    let last = key.rsplit('.').next().unwrap_or(key);
                    !self.names(last) && !self.names(key)
                });
                fields.values_mut().for_each(|v| self.strip(v));
            }
            Value::Array(items) => items.iter_mut().for_each(|v| self.strip(v)),
            _ => {}
        }
    }

    /// A value the server sent as text, as an assistant may see it. JSON loses
    /// its hidden fields; other text that names a hidden column is withheld
    /// whole, as is text that could spell one with escapes.
    pub fn cell(&self, text: String) -> String {
        if self.is_empty() {
            return text;
        }
        let trimmed = text.trim_start();
        if trimmed.starts_with(['{', '[', '"'])
            && let Ok(original) = serde_json::from_str::<Value>(&text)
        {
            let mut value = original.clone();
            self.strip(&mut value);
            self.scrub_strings(&mut value);
            return if value == original {
                text
            } else {
                value.to_string()
            };
        }
        if self.mentioned(&text) || text.contains("\\u") {
            HIDDEN.to_owned()
        } else {
            text
        }
    }

    /// Strings inside JSON are looked at as cells are: they may hold JSON.
    fn scrub_strings(&self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.cell(std::mem::take(text)),
            Value::Array(items) => items.iter_mut().for_each(|v| self.scrub_strings(v)),
            Value::Object(fields) => fields.values_mut().for_each(|v| self.scrub_strings(v)),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hidden(patterns: &[&str]) -> Hidden {
        Hidden::new(&patterns.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>())
    }

    #[test]
    fn hides_a_column_of_every_table_with_a_star() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let found = hidden.in_table("Users", "PASSWORD_HASH");

        // Assert
        assert!(found);
    }

    #[test]
    fn leaves_the_same_column_of_another_table_visible() {
        // Arrange
        let hidden = hidden(&["users.email"]);

        // Act
        let found = hidden.in_table("orders", "email");

        // Assert
        assert!(!found);
    }

    #[test]
    fn removes_a_nested_hidden_field_from_json() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let shown = hidden.cell(r#"{"a":[{"Password_Hash":"x","name":"ana"}]}"#.into());

        // Assert
        assert_eq!(shown, r#"{"a":[{"name":"ana"}]}"#);
    }

    #[test]
    fn removes_a_hidden_field_spelled_with_escapes() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let shown = hidden.cell(r#"{"\u0070assword_hash":"s3cret"}"#.into());

        // Assert
        assert_eq!(shown, "{}");
    }

    #[test]
    fn removes_a_hidden_field_from_json_kept_in_a_string() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let shown = hidden.cell(r#"{"raw":"{\"password_hash\":\"s3cret\"}"}"#.into());

        // Assert
        assert!(!shown.contains("s3cret"), "{shown}");
    }

    #[test]
    fn withholds_text_that_names_a_hidden_column() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let shown = hidden.cell("[password_hash, s3cret]".into());

        // Assert
        assert_eq!(shown, HIDDEN);
    }

    #[test]
    fn leaves_other_text_as_it_is() {
        // Arrange
        let hidden = hidden(&["*.password_hash"]);

        // Act
        let shown = hidden.cell("{1,2}".into());

        // Assert
        assert_eq!(shown, "{1,2}");
    }
}
