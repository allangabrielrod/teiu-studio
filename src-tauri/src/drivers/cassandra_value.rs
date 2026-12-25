//! CQL values as the text the grid shows.

use scylla::value::CqlValue;

/// A value of its own in a cell. Text is shown as it is; inside a collection it
/// is written as CQL writes it.
pub(super) fn cell(value: &CqlValue) -> String {
    match value {
        CqlValue::Ascii(text) | CqlValue::Text(text) => text.clone(),
        CqlValue::Inet(address) => address.to_string(),
        // The driver writes these as literals, between quotes.
        CqlValue::Date(_) | CqlValue::Time(_) | CqlValue::Timestamp(_) => {
            value.to_string().trim_matches('\'').to_owned()
        }
        other => literal(other),
    }
}

/// A value as a CQL literal that the server reads back as the same value.
pub(super) fn literal(value: &CqlValue) -> String {
    match value {
        // The driver writes these as CQL does not read them.
        CqlValue::Float(n) if !n.is_finite() => infinite(f64::from(*n)),
        CqlValue::Double(n) if !n.is_finite() => infinite(*n),
        // All the parts of a duration share one sign, written once.
        CqlValue::Duration(d) => {
            let negative = d.months < 0 || d.days < 0 || d.nanoseconds < 0;
            format!(
                "{}{}mo{}d{}ns",
                if negative { "-" } else { "" },
                d.months.unsigned_abs(),
                d.days.unsigned_abs(),
                d.nanoseconds.unsigned_abs()
            )
        }
        // Outside the years of four digits, the server takes only the number.
        CqlValue::Date(date) if !four_digit_year(&value.to_string()) => date.0.to_string(),
        CqlValue::Timestamp(time) if !four_digit_year(&value.to_string()) => time.0.to_string(),
        CqlValue::Decimal(decimal) => {
            let (bytes, scale) = decimal.as_signed_be_bytes_slice_and_exponent();
            scaled(integer(bytes), scale)
        }
        CqlValue::Varint(number) => integer(number.as_signed_bytes_be_slice()),
        CqlValue::Empty => String::new(),
        CqlValue::List(items) | CqlValue::Vector(items) => {
            format!("[{}]", joined(items.iter().map(literal)))
        }
        CqlValue::Set(items) => format!("{{{}}}", joined(items.iter().map(literal))),
        CqlValue::Map(pairs) => {
            let pairs = pairs
                .iter()
                .map(|(k, v)| format!("{}: {}", literal(k), literal(v)));
            format!("{{{}}}", joined(pairs))
        }
        CqlValue::UserDefinedType { fields, .. } => {
            let fields = fields
                .iter()
                .map(|(name, value)| format!("{}: {}", field(name), optional(value.as_ref())));
            format!("{{{}}}", joined(fields))
        }
        CqlValue::Tuple(items) => {
            format!("({})", joined(items.iter().map(|v| optional(v.as_ref()))))
        }
        other => other.to_string(),
    }
}

/// Whether a date the driver wrote, `'2026-12-22…'`, starts with a plain year.
fn four_digit_year(written: &str) -> bool {
    written
        .get(1..6)
        .is_some_and(|y| y.ends_with('-') && y[..4].bytes().all(|b| b.is_ascii_digit()))
}

fn infinite(number: f64) -> String {
    match number {
        n if n.is_nan() => "NaN",
        n if n > 0.0 => "Infinity",
        _ => "-Infinity",
    }
    .to_owned()
}

/// A field name of a user type, quoted only when it has to be.
fn field(name: &str) -> String {
    let plain = name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if plain {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

fn optional(value: Option<&CqlValue>) -> String {
    value.map_or_else(|| "null".to_owned(), literal)
}

fn joined(parts: impl Iterator<Item = String>) -> String {
    parts.collect::<Vec<_>>().join(", ")
}

/// A two's complement big-endian integer of any size, in decimal.
fn integer(bytes: &[u8]) -> String {
    let negative = bytes.first().is_some_and(|b| b & 0x80 != 0);
    let mut magnitude = bytes.to_vec();
    if negative {
        let mut carry = true;
        for byte in magnitude.iter_mut().rev() {
            (*byte, carry) = (!*byte).overflowing_add(u8::from(carry));
        }
    }
    let mut digits = Vec::new();
    while magnitude.iter().any(|&b| b != 0) {
        let mut remainder = 0u32;
        for byte in &mut magnitude {
            let current = remainder * 256 + u32::from(*byte);
            *byte = (current / 10) as u8;
            remainder = current % 10;
        }
        digits.push(char::from(b'0' + remainder as u8));
    }
    if digits.is_empty() {
        return "0".to_owned();
    }
    if negative {
        digits.push('-');
    }
    digits.iter().rev().collect()
}

/// `unscaled` × 10^-`scale`.
fn scaled(unscaled: String, scale: i32) -> String {
    let (sign, digits) = match unscaled.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", unscaled.as_str()),
    };
    // A scale the server could send but no one could read in full.
    if !(0..=1000).contains(&scale) {
        return format!("{unscaled}E{}", -i64::from(scale));
    }
    let scale = scale as usize;
    if scale == 0 {
        return unscaled;
    }
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    format!("{sign}{whole}.{fraction}")
}

#[cfg(test)]
mod tests {
    use scylla::value::{CqlDecimal, CqlDuration, CqlVarint};

    use super::*;

    #[test]
    fn writes_a_negative_decimal_with_its_scale() {
        // Arrange
        let value = CqlValue::Decimal(CqlDecimal::from_signed_be_bytes_and_exponent(vec![0xfb], 2));

        // Act
        let text = cell(&value);

        // Assert
        assert_eq!(text, "-0.05");
    }

    #[test]
    fn writes_a_varint_larger_than_64_bits() {
        // Arrange
        let mut bytes = vec![1];
        bytes.extend([0; 8]);
        let value = CqlValue::Varint(CqlVarint::from_signed_bytes_be(bytes));

        // Act
        let text = cell(&value);

        // Assert
        assert_eq!(text, "18446744073709551616");
    }

    #[test]
    fn quotes_text_inside_a_list_only() {
        // Arrange
        let value = CqlValue::List(vec![CqlValue::Text("it's".into())]);

        // Act
        let text = cell(&value);

        // Assert
        assert_eq!(text, "['it''s']");
    }

    #[test]
    fn writes_a_negative_duration_with_one_sign() {
        // Arrange
        let value = CqlValue::Duration(CqlDuration {
            months: -1,
            days: -2,
            nanoseconds: -3,
        });

        // Act
        let text = literal(&value);

        // Assert
        assert_eq!(text, "-1mo2d3ns");
    }

    #[test]
    fn writes_infinity_as_cql_names_it() {
        // Act
        let text = literal(&CqlValue::Double(f64::NEG_INFINITY));

        // Assert
        assert_eq!(text, "-Infinity");
    }
}
