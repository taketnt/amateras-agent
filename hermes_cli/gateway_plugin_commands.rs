//! Catalog data is scoped to one authorized gateway connection and session.
use super::gateway_agent::{rpc, Authorized};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct Catalog {
    boundary: Option<(String, u64, String, u64)>,
    names: BTreeMap<String, String>,
    busy: BTreeSet<String>,
    skills: BTreeMap<String, Value>,
    warning: String,
}

fn pairs(v: &Value) -> BTreeMap<String, String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let r = row.as_array()?;
            if r.len() != 2 {
                return None;
            }
            Some((
                r[0].as_str()?.into(),
                r[1].as_str().unwrap_or_default().into(),
            ))
        })
        .collect()
}

impl Catalog {
    pub fn invalidate(&mut self) {
        *self = Self::default();
    }

    pub fn read(
        &mut self,
        c: &mut impl Authorized,
        connection: &str,
        session: &str,
        rev: u64,
    ) -> Result<(), String> {
        self.invalidate();
        if connection.is_empty() {
            return Err("missing connection identity".into());
        }
        let epoch = c.epoch();
        let args = if session.is_empty() {
            json!({})
        } else {
            json!({"session_id":session})
        };
        let v = match rpc(c, "commands.catalog", args) {
            Err(e) if e == "invalid_params" && !session.is_empty() && epoch == c.epoch() => {
                rpc(c, "commands.catalog", json!({}))?
            }
            other => other?,
        };
        if !v.is_object()
            || epoch != c.epoch()
            || v["plugin_discovery_error"]
                .as_str()
                .is_some_and(|e| !e.is_empty())
            || v["plugin_discovery_error"] == true
        {
            return Err("plugin command discovery failed".into());
        }
        self.load(&v);
        self.boundary = Some((connection.into(), epoch, session.into(), rev));
        Ok(())
    }

    fn load(&mut self, v: &Value) {
        if let Some(commands) = v["plugin_commands"].as_object() {
            for (k, desc) in commands {
                self.names.insert(
                    k.trim_start_matches('/').into(),
                    desc.as_str().unwrap_or_default().into(),
                );
            }
        } else {
            for cat in v["categories"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|v| v["name"] == "Plugin commands")
            {
                for (k, desc) in pairs(&cat["pairs"]) {
                    self.names.insert(k.trim_start_matches('/').into(), desc);
                }
            }
        }
        self.busy = v["plugin_busy_commands"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| Some(k.as_str()?.trim_start_matches('/').into()))
            .collect();
        let descriptions = pairs(&v["pairs"]);
        let keys: Vec<&str> = match &v["skills"] {
            Value::Object(m) => m.keys().map(String::as_str).collect(),
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        for key in keys {
            self.skills.insert(key.into(),json!({"name":key.trim_start_matches('/'),
                "description":descriptions.get(key).filter(|s| !s.is_empty()).map_or("Skill",String::as_str)}));
        }
        self.warning = v["warning"].as_str().unwrap_or_default().into();
    }

    pub fn names(&self) -> &BTreeMap<String, String> {
        &self.names
    }
    pub fn skills(&self) -> &BTreeMap<String, Value> {
        &self.skills
    }
    pub fn skill_notes(&self) -> &str {
        &self.warning
    }

    fn registered(&self, name: &str) -> Option<String> {
        if self.names.contains_key(name) {
            return Some(name.into());
        }
        let folded = name.replace('_', "-");
        let mut matches = self.names.keys().filter(|s| s.replace('_', "-") == folded);
        let first = matches.next()?;
        matches.next().is_none().then(|| first.clone())
    }

    pub fn resolve(
        &mut self,
        c: &mut impl Authorized,
        connection: &str,
        session: &str,
        rev: u64,
        name: &str,
    ) -> Result<Option<String>, String> {
        let key = (connection.to_string(), c.epoch(), session.to_string(), rev);
        if self.boundary.as_ref() != Some(&key) || !self.names.contains_key(name) {
            self.read(c, connection, session, rev)?;
        }
        Ok(self.registered(name))
    }

    pub fn runs_mid_turn(&self, exact: &str) -> bool {
        self.names.contains_key(exact) && self.busy.contains(exact)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        c: &mut impl Authorized,
        connection: &str,
        session: &str,
        rev: u64,
        name: &str,
        arg: &str,
        owner: Option<&str>,
    ) -> Result<Value, String> {
        if session.is_empty()
            || name.is_empty()
            || name
                .chars()
                .any(|ch| ch.is_whitespace() || ch.is_control() || ch == '/')
        {
            return Err("invalid command".into());
        }
        let exact = self
            .resolve(c, connection, session, rev, name)?
            .ok_or("unknown plugin command")?;
        let command = if arg.is_empty() {
            exact
        } else {
            format!("{exact} {arg}")
        };
        let mut params = json!({"session_id":session,"command":command});
        if let Some(id) = owner {
            params["ask_owner"] = json!(id);
        }
        let r = match rpc(c, "slash.exec", params) {
            Err(e) if e == "unsupported_command" => json!({"type":"unsupported"}),
            other => other?,
        };
        if r["type"].as_str().is_some_and(|kind| kind != "exec") {
            self.invalidate();
            return Err("plugin command unavailable; no retry".into());
        }
        Ok(r)
    }
}

pub fn loaded(reply: &Value) -> BTreeMap<String, Value> {
    reply["plugins"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r["name"].as_str()?.into(), r.clone())))
        .collect()
}

pub fn toolsets(reply: &Value) -> Value {
    let mut rows = vec![];
    let mut scoped = json!({});
    for r in reply["toolsets"].as_array().into_iter().flatten() {
        let Some(key) = r["key"].as_str() else {
            continue;
        };
        rows.push(json!([
            key,
            r["label"].as_str().filter(|s| !s.is_empty()).unwrap_or(key),
            r["description"].as_str().unwrap_or_default()
        ]));
        if r["default_platforms"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            scoped[key] = r["default_platforms"].clone();
        }
    }
    let servers: BTreeSet<_> = reply["portable_mcp_servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    json!({"toolsets":rows,"default_platforms":scoped,"portable_mcp_servers":servers})
}

crate::native::failure::named! {
    CatalogUnavailable: ["Exception"],
}

crate::native::inputs::fields! {
    Params {
        owner,
        session_id,
    }
    Payload {
        id,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Reply {
        message,
        name,
        notice,
        portable_mcp_servers,
    }
    Row {
        name,
    }
}

pub const CHOICE_POLL_S: f64 = 0.1;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Frame {
        method,
        params,
    }
}

crate::native::inputs::required! {
    Catalog {
        plugin_discovery_error,
    }
    Frame {
        id,
        params,
    }
    Reply {
        message,
    }
    Row {
        name,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Frame {
        id ["id"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Reply {
        notice_or_output ["notice", "output"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Catalog {
        categories || [],
        pairs || [],
        plugin_busy_commands,
        plugin_commands,
        plugin_discovery_error,
        skills,
        warning || "",
    }
    Category {
        name,
        pairs || [],
    }
}

crate::native::inputs::checks! {
    Catalog {
        has_plugin_discovery_error ["plugin_discovery_error"] truthy,
    }
    Frame {
        method_is_clarify ["method"] eq => "clarify",
    }
    Params {
        owner_is_null ["owner"] eq => null,
    }
    Reply {
        has_message ["message"] truthy,
        has_notice ["notice"] truthy,
        has_output ["output"] truthy,
        type_is_skill ["type"] eq => "skill",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_precedence_and_invalidation() {
        let mut cat = Catalog::default();
        cat.load(&json!({"plugin_commands":{"/my-tool":"a","my_tool":"b"},"plugin_busy_commands":["/my-tool"],
            "skills":{"/read":{}},"pairs":[["/read","description"]]}));
        assert_eq!(cat.registered("my_tool").as_deref(), Some("my_tool"));
        assert!(cat.runs_mid_turn("my-tool"));
        assert_eq!(cat.skills()["/read"]["description"], "description");
        cat.invalidate();
        assert!(cat.names().is_empty() && !cat.runs_mid_turn("my-tool"));
    }
}
