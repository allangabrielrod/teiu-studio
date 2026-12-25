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

fn literal(value: &CqlValue) -> String {
    match value {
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
                .map(|(name, value)| format!("{name}: {}", optional(value.as_ref())));
            format!("{{{}}}", joined(fields))
        }
        CqlValue::Tuple(items) => {
            format!("({})", joined(items.iter().map(|v| optional(v.as_ref()))))
        }
        other => other.to_string(),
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
    use scylla::value::{CqlDecimal, CqlVarint};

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
}
