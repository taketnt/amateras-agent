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

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn legacy_root_requires_exact_owner_record() {
        let db = Connection::open_in_memory().unwrap();
        assert_eq!(
            legacy_lineage_root(&db, &json!({"session_id":"s"})),
            Ok("s")
        );
        db.execute_batch("CREATE TABLE state_meta(key PRIMARY KEY,value)")
            .unwrap();
        let mut receipt = json!({"session_id":"s","legacy_session_id":"s","profile_id":"p","principal_id":"owner"});
        assert_eq!(
            legacy_lineage_root(&db, &receipt),
            Err("storage_unavailable")
        );
        db.execute(
            "INSERT INTO state_meta VALUES(?,?)",
            [format!("{LEGACY_PREFIX}s"), receipt.to_string()],
        )
        .unwrap();
        assert_eq!(legacy_lineage_root(&db, &receipt), Ok("s"));
        receipt["principal_id"] = "other".into();
        assert_eq!(
            legacy_lineage_root(&db, &receipt),
            Err("storage_unavailable")
        );
        receipt["legacy_session_id"] = "other".into();
        assert_eq!(
            legacy_lineage_root(&db, &receipt),
            Err("storage_unavailable")
        );
    }
}
