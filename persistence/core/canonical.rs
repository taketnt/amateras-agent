//! Compact sorted JSON for stored payloads, receipts and admission digests.
//! JSON values already exclude non-finite numbers and invalid Unicode.
use super::errors::AuthorityRefusal;
use serde_json::Value;
use std::fmt::Write;

/// Keep the serializer's shortest round-tripping digits, but use Python's
/// fixed/scientific thresholds, explicit exponent sign and two-digit minimum.
fn write_float(out: &mut String, repr: &str) {
    let unsigned = if let Some(s) = repr.strip_prefix('-') {
        out.push('-');
        s
    } else {
        repr
    };
    let (mantissa, exponent) = unsigned.split_once('e').map_or((unsigned, 0), |(m, e)| {
        (m, e.parse::<i32>().expect("JSON exponent"))
    });
    let point = mantissa.find('.').unwrap_or(mantissa.len());
    let digits = mantissa.replace('.', "");
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        out.push_str("0.0");
        return;
    }
    let exponent = exponent + point as i32 - (digits.len() - significant.len()) as i32 - 1;
    let digits = significant.trim_end_matches('0');
    if !(-4..16).contains(&exponent) {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        write!(out, "e{exponent:+03}").unwrap();
    } else if exponent < 0 {
        out.push_str("0.");
        out.push_str(&"0".repeat((-exponent - 1) as usize));
        out.push_str(digits);
    } else {
        let point = exponent as usize + 1;
        if point < digits.len() {
            out.push_str(&digits[..point]);
            out.push('.');
            out.push_str(&digits[point..]);
        } else {
            out.push_str(digits);
            out.push_str(&"0".repeat(point - digits.len()));
            out.push_str(".0");
        }
    }
}

fn encode(out: &mut String, value: &Value) {
    match value {
        Value::Object(map) => {
            out.push('{');
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_unstable_by_key(|(k, _)| *k);
            for (i, (key, child)) in entries.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).expect("valid JSON string"));
                out.push(':');
                encode(out, child);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, child) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                encode(out, child);
            }
            out.push(']');
        }
        Value::Number(n) if n.is_f64() => write_float(out, &n.to_string()),
        _ => out.push_str(&value.to_string()),
    }
}

pub fn canonical_dumps(value: &Value) -> String {
    let mut out = String::new();
    encode(&mut out, value);
    out
}

pub fn canonical_json(value: &Value) -> Result<String, AuthorityRefusal> {
    if !value.is_object() {
        return Err(AuthorityRefusal::new("invalid_params"));
    }
    Ok(canonical_dumps(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn object_only_sorted_recursively_and_utf8() {
        let v = json!({"z":"日本語\n", "a": [{"β":true, "a":null}]});
        assert_eq!(
            canonical_json(&v).unwrap(),
            r#"{"a":[{"a":null,"β":true}],"z":"日本語\n"}"#
        );
        assert!(canonical_json(&json!([{}])).is_err());
        assert_eq!(canonical_dumps(&json!([{}])), "[{}]");
    }

    #[test]
    fn python_float_notation_is_digest_stable() {
        assert_eq!(
            canonical_dumps(&json!([
                -0.0, 0, 2.0, 1e-4, 1e-5, 1e15, 1e16, -1.234e-7, 5e-324, 1.25
            ])),
            "[-0.0,0,2.0,0.0001,1e-05,1000000000000000.0,1e+16,-1.234e-07,5e-324,1.25]"
        );
    }
}
