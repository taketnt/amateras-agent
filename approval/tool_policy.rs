//! Per-tool rules evaluated on the final handler input.
use crate::session_rules::tool_call_entries::canonical_name;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Decision {
    #[default]
    Allow,
    Ask,
    Deny,
}

#[derive(Clone)]
struct Rule {
    name: String,
    target: Option<(String, String)>,
    decision: Decision,
}

#[derive(Default, Clone)]
pub struct Policy(Vec<Rule>);

fn matches(pattern: &str, value: &str) -> bool {
    let value = value.trim().to_lowercase();
    match pattern.strip_suffix('*') {
        Some(prefix) => value.starts_with(prefix),
        None => value == pattern,
    }
}

fn argument(pattern: &str, value: &Value) -> bool {
    match value {
        Value::Array(a) => a.iter().any(|v| argument(pattern, v)),
        Value::Object(m) => m.values().any(|v| argument(pattern, v)),
        Value::String(s) => matches(pattern, s),
        Value::Null => matches(pattern, ""),
        _ => matches(pattern, &value.to_string()),
    }
}

fn pattern(s: &str) -> Result<String, &'static str> {
    let s = s.trim();
    if s.strip_suffix('*')
        .unwrap_or(s)
        .contains(['*', '?', '[', ']', '(', ')'])
    {
        return Err("unsupported tool policy pattern");
    }
    Ok(s.to_lowercase())
}

impl Policy {
    pub(crate) fn gateway_policy() -> Result<Self, String> {
        let raw = match std::env::var("AMATERAS_TOOL_POLICY") {
            Err(std::env::VarError::NotPresent) => return Ok(Self::default()),
            Ok(raw) => raw,
            _ => return Err("invalid AMATERAS_TOOL_POLICY".into()),
        };
        let map = serde_json::from_str(&raw).map_err(|_| "invalid AMATERAS_TOOL_POLICY")?;
        Self::parse(&map).map_err(String::from)
    }

    /// Parse the approvals.tools map. Only exact and trailing-star patterns are supported.
    pub fn parse(map: &Value) -> Result<Self, &'static str> {
        let mut rules = Vec::new();
        for (raw, verb) in map.as_object().ok_or("expected approvals.tools map")? {
            let decision = match verb
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
                .as_str()
            {
                "allow" => Decision::Allow,
                "ask" => Decision::Ask,
                "deny" => Decision::Deny,
                _ => return Err("invalid tool policy decision"),
            };
            let (name, target) = if let Some((name, rest)) = raw.trim().split_once('(') {
                let (key, value) = rest
                    .strip_suffix(')')
                    .and_then(|r| r.split_once('='))
                    .ok_or("expected tool(argument=value)")?;
                if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    return Err("invalid argument name");
                }
                (name, Some((key.to_owned(), pattern(value)?)))
            } else {
                (raw.as_str(), None)
            };
            let name = pattern(name)?;
            if name.is_empty()
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-*".contains(c))
            {
                return Err("invalid tool name");
            }
            rules.push(Rule {
                name: canonical_name(&name).into(),
                target,
                decision,
            });
        }
        Ok(Self(rules))
    }

    pub fn evaluate(&self, name: &str, args: &Value) -> Decision {
        let name = canonical_name(name);
        self.0
            .iter()
            .filter(|r| {
                matches(&r.name, name)
                    && r.target.as_ref().is_none_or(|(k, v)| argument(v, &args[k]))
            })
            .map(|r| r.decision)
            .max()
            .unwrap_or_default()
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct ToolRule {
        key: String,
        tool: String,
        verb: String,
        arg: Option<String> => null,
        value: Option<String> => null,
    }
}

crate::native::failure::named! {
    ToolPolicyUnavailable: ["Exception"],
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        approved,
        message,
    }
}

pub const DISPLAY_ARGS_CHARS: usize = 600;

crate::native::inputs::required! {
    Targeted {
        arg,
        tool,
        value,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Approvals {
        tools,
    }
}

crate::native::inputs::checks! {
    Result {
        has_approved ["approved"] truthy,
    }
}
