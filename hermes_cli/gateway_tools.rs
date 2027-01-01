//! Session-bound process and subagent observations. Polling is driven by the caller.
use super::gateway_agent::{rpc, Authorized};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const POLL_SECONDS: f64 = 1.;
pub const RETAIN_SECONDS: f64 = 60.;

#[derive(Default)]
pub struct GatewayProcessView {
    session: String,
    rows: Vec<Value>,
    polled: Option<f64>,
    dirty: bool,
    delegations: u64,
    subagents: Vec<Value>,
    sub_polled: Option<f64>,
    seen: f64,
    watch_until: f64,
    tail: Option<(String, f64, Option<String>)>,
}

impl GatewayProcessView {
    pub fn bind(session: &str) -> Self {
        Self {
            session: session.into(),
            dirty: true,
            ..Self::default()
        }
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }
    pub fn get(&self, id: &str) -> Option<&Value> {
        self.rows.iter().find(|r| r["session_id"] == id)
    }
    pub fn count_running(&self) -> usize {
        self.rows.iter().filter(|r| r["status"] != "exited").count()
    }

    pub fn refresh(
        &mut self,
        c: &mut impl Authorized,
        now: f64,
        force: bool,
    ) -> Result<(), String> {
        if !force
            && (self.polled.is_some_and(|p| now - p < POLL_SECONDS)
                || (!self.dirty
                    && !self.rows.iter().any(|r| {
                        r["status"] != "exited"
                            || r["exited_at"]
                                .as_f64()
                                .is_some_and(|s| s > 0. && now - s <= RETAIN_SECONDS)
                    })))
        {
            return Ok(());
        }
        self.polled = Some(now);
        let reply = rpc(c, "process.list", json!({"session_id":self.session}))?;
        self.rows = reply["processes"].as_array().cloned().unwrap_or_default();
        self.dirty = false;
        Ok(())
    }

    pub fn list_sessions(&self, now: f64) -> Vec<Value> {
        self.rows.iter().map(|r| {
            let exited = r["status"] == "exited";
            let uptime = r["started_epoch"].as_f64().filter(|t| *t > 0.).map_or(0,|s| (now-s) as i64);
            json!({"session_id":r["session_id"],"command":r["command"].as_str().unwrap_or_default().chars().take(200).collect::<String>(),
                "status":if exited {"exited"} else {"running"},"exit_code":r["exit_code"],
                "completion_reason":if exited {Some(r["completion_reason"].as_str().unwrap_or("exited"))} else {None},
                "uptime_seconds":uptime})
        }).collect()
    }

    pub fn kill_process(&mut self, c: &mut impl Authorized, id: &str) -> Result<Value, String> {
        if id.is_empty() || self.get(id).is_none() {
            return Err("unknown process".into());
        }
        let result = rpc(
            c,
            "process.kill",
            json!({"session_id":self.session,"process_id":id}),
        )?;
        self.dirty = true;
        Ok(result)
    }

    pub fn kill_all(&mut self, c: &mut impl Authorized) -> Result<u64, String> {
        let result = rpc(c, "process.stop", json!({"session_id":self.session}))?;
        self.delegations = result["delegations"].as_u64().unwrap_or_default();
        self.dirty = true;
        Ok(result["killed"].as_u64().unwrap_or_default())
    }

    pub fn take_interrupted_delegations(&mut self) -> u64 {
        std::mem::take(&mut self.delegations)
    }

    pub fn background_counts(&self, usage: &Value) -> Value {
        json!({"active_background_processes":self.count_running(),
            "active_background_subagents":usage["active_subagents"].as_u64().unwrap_or_default()})
    }

    pub fn watch_subagents(&mut self, now: f64, seconds: f64) {
        self.watch_until = now + seconds;
        self.sub_polled = None;
    }

    pub fn subagent_rows(
        &mut self,
        c: &mut impl Authorized,
        now: f64,
        busy: bool,
        active: u64,
    ) -> &[Value] {
        if (busy || !self.subagents.is_empty() || now < self.watch_until || active > 0)
            && self.sub_polled.is_none_or(|t| now - t >= POLL_SECONDS)
        {
            self.sub_polled = Some(now);
            match rpc(c, "subagent.list", json!({"session_id":self.session})) {
                Ok(r) => {
                    self.subagents = r["subagents"].as_array().cloned().unwrap_or_default();
                    self.seen = now;
                }
                Err(_) if now - self.seen > RETAIN_SECONDS => self.subagents.clear(),
                _ => {}
            }
        }
        &self.subagents
    }

    pub fn subagent_tail(
        &mut self,
        c: &mut impl Authorized,
        id: &str,
        now: f64,
        fetch: bool,
    ) -> Option<String> {
        let cached = self.tail.as_ref().filter(|(k, _, _)| k == id);
        if !fetch || cached.is_some_and(|(_, t, _)| now - *t < POLL_SECONDS) {
            return cached?.2.clone();
        }
        let text = rpc(
            c,
            "subagent.tail",
            json!({"session_id":self.session,"subagent_id":id}),
        )
        .ok()
        .filter(|r| r["available"] == true)
        .and_then(|r| {
            Some(
                r["text"]
                    .as_str()?
                    .chars()
                    .filter(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'))
                    .collect::<String>(),
            )
        });
        self.tail = Some((id.into(), now, text.clone()));
        text
    }

    pub fn subagent_control(
        &mut self,
        c: &mut impl Authorized,
        id: &str,
        message: Option<&str>,
    ) -> Result<Value, String> {
        if id.is_empty() {
            return Err("missing subagent".into());
        }
        let mut args = json!({"session_id":self.session,"subagent_id":id});
        let method = if let Some(s) = message {
            args["text"] = json!(s);
            "subagent.steer"
        } else {
            "subagent.interrupt"
        };
        let r = rpc(c, method, args)?;
        self.sub_polled = None;
        Ok(r)
    }

    /// Fetch the gateway's current pre-search catalog. Never substitute local
    /// tools when a remote session refuses or returns an inconsistent view.
    pub fn session_tools(&self, c: &mut impl Authorized) -> Result<SessionToolList, String> {
        use crate::tui_gateway::contracts::registry::{lookup, Kind};
        if self.session.trim().is_empty() {
            return Err("missing session".into());
        }
        let result = rpc(c, "tools.show", json!({"session_id":self.session}))?;
        let invalid = || "invalid tool catalog".to_string();
        let spec = lookup(Kind::Method, "tools.show").ok_or_else(invalid)?;
        spec.check_output(&result).map_err(|_| invalid())?;
        let (tools, groups) = session_tools(&result);
        if result["total"].as_u64() != Some(tools.len() as u64)
            || groups.len() != tools.len()
            || groups
                .iter()
                .any(|(name, set)| name.trim().is_empty() || set.trim().is_empty())
        {
            return Err(invalid());
        }
        Ok((tools, groups))
    }

    pub fn reload_gateway_skills(
        &self,
        c: &mut impl Authorized,
        cache: &mut super::gateway_plugin_commands::Catalog,
    ) -> Result<Value, String> {
        let result = rpc(c, "skills.reload", json!({"session_id":self.session}))?;
        cache.invalidate();
        Ok(result["result"].clone())
    }
}

pub type SessionToolList = (Vec<Value>, BTreeMap<String, String>);
pub fn session_tools(result: &Value) -> SessionToolList {
    let mut tools = Vec::new();
    let mut groups = BTreeMap::new();
    for section in result["sections"].as_array().into_iter().flatten() {
        for row in section["tools"].as_array().into_iter().flatten() {
            if let Some(name) = row["name"].as_str() {
                groups.insert(
                    name.into(),
                    section["name"].as_str().unwrap_or_default().into(),
                );
                tools.push(json!({"type":"function","function":{"name":name,"description":row["description"].as_str().unwrap_or_default()}}));
            }
        }
    }
    (tools, groups)
}

crate::native::inputs::fields! {
    Usage {
        active_subagents,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        last_tool || "",
        started_at,
    }
    Result {
        available,
        delegations || 0,
        found,
        killed || 0,
        sections || [],
        status,
        text,
    }
    Row {
        command || "",
        completion_reason || "exited",
        description || "",
        exit_code,
        exited_at || 0.0,
        live_transcript,
        output_tail || "",
        session_id || "",
        started_epoch || 0.0,
        status,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        name,
        tools || [],
    }
}

crate::native::inputs::required! {
    Row {
        name,
        started_at,
        subagent_id,
    }
}

crate::native::inputs::checks! {
    Result {
        has_found ["found"] truthy,
        status_is_queued ["status"] eq => "queued",
    }
    Row {
        status_is_exited ["status"] eq => "exited",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_projection_and_tool_groups() {
        let mut v = GatewayProcessView::bind("s");
        v.rows
            .push(json!({"command":"x".repeat(201),"started_epoch":1.4}));
        assert_eq!(
            v.list_sessions(3.)[0]["command"].as_str().unwrap().len(),
            200
        );
        assert_eq!(v.count_running(), 1);
        let (t, g) =
            session_tools(&json!({"sections":[{"name":"read","tools":[{"name":"file"}]}]}));
        assert_eq!(t[0]["function"]["description"], "");
        assert_eq!(g["file"], "read");
    }
}
