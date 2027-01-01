use super::rules::coerce_epoch;
use serde_json::{json, Value};
pub fn parse_tool_calls(raw: &Value) -> Value {
    match raw.as_str() {
        Some(s) => serde_json::from_str(s).unwrap_or_else(|_| json!([])),
        None => raw.clone(),
    }
}
pub fn tool_calls_count(raw: &Value) -> usize {
    match raw {
        Value::Null => 0,
        Value::Array(a) => a.len(),
        _ => 1,
    }
}
pub fn tool_calls_len(raw: &Value, scalar: usize) -> usize {
    match parse_tool_calls(raw) {
        Value::Null | Value::Bool(false) => 0,
        Value::Array(a) => a.len(),
        Value::String(s) if s.is_empty() => 0,
        Value::Number(n) if n.as_f64() == Some(0.0) => 0,
        Value::Object(m) if m.is_empty() => 0,
        _ => scalar,
    }
}
pub fn summary_timestamp(
    following: Option<f64>,
    last: Option<f64>,
    offset: usize,
    preceding: Option<f64>,
) -> Option<f64> {
    [last, preceding]
        .into_iter()
        .flatten()
        .filter(|ts| following.is_none_or(|bound| *ts <= bound))
        .chain(following.map(|v| v - offset as f64 * 1e-6))
        .reduce(f64::max)
}
pub fn stamp_compaction_summary_timestamps(
    rows: &mut [Value],
    last: Option<f64>,
    cloned_after: Option<f64>,
) {
    let mut next = None;
    let mut following = vec![None; rows.len()];
    for (i, row) in rows.iter().enumerate().rev() {
        next = coerce_epoch(&row["timestamp"]).or(next);
        following[i] = next;
    }
    let unstamped =
        |v: &Value| v["_compressed_summary"] == true && coerce_epoch(&v["timestamp"]).is_none();
    let mut i = 0;
    let mut prev = None;
    while i < rows.len() {
        if !unstamped(&rows[i]) {
            prev = coerce_epoch(&rows[i]["timestamp"]).or(prev);
            i += 1;
            continue;
        }
        let start = i;
        while i < rows.len() && unstamped(&rows[i]) {
            i += 1;
        }
        let bound = following[start]
            .into_iter()
            .chain(cloned_after)
            .reduce(f64::min);
        for (j, row) in rows[start..i].iter_mut().enumerate() {
            if let Some(ts) = summary_timestamp(bound, last, i - start - j, prev) {
                row["timestamp"] = ts.into();
            }
        }
    }
}

crate::native::inputs::fields! {
    Msg {
        compressed_summary ["_compressed_summary"],
        timestamp,
    }
}

crate::native::inputs::required! {
    Row {
        expires_at,
        holder,
    }
}
