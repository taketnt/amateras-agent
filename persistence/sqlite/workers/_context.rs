use super::_receipt::{fields, invalid, refuse, WorkerResult};
use crate::persistence::workers::vocabulary::SIDECAR_KEYS;
use rusqlite::{params, types::ValueRef, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const WORKER_CONTEXT_HANDLERS: &[&str] = &[
    "session.prompt",
    "session.sidecars",
    "session.tools",
    "session.tail_role",
    "session.row_role",
];
pub fn worker_context(db: &Connection, sid: &str) -> WorkerResult<Value> {
    let result=db.query_row("SELECT s.*,COALESCE(sp.prompt,s.system_prompt) AS _system_prompt_resolved,COALESCE(tp.prompt,s.tool_names) AS _tool_names_resolved FROM sessions s LEFT JOIN system_prompts sp ON sp.hash=s.system_prompt_hash LEFT JOIN system_prompts tp ON tp.hash=s.tool_names WHERE s.id=?",[sid],|r|{
        let mut v=json!({});
        for (i,&name) in r.as_ref().column_names().iter().enumerate(){
            let key=match name{"_system_prompt_resolved"=>"system_prompt","_tool_names_resolved"=>"tool_names",other=>other};
            v[key]=match r.get_ref(i)?{
                ValueRef::Integer(n)=>json!(n),ValueRef::Real(n)=>json!(n),ValueRef::Text(t)=>json!(String::from_utf8_lossy(t)),ValueRef::Blob(_)|ValueRef::Null=>Value::Null
            };
        }
        Ok(v)
    }).optional()?.ok_or_else(||refuse("not_found"))?;
    Ok(result)
}
fn set_text(db: &Connection, sid: &str, prompt: bool, value: Option<&str>) -> WorkerResult<()> {
    let old: Option<String> = db.query_row(
        if prompt {
            "SELECT system_prompt_hash FROM sessions WHERE id=?"
        } else {
            "SELECT tool_names FROM sessions WHERE id=?"
        },
        [sid],
        |r| r.get(0),
    )?;
    let hash = value.map(|s| format!("{:x}", Sha256::digest(s.as_bytes())));
    if let (Some(h), Some(t)) = (&hash, value) {
        db.execute(
            "INSERT INTO system_prompts(hash,prompt) VALUES(?,?) ON CONFLICT(hash) DO NOTHING",
            params![h, t],
        )?;
    }
    db.execute(
        if prompt {
            "UPDATE sessions SET system_prompt_hash=?,system_prompt=NULL WHERE id=?"
        } else {
            "UPDATE sessions SET tool_names=? WHERE id=?"
        },
        params![hash, sid],
    )?;
    if let Some(old) = old {
        db.execute("DELETE FROM system_prompts WHERE hash=?1 AND NOT EXISTS(SELECT 1 FROM sessions WHERE system_prompt_hash=?1 OR tool_names=?1)",[old])?;
    }
    Ok(())
}
fn names(v: &Value) -> bool {
    v.as_array().is_some_and(|a| {
        a.iter().all(|n| {
            n.as_str()
                .is_some_and(|s| !s.is_empty() && s.chars().count() <= 256)
        })
    })
}
pub fn handle(db: &Connection, sid: &str, name: &str, p: &Value) -> WorkerResult<Value> {
    match name {
        "session.prompt" => {
            fields(p, &["system_prompt"], &[])?;
            if !p["system_prompt"].is_null() && !p["system_prompt"].is_string() {
                return Err(invalid());
            }
            set_text(db, sid, true, p["system_prompt"].as_str())?;
        }
        "session.sidecars" => {
            fields(p, &["patch"], &[])?;
            fields(&p["patch"], &[], SIDECAR_KEYS)?;
            let raw: Option<String> =
                db.query_row("SELECT model_config FROM sessions WHERE id=?", [sid], |r| {
                    r.get(0)
                })?;
            let mut cfg: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
            let obj = cfg.as_object_mut().ok_or_else(invalid)?;
            for (key, value) in p["patch"].as_object().ok_or_else(invalid)? {
                if value.is_null() {
                    obj.remove(key);
                } else {
                    obj.insert(key.clone(), value.clone());
                }
            }
            db.execute(
                "UPDATE sessions SET model_config=? WHERE id=?",
                params![cfg.to_string(), sid],
            )?;
        }
        "session.tools" => {
            fields(p, &["tool_names"], &[])?;
            let pin = &p["tool_names"];
            if pin.is_object() {
                fields(
                    pin,
                    &["version", "tools"],
                    &["delegation_backend", "memory_provider_tool_names"],
                )?;
                if !pin["version"].is_string()
                    || !pin["tools"].is_array()
                    || pin
                        .get("delegation_backend")
                        .is_some_and(|v| v.as_str().is_none_or(|s| s.chars().count() > 64))
                    || pin
                        .get("memory_provider_tool_names")
                        .is_some_and(|v| !names(v))
                {
                    return Err(invalid());
                }
            } else if !pin.is_null() && !names(pin) {
                return Err(invalid());
            }
            let encoded = (!pin.is_null()).then(|| pin.to_string());
            if encoded.as_ref().is_some_and(|v| v.len() > 4 * 1024 * 1024) {
                return Err(invalid());
            }
            set_text(db, sid, false, encoded.as_deref())?;
        }
        "session.tail_role" | "session.row_role" => {
            let role: Option<String> = if name == "session.tail_role" {
                fields(p, &[], &[])?;
                db.query_row("SELECT json_extract(body,'$.role') FROM messages WHERE session_id=? AND coalesce(json_extract(body,'$.active'),1)=1 AND json_extract(body,'$.role') NOT IN ('session_meta','system') ORDER BY seq DESC LIMIT 1",[sid],|r|r.get(0)).optional()?
            } else {
                fields(p, &["row_id"], &[])?;
                db.query_row("SELECT json_extract(body,'$.role') FROM messages WHERE rowid=? AND session_id=? AND coalesce(json_extract(body,'$.active'),1)=1",params![p["row_id"].as_i64().ok_or_else(invalid)?,sid],|r|r.get(0)).optional()?
            };
            return Ok(json!({"value":role}));
        }
        _ => return Err(invalid()),
    }
    Ok(json!({"value":null}))
}
pub fn stamp_cache_generation(db: &Connection, sid: &str, clock: &str) -> WorkerResult<String> {
    let Ok(mut event) = serde_json::from_str::<Value>(clock) else {
        return Ok(clock.into());
    };
    if !event.is_object() {
        return Ok(clock.into());
    }
    let n:i64=db.query_row("SELECT count(*) FROM messages WHERE session_id=? AND json_extract(body,'$.active')=0 AND json_extract(body,'$.compacted')=1",[sid],|r|r.get(0))?;
    event["generation"] = json!(n);
    Ok(event.to_string())
}

crate::native::inputs::required! {
    Payload {
        patch,
        row_id,
        system_prompt,
        tool_names,
    }
    Pin {
        tools,
        version,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Pin {
        delegation_backend => "",
        memory_provider_tool_names => [],
    }
}

crate::native::inputs::assign! {
    Event {
        set_generation ["generation"],
    }
}
