//! Worker constructor. The caller owns the transaction and validates worker identity.
use rusqlite::{params, OptionalExtension, Result, Transaction};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub fn insert_session_row_in_transaction(
    tx: &Transaction<'_>,
    sid: &str,
    source: &str,
    fields: &Value,
    own_profile: &str,
    now: f64,
) -> Result<()> {
    if sid.trim().is_empty() || !now.is_finite() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    super::turn_clock::ensure_turn_clock_schema(tx)?;
    let prior = tx
        .query_row(
            "SELECT parent_session_id FROM sessions WHERE id=?1",
            [sid],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?;
    if prior.is_none()
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM state_meta WHERE key=?1)",
            [format!("gateway.retired_session.v1.{sid}")],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let mut cfg = fields["model_config"].clone();
    if fields["session_key"]
        .as_str()
        .is_some_and(|s| !s.is_empty())
        && !cfg["_reset_from"].is_null()
    {
        if let Some(map) = cfg.as_object_mut() {
            map.remove("_delegate_from");
        }
    }
    let config = cfg
        .as_object()
        .filter(|m| !m.is_empty())
        .map(|_| cfg.to_string());
    let hash = if let Some(prompt) = fields["system_prompt"].as_str().filter(|s| !s.is_empty()) {
        let h = format!("{:x}", Sha256::digest(prompt.as_bytes()));
        tx.execute(
            "INSERT OR IGNORE INTO system_prompts(hash,prompt) VALUES(?1,?2)",
            params![h, prompt],
        )?;
        Some(h)
    } else {
        None
    };
    let parent = fields["parent_session_id"]
        .as_str()
        .filter(|s| !s.is_empty());
    tx.execute(r#"INSERT INTO sessions(id,revision,phase,row_count,todos,source,created_source,user_id,session_key,chat_id,chat_type,
        model,model_config,system_prompt_hash,parent_session_id,started_at)
        VALUES(?1,0,'new',0,'{"revision":0,"todos":[]}',?2,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
        ON CONFLICT(id) DO UPDATE SET
        source=CASE WHEN coalesce(sessions.source,'unknown')='unknown' THEN excluded.source ELSE sessions.source END,
        created_source=CASE WHEN coalesce(sessions.created_source,'') IN ('','unknown','local') THEN
            coalesce(nullif(excluded.created_source,'local'),sessions.created_source) ELSE sessions.created_source END,
        model=coalesce(sessions.model,excluded.model),
        model_config=CASE WHEN excluded.model_config IS NOT NULL AND json_type(sessions.model_config,'$._reset_from') IS NOT NULL
            AND json_remove(sessions.model_config,'$._reset_from')='{}'
            THEN json_set(json_remove(excluded.model_config,'$._delegate_from'),'$._reset_from',json_extract(sessions.model_config,'$._reset_from'))
            ELSE coalesce(sessions.model_config,excluded.model_config) END,
        system_prompt_hash=coalesce(sessions.system_prompt_hash,excluded.system_prompt_hash),
        system_prompt=CASE WHEN sessions.system_prompt_hash IS NULL AND excluded.system_prompt_hash IS NOT NULL THEN NULL ELSE sessions.system_prompt END,
        session_key=coalesce(sessions.session_key,excluded.session_key),chat_id=coalesce(sessions.chat_id,excluded.chat_id),
        chat_type=coalesce(sessions.chat_type,excluded.chat_type),parent_session_id=coalesce(sessions.parent_session_id,excluded.parent_session_id)"#,
        params![sid,source,fields["user_id"].as_str(),fields["session_key"].as_str(),fields["chat_id"].as_str(),fields["chat_type"].as_str(),
            fields["model"].as_str(),config,hash,parent,now])?;
    super::prompt_refs::drop_prompts_if_unreferenced(tx, &[hash.as_deref()])?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS session_lifecycle(
        id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,metadata TEXT NOT NULL)",
    )?;
    let get_meta = |id: &str| -> Result<Value> {
        let raw = tx
            .query_row(
                "SELECT metadata FROM session_lifecycle WHERE id=?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        serde_json::from_str(raw.as_deref().unwrap_or("{}"))
            .map_err(|_| rusqlite::Error::InvalidQuery)
    };
    let mut meta = get_meta(sid)?;
    if !meta.is_object() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    for k in [
        "thread_id",
        "cwd",
        "profile_name",
        "transport_profile",
        "git_repo_root",
        "origin_json",
        "display_name",
    ] {
        if meta[k].is_null() && !fields[k].is_null() {
            meta[k] = fields[k].clone();
        }
    }
    if meta["profile_name"]
        .as_str()
        .unwrap_or("")
        .trim()
        .is_empty()
        && !own_profile.trim().is_empty()
    {
        meta["profile_name"] = own_profile.into();
    }
    if let Some(pid) = prior.flatten().as_deref().or(parent) {
        let inherited = get_meta(pid)?;
        for k in ["cwd", "git_repo_root"] {
            if meta[k].is_null() && !inherited[k].is_null() {
                meta[k] = inherited[k].clone();
            }
        }
        if super::turn_clock::conversation(tx, sid, true)?.contains(pid) {
            tx.execute("UPDATE sessions SET session_key=coalesce(session_key,(SELECT session_key FROM sessions WHERE id=?2)),
                chat_id=coalesce(chat_id,(SELECT chat_id FROM sessions WHERE id=?2)),
                chat_type=coalesce(chat_type,(SELECT chat_type FROM sessions WHERE id=?2)) WHERE id=?1",params![sid,pid])?;
            for k in ["thread_id", "transport_profile", "origin_json"] {
                if meta[k].is_null() && !inherited[k].is_null() {
                    meta[k] = inherited[k].clone();
                }
            }
        }
    }
    tx.execute("INSERT INTO session_lifecycle(id,metadata) VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET metadata=excluded.metadata",params![sid,meta.to_string()])?;
    Ok(())
}

crate::native::inputs::fields! {
    @module option_inputs;
    ModelConfig {
        delegate_from ["_delegate_from"],
        reset_from ["_reset_from"],
    }
}

crate::native::inputs::checks! {
    ModelConfig {
        delegate_from_is_not_null ["_delegate_from"] ne => null,
        reset_from_is_not_null ["_reset_from"] ne => null,
    }
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    #[test]
    fn worker_upsert_preserves_prompt_used_as_tools() -> Result<()> {
        let mut db = rusqlite::Connection::open_in_memory()?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE sessions(id TEXT PRIMARY KEY,revision,phase,row_count,todos);",
        )?;
        let insert = |sid, prompt| {
            insert_session_row_in_transaction(
                &tx,
                sid,
                "cli",
                &serde_json::json!({"system_prompt":prompt}),
                "test",
                1.,
            )
        };
        insert("a", "shared")?;
        insert("b", "own")?;
        tx.execute("UPDATE sessions SET tool_names=system_prompt_hash,system_prompt_hash=NULL WHERE id='a'",[])?;
        insert("b", "shared")?;
        assert_eq!(
            tx.query_row("SELECT count(*) FROM system_prompts", [], |r| r
                .get::<_, i64>(0))?,
            2
        );
        super::super::prompt_refs::point_session_at_stored_text(&tx, "a", "tool_names", None)?;
        assert_eq!(
            tx.query_row("SELECT prompt FROM system_prompts", [], |r| r
                .get::<_, String>(0))?,
            "own"
        );
        Ok(())
    }
}
