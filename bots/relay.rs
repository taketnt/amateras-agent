//! Profile-local relay queue. Claims never connect to a remote service.
use super::roster_probe::{alias_forms, valid_name};
use crate::gateway::session_bot_mailbox::{BotResult, CONFLICT, STORAGE};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeSet;
pub const DEFAULT_ENVELOPE_TTL_SECONDS: i64 = 900;
pub const ROSTER_FRESH_SECONDS: i64 = 600;
pub const REOFFER_AFTER_SECONDS: i64 = 1560;
pub const REPLY_WAIT_SECONDS: i64 = 3120;
pub const STALE_AFTER_SECONDS: i64 = 21600;
pub fn relay_owner(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn field<'a>(r: &'a Value, key: &str) -> &'a str {
    r[key].as_str().unwrap_or("").trim()
}
pub fn normalize_roster_row(r: &Value, owner: &str) -> Option<Value> {
    let profile = field(r, "profile");
    let conn = field(r, "connection_id");
    let mut handle = field(r, "handle").trim_start_matches('@');
    if handle.is_empty() {
        handle = if profile == "default" {
            "amateras"
        } else {
            profile
        };
    }
    if ![profile, conn, handle].into_iter().all(valid_name) || !relay_owner(owner) {
        return None;
    }
    let mut out = json!({"profile":profile,"connection_id":conn,"handle":handle,"desktop":owner});
    for (key, max) in [
        ("title", 120),
        ("connection_label", 80),
        ("description", 160),
    ] {
        out[key] = json!(field(r, key)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(max)
            .collect::<String>());
    }
    if r["online"].is_boolean() {
        out["online"] = r["online"].clone();
    }
    Some(out)
}
pub fn resolve_remote_target<'a>(raw: &str, rows: &'a [Value]) -> BotResult<Option<&'a Value>> {
    let raw = raw.trim().trim_start_matches('@');
    let (want, conn) = raw
        .split_once('@')
        .map_or((raw, None), |(w, c)| (w, Some(c)));
    if want.is_empty() || conn.is_some_and(|c| !valid_name(c)) {
        return Err("invalid_target");
    }
    let mut exact = Vec::new();
    let mut alias = Vec::new();
    for r in rows {
        if conn.is_some_and(|s| !field(r, "connection_id").eq_ignore_ascii_case(s)) {
            continue;
        }
        if ["profile", "handle"]
            .iter()
            .any(|k| field(r, k).eq_ignore_ascii_case(want))
        {
            exact.push(r);
        } else if alias_forms(field(r, "title")).contains(&want.to_ascii_lowercase()) {
            alias.push(r);
        }
    }
    let matches = if exact.is_empty() { alias } else { exact };
    if matches.len() > 1 {
        return Err("ambiguous_target");
    }
    Ok(matches.into_iter().next())
}
pub fn remote_target_forms(rows: &[Value], taken: &BTreeSet<String>) -> Vec<String> {
    let mut forms = Vec::new();
    for row in rows {
        let h = field(row, "handle");
        let conn = field(row, "connection_id");
        if !valid_name(h) || !valid_name(conn) {
            continue;
        }
        let v = if !taken.contains(&h.to_ascii_lowercase())
            && matches!(resolve_remote_target(h, rows), Ok(Some(_)))
        {
            h.to_owned()
        } else {
            format!("{h}@{conn}")
        };
        if matches!(resolve_remote_target(&v, rows), Ok(Some(_))) {
            forms.push(v);
        }
    }
    forms
}
pub fn delivery_turn_author(
    profile: &str,
    handle: &str,
    connection: Option<&str>,
) -> Option<Value> {
    if !valid_name(profile) || connection.is_some_and(|c| !valid_name(c)) {
        return None;
    }
    let id = connection.map_or_else(
        || format!("bot:{profile}"),
        |c| format!("bot:{c}/{profile}"),
    );
    Some(json!({"id":id,"name":if valid_name(handle){handle}else{profile},"is_bot":true}))
}
pub struct Relay<'a> {
    db: &'a mut Connection,
    scope: String,
}
impl<'a> Relay<'a> {
    pub fn new(db: &'a mut Connection, scope: &str) -> BotResult<Self> {
        if scope.trim().is_empty() {
            return Err("profile_mismatch");
        }
        db.execute_batch("CREATE TABLE IF NOT EXISTS bot_relay_roster(scope TEXT,owner TEXT,stamp INTEGER,rows TEXT,PRIMARY KEY(scope,owner));
        CREATE TABLE IF NOT EXISTS bot_relay_outbox(scope TEXT,id TEXT,owner TEXT,created INTEGER,body TEXT,claimed INTEGER,reply TEXT,PRIMARY KEY(scope,id));").map_err(|_|STORAGE)?;
        Ok(Self {
            db,
            scope: scope.into(),
        })
    }
    pub fn write_remote_roster(&self, owner: &str, rows: &[Value], now: i64) -> BotResult<usize> {
        if !relay_owner(owner) || now < 0 {
            return Err("invalid_params");
        }
        let mut seen = BTreeSet::new();
        let data: Vec<_> = rows
            .iter()
            .filter_map(|r| normalize_roster_row(r, owner))
            .filter(|r| {
                seen.insert((
                    field(r, "connection_id").to_owned(),
                    field(r, "profile").to_owned(),
                ))
            })
            .collect();
        let n=self.db.execute("INSERT INTO bot_relay_roster VALUES(?1,?2,?3,?4) ON CONFLICT(scope,owner) DO UPDATE SET stamp=excluded.stamp,rows=excluded.rows WHERE stamp<=excluded.stamp",params![self.scope,owner,now,json!(data).to_string()]).map_err(|_|STORAGE)?;
        if n == 0 {
            return Err("stale_generation");
        }
        Ok(data.len())
    }
    pub fn read_remote_roster(&self, now: i64) -> BotResult<Vec<Value>> {
        let mut q=self.db.prepare("SELECT rows FROM bot_relay_roster WHERE scope=?1 AND stamp BETWEEN ?2 AND ?3 ORDER BY owner").map_err(|_|STORAGE)?;
        let mut out = Vec::new();
        for row in q
            .query_map(
                params![self.scope, now.saturating_sub(ROSTER_FRESH_SECONDS), now],
                |r| r.get::<_, String>(0),
            )
            .map_err(|_| STORAGE)?
        {
            out.extend(
                serde_json::from_str::<Vec<Value>>(&row.map_err(|_| STORAGE)?)
                    .map_err(|_| STORAGE)?,
            );
        }
        Ok(out)
    }
    pub fn enqueue_envelope(
        &self,
        id: &str,
        target: &str,
        profile: &str,
        handle: &str,
        message: &str,
        now: i64,
    ) -> BotResult<Value> {
        if !relay_owner(id)
            || !valid_name(profile)
            || !valid_name(handle)
            || message.trim().is_empty()
            || message.chars().count() > 100_000
            || now < 0
        {
            return Err("invalid_params");
        }
        let rows = self.read_remote_roster(now)?;
        let r = resolve_remote_target(target, &rows)?.ok_or("runtime_offline")?;
        if r["online"] == false {
            return Err("runtime_offline");
        }
        let owner = field(r, "desktop");
        let env = json!({"id":id,"created_at":now,"canonical_delivery_v1":true,"from_profile":profile,"from_handle":handle,
            "target_connection":r["connection_id"],"target_profile":r["profile"],"target_handle":r["handle"],"target_desktops":[owner],"message":message});
        let n=self.db.execute("INSERT OR IGNORE INTO bot_relay_outbox(scope,id,owner,created,body) VALUES(?1,?2,?3,?4,?5)",params![self.scope,id,owner,now,env.to_string()]).map_err(|_|STORAGE)?;
        if n == 0 {
            return Err(CONFLICT);
        }
        Ok(env)
    }
    pub fn claim_pending_envelopes(&mut self, owner: &str, now: i64) -> BotResult<Vec<Value>> {
        if !relay_owner(owner) || now < 0 {
            return Err("invalid_params");
        }
        let tx = self
            .db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| STORAGE)?;
        let mut out = Vec::new();
        {
            let mut q=tx.prepare("SELECT id,body,created,claimed FROM bot_relay_outbox WHERE scope=?1 AND owner=?2 AND reply IS NULL AND created<=?3 ORDER BY created,id").map_err(|_|STORAGE)?;
            let rows = q
                .query_map(params![self.scope, owner, now], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                })
                .map_err(|_| STORAGE)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| STORAGE)?;
            for (id, body, created, claimed) in rows {
                if claimed.is_none() && now.saturating_sub(created) > DEFAULT_ENVELOPE_TTL_SECONDS {
                    let reply = json!({"id":id,"at":now,"error":"Delivery expired","reason":"queued_expired","reply":""});
                    tx.execute(
                        "UPDATE bot_relay_outbox SET reply=?1 WHERE scope=?2 AND id=?3",
                        params![reply.to_string(), self.scope, id],
                    )
                    .map_err(|_| STORAGE)?;
                    continue;
                }
                if claimed.is_some_and(|t| now.saturating_sub(t) < REOFFER_AFTER_SECONDS) {
                    continue;
                }
                let v: Value = serde_json::from_str(&body).map_err(|_| STORAGE)?;
                if v["id"] != id.as_str()
                    || v["canonical_delivery_v1"] != true
                    || v["target_desktops"][0] != owner
                {
                    return Err(CONFLICT);
                }
                tx.execute(
                    "UPDATE bot_relay_outbox SET claimed=?1 WHERE scope=?2 AND id=?3",
                    params![now, self.scope, id],
                )
                .map_err(|_| STORAGE)?;
                out.push(v);
            }
        }
        tx.commit().map_err(|_| STORAGE)?;
        Ok(out)
    }
    pub fn write_reply(
        &self,
        owner: &str,
        id: &str,
        reply: &str,
        error: &str,
        reason: &str,
        now: i64,
    ) -> BotResult<Value> {
        if !relay_owner(id) || !relay_owner(owner) || now < 0 {
            return Err("invalid_params");
        }
        let code = if reason.is_empty() && !error.is_empty() {
            super::failure_reasons::classify_agent_error(error)
        } else {
            reason
        };
        let v = json!({"id":id,"at":now,"reply":reply,"error":error,"reason":code});
        self.db.execute("UPDATE bot_relay_outbox SET reply=?1 WHERE scope=?2 AND id=?3 AND owner=?4 AND claimed IS NOT NULL AND reply IS NULL",params![v.to_string(),self.scope,id,owner]).map_err(|_|STORAGE)?;
        self.read_reply(owner, id)?.ok_or("not_found")
    }
    pub fn read_reply(&self, owner: &str, id: &str) -> BotResult<Option<Value>> {
        let raw:Option<String>=self.db.query_row("SELECT reply FROM bot_relay_outbox WHERE scope=?1 AND owner=?2 AND id=?3 AND reply IS NOT NULL",params![self.scope,owner,id],|r|r.get(0)).optional().map_err(|_|STORAGE)?;
        raw.map(|s| serde_json::from_str(&s).map_err(|_| STORAGE))
            .transpose()
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        bot_mode,
    }
}

crate::native::failure::named! {
    MailboxBusyError: ["RuntimeError", "Exception"],
}
