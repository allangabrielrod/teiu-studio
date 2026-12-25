//! SQL Server's values as text, written as its own tools write them.

use mssql_tds::datatypes::column_values::{ColumnValues, SqlTime};

/// Days from 0001-01-01 to 1900-01-01, where `datetime` counts from.
const TO_1900: i64 = 693_595;

/// The year, month and day of a count of days since 0001-01-01.
fn date(days: i64) -> String {
    // Howard Hinnant's `civil_from_days`, with years starting in March.
    let z = days + 306;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A time of day given in units of 100 ns, with `scale` decimals.
fn clock(ticks: u64, scale: u8) -> String {
    let seconds = ticks / 10_000_000;
    let mut text = format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    );
    if scale > 0 {
        let fraction = format!("{:07}", ticks % 10_000_000);
        text.push('.');
        text.push_str(&fraction[..usize::from(scale.min(7))]);
    }
    text
}

/// The crate calls them nanoseconds, but they are the wire's 100 ns units.
fn time(value: &SqlTime) -> String {
    clock(value.time_nanoseconds, value.scale)
}

fn money(units: i64) -> String {
    let sign = if units < 0 { "-" } else { "" };
    let units = units.unsigned_abs();
    format!("{sign}{}.{:04}", units / 10_000, units % 10_000)
}

fn hex(bytes: &[u8], at_most: usize) -> String {
    let mut text = String::from("0x");
    for byte in bytes.iter().take(at_most) {
        text.push_str(&format!("{byte:02X}"));
    }
    text
}

/// A value as text, or `None` for NULL. Binary data is shown in hexadecimal, at
/// most `bytes` of it.
pub fn text(value: &ColumnValues, bytes: usize) -> Option<String> {
    const DAY: u64 = 864_000_000_000;
    Some(match value {
        ColumnValues::Null => return None,
        ColumnValues::TinyInt(v) => v.to_string(),
        ColumnValues::SmallInt(v) => v.to_string(),
        ColumnValues::Int(v) => v.to_string(),
        ColumnValues::BigInt(v) => v.to_string(),
        ColumnValues::Real(v) => v.to_string(),
        ColumnValues::Float(v) => v.to_string(),
        ColumnValues::Decimal(v) | ColumnValues::Numeric(v) => v.to_string(),
        ColumnValues::Bit(v) => u8::from(*v).to_string(),
        ColumnValues::String(v) => v.to_utf8_string(),
        ColumnValues::DateTime(v) => {
            // Ticks of 1/300 s, shown in the milliseconds SQL Server shows.
            let millis = (u64::from(v.time) * 10 + 1) / 3;
            format!(
                "{} {}",
                date(TO_1900 + i64::from(v.days)),
                clock(millis * 10_000, 3)
            )
        }
        ColumnValues::SmallDateTime(v) => format!(
            "{} {}",
            date(TO_1900 + i64::from(v.days)),
            clock(u64::from(v.time) * 600_000_000, 0)
        ),
        ColumnValues::Date(v) => date(v.get_days().into()),
        ColumnValues::Time(v) => time(v),
        ColumnValues::DateTime2(v) => format!("{} {}", date(v.days.into()), time(&v.time)),
        ColumnValues::DateTimeOffset(v) => {
            // The wire holds UTC; the value is shown in its own offset.
            let offset = i64::from(v.offset) * 600_000_000;
            let local = i64::from(v.datetime2.days) * DAY as i64
                + v.datetime2.time.time_nanoseconds as i64
                + offset;
            let sign = if v.offset < 0 { '-' } else { '+' };
            let minutes = v.offset.unsigned_abs();
            format!(
                "{} {} {sign}{:02}:{:02}",
                date(local.div_euclid(DAY as i64)),
                clock(local.rem_euclid(DAY as i64) as u64, v.datetime2.time.scale),
                minutes / 60,
                minutes % 60
            )
        }
        ColumnValues::SmallMoney(v) => money(v.int_val.into()),
        ColumnValues::Money(v) => {
            money((i64::from(v.msb_part) << 32) | i64::from(v.lsb_part as u32))
        }
        ColumnValues::Bytes(v) => hex(v, bytes),
        ColumnValues::Xml(v) => v.as_string(),
        ColumnValues::Uuid(v) => v.to_string().to_uppercase(),
        ColumnValues::Json(v) => String::from_utf8_lossy(&v.bytes).into_owned(),
        ColumnValues::Vector(v) => match v.as_f32() {
            Some(values) => format!("{values:?}"),
            None => format!("{v:?}"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_the_day_datetime_counts_from() {
        // Act
        let day = date(TO_1900);

        // Assert
        assert_eq!(day, "1900-01-01");
    }

    #[test]
    fn writes_a_leap_day() {
        // Act
        let day = date(738_944);

        // Assert
        assert_eq!(day, "2024-02-29");
    }

    #[test]
    fn keeps_the_sign_of_money_under_one() {
        // Act
        let text = money(-500);

        // Assert
        assert_eq!(text, "-0.0500");
    }
}
