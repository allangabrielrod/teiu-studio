//! Writes the values the Oracle driver returns as text.

use std::fmt::Write as _;

use oracledb::{
    JsonValue, Metadata, OracleIntervalDS, OracleIntervalYM, OracleTimestamp, Row, Vector,
    VectorData,
};

pub(super) fn type_of(column: &Metadata) -> &str {
    column.db_type().name().trim_start_matches("DB_TYPE_")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02X}");
        out
    })
}

fn timestamp(value: OracleTimestamp) -> String {
    value.to_string().replace('T', " ")
}

fn vector(value: &Vector) -> String {
    fn list<T: std::fmt::Display>(values: &[T]) -> String {
        let values: Vec<String> = values.iter().map(ToString::to_string).collect();
        format!("[{}]", values.join(","))
    }
    match value {
        Vector::Dense(VectorData::Float32(v)) => list(v),
        Vector::Dense(VectorData::Float64(v)) => list(v),
        Vector::Dense(VectorData::Int8(v)) => list(v),
        Vector::Dense(VectorData::Binary(v)) => list(v),
        Vector::Sparse(_) => "<VECTOR>".to_owned(),
    }
}

fn json(value: &JsonValue) -> serde_json::Value {
    use serde_json::Value;
    match value {
        JsonValue::Null => Value::Null,
        JsonValue::Boolean(v) => Value::Bool(*v),
        JsonValue::String(v) => Value::String(v.clone()),
        // Kept as written, since a number may not fit in a float.
        JsonValue::Number(v) => {
            serde_json::from_str(&v.to_string()).unwrap_or_else(|_| Value::String(v.to_string()))
        }
        JsonValue::BinaryDouble(v) => Value::from(*v),
        JsonValue::BinaryFloat(v) => Value::from(f64::from(*v)),
        JsonValue::JsonArray(v) => Value::Array(v.iter().map(json).collect()),
        JsonValue::JsonObject(v) => {
            Value::Object(v.iter().map(|(k, v)| (k.clone(), json(v))).collect())
        }
        JsonValue::Raw(v) | JsonValue::JsonId(v) => Value::String(hex(v)),
        JsonValue::Timestamp(v) => Value::String(timestamp(*v)),
        JsonValue::IntervalDS(v) => Value::String(v.to_string()),
        JsonValue::IntervalYM(v) => Value::String(v.to_string()),
        JsonValue::Vector(v) => Value::String(vector(v)),
    }
}

/// The value of column `at` of a row, `None` for `NULL`. One of a type that
/// cannot be read is shown by the name of its type.
pub(super) fn text(row: &Row, at: usize, column: &Metadata) -> Option<String> {
    let kind = type_of(column);
    macro_rules! read {
        ($type:ty, $write:expr) => {
            row.get::<Option<$type>>(at).map(|value| value.map($write))
        };
    }
    let value = match kind {
        "NUMBER" | "BINARY_INTEGER" | "CHAR" | "NCHAR" | "VARCHAR" | "NVARCHAR" | "LONG"
        | "LONG_NVARCHAR" | "CLOB" | "NCLOB" | "ROWID" | "UROWID" | "XMLTYPE" | "VARCHAR2"
        | "NVARCHAR2" => read!(String, |v| v),
        "RAW" | "LONG_RAW" | "BLOB" | "LONG RAW" => read!(Vec<u8>, |v| hex(&v)),
        "DATE"
        | "TIMESTAMP"
        | "TIMESTAMP_TZ"
        | "TIMESTAMP_LTZ"
        | "TIMESTAMP WITH TIME ZONE"
        | "TIMESTAMP WITH LOCAL TIME ZONE" => read!(OracleTimestamp, timestamp),
        "BINARY_DOUBLE" => read!(f64, |v| v.to_string()),
        "BINARY_FLOAT" => read!(f32, |v| v.to_string()),
        "BOOLEAN" => read!(bool, |v| v.to_string().to_uppercase()),
        "INTERVAL_DS" | "INTERVAL DAY TO SECOND" => read!(OracleIntervalDS, |v| v.to_string()),
        "INTERVAL_YM" | "INTERVAL YEAR TO MONTH" => read!(OracleIntervalYM, |v| v.to_string()),
        "JSON" => read!(JsonValue, |v| json(&v).to_string()),
        "VECTOR" => read!(Vector, |v| vector(&v)),
        _ => return Some(format!("<{}>", kind)),
    };
    value.unwrap_or_else(|_| Some(format!("<{}>", kind)))
}
