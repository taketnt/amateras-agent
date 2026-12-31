//! Opaque v1 cursors. Always filter the owner's current rows before applying an anchor.
use crate::gateway::{
    hosted_room_attachments::{decode_content_base64, encode_content_base64},
    session_controls::{invalid, text, ControlResult},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
pub fn timestamp(row: &Value) -> f64 {
    row["last_active"]
        .as_f64()
        .filter(|n| *n != 0.)
        .or_else(|| row["started_at"].as_f64())
        .unwrap_or_default()
}
pub fn id(row: &Value) -> &str {
    row["id"].as_str().unwrap_or_default()
}
pub fn order(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        timestamp(b)
            .total_cmp(&timestamp(a))
            .then_with(|| id(b).cmp(id(a)))
    })
}
fn snapshot(project: &str, rows: &[Value]) -> String {
    let mut hash = Sha256::new();
    hash.update(format!("{project}\0{}", rows.len()));
    for row in rows {
        hash.update(format!("\0{}:{:?}", id(row), timestamp(row)))
    }
    format!("{:x}", hash.finalize())[..12].into()
}
fn encode(project: &str, row: &Value, stamp: &str) -> String {
    let v = json!({"v":1,"p":project,"id":id(row),"t":timestamp(row),"s":stamp});
    encode_content_base64(v.to_string().as_bytes())
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}
pub fn decode(raw: &str, project: &str) -> ControlResult<(f64, String)> {
    let token = raw.trim();
    if token.len() > 4096
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(invalid());
    }
    let mut data = token.replace('-', "+").replace('_', "/");
    while data.len() % 4 != 0 {
        data.push('=')
    }
    let bytes = decode_content_base64(&data).map_err(|_| invalid())?;
    let obj: Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if obj["v"] != 1 || obj["p"] != project || !obj["s"].is_string() {
        return Err(invalid());
    }
    Ok((
        obj["t"].as_f64().ok_or_else(invalid)?,
        text(&obj["id"])?.into(),
    ))
}
fn matches_ids(row: &Value, set: &BTreeSet<&str>) -> bool {
    [&row["id"], &row["_lineage_root_id"]]
        .into_iter()
        .chain(row["_lineage_ids"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .any(|k| set.contains(k))
}
pub struct Page<'a> {
    pub rows: &'a [Value],
    pub shelf: Vec<&'a Value>,
    pub next: Option<String>,
}
pub fn slice<'a>(
    project: &str,
    rows: &'a [Value],
    p: &Value,
    lanes: bool,
) -> ControlResult<Page<'a>> {
    let limit = if lanes {
        &p["limit"]
    } else {
        p.get("per_project_limit")
            .filter(|v| !v.is_null())
            .unwrap_or(&p["preview_limit"])
    };
    let limit = limit.as_i64().unwrap_or(25).clamp(1, 200) as usize;
    let cursor = p["cursor"]
        .as_str()
        .map(|c| decode(c, project))
        .transpose()?;
    let start = cursor.as_ref().map_or(0, |(ts, key)| {
        rows.partition_point(|r| (timestamp(r), id(r)) >= (*ts, key.as_str()))
    });
    let end = (start + limit).min(rows.len());
    let page = &rows[start..end];
    let next =
        (end < rows.len()).then(|| encode(project, &rows[end - 1], &snapshot(project, rows)));
    let pinned = p["pinned_ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let shelf = if cursor.is_some() {
        vec![]
    } else {
        rows[end..]
            .iter()
            .filter(|r| r["pinned"] == true || r["is_active"] == true || matches_ids(r, &pinned))
            .collect()
    };
    Ok(Page {
        rows: page,
        shelf,
        next,
    })
}
