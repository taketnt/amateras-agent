//! Backend configuration projected by the activation-scoped host.
//! The host must verify ownership, user presence, locks and revision again
//! at atomic commit. Nothing here reads secrets or invokes providers.
use super::services::{Service, Services};
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, &'static str>;
const EDIT_ATTEMPTS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Delegation,
    Tts,
    Transcription,
    Web,
    Browser,
}

impl Family {
    fn spec(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Self::Delegation => ("delegation", "delegation_provider", "delegation", "backend"),
            Self::Tts => ("tts", "tts_provider", "tts", "provider"),
            Self::Transcription => ("transcription", "transcription_provider", "stt", "provider"),
            Self::Web => ("web", "web_search_provider", "web", "backend"),
            Self::Browser => ("browser", "browser_provider", "browser", "cloud_provider"),
        }
    }

    fn key(self, name: &str) -> Result<String> {
        let name = name.trim();
        let key = name.to_ascii_lowercase();
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || (self == Self::Web && name != "exa")
            || (self == Self::Browser && key != name)
            || (self != Self::Delegation
                && matches!(
                    key.as_str(),
                    "providers" | "use_gateway" | "search_backend" | "extract_backend"
                ))
            || (self != Self::Delegation && key == self.spec().3)
        {
            return Err("invalid or reserved backend");
        }
        Ok(key)
    }

    fn path(self, key: &str) -> String {
        if self == Self::Delegation {
            format!("delegation.backends.{key}")
        } else {
            format!("{}.{key}", self.spec().2)
        }
    }
}

fn overlaps(a: &str, b: &str) -> bool {
    a == b
        || a.strip_prefix(b).is_some_and(|v| v.starts_with('.'))
        || b.strip_prefix(a).is_some_and(|v| v.starts_with('.'))
}

fn check_change(before: &Value, after: &Value, path: &str, pins: &[String]) -> Result<()> {
    if before == after {
        return Ok(());
    }
    if let (Some(a), Some(b)) = (before.as_object(), after.as_object()) {
        for key in a.keys().chain(b.keys()) {
            if key.is_empty() || key.contains('.') {
                return Err("ambiguous backend key");
            }
            let child = format!("{path}.{key}");
            match (a.get(key), b.get(key)) {
                (Some(old), Some(new)) => check_change(old, new, &child, pins)?,
                _ if pins.iter().any(|p| overlaps(&child, p)) => {
                    return Err("administrator-managed backend field");
                }
                _ => {}
            }
        }
    } else if pins.iter().any(|p| overlaps(path, p)) {
        return Err("administrator-managed backend field");
    }
    Ok(())
}

fn choose(family: Family, key: &str, state: &Value, pins: &[String]) -> Result<Value> {
    if state["user_action"] != true || state["ready"] != true || state["shadowed"] != false {
        return Err("backend selection not permitted or unavailable");
    }
    let (_, _, section, selection) = family.spec();
    let before = &state["selection_config"];
    let mut next = before
        .as_object()
        .ok_or("missing selection config")?
        .clone();
    next.insert(selection.to_owned(), json!(key));
    if family != Family::Delegation {
        next.remove("use_gateway");
    }
    if family == Family::Web {
        let visible = ["search", "extract"].iter().any(|capability| {
            let pin = format!("{capability}_backend");
            state["capabilities"]
                .as_array()
                .is_some_and(|list| list.contains(&json!(capability)))
                && next
                    .get(&pin)
                    .and_then(Value::as_str)
                    .is_none_or(|v| v.trim().is_empty() || v.trim().eq_ignore_ascii_case(key))
        });
        if !visible {
            return Err("backend is shadowed by web capability selections");
        }
    }
    let next = Value::Object(next);
    check_change(before, &next, section, pins)?;
    Ok(next)
}

pub struct PluginBackends<'a>(pub Services<'a>);

impl PluginBackends<'_> {
    fn call(&self, family: Family, op: &str, params: Value) -> Result<Value> {
        let (family, kind, section, selection) = family.spec();
        self.0.invoke(
            Service::Backends,
            &json!({
                "operation":op, "family":family, "kind":kind, "section":section,
                "selection":selection, "params":params
            }),
        )
    }

    pub fn list(&self) -> Result<Vec<Value>> {
        let rows = self.call(Family::Delegation, "list", Value::Null)?;
        rows.as_array()
            .ok_or("invalid backend list")?
            .iter()
            .map(|row| {
                let name = row["name"].as_str().ok_or("missing name")?;
                let label = row["label"].as_str().ok_or("missing label")?;
                Ok(json!({
                    "name": name, "label": label, "available": row["available"] == true,
                    "description": row["summary"].as_str().unwrap_or_default(),
                    "reason": row["reason"].as_str().unwrap_or_default(),
                    "route_keys": row["route_keys"].as_array().cloned().unwrap_or_default()
                }))
            })
            .collect()
    }

    pub fn section(&self) -> Result<Value> {
        let section = self.call(Family::Delegation, "section", Value::Null)?;
        let mut public = json!({});
        for key in ["backend", "model", "provider", "reasoning_effort"] {
            if let Some(v) = section.get(key) {
                public[key] = v.clone();
            }
        }
        if let Some(url) = section["base_url"].as_str() {
            if url.starts_with("https://") && !url.contains(['@', '?', '#', '\\']) {
                public["base_url"] = json!(url);
            }
        }
        if let Some(blocks) = section["backends"].as_object() {
            public["backends"] = json!({});
            for key in blocks.keys() {
                if let Ok(block) = self.config(Family::Delegation, key) {
                    public["backends"][key] = block;
                }
            }
        }
        self.0.ensure_active()?;
        Ok(public)
    }

    pub fn selected(&self, family: Family) -> Result<String> {
        let current = self.call(family, "selected", Value::Null)?;
        match current.as_str() {
            Some("") => Ok(String::new()),
            Some(s) => family.key(s),
            None => Err("invalid selected backend"),
        }
    }

    fn state(&self, family: Family, key: &str) -> Result<Value> {
        let state = self.call(family, "inspect", json!({"name":key}))?;
        if state["owned"] != true || state["reserved"] != false || !state["config"].is_object() {
            return Err("unowned or reserved backend block");
        }
        Ok(state)
    }

    pub fn config(&self, family: Family, name: &str) -> Result<Value> {
        let key = family.key(name)?;
        Ok(self.state(family, &key)?["config"].clone())
    }

    pub fn select(&self, family: Family, name: &str, session: Option<&str>) -> Result<()> {
        if session.is_some() && family != Family::Delegation {
            return Err("immediate selection only applies to delegation");
        }
        self.edit(family, name, true, session, |_| Ok(()))
    }

    pub fn update_config(
        &self,
        family: Family,
        name: &str,
        select: bool,
        change: impl FnMut(&mut Value) -> Result<()>,
    ) -> Result<()> {
        self.edit(family, name, select, None, change)
    }

    fn edit(
        &self,
        family: Family,
        name: &str,
        select: bool,
        session: Option<&str>,
        mut change: impl FnMut(&mut Value) -> Result<()>,
    ) -> Result<()> {
        let key = family.key(name)?;
        let path = family.path(&key);
        for _ in 0..EDIT_ATTEMPTS {
            let state = self.state(family, &key)?;
            if state["managed"] != false || state["revision"].is_null() {
                return Err("configuration unavailable for editing");
            }
            let pins: Vec<String> = serde_json::from_value(state["pins"].clone())
                .map_err(|_| "invalid administrator lock list")?;
            let mut next = state["config"].clone();
            change(&mut next)?;
            if !next.is_object() {
                return Err("backend settings must be an object");
            }
            check_change(&state["config"], &next, &path, &pins)?;
            let selection = select
                .then(|| choose(family, &key, &state, &pins))
                .transpose()?;
            let saved = self.call(
                family,
                "replace_config",
                json!({
                    "name":key, "path":path, "revision":state["revision"],
                    "expected":state["config"], "block":next, "selection":selection,
                    "apply_now":session.is_some(), "session_key":session.unwrap_or_default()
                }),
            )?;
            match saved.as_bool() {
                Some(true) => return Ok(()),
                Some(false) => continue,
                None => return Err("invalid commit result"),
            }
        }
        Err("concurrent configuration changes exhausted retries")
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        available,
        reason || "",
        summary || "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        backends,
        base_url,
    }
}

crate::native::inputs::required! {
    Row {
        label,
        name,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Effective {
        use_gateway,
    }
    Row {
        route_keys,
    }
}

crate::native::inputs::edits! {
    After {
        pop_use_gateway remove ["use_gateway"] => null,
    }
}

crate::native::inputs::assign! {
    Public {
        set_backends ["backends"],
        set_base_url ["base_url"],
    }
}

crate::native::inputs::checks! {
    Row {
        available_is_true ["available"] eq => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserve_nested_locks_and_disallow_unselected_search_backends() {
        let before = json!({"a":{"key":1,"other":0}});
        let pins = vec!["tts.voice.a.key".to_string()];
        assert!(check_change(&before, &json!({}), "tts.voice", &pins).is_err());
        let after = json!({"a":{"key":1,"other":2}});
        assert!(check_change(&before, &after, "tts.voice", &pins).is_ok());
        assert!(Family::Web.key("other").is_err());
        assert_eq!(Family::Web.key("exa").unwrap(), "exa");
        assert!(Family::Transcription.key("provider").is_err());
    }

    #[test]
    fn explicit_ready_unshadowed_user_selection_required() {
        let mut state = json!({
            "user_action":false, "ready":true, "shadowed":false,
            "selection_config":{"use_gateway":true}, "capabilities":["extract"]
        });
        assert!(choose(Family::Web, "exa", &state, &[]).is_err());
        state["user_action"] = json!(true);
        let next = choose(Family::Web, "exa", &state, &[]).unwrap();
        assert_eq!(next, json!({"backend":"exa"}));
        state["selection_config"]["extract_backend"] = json!("other");
        assert!(choose(Family::Web, "exa", &state, &[]).is_err());
    }
}
