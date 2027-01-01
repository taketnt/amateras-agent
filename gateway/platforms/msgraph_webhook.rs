//! Teams-only Graph change intake. The owner supplies trusted peer and subscription verification.
use crate::gateway::platform_adapter::RouteResponse;
use crate::plugins::platforms::teams::adapter::{MAX_BODY_BYTES, MAX_MESSAGE_LENGTH};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, VecDeque},
    net::IpAddr,
};
pub const DEFAULT_MAX_SEEN_RECEIPTS: usize = 5000;
pub const DEFAULT_MAX_BODY_BYTES: usize = MAX_BODY_BYTES;
#[derive(Clone, Copy)]
pub struct Network(IpAddr, u8);
impl Network {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (ip, prefix) = text
            .split_once('/')
            .map_or((text, None), |(s, p)| (s, Some(p)));
        let ip = ip.parse::<IpAddr>().ok()?;
        let bits = if ip.is_ipv4() { 32 } else { 128 };
        let len = match prefix {
            Some(p) => p.parse::<u8>().ok()?,
            None => bits,
        };
        (len <= bits).then_some(Self(ip, len))
    }
    pub fn contains(self, peer: IpAddr) -> bool {
        match (self.0, peer) {
            (IpAddr::V4(a), IpAddr::V4(b)) => {
                (u32::from(a) ^ u32::from(b)).leading_zeros() >= u32::from(self.1)
            }
            (IpAddr::V6(a), IpAddr::V6(b)) => {
                (u128::from(a) ^ u128::from(b)).leading_zeros() >= u32::from(self.1)
            }
            _ => false,
        }
    }
}
fn resource_accepted(resource: &str, allowed: &[String]) -> bool {
    let path = resource.trim().trim_matches('/');
    let first = path.split('/').next().unwrap_or("");
    let teams = matches!(first, "teams" | "chats")
        || (first.ends_with("')")
            && (first.starts_with("teams('") || first.starts_with("chats('")));
    if !teams
        || path.contains(['\\', '?', '#', '%'])
        || path.chars().any(char::is_control)
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return false;
    }
    allowed.iter().any(|item| {
        let prefix = item.trim().trim_end_matches('*').trim_matches('/');
        !prefix.is_empty()
            && (path == prefix
                || path
                    .strip_prefix(prefix)
                    .is_some_and(|s| s.starts_with('/')))
    })
}
pub struct TeamsNotification {
    pub subscription: String,
    pub message_id: String,
    pub resource: String,
    pub change_type: String,
    pub resource_id: Option<String>,
}
impl TeamsNotification {
    pub fn render_prompt(&self, template: &str) -> String {
        let default = "Microsoft Graph change notification:\n\n{change_type} {resource}";
        let template = if template.is_empty() {
            default
        } else {
            template
        };
        let mut text = String::new();
        for (i, s) in template.split('{').enumerate() {
            if i == 0 {
                text.push_str(s);
                continue;
            }
            let Some((key, tail)) = s.split_once('}') else {
                text.push('{');
                text.push_str(s);
                continue;
            };
            match key {
                "subscription_id" | "notification.subscriptionId" => {
                    text.push_str(&self.subscription)
                }
                "resource" | "notification.resource" => text.push_str(&self.resource),
                "change_type" | "notification.changeType" => text.push_str(&self.change_type),
                "notification.resourceData.id" => {
                    text.push_str(self.resource_id.as_deref().unwrap_or(""))
                }
                _ => {
                    text.push('{');
                    text.push_str(key);
                    text.push('}');
                }
            }
            text.push_str(tail);
            if text.len() > MAX_MESSAGE_LENGTH * 4 {
                break;
            }
        }
        text.chars().take(MAX_MESSAGE_LENGTH).collect()
    }
}
#[derive(Default)]
pub struct TeamsIntake {
    seen: BTreeSet<String>,
    order: VecDeque<String>,
    pub accepted: u64,
    pub duplicate: u64,
}
pub struct Policy {
    pub sources: Vec<Network>,
    pub resources: Vec<String>,
    pub max_body: usize,
    pub max_receipts: usize,
}
impl Policy {
    pub fn new(cidrs: &str, resources: Vec<String>) -> Option<Self> {
        let sources = cidrs
            .split(',')
            .map(Network::parse)
            .collect::<Option<Vec<_>>>()?;
        if sources.is_empty() || resources.is_empty() {
            return None;
        }
        Some(Self {
            sources,
            resources,
            max_body: MAX_BODY_BYTES,
            max_receipts: DEFAULT_MAX_SEEN_RECEIPTS,
        })
    }
}
fn status(code: u16) -> RouteResponse {
    RouteResponse {
        status: code,
        ..Default::default()
    }
}
impl TeamsIntake {
    /// Validate clientState locally against its specific subscription and resource.
    /// Only the public projection is passed to the local admission callback.
    pub fn handle(
        &mut self,
        policy: &Policy,
        peer: IpAddr,
        validation: Option<&str>,
        body: &[u8],
        verify: impl Fn(&str, &str, &str) -> bool,
        mut admit: impl FnMut(TeamsNotification) -> Result<(), String>,
    ) -> RouteResponse {
        if !policy.sources.iter().any(|net| net.contains(peer)) {
            return status(403);
        }
        if body.len() > policy.max_body.min(MAX_BODY_BYTES) {
            return status(413);
        }
        if let Some(token) = validation.filter(|t| !t.is_empty()) {
            if token.len() > 4096 || token.chars().any(char::is_control) {
                return status(400);
            }
            return RouteResponse {
                body: token.as_bytes().to_owned(),
                ..Default::default()
            };
        }
        let Ok(value) = serde_json::from_slice::<Value>(body) else {
            return status(400);
        };
        let Some(notifications) = value["value"].as_array() else {
            return status(400);
        };
        let (mut success, mut auth, mut other) = (false, false, false);
        for n in notifications {
            let resource = n["resource"].as_str().unwrap_or("");
            let sub = n["subscriptionId"].as_str().unwrap_or("").trim();
            if sub.is_empty() || !resource_accepted(resource, &policy.resources) {
                other = true;
                continue;
            }
            let state = n["clientState"].as_str().unwrap_or("");
            if state.is_empty() || !verify(sub, resource, state) {
                auth = true;
                continue;
            }
            let id = n["id"].as_str().map(str::trim).filter(|v| !v.is_empty());
            let key = id.map(|id| {
                format!(
                    "{:x}",
                    Sha256::digest(serde_json::json!([sub, id]).to_string().as_bytes())
                )
            });
            if key.as_ref().is_some_and(|k| self.seen.contains(k)) {
                self.duplicate = self.duplicate.saturating_add(1);
                success = true;
                continue;
            }
            let change_type = n["changeType"].as_str().unwrap_or("");
            let data = &n["resourceData"];
            let message_id = id.map(|s| format!("id:{s}")).unwrap_or_else(|| {
                format!(
                    "sha256:{:x}",
                    Sha256::digest(
                        serde_json::json!([
                            sub,
                            resource,
                            change_type,
                            data["id"],
                            data["@odata.etag"]
                        ])
                        .to_string()
                        .as_bytes()
                    )
                )
            });
            let event = TeamsNotification {
                subscription: sub.into(),
                resource: resource.into(),
                message_id,
                change_type: change_type.into(),
                resource_id: data["id"].as_str().map(str::to_owned),
            };
            if admit(event).is_err() {
                return status(503);
            }
            if let Some(k) = key {
                self.seen.insert(k.clone());
                self.order.push_back(k);
                while self.order.len() > policy.max_receipts.clamp(1, DEFAULT_MAX_SEEN_RECEIPTS) {
                    if let Some(old) = self.order.pop_front() {
                        self.seen.remove(&old);
                    }
                }
            }
            self.accepted = self.accepted.saturating_add(1);
            success = true;
        }
        status(if success {
            202
        } else if auth && !other {
            403
        } else {
            400
        })
    }
}

crate::native::patterns::compiled!(TEMPLATE_KEY_PATTERN, r#"\{([a-zA-Z0-9_.]+)\}"#);

crate::native::inputs::fields! {
    Body {
        value,
    }
    Extra {
        accepted_resources || [],
        allowed_source_cidrs,
        client_state,
        health_path => "/health",
    }
}

pub const DEFAULT_PORT: usize = 8646;

crate::native::inputs::required! {
    Counts {
        accepted,
        duplicate,
        other,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Notification {
        client_state ["clientState"],
        id || "",
        resource || "",
        subscription_id ["subscriptionId"] => "unknown",
    }
}

crate::native::inputs::assign! {
    Source {
        set_is_bot ["is_bot"],
    }
}

crate::native::inputs::normalized! {
    Notification {
        id_strip ["id"] trim true true => "",
    }
}
