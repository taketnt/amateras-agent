use crate::session_rules::state_compat::{self as compat, CompatVerdict, StateRelease};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use std::collections::BTreeSet;

pub struct StateFacts {
    pub declared: BTreeSet<String>,
    pub schema_version: Option<i64>,
    pub writer_raw: Option<Vec<u8>>,
    pub runtime_epoch: Option<i64>,
}

pub fn running_release() -> StateRelease {
    // Only declare implemented features of the native Amateras schema.
    compat::release_for(3, BTreeSet::new())
}

pub fn read_state_compat_facts(db: &Connection) -> rusqlite::Result<StateFacts> {
    let mut query = db.prepare("SELECT lower(name) FROM sqlite_master WHERE type='table'")?;
    let tables = query
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<BTreeSet<_>>>()?;
    let mut declared = BTreeSet::new();
    let mut writer_raw = None;
    if tables.contains("state_meta") {
        let mut q = db.prepare("SELECT key FROM state_meta WHERE substr(key,1,length(?1))=?1")?;
        let keys = q
            .query_map([compat::FEATURE_MARKER_PREFIX], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        declared = compat::declared_features(keys.iter().map(String::as_str));
        writer_raw = db
            .query_row(
                "SELECT CAST(coalesce(value,'') AS BLOB) FROM state_meta WHERE key=?1",
                [compat::WRITER_KEY],
                |r| r.get(0),
            )
            .optional()?;
    }
    let schema_version = if tables.contains("schema_version") {
        db.query_row("SELECT max(version) FROM schema_version", [], |r| r.get(0))?
    } else {
        db.query_row("PRAGMA user_version", [], |r| r.get(0))?
    };
    let runtime_epoch = if tables.contains("runtime_epoch") {
        db.query_row(
            "SELECT epoch FROM runtime_epoch WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?
    } else {
        None
    };
    Ok(StateFacts {
        declared,
        schema_version,
        writer_raw,
        runtime_epoch,
    })
}

pub fn activate_for_running_build(tx: &Transaction<'_>) -> Result<CompatVerdict, String> {
    let target = running_release();
    let facts = read_state_compat_facts(tx).map_err(|e| e.to_string())?;
    let source = compat::parse_writer_record(facts.writer_raw.as_deref(), facts.schema_version);
    let verdict = compat::require_compatible(compat::assess_state_compatibility(
        &facts.declared,
        source.as_ref(),
        &target,
    ))
    .map_err(|_| compat::REFUSAL_REASON.to_owned())?;
    tx.execute("INSERT INTO state_meta(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE state_meta.value IS NOT excluded.value",params![compat::WRITER_KEY,target.to_record().to_string()]).map_err(|e|e.to_string())?;
    Ok(verdict)
}
