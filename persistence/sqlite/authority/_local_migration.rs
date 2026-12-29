use super::{
    _binding_history::{history_binding, rule},
    _local::idle,
    bindings::{meta, refusal, sql},
};
use crate::{
    persistence::{
        authority::{
            bindings::*,
            vocabulary::{OwnerRule, LEGACY_LOCAL_SOURCES},
        },
        core::identity::SessionId,
        sqlite::conversation::_store::{
            local::POLICY_PREFIX, model_config::compression_tip_on, sessions::get_session,
        },
    },
    session_rules::legacy_local as legacy,
};
use rusqlite::{params, Connection, Transaction};
use serde_json::json;

pub const LEGACY_PREFIX: &str = "gateway.local_legacy.v1:";
pub fn bind_legacy_target(
    tx: &Transaction<'_>,
    b: &NewSessionBinding,
    owner: Option<&OwnerRule>,
) -> BindingResult<()> {
    let id = &b.session_id.0;
    if b.legacy_session_id.as_ref() != Some(id) {
        return Err(refusal("storage_unavailable"));
    }
    let row = get_session(tx, id)
        .map_err(sql)?
        .ok_or_else(|| refusal("not_found"))?;
    let policy = owner.map(rule);
    legacy::validate_legacy_row(&b.profile_id, &row, Some(&b.principal_id), policy.as_ref())
        .map_err(refusal)?;
    if history_binding(tx, id)?
        .is_some_and(|v| !legacy::binding_names(&v, &b.principal_id, policy.as_ref()))
    {
        return Err(refusal("permission_denied"));
    }
    if compression_tip_on(tx, id).map_err(sql)? != *id {
        return Err(refusal("admission_conflict"));
    }
    if !idle(tx, id)? {
        return Err(refusal("runtime_coordination_required"));
    }
    let key = format!("{LEGACY_PREFIX}{id}");
    if meta(tx, &key)?.is_some() {
        return Err(refusal("storage_unavailable"));
    }
    let source = if legacy::client_history_row(&row, policy.as_ref()) {
        "desktop"
    } else {
        row["source"].as_str().ok_or_else(|| refusal("not_found"))?
    };
    tx.execute("UPDATE sessions SET source=?,session_key=?,chat_id=?,user_id=?,chat_type='dm',origin_json=? WHERE id=?",
        params![source,b.route,id,b.principal_id,json!(b.entry.get("origin")).to_string(),id]).map_err(sql)?;
    let mark = json!({"session_id":id,"profile_id":b.profile_id,"principal_id":b.principal_id,"legacy_session_id":id});
    tx.execute(
        "INSERT INTO state_meta(key,value) VALUES(?,?)",
        params![key, mark.to_string()],
    )
    .map_err(sql)?;
    Ok(())
}
pub fn legacy_adoption_scan(
    db: &Connection,
    owner: &OwnerRule,
) -> BindingResult<LegacyAdoptionScan> {
    let policy = rule(owner);
    let refused = legacy::not_client_labels(&policy);
    let mut q=db.prepare("SELECT id,source,COALESCE(session_key,'')='' AND COALESCE(chat_id,'')='' AND COALESCE(origin_json,'')=''
        FROM sessions WHERE source IS NOT NULL ORDER BY started_at,id").map_err(sql)?;
    let mut rows = q.query([]).map_err(sql)?;
    let mut session_ids = Vec::new();
    while let Some(r) = rows.next().map_err(sql)? {
        let source: String = r.get(1).map_err(sql)?;
        if LEGACY_LOCAL_SOURCES.contains(&source.as_str())
            || (r.get::<_, bool>(2).map_err(sql)? && !refused.contains(source.as_str()))
        {
            session_ids.push(SessionId(r.get(0).map_err(sql)?));
        }
    }
    let mut q = db
        .prepare("SELECT key FROM state_meta WHERE key GLOB ? OR key GLOB ?")
        .map_err(sql)?;
    let keys = q
        .query_map(
            [format!("{POLICY_PREFIX}*"), format!("{LEGACY_PREFIX}*")],
            |r| r.get::<_, String>(0),
        )
        .map_err(sql)?;
    let mut marked = std::collections::HashSet::new();
    for k in keys {
        let k = k.map_err(sql)?;
        if let Some(id) = k
            .strip_prefix(POLICY_PREFIX)
            .or_else(|| k.strip_prefix(LEGACY_PREFIX))
        {
            marked.insert(id.to_owned());
        }
    }
    Ok(LegacyAdoptionScan {
        session_ids,
        marked,
    })
}
