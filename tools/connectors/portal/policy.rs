//! Compose member policy patches without rewriting organization or role rules.
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidPolicy;

pub fn valid_slug(name: &str) -> bool {
    let first = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    name.bytes().next().is_some_and(first)
        && name.bytes().all(|b| first(b) || matches!(b, b'_' | b'-'))
}

struct Member<'a> {
    allow: bool,
    connectors: Vec<&'a str>,
}

impl<'a> Member<'a> {
    fn new(body: Option<&'a Value>) -> Result<Self, InvalidPolicy> {
        let (allow, raw) = match body {
            None => (false, None),
            Some(body) => match body["mode"].as_str() {
                Some("unrestricted") => (false, None),
                Some("deny-all") => (true, None),
                Some("allow") => (true, Some(&body["connectors"])),
                Some("deny") => (false, Some(&body["disabled_connectors"])),
                _ => return Err(InvalidPolicy),
            },
        };
        let mut connectors = Vec::new();
        if let Some(raw) = raw {
            for value in raw.as_array().ok_or(InvalidPolicy)? {
                connectors.push(
                    value
                        .as_str()
                        .filter(|v| valid_slug(v))
                        .ok_or(InvalidPolicy)?,
                );
            }
        }
        Ok(Self { allow, connectors })
    }
    fn permits(&self, slug: &str) -> bool {
        self.connectors.contains(&slug) == self.allow
    }
    fn patch(&self) -> Value {
        let mut patch = json!({"scope":"member"});
        patch[if self.allow {
            "connectors"
        } else {
            "disabledConnectors"
        }] = json!(self.connectors);
        patch
    }
}

pub fn member_allows(body: Option<&Value>, slug: &str) -> Result<bool, InvalidPolicy> {
    if !valid_slug(slug) {
        return Err(InvalidPolicy);
    }
    Ok(Member::new(body)?.permits(slug))
}

pub fn compose_connector_write(
    body: Option<&Value>,
    slug: &str,
    enabled: bool,
) -> Result<Value, InvalidPolicy> {
    if !valid_slug(slug) {
        return Err(InvalidPolicy);
    }
    let mut member = Member::new(body)?;
    member.connectors.retain(|&s| s != slug);
    if enabled == member.allow {
        member.connectors.push(slug);
    }
    Ok(member.patch())
}

pub fn compose_tools_write(
    body: Option<&Value>,
    slug: &str,
    disabled: &[Value],
) -> Result<Value, InvalidPolicy> {
    let member = Member::new(body)?;
    if !valid_slug(slug)
        || !member.permits(slug)
        || disabled.len() > 2000
        || disabled.iter().any(|v| {
            v.as_str().is_none_or(|s| {
                s.trim().is_empty() || s.chars().count() > 256 || s.chars().any(char::is_control)
            })
        })
    {
        return Err(InvalidPolicy);
    }
    let mut patch = member.patch();
    patch["tools"] = json!({slug:disabled});
    Ok(patch)
}
