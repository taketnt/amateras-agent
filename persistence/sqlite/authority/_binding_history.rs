use super::bindings::{meta, refusal, sql};
use crate::{
    persistence::{
        authority::{bindings::BindingResult, vocabulary::OwnerRule},
        sqlite::conversation::_store::sessions::get_session,
    },
    session_rules::legacy_local as legacy,
};
use rusqlite::{params, Connection, Transaction};
use serde_json::{json, Value};
pub const BINDING_PREFIX: &str = "gateway.history_control.v1.";
pub(super) fn rule(r: &OwnerRule) -> legacy::OwnerRule {
    legacy::OwnerRule {
        host_subject: r.host_subject.clone(),
        messaging_labels: r.messaging_labels.clone(),
        login_providers: r.login_providers.clone(),
    }
}
pub fn history_binding(db: &Connection, id: &str) -> BindingResult<Option<String>> {
    meta(db, &format!("{BINDING_PREFIX}{id}"))
}
fn routed(row: &Value) -> bool {
    ["session_key", "chat_id", "origin_json"]
        .iter()
        .any(|k| row[*k].as_str().is_some_and(|s| !s.is_empty()))
}
pub fn authorize_history(
    db: &Connection,
    id: &str,
    profile: &str,
    subject: &str,
    may_create: bool,
    native: Option<bool>,
    owner: Option<&OwnerRule>,
) -> BindingResult<bool> {
    let Some(row) = get_session(db, id).map_err(sql)? else {
        return Ok(false);
    };
    if routed(&row) {
        return Ok(false);
    }
    let policy = owner.map(rule);
    let owner = policy.as_ref();
    if let Some(saved) = history_binding(db, id)? {
        return if legacy::binding_names(&saved, subject, owner) {
            Ok(true)
        } else {
            Err(refusal("permission_denied"))
        };
    }
    let stamped = row["user_id"].as_str().is_some_and(|s| !s.is_empty())
        && !legacy::legacy_account_label(&row, owner);
    let own = stamped && legacy::login_owned_by(&row, subject, owner);
    let profile_matches = row["profile_name"]
        .as_str()
        .is_none_or(|s| s.is_empty() || s == profile);
    if native == Some(false) && !(own && profile_matches) {
        return Err(refusal("permission_denied"));
    }
    if row["source"] != "import" && !legacy::legacy_history_row(&row, owner) {
        return Ok(false);
    }
    if !may_create || (stamped && !own) {
        return Err(refusal("permission_denied"));
    }
    Ok(true)
}
pub fn import_history_control(
    tx: &Transaction<'_>,
    profile: &str,
    subject: &str,
    ids: &[String],
) -> BindingResult<()> {
    if profile.is_empty() || subject.is_empty() {
        return Err(refusal("invalid_params"));
    }
    let value = json!([profile, subject]).to_string();
    for id in ids {
        tx.execute("INSERT INTO state_meta(key,value) SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM sessions WHERE id=?3)",
            params![format!("{BINDING_PREFIX}{id}"),value,id]).map_err(sql)?;
    }
    Ok(())
}
pub fn same_history_owner(
    db: &Connection,
    anchor: &str,
    id: &str,
    owner: Option<&OwnerRule>,
) -> BindingResult<bool> {
    let (Some(a), Some(b)) = (
        get_session(db, anchor).map_err(sql)?,
        get_session(db, id).map_err(sql)?,
    ) else {
        return Ok(false);
    };
    if routed(&b) {
        return Ok(["user_id", "session_key", "chat_id"]
            .iter()
            .all(|k| a[*k] == b[*k]));
    }
    let policy = owner.map(rule);
    let owner = policy.as_ref();
    let saved = history_binding(db, id)?;
    if !legacy::bindings_agree(
        saved.as_deref(),
        history_binding(db, anchor)?.as_deref(),
        owner,
    ) {
        return Ok(false);
    }
    let subject = a["user_id"].as_str().unwrap_or("");
    let user = b["user_id"].as_str().unwrap_or("");
    Ok(saved.is_some()
        || ((b["source"] == "import"
            || legacy::legacy_history_row(&b, owner)
            || (a["source"] == b["source"] && !routed(&a)))
            && (user.is_empty()
                || legacy::legacy_account_label(&b, owner)
                || legacy::owners_agree(user, subject, owner)
                || legacy::login_owned_by(&b, subject, owner))))
}
