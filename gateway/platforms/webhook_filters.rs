//! Local webhook predicates. Unavailable capabilities fail closed, including under negation.
use serde_json::Value;
use std::path::{Path, PathBuf};
pub const DEFAULT_SCRIPT_TIMEOUT_SECONDS: u64 = 30;
pub trait FilterHost {
    fn regex(&self, _pattern: &str, _value: &str) -> Option<bool> {
        None
    }
    fn profile_list(&self, _name: &str) -> Option<String> {
        None
    }
}
impl FilterHost for () {}
pub fn filter_values(raw: &str) -> Vec<Value> {
    let raw = raw.trim_start_matches('\u{feff}');
    match serde_json::from_str(raw) {
        Ok(Value::Array(a)) => a,
        Ok(Value::Object(o)) => o.keys().cloned().map(Value::String).collect(),
        Ok(v) => vec![v],
        Err(_) => raw
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.into())
            .collect(),
    }
}
pub fn resolve_script_path(home: &Path, name: &str) -> Option<PathBuf> {
    let base = home.canonicalize().ok()?;
    let scripts = base.join("scripts").canonicalize().ok()?;
    if !scripts.starts_with(&base) || scripts == base {
        return None;
    }
    let name = name.trim();
    let path = if let Some(rest) = name.strip_prefix("~/.amateras/") {
        base.join(rest)
    } else {
        scripts.join(name)
    };
    let path = path.canonicalize().ok()?;
    (path.starts_with(&scripts) && path.is_file()).then_some(path)
}
/// Only consume output already redacted by an authorized host. No process is launched.
pub fn script_result(payload: &Value, exit_code: i32, redacted_stdout: &str) -> Option<Value> {
    let text = redacted_stdout.trim();
    if exit_code != 0 || matches!(text, "" | "[SILENT]" | "[REDACTED - redaction failed]") {
        return None;
    }
    let v = match serde_json::from_str::<Value>(text) {
        Ok(v) => v,
        Err(_) if payload.is_object() => {
            let mut v = payload.clone();
            v["script_output"] = text.into();
            v
        }
        Err(_) => return None,
    };
    (v.is_object()
        && v["[SILENT]"] != true
        && v["__amateras_ignore__"] != true
        && v["__hermes_ignore__"] != true)
        .then_some(v)
}
fn stringify(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        _ => v.to_string(),
    }
}
pub struct WebhookRouteProcessor<'a> {
    pub host: &'a dyn FilterHost,
    pub payload: &'a Value,
    pub headers: &'a Value,
    pub event_type: &'a str,
}
impl WebhookRouteProcessor<'_> {
    pub fn resolve_filter_field(&self, field: &str) -> Option<Value> {
        let mut parts = field.trim().split('.').filter(|x| !x.is_empty()).peekable();
        let mut v = match *parts.peek()? {
            "payload" => {
                parts.next();
                self.payload.get("payload").unwrap_or(self.payload)
            }
            "event" | "event_type" => {
                parts.next();
                return parts.next().is_none().then(|| self.event_type.into());
            }
            "headers" => {
                parts.next();
                self.headers
            }
            _ => self.payload,
        };
        for key in parts {
            v = if v.is_array() && key.bytes().all(|b| b.is_ascii_digit()) {
                v.get(key.parse::<usize>().ok()?)?
            } else {
                v.get(key)?
            };
        }
        Some(v.clone())
    }
    fn evaluate(&self, s: &Value, depth: u8) -> Option<bool> {
        if depth > 48 || !s.is_object() {
            return None;
        }
        for name in ["all", "any"] {
            if let Some(items) = s.get(name) {
                let all = name == "all";
                for item in items.as_array()? {
                    if self.evaluate(item, depth + 1)? != all {
                        return Some(!all);
                    }
                }
                return Some(all);
            }
        }
        if let Some(item) = s.get("not") {
            return Some(!self.evaluate(item, depth + 1)?);
        }
        let field = s["field"].as_str()?;
        if field.trim().trim_matches('.').is_empty() {
            return None;
        }
        let owned = self.resolve_filter_field(field);
        let v = owned.as_ref();
        if let Some(x) = s.get("exists") {
            return Some(v.is_some() == x.as_bool()?);
        }
        if s["missing"] == true {
            return Some(v.is_none());
        }
        if let Some(x) = s.get("equals") {
            return Some(v == Some(x));
        }
        if let Some(x) = s.get("not_equals") {
            return Some(v != Some(x));
        }
        let Some(v) = v else { return Some(false) };
        if let Some(x) = s.get("contains") {
            return Some(match v {
                Value::Array(a) => a.contains(x),
                Value::Object(o) => o.contains_key(x.as_str()?),
                _ => stringify(v).contains(&stringify(x)),
            });
        }
        if let Some(x) = s.get("in") {
            return Some(x.as_array()?.contains(v));
        }
        if let Some(x) = s.get("in_file") {
            let path = x.as_str()?;
            if path.is_empty()
                || !Path::new(path)
                    .components()
                    .all(|p| matches!(p, std::path::Component::Normal(_)))
            {
                return None;
            }
            return Some(filter_values(&self.host.profile_list(path)?).contains(v));
        }
        self.host.regex(s["regex"].as_str()?, &stringify(v))
    }
    pub fn filter_matches(&self, s: &Value) -> bool {
        self.evaluate(s, 0) == Some(true)
    }
    pub fn route_filters_match(&self, config: &Value) -> bool {
        match &config["filters"] {
            Value::Null => config.is_object(),
            Value::Array(items) => items.iter().all(|s| self.filter_matches(s)),
            s => self.filter_matches(s),
        }
    }
}

crate::hermes_cli::config::readers! {
    RouteConfig {
        filters,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    RouteConfig {
        filters || [],
    }
    Spec {
        field,
        missing,
        not_field ["not"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Spec {
        exists ["exists"],
        not_field ["not"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Spec {
        not_field ["not"],
    }
}

crate::native::inputs::checks! {
    Spec {
        missing_is_true ["missing"] eq => true,
    }
}
