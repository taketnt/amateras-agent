use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
pub const LEGACY_PREFIX: &str = "gateway.local_legacy.v1:";
pub fn legacy_lineage_root<'a>(
    db: &Connection,
    receipt: &'a Value,
) -> Result<&'a str, &'static str> {
    let invalid = "storage_unavailable";
    let root = receipt["session_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(invalid)?;
    if let Some(legacy) = receipt.get("legacy_session_id") {
        if legacy != root {
            return Err(invalid);
        }
        let expected = json!({"session_id":root,"profile_id":receipt["profile_id"].as_str().ok_or(invalid)?,"principal_id":receipt["principal_id"].as_str().ok_or(invalid)?,"legacy_session_id":root});
        let saved: Option<String> = db
            .query_row(
                "SELECT value FROM state_meta WHERE key=?",
                [format!("{LEGACY_PREFIX}{root}")],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| invalid)?;
        if serde_json::from_str::<Value>(&saved.ok_or(invalid)?).map_err(|_| invalid)? != expected {
            return Err(invalid);
        }
    }
    Ok(root)
}
