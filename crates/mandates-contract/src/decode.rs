//! Strict JSON input for the generated wire types. Reject duplicate keys before
//! map construction, including inside a nested map of resource amounts.
use crate::Error;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, DeserializeOwned, MapAccess, SeqAccess, Visitor},
};
use serde_json::Value;
use std::fmt;

/// Decode a bounded JSON document. The host chooses the bound before reading
/// the request. Shape validation does not establish the sender's authority.
pub fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8], max_bytes: usize) -> Result<T, Error> {
    decode_detailed(bytes, max_bytes).map_err(|failure| failure.error)
}

/// Diagnostic for trusted host tooling. Paths and reasons may include input
/// data. Return only [Self::error] across an untrusted boundary.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{path}: {reason}")]
pub struct DecodeError {
    /// Stable v1 rejection code.
    pub error: Error,
    /// Field or enclosing container, rooted at `$`.
    pub path: String,
    /// Parser or validation detail, including location when available.
    pub reason: String,
}

impl DecodeError {
    fn invalid(path: String, reason: impl ToString) -> Self {
        Self {
            error: Error::Invalid,
            path,
            reason: reason.to_string(),
        }
    }

    fn tracked(failure: serde_path_to_error::Error<serde_json::Error>) -> Self {
        let path = failure.path().to_string();
        let path = match path.as_str() {
            "." | "" => "$".to_owned(),
            p if p.starts_with('[') => format!("${p}"),
            p => format!("$.{p}"),
        };
        Self::invalid(path, failure.into_inner())
    }
}

/// Perform the same strict checks as [decode] with field-level diagnostics.
/// Missing members are reported on their containing object.
pub fn decode_detailed<T: DeserializeOwned + Serialize>(
    bytes: &[u8],
    max_bytes: usize,
) -> Result<T, DecodeError> {
    if bytes.len() > max_bytes {
        return Err(DecodeError {
            error: Error::Limit,
            path: "$".into(),
            reason: format!("input exceeds {max_bytes} bytes"),
        });
    }
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    let Strict(input) =
        serde_path_to_error::deserialize(&mut parser).map_err(DecodeError::tracked)?;
    parser
        .end()
        .map_err(|e| DecodeError::invalid("$".into(), e))?;
    let decoded: T =
        serde_path_to_error::deserialize(input.clone()).map_err(DecodeError::tracked)?;
    // Serde also accepts positional arrays for structs. The wire format requires names.
    let encoded =
        serde_json::to_value(&decoded).map_err(|e| DecodeError::invalid("$".into(), e))?;
    let mut path = String::from("$");
    if !same_shape(&input, &encoded, &mut path) {
        return Err(DecodeError::invalid(
            path,
            "unexpected JSON shape for this field",
        ));
    }
    Ok(decoded)
}

fn same_shape(input: &Value, encoded: &Value, path: &mut String) -> bool {
    use std::fmt::Write;
    let base = path.len();
    let valid = match (input, encoded) {
        (Value::Object(a), Value::Object(b)) => a.iter().all(|(key, value)| {
            path.truncate(base);
            path.push('.');
            path.push_str(key);
            b.get(key)
                .is_some_and(|other| same_shape(value, other, path))
        }),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).enumerate().all(|(i, (x, y))| {
                    path.truncate(base);
                    let _ = write!(path, "[{i}]");
                    same_shape(x, y, path)
                })
        }
        // Set elements may have been reordered.
        (Value::String(_), Value::String(_))
        | (Value::Number(_), Value::Number(_))
        | (Value::Bool(_), Value::Bool(_))
        | (Value::Null, Value::Null) => true,
        _ => false,
    };
    if valid {
        path.truncate(base);
    }
    valid
}

struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Json).map(Strict)
    }
}

struct Json;
impl<'de> Visitor<'de> for Json {
    type Value = Value;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value with unique keys and integer numbers")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Value, M::Error> {
        let mut fields = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if fields.contains_key(&key) {
                return Err(de::Error::custom(format!("duplicate member {key:?}")));
            }
            fields.insert(key, map.next_value::<Strict>()?.0);
        }
        Ok(Value::Object(fields))
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut seq: S) -> Result<Value, S::Error> {
        let mut values = Vec::new();
        while let Some(Strict(value)) = seq.next_element()? {
            values.push(value);
        }
        Ok(Value::Array(values))
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
}
