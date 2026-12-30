//! Preserve decimal integer semantics for MCP limits without changing XPath
//! doubles, request IDs, or the JSON representation used by the worker.
use serde_json::{Value, value::RawValue};
use std::collections::BTreeMap;

const LIMITS: [&str; 3] = ["page_size", "max_depth", "max_entries"];

pub fn decode(bytes: &[u8]) -> serde_json::Result<Value> {
    let parsed = serde_json::from_slice::<Value>(bytes);
    if let Ok(frame) = &parsed {
        let args = &frame["params"]["arguments"];
        if !LIMITS.iter().any(|key| args[key].is_f64()) {
            return parsed;
        }
    }
    // Decimal tokens can round to integers, underflow, or overflow f64.
    // Revisit only the envelopes leading to these three arguments.
    decode_limits(bytes, &["params", "arguments"]).or(parsed)
}

fn decode_limits(bytes: &[u8], path: &[&str]) -> serde_json::Result<Value> {
    let fields: BTreeMap<String, &RawValue> = serde_json::from_slice(bytes)?;
    let mut object = serde_json::Map::new();
    for (name, raw) in fields {
        let token = raw.get();
        let value = match path {
            [key, rest @ ..] if name == *key => decode_limits(token.as_bytes(), rest)?,
            [] if LIMITS.contains(&name.as_str()) => {
                // Invalid values stay present so the tool reports an input error.
                integer(token).map(Value::from).unwrap_or(Value::Null)
            }
            _ => serde_json::from_str(token)?,
        };
        object.insert(name, value);
    }
    Ok(Value::Object(object))
}

/// Input is a complete JSON token validated by RawValue. Strip decimal
/// trailing zeros before shifting. Never expand an exponent into a string.
fn integer(token: &str) -> Option<u64> {
    let negative = token.starts_with('-');
    let unsigned = token.strip_prefix('-').unwrap_or(token);
    if !unsigned.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let fraction = mantissa.split_once('.').map_or(0, |(_, tail)| tail.len());
    let digits = mantissa.replace('.', "");
    let significant = digits.trim_end_matches('0');
    if significant.is_empty() {
        return Some(0);
    }
    if negative {
        return None;
    }
    let zeros = digits.len() - significant.len();
    let scale = exponent
        .parse::<i64>()
        .ok()?
        .checked_sub(fraction as i64)?
        .checked_add(zeros as i64)?;
    let factor = 10u64.checked_pow(scale.try_into().ok()?)?;
    significant.parse::<u64>().ok()?.checked_mul(factor)
}

#[test]
fn large_exponents_stay_bounded() {
    for token in ["0", "-0.00e+999999999999999999999", "0e-500"] {
        assert_eq!(integer(token), Some(0));
    }
    for token in [
        "1e999999999999999999999",
        "1e-500",
        "10e9223372036854775807",
        "-0.01",
        "true",
        "\"1\"",
    ] {
        assert_eq!(integer(token), None);
    }
    assert_eq!(integer("1000000000000000000000000e-24"), Some(1));
}
