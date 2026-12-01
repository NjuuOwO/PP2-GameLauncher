//! serde helpers to stay compatible with the JSON written by Newtonsoft.Json in the C# launcher
//! (null strings, numbers sent as strings and vice versa, byte[] as base64).

use serde::{Deserialize, Deserializer};

/// `null` -> `""`
pub fn nstr<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

/// Accepts a string or any JSON scalar and returns it as a string.
pub fn any_str<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s,
        other => other.to_string(),
    })
}

/// Accepts a number or a numeric string, falls back to 0.
pub fn any_i64<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::Number(n) => n.as_i64().unwrap_or(0),
        serde_json::Value::String(s) => s.trim().parse().unwrap_or(0),
        _ => 0,
    })
}

/// `null` -> empty vec
pub fn nvec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Vec<T>, D::Error> {
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

/// Newtonsoft serialises `byte[]` as a base64 string.
pub fn b64_bytes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    use base64::Engine;
    let s = Option::<String>::deserialize(d)?.unwrap_or_default();
    Ok(base64::engine::general_purpose::STANDARD.decode(s.trim()).unwrap_or_default())
}

/// Like `any_str` but for lists of mixed values (`List<object>` in C#).
pub fn str_vec<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let v = Option::<Vec<serde_json::Value>>::deserialize(d)?.unwrap_or_default();
    Ok(v.into_iter()
        .filter_map(|x| match x {
            serde_json::Value::String(s) => Some(s),
            serde_json::Value::Null => None,
            other => Some(other.to_string()),
        })
        .collect())
}

/// Pretty JSON with 2-space indentation (same layout as `Formatting.Indented`).
pub fn to_pretty<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| "{}".into())
}
