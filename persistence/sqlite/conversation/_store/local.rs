//! Local policy receipts and conversation segments.
use rusqlite::{Connection, OptionalExtension, Result, Transaction};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const POLICY_PREFIX: &str = "gateway.local_policy.v1:";
pub const API_BINDING_PREFIX: &str = "gateway.api.binding.v1.";
pub const API_DECLARED_PREFIX: &str = "gateway.api.conversation.v1.";
pub type Heads = HashMap<String, (String, Vec<String>)>;

fn receipt(db: &Connection, id: &str) -> Result<Value> {
    let raw: Option<String> = db
        .query_row(
            "SELECT value FROM state_meta WHERE key=?",
            [format!("{POLICY_PREFIX}{id}")],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}
pub fn local_lineage_owner(db: &Connection, sid: &str) -> Result<String> {
    let owner = db
        .query_row("SELECT chat_id FROM sessions WHERE id=?", [sid], |r| {
            r.get::<_, Option<String>>(0)
        })
        .optional()?
        .flatten();
    if let Some(owner) = owner.filter(|v| !v.is_empty() && v != sid) {
        if receipt(db, &owner)?["lineage"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|v| v == sid))
        {
            return Ok(owner);
        }
    }
    Ok(sid.to_owned())
}
fn distinct(ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    ids.into_iter().filter(|s| seen.insert(s.clone())).collect()
}
pub fn local_conversation_ids(db: &Connection, sid: &str) -> Result<Vec<String>> {
    let owner = local_lineage_owner(db, sid)?;
    let data = receipt(db, &owner)?;
    let Some(line) = data["lineage"].as_array() else {
        return Ok(vec![sid.into()]);
    };
    Ok(distinct(std::iter::once(owner).chain(
        line.iter().filter_map(Value::as_str).map(str::to_owned),
    )))
}
pub fn owned_lineage_ids(db: &Connection, sid: &str) -> Result<Vec<String>> {
    Ok(distinct(
        std::iter::once(sid.to_owned()).chain(local_conversation_ids(db, sid)?),
    ))
}
pub fn retire_local_receipts(tx: &Transaction<'_>, ids: &[String]) -> Result<usize> {
    let targets: HashSet<_> = ids
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    let mut keys: HashSet<String> = targets
        .iter()
        .map(|id| format!("{API_BINDING_PREFIX}{id}"))
        .collect();
    let mut q = tx.prepare("SELECT key,value FROM state_meta WHERE key GLOB ?1 OR key GLOB ?2")?;
    let mut rows = q.query([
        format!("{POLICY_PREFIX}*"),
        format!("{API_DECLARED_PREFIX}*"),
    ])?;
    while let Some(r) = rows.next()? {
        let (key, raw): (String, String) = (r.get(0)?, r.get(1)?);
        let matches = if key.starts_with(API_DECLARED_PREFIX) {
            targets.contains(raw.as_str())
        } else {
            let v: Value = serde_json::from_str(&raw).unwrap_or_default();
            v["entry"]["session_id"]
                .as_str()
                .is_some_and(|s| targets.contains(s))
        };
        if matches {
            keys.insert(key);
        }
    }
    let mut count = 0;
    for k in keys {
        count += tx.execute("DELETE FROM state_meta WHERE key=?", [k])?;
    }
    Ok(count)
}
pub fn local_lineage_index(db: &Connection) -> Result<(HashSet<String>, Heads)> {
    let mut superseded = HashSet::new();
    let mut heads = Heads::new();
    let mut stmt = db.prepare("SELECT value FROM state_meta WHERE key GLOB ?")?;
    let mut rows = stmt.query([format!("{POLICY_PREFIX}*")])?;
    let mut reset = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND end_reason='session_reset')",
    )?;
    while let Some(r) = rows.next()? {
        let Ok(v) = serde_json::from_str::<Value>(&r.get::<_, String>(0)?) else {
            continue;
        };
        let Some(owner) = v["session_id"].as_str() else {
            continue;
        };
        let Ok(line) = serde_json::from_value::<Vec<String>>(v["lineage"].clone()) else {
            continue;
        };
        if line.len() < 2 {
            continue;
        }
        let mut head = line[0].clone();
        for pair in line.windows(2) {
            if reset.query_row([&pair[0]], |r| r.get::<_, bool>(0))? {
                superseded.insert(head);
                head = pair[1].clone();
            }
        }
        heads.insert(head, (owner.into(), line));
    }
    Ok((superseded, heads))
}
pub fn exclude_superseded_segments(
    db: &Connection,
    clauses: &mut Vec<String>,
    params: &mut Vec<String>,
) -> Result<Heads> {
    let (old, heads) = local_lineage_index(db)?;
    if !old.is_empty() {
        let mut ids: Vec<_> = old.into_iter().collect();
        ids.sort();
        clauses.push("s.id NOT IN (SELECT value FROM json_each(?))".into());
        params.push(json!(ids).to_string());
    }
    Ok(heads)
}
pub fn annotate_local_lineages(sessions: &mut [Value], heads: &Heads) {
    for row in sessions {
        let root = row["_lineage_root_id"]
            .as_str()
            .or_else(|| row["id"].as_str());
        if let Some((_, ids)) = root.and_then(|r| heads.get(r)) {
            let existing = row["_lineage_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned);
            let merged = distinct(ids.iter().cloned().chain(existing));
            row["_lineage_ids"] = json!(merged);
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        session_id,
    }
    Row {
        lineage_ids ["_lineage_ids"],
        lineage_root_id ["_lineage_root_id"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        lineage,
    }
    Value {
        entry,
    }
}

crate::native::inputs::required! {
    Row {
        id,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Receipt {
        session_id,
    }
}

crate::native::inputs::assign! {
    Row {
        set_lineage_ids ["_lineage_ids"],
    }
}
